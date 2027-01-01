use crate::downloads;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::Duration,
};
use windows::{
    core::w,
    Win32::{Foundation::ERROR_SUCCESS, Storage::FileSystem::FILE_SHARE_READ, System::Registry::*},
};

const REPO: &str = "yamix0/luma-launcher";
const MAX_SIZE: u64 = 512 * 1024 * 1024;

#[derive(Clone)]
struct Release {
    version: String,
    size: u64,
    hash: String,
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        *number = part.parse().ok()?;
        if number.to_string() != part {
            return None;
        }
    }
    parts.next().is_none().then_some(numbers)
}

// A stable release supersedes an RC with the same numeric version.
fn newer_stable(next: [u32; 3], current: &str) -> bool {
    let (base, rc) = current
        .split_once("-rc.")
        .map_or((current, false), |(v, _)| (v, true));
    version(base).is_some_and(|installed| next > installed || (rc && next == installed))
}

fn latest(json: &Value) -> Result<Option<Release>, ()> {
    if json["draft"] != false || json["prerelease"] != false {
        return Ok(None);
    }
    let Some(tag) = json["tag_name"].as_str().and_then(|s| s.strip_prefix('v')) else {
        return Ok(None);
    };
    let Some(next) = version(tag) else {
        return Ok(None);
    };
    if !newer_stable(next, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let name = format!("Luma-Setup-{tag}-x64.exe");
    let asset = json["assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|a| a["name"] == name && a["state"] == "uploaded")
        })
        .ok_or(())?;
    let size = asset["size"]
        .as_u64()
        .filter(|n| (1..=MAX_SIZE).contains(n))
        .ok_or(())?;
    let hash = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or(())?;
    Ok(Some(Release {
        version: tag.into(),
        size,
        hash: hash.to_ascii_lowercase(),
    }))
}

fn check() -> Result<Option<Release>, ()> {
    let mut bytes = Vec::new();
    match downloads::request(
        "api.github.com",
        &format!("/repos/{REPO}/releases/latest"),
        2 * 1024 * 1024,
        true,
        |chunk| {
            bytes.extend_from_slice(chunk);
            true
        },
    ) {
        Some(404) => Ok(None),
        Some(200) => latest(&serde_json::from_slice(&bytes).map_err(|_| ())?),
        _ => Err(()),
    }
}

impl Release {
    // Deny writes and replacement until the verified image has been started.
    fn verify(&self, path: &Path) -> Option<File> {
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)
            .ok()?;
        if file.metadata().ok()?.len() != self.size {
            return None;
        }
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).ok()?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        (format!("{:x}", hash.finalize()) == self.hash).then_some(file)
    }

    fn download(&self, path: &Path, cancel: &AtomicBool, progress: impl Fn(u64)) -> Result<(), ()> {
        let url = format!(
            "/{REPO}/releases/download/v{0}/Luma-Setup-{0}-x64.exe",
            self.version
        );
        self.stage(path, cancel, |file| {
            let mut bytes = 0;
            let status =
                downloads::request("github.com", &url, self.size as usize, true, |chunk| {
                    if cancel.load(Ordering::Relaxed) || file.write_all(chunk).is_err() {
                        return false;
                    }
                    let previous = bytes * 100 / self.size;
                    bytes += chunk.len() as u64;
                    let percent = bytes * 100 / self.size;
                    if percent != previous {
                        progress(percent);
                    }
                    true
                });
            (status == Some(200)).then_some(()).ok_or(())
        })
    }

    fn stage(
        &self,
        path: &Path,
        cancel: &AtomicBool,
        transfer: impl FnOnce(&mut File) -> Result<(), ()>,
    ) -> Result<(), ()> {
        fs::create_dir_all(path.parent().ok_or(())?).map_err(|_| ())?;
        let part = path.with_extension("exe.part");
        let _ = fs::remove_file(&part);
        let mut file = File::create_new(&part).map_err(|_| ())?;
        let result = transfer(&mut file).and_then(|_| file.sync_all().map_err(|_| ()));
        drop(file);
        if result.is_err()
            || cancel.load(Ordering::Relaxed)
            || self.verify(&part).is_none()
            || fs::rename(&part, path).is_err()
        {
            let _ = fs::remove_file(&part);
            return Err(());
        }
        Ok(())
    }
}

fn installed() -> bool {
    let mut raw = vec![0u16; 32768];
    let mut size = (raw.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\ac17f462-0e10-5c7e-9f2b-558f1cc0aa62"),
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(raw.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size < 2 {
        return false;
    }
    let dir = String::from_utf16_lossy(&raw[..size as usize / 2 - 1]);
    let registered = Path::new(&dir).join("Luma.exe");
    std::env::current_exe()
        .and_then(fs::canonicalize)
        .is_ok_and(|exe| fs::canonicalize(registered).is_ok_and(|path| exe == path))
}

enum State {
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(Arc<AtomicBool>, u64),
    Ready(Release),
    Verifying,
    Verified(File),
    Failed,
}

pub struct Updater {
    path: PathBuf,
    state: State,
    send: mpsc::Sender<State>,
    receive: mpsc::Receiver<State>,
    wake: fn(isize),
    handle: isize,
}

impl Updater {
    pub fn new(profile: &Path, handle: isize, wake: fn(isize), updated: bool) -> Option<Self> {
        if !installed() {
            return None;
        }
        let path = profile.with_file_name("updates").join("Luma-Setup.exe");
        if updated {
            let file = path.clone();
            thread::spawn(move || {
                for _ in 0..10 {
                    if fs::remove_file(&file).is_ok() || !file.exists() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
            });
        }
        let (send, receive) = mpsc::channel();
        let mut updater = Self {
            path,
            state: State::Idle,
            send,
            receive,
            handle,
            wake,
        };
        updater.check();
        Some(updater)
    }

    pub fn label(&self) -> String {
        match &self.state {
            State::Idle => "Check for updates".into(),
            State::Checking => "Checking…".into(),
            State::Current => "Up to date".into(),
            State::Available(r) => format!("Download {}", r.version),
            State::Downloading(cancel, _) if cancel.load(Ordering::Relaxed) => "Canceling…".into(),
            State::Downloading(_, percent) => format!("Cancel · {percent}%"),
            State::Ready(r) => format!("Install {} & restart", r.version),
            State::Verifying | State::Verified(_) => "Verifying…".into(),
            State::Failed => "Retry update".into(),
        }
    }

    pub fn offer(&self) -> Option<(&str, u64)> {
        match &self.state {
            State::Available(r) | State::Ready(r) => Some((&r.version, r.size)),
            _ => None,
        }
    }

    pub fn release_notes(&self) -> Option<String> {
        self.offer()
            .map(|(version, _)| format!("https://github.com/{REPO}/releases/tag/v{version}"))
    }

    pub fn refresh(&mut self) {
        if self.offer().is_some() {
            self.start_check();
        } else {
            self.check();
        }
    }

    fn checked(
        result: Result<Option<Release>, ()>,
        previous: Option<Release>,
        path: &Path,
    ) -> State {
        match result {
            Ok(None) => State::Current,
            Ok(Some(r)) if r.verify(path).is_some() => State::Ready(r),
            Ok(Some(r)) => State::Available(r),
            Err(()) => match previous {
                Some(r) if r.verify(path).is_some() => State::Ready(r),
                _ => State::Failed,
            },
        }
    }

    fn start_check(&mut self) {
        let previous = match std::mem::replace(&mut self.state, State::Checking) {
            State::Ready(r) => Some(r),
            _ => None,
        };
        let (path, send, wake, handle) =
            (self.path.clone(), self.send.clone(), self.wake, self.handle);
        thread::spawn(move || {
            if send.send(Self::checked(check(), previous, &path)).is_ok() {
                wake(handle);
            }
        });
    }

    pub fn ready_to_install(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }
    pub fn installing(&self) -> bool {
        matches!(self.state, State::Verifying | State::Verified(_))
    }

    pub fn check(&mut self) {
        if matches!(self.state, State::Idle | State::Current | State::Failed) {
            self.action();
        }
    }

    pub fn activate(&mut self, displayed: &str) {
        if self.label() == displayed {
            self.action();
        }
    }

    fn action(&mut self) {
        let send = self.send.clone();
        let wake = self.wake;
        let handle = self.handle;
        let path = self.path.clone();
        let notify = move |state| {
            if send.send(state).is_ok() {
                wake(handle);
            }
        };
        match &self.state {
            State::Idle | State::Current | State::Failed => self.start_check(),
            State::Available(release) => {
                let release = release.clone();
                let cancel = Arc::new(AtomicBool::new(false));
                self.state = State::Downloading(cancel.clone(), 0);
                thread::spawn(move || {
                    let result = release.download(&path, &cancel, |p| {
                        notify(State::Downloading(cancel.clone(), p));
                    });
                    notify(match result {
                        Ok(()) => State::Ready(release),
                        Err(()) if cancel.load(Ordering::Relaxed) => State::Available(release),
                        Err(()) => State::Failed,
                    });
                });
            }
            State::Downloading(cancel, _) => cancel.store(true, Ordering::Relaxed),
            State::Ready(release) => {
                let release = release.clone();
                self.state = State::Verifying;
                thread::spawn(move || {
                    notify(release.verify(&path).map_or(State::Failed, State::Verified));
                });
            }
            _ => {}
        }
    }

    pub fn finish(&mut self, busy: bool) -> bool {
        for state in self.receive.try_iter() {
            self.state = state;
        }
        if let State::Verified(_lock) = &self.state {
            if !busy
                && Command::new(&self.path)
                    .args(["/S", "--updated", "--force-run"])
                    .spawn()
                    .is_ok()
            {
                return true;
            }
            self.state = State::Failed;
        }
        false
    }
}

impl Drop for Updater {
    fn drop(&mut self) {
        if let State::Downloading(cancel, _) = &self.state {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests;

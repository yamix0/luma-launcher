//! Close only the original publisher window after a tracked game exits.
use super::*;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::atomic::AtomicU64,
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{FILETIME, HANDLE, WAIT_TIMEOUT},
        System::Diagnostics::ToolHelp::*,
        UI::Shell::*,
    },
};

static GENERATION: AtomicU64 = AtomicU64::new(0);

pub struct Launcher {
    bootstrap: OwnedHandle,
    game: PublisherGame,
    path: PathBuf,
}

impl Launcher {
    pub fn cancel_pending() {
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }

    pub fn open(game: PublisherGame, path: &Path) -> windows::core::Result<Option<Self>> {
        let file = HSTRING::from(path.as_os_str());
        let dir = HSTRING::from(path.parent().unwrap_or(path).as_os_str());
        let args = HSTRING::from(game.arguments());
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: PCWSTR(dir.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe {
            ShellExecuteExW(&mut info)?;
        }
        let handle = info.hProcess;
        // Shell activation can succeed without returning a newly started process.
        Ok((!handle.is_invalid()).then(|| Self {
            bootstrap: unsafe { OwnedHandle::from_raw_handle(handle.0) },
            game,
            path: path.to_owned(),
        }))
    }

    pub fn after_exit(self, watch: PathBuf) {
        let generation = GENERATION.load(Ordering::Acquire);
        thread::spawn(move || {
            with_automation(|api| self.close_ready(api, &watch, generation));
        });
    }

    fn close_ready(&self, api: &IUIAutomation2, watch: &Path, generation: u64) -> Option<()> {
        let start = Instant::now();
        let valid = || {
            GENERATION.load(Ordering::Acquire) == generation
                && start.elapsed() < Duration::from_secs(10)
        };
        let title = HSTRING::from(title(self.game));
        let mut previous = None;
        // Allow the game's bootstrap to finish and the launcher to restore its idle UI.
        thread::sleep(Duration::from_secs(1));
        while valid() {
            thread::sleep(Duration::from_millis(650));
            let Ok(hwnd) = (unsafe { FindWindowW(None, &title) }) else {
                if previous.is_some() {
                    return None;
                }
                continue;
            };
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                if previous.is_some() {
                    return None;
                }
                continue;
            }
            let pid = window_pid(hwnd)?;
            let child = self.owned_child(pid)?;
            // A visible update, modal or conflicting action aborts this attempt permanently.
            let ready = probe(api, hwnd, self.game, &self.path)??;
            if let Some((last, button)) = previous {
                if last != hwnd
                    || !unsafe { api.CompareElements(&button, &ready.button) }
                        .ok()?
                        .as_bool()
                    || crate::playback::game_running(watch) != Some(false)
                {
                    return None;
                }
                unsafe {
                    if let Some(tab) = ready.selected {
                        if tab.CurrentClassName().ok()? != SELECTED
                            || tab.CurrentName().ok()? != "Wuthering Waves"
                            || !tab.CurrentIsEnabled().ok()?.as_bool()
                        {
                            return None;
                        }
                    }
                    if !ready.button.CurrentIsEnabled().ok()?.as_bool()
                        || ready.button.CurrentIsOffscreen().ok()?.as_bool()
                        || ready.label.CurrentIsOffscreen().ok()?.as_bool()
                        || !ready.label.CurrentIsEnabled().ok()?.as_bool()
                        || ready.label.CurrentName().ok()? != start_label(self.game)
                        || window_pid(hwnd)? != pid
                        || WaitForSingleObject(HANDLE(child.as_raw_handle()), 0) != WAIT_TIMEOUT
                        || !valid()
                    {
                        return None;
                    }
                    return PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).ok();
                }
            }
            previous = Some((hwnd, ready.button));
        }
        None
    }

    fn owned_child(&self, pid: u32) -> Option<OwnedHandle> {
        unsafe {
            let parent = HANDLE(self.bootstrap.as_raw_handle());
            let expected = GetProcessId(parent);
            let process = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .ok()?;
            let child = OwnedHandle::from_raw_handle(process.0);
            let (born, _) = times(process)?;
            let (opened, exited) = times(parent)?;
            let exited = if WaitForSingleObject(parent, 0) == WAIT_TIMEOUT {
                0
            } else {
                exited
            };
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let _guard = OwnedHandle::from_raw_handle(snapshot.0);
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            Process32FirstW(snapshot, &mut entry).ok()?;
            while entry.th32ProcessID != pid {
                Process32NextW(snapshot, &mut entry).ok()?;
            }
            spawned_by(expected, entry.th32ParentProcessID, opened, exited, born).then_some(child)
        }
    }
}

fn window_pid(hwnd: HWND) -> Option<u32> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (pid != 0
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetLastActivePopup(hwnd) == hwnd)
            .then_some(pid)
    }
}

fn times(process: HANDLE) -> Option<(u64, u64)> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe {
        GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user).ok()?;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some((ticks(start), ticks(end)))
}

fn spawned_by(expected: u32, parent: u32, opened: u64, exited: u64, born: u64) -> bool {
    expected != 0
        && expected == parent
        && opened > 0
        && born >= opened
        && (exited == 0 || born <= exited)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_direct_child_born_during_this_launch() {
        assert!(spawned_by(7, 7, 100, 120, 110));
        assert!(spawned_by(7, 7, 100, 0, 110));
        assert!(!spawned_by(7, 8, 100, 120, 110));
        assert!(!spawned_by(7, 7, 100, 120, 90));
        assert!(!spawned_by(7, 7, 100, 120, 130));
        assert!(!spawned_by(0, 0, 100, 120, 110));
    }
}

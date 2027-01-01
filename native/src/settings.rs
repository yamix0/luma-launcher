use crate::profile::{new_id, Profile};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Instant,
};
use windows::{
    core::{w, HSTRING},
    Win32::{Foundation::*, Graphics::Gdi::*, System::Registry::*, UI::WindowsAndMessaging::*},
};

pub enum Change {
    Setup {
        scan: bool,
        grid: bool,
        motion: bool,
    },
    Flag(&'static str, bool),
    Close(&'static str),
    Folders(&'static str, Vec<PathBuf>, bool),
    Startup(bool),
}

// Re-read on the writer thread. Never serialize the reduced Rust profile over Electron's JSON.
pub fn save(library: &Path, change: Change) -> io::Result<()> {
    if let Change::Startup(on) = change {
        return set_startup(on);
    }
    let path = library.with_file_name("settings.json");
    let read = || match fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let before = read()?;
    let mut data: Value = match before.as_deref() {
        None => json!({}),
        Some(bytes) => serde_json::from_slice(bytes)?,
    };
    if !data.is_object() {
        return Err(io::Error::other("Invalid settings.json"));
    }
    match change {
        Change::Startup(_) => unreachable!(),
        Change::Setup { scan, grid, motion } => {
            data["welcome"] = false.into();
            data["motion"] = motion.into();
            data["gridOnStart"] = grid.into();
            data["auto"] = scan.into();
            data["liveDiscovery"] = scan.into();
        }
        Change::Flag(key, value) => {
            if matches!(key, "auto" | "liveDiscovery") {
                let auto = data["auto"].as_bool().unwrap_or(true) && data["welcome"] != true;
                let live =
                    data["liveDiscovery"].as_bool().unwrap_or(auto) && data["welcome"] != true;
                data["auto"] = auto.into();
                data["liveDiscovery"] = live.into();
                if data["welcome"] == true {
                    data["welcome"] = false.into();
                }
            }
            data[key] = value.into();
        }
        Change::Close(mode) => data["closeMode"] = mode.into(),
        Change::Folders(field, paths, remove) => {
            if data[field].is_null() {
                data[field] = json!([])
            }
            let roots = data[field]
                .as_array_mut()
                .ok_or_else(|| io::Error::other("Invalid folder list"))?;
            for p in paths {
                let matches = |v: &Value| {
                    v.as_str().is_some_and(|s| {
                        luma_native::files::key(Path::new(s)) == luma_native::files::key(&p)
                    })
                };
                if remove {
                    roots.retain(|v| !matches(v))
                } else if !p.is_absolute() || !p.is_dir() {
                    return Err(io::Error::other("Folder unavailable"));
                } else if !roots.iter().any(matches) {
                    roots.push(json!(p))
                }
            }
        }
    }
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    if let Some(bytes) = &before {
        let backup = dir.join("settings.json.before-s9.bak");
        if !backup.exists() {
            let mut out = fs::File::create_new(backup)?;
            out.write_all(bytes)?;
            out.sync_all()?;
        }
    }
    let tmp = dir.join(format!("settings-{}.tmp", new_id()?));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut f, &data)?;
        f.sync_all()?;
        drop(f);
        if read()? != before {
            return Err(io::Error::other("Settings changed in another app"));
        }
        fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

const RUN: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
pub fn startup() -> Option<bool> {
    let mut buf = [0u16; 2048];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            w!("Luma"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Some(false);
    }
    status.ok().ok()?;
    let command = String::from_utf16(&buf[..buf.iter().position(|&n| n == 0)?]).ok()?;
    command
        .trim_matches('"')
        .eq_ignore_ascii_case(&std::env::current_exe().ok()?.to_string_lossy())
        .then_some(true)
}
fn set_startup(on: bool) -> io::Result<()> {
    let old =
        startup().ok_or_else(|| io::Error::other("Another startup command already exists"))?;
    if on == old {
        return Ok(());
    }
    unsafe {
        let value = HSTRING::from(format!("\"{}\"", std::env::current_exe()?.display()));
        let code = if on {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                w!("Luma"),
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                ((value.len() + 1) * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Luma"))
        };
        code.ok().map_err(io::Error::other)
    }
}

#[derive(Default)]
pub struct Fullscreen(Option<(WINDOWPLACEMENT, i32)>);
impl Fullscreen {
    pub fn apply(&mut self, hwnd: HWND, on: bool) -> windows::core::Result<()> {
        if self.0.is_some() == on {
            return Ok(());
        }
        unsafe {
            let flags = SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE;
            if let Some((placement, style)) = self.0.take() {
                SetWindowLongW(hwnd, GWL_STYLE, style);
                SetWindowPlacement(hwnd, &placement)?;
                SetWindowPos(hwnd, None, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE)?;
            } else {
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                GetWindowPlacement(hwnd, &mut placement)?;
                let style = GetWindowLongW(hwnd, GWL_STYLE);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info)
                    .ok()?;
                let r = info.rcMonitor;
                self.0 = Some((placement, style));
                if IsZoomed(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as i32));
                SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    flags,
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Welcome,
    Install,
    Notes,
    General,
    Appearance,
    Library,
    Folders,
    Excluded,
    Artwork,
    Cache,
    ClearCache,
    About,
}
#[derive(Default)]
pub struct Panel {
    pub grid: bool,
    pub reduced: bool,
    pub finish_scan: Option<bool>,
    pub switch: Option<(usize, Instant)>,
    pub travel: f32,
    pub page: Page,
    pub selected: Option<usize>,
    pub folder: usize,
    pub profile: Option<Profile>,
    pub startup: Option<bool>,
    pub installed: bool,
    pub saving: bool,
    pub slide: Option<Instant>,
    pub progress: f32,
}
impl Panel {
    pub fn folders<'a>(&self, p: &'a Profile) -> &'a [PathBuf] {
        if self.page == Page::Excluded {
            &p.excluded
        } else {
            &p.roots
        }
    }
    pub fn field(&self) -> &'static str {
        if self.page == Page::Excluded {
            "excludedFolders"
        } else {
            "roots"
        }
    }
    pub fn go(&mut self, page: Page) {
        self.switch = None;
        self.page = page;
        self.slide = Some(Instant::now());
        self.progress = 0.;
        self.selected = None;
    }
    pub fn back(&mut self) -> bool {
        match self.page {
            Page::Home | Page::Welcome => return false,
            Page::Install | Page::Notes => self.go(Page::About),
            Page::Cache => self.go(Page::Artwork),
            Page::ClearCache => self.go(Page::Cache),
            Page::Folders | Page::Excluded => self.go(Page::Library),
            _ => self.go(Page::Home),
        }
        true
    }
    pub fn tick(&mut self, now: Instant, motion: bool) {
        if let Some((_, start)) = self.switch {
            let t = if motion {
                (now.saturating_duration_since(start).as_secs_f32() / 0.16).min(1.)
            } else {
                1.
            };
            self.travel = t * t * (3. - 2. * t);
            if t >= 1. {
                self.switch = None;
            }
        }
        if let Some(start) = self.slide {
            let t = if motion {
                (now.saturating_duration_since(start).as_secs_f32() / 0.17).min(1.)
            } else {
                1.
            };
            self.progress = 1. - (1. - t).powi(3);
            if t >= 1. {
                self.slide = None;
            }
        }
    }
    pub fn title(&self) -> &'static str {
        if self.saving {
            return "Saving…";
        }
        match self.page {
            Page::Welcome => "Welcome to Luma",
            Page::Notes => "What's new",
            Page::Install => "Restart Luma?",
            Page::Home => "Settings",
            Page::General => "General",
            Page::Appearance => "Appearance",
            Page::Library => "Library",
            Page::Excluded => "Excluded folders",
            Page::Folders => "Scan folders",
            Page::Cache => "Artwork cache",
            Page::ClearCache => "Clear downloads?",
            Page::Artwork => "Artwork",
            Page::About => "About Luma",
        }
    }
    pub fn labels(&self) -> &'static [&'static str] {
        match self.page {
            Page::Welcome => &[
                "Grid on startup",
                "Reduce motion",
                "Scan my libraries",
                "Start with manual setup",
            ],
            Page::Notes => &[
                "Back",
                "Multi-drive scanning",
                "Repair game paths",
                "Artwork & cache tools",
                "All releases on GitHub",
            ],
            Page::Install => &["Cancel", "Install and restart"],
            Page::Home => &[
                "General",
                "Appearance",
                "Library",
                "Artwork",
                "About & updates",
                "Scan libraries",
            ],
            Page::General => &[
                "Back",
                "When closing",
                "Return after game",
                "Start with Windows",
            ],
            Page::Appearance => &[
                "Back",
                "Animations",
                "Full screen · F11",
                "Detected logos",
                "Grid on startup",
            ],
            Page::Library => &[
                "Back",
                "Scan on startup",
                "Live discovery",
                "Scan folders",
                "Excluded folders",
                "Deep scan",
            ],
            Page::Excluded => &[
                "Back",
                "Exclude folders",
                "Previous folder",
                "Next folder",
                "Include again",
            ],
            Page::Folders => &[
                "Back",
                "Add folder",
                "Previous folder",
                "Next folder",
                "Remove from scan",
            ],
            Page::Artwork => &[
                "Back",
                "Auto-download",
                "SteamGridDB key",
                "Open artwork folder",
                "Manage cache",
            ],
            Page::Cache => &[
                "Back",
                "Check usage",
                "Clean unused images",
                "Clear all downloads…",
            ],
            Page::ClearCache => &["Cancel", "Clear cached images"],
            Page::About => &[
                "Back",
                "Luma for Windows",
                "GitHub project",
                "Check for updates",
                "Release notes",
            ],
        }
    }
    pub fn toggle(&self, i: usize) -> Option<(&'static str, bool)> {
        let p = self.profile.as_ref()?;
        Some(match (self.page, i) {
            (Page::General, 2) => ("returnAfterGame", p.return_after),
            (Page::Appearance, 4) => ("gridOnStart", p.grid),
            (Page::Appearance, 1) => ("motion", p.motion),
            (Page::Appearance, 2) => ("fullscreen", p.fullscreen),
            (Page::Appearance, 3) => ("scannedLogos", p.scanned_logos),
            (Page::Library, 1) => ("auto", p.auto),
            (Page::Library, 2) => ("liveDiscovery", p.live),
            (Page::Artwork, 1) => ("autoArtwork", p.online),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_is_only_for_new_profiles_and_survives_restart() {
        let file = fixture(b"{}");
        assert!(!Profile::open(file.clone()).welcome);
        fs::remove_file(file.with_file_name("settings.json")).unwrap();
        assert!(Profile::open(file.clone()).welcome);
        save(
            &file,
            Change::Setup {
                scan: false,
                grid: true,
                motion: false,
            },
        )
        .unwrap();
        let p = Profile::open(file);
        assert!(!p.welcome && !p.auto && !p.live && p.grid && !p.motion);
    }
    fn fixture(bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("luma-s9-{}", new_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("settings.json"), bytes).unwrap();
        dir.join("games.json")
    }
    #[test]
    fn retains_legacy_values_and_external_changes_across_restarts() {
        let original=br#"{"language":"vi","audio":{"enabled":true},"ignored":["old"],"closeMode":"tray","welcome":true,"unknown":7}"#;
        let file = fixture(original);
        let path = file.with_file_name("settings.json");
        save(&file, Change::Flag("motion", false)).unwrap();
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["welcome"], true);
        value["external"] = json!(["another edit"]);
        fs::write(&path, value.to_string()).unwrap();
        save(&file, Change::Flag("liveDiscovery", true)).unwrap();
        let p = Profile::open(file.clone());
        assert!(p.live && !p.auto && !p.motion && p.tray);
        save(&file, Change::Close("exit")).unwrap();
        let final_value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for key in ["external", "language", "audio", "ignored", "unknown"] {
            assert_eq!(value[key], final_value[key]);
        }
        assert_eq!(
            fs::read(file.with_file_name("settings.json.before-s9.bak")).unwrap(),
            original
        );
        assert!(!file.exists());
    }
    #[test]
    fn scan_roots_are_deduplicated_and_removal_leaves_files_alone() {
        let file = fixture(b"{}");
        let root = file.parent().unwrap().to_path_buf();
        for _ in 0..2 {
            save(&file, Change::Folders("roots", vec![root.clone()], false)).unwrap();
        }
        assert_eq!(Profile::open(file.clone()).roots, vec![root.clone()]);
        save(&file, Change::Folders("roots", vec![root.clone()], true)).unwrap();
        assert!(Profile::open(file).roots.is_empty() && root.join("settings.json").exists());
    }
    #[test]
    fn invalid_preferences_cannot_be_overwritten() {
        for original in [b"{".as_slice(), b"[]", b"null"] {
            let file = fixture(original);
            assert!(save(&file, Change::Close("tray")).is_err());
            assert_eq!(
                fs::read(file.with_file_name("settings.json")).unwrap(),
                original
            );
        }
    }
    #[test]
    fn nested_back_and_reduced_motion_finish_immediately() {
        let mut s = Panel::default();
        s.go(Page::Folders);
        assert!(s.back() && s.page == Page::Library);
        s.switch = Some((1, Instant::now()));
        s.tick(Instant::now(), false);
        assert!(s.slide.is_none() && s.switch.is_none());
        assert!(s.back() && !s.back());
    }
}

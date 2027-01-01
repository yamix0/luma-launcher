use crate::files::{directory, key, real};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};
use windows::{
    core::{Interface, HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
        System::{Com::*, Registry::*},
        UI::Shell::*,
    },
};

#[derive(Default)]
pub(super) struct Hints {
    pub roots: Vec<PathBuf>,
    pub links: Vec<(String, PathBuf)>,
    pub registry: Vec<PathBuf>,
}

fn local(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_some()
        && path.to_string_lossy().as_bytes().get(1) == Some(&b':')
}
fn gaming(path: &Path) -> bool {
    path.iter().any(|part| {
        matches!(
            part.to_string_lossy().to_lowercase().as_str(),
            "games"
                | "my games"
                | "gog games"
                | "steamapps"
                | "epic games"
                | "hoyoplay"
                | "yostargames"
                | "kurogames launcher"
                | "silverpalacelauncherglobal"
        )
    })
}
fn reg_value(parent: HKEY, sub: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 4096];
    let mut size = 8192;
    let status = unsafe {
        RegGetValueW(
            parent,
            &HSTRING::from(sub),
            &HSTRING::from(name),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    Some(
        String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0)?])
            .trim_matches('"')
            .to_owned(),
    )
}

fn registry(out: &mut Hints, stop: &AtomicBool) {
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let mut h = HKEY::default();
            if unsafe {
                RegOpenKeyExW(
                    hive,
                    windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
                    None,
                    KEY_READ | view,
                    &mut h,
                )
            } != ERROR_SUCCESS
            {
                continue;
            }
            for i in 0..8192 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let mut buf = [0u16; 256];
                let mut len = buf.len() as u32;
                if unsafe {
                    RegEnumKeyExW(
                        h,
                        i,
                        Some(PWSTR(buf.as_mut_ptr())),
                        &mut len,
                        None,
                        None,
                        None,
                        None,
                    )
                } != ERROR_SUCCESS
                {
                    break;
                }
                let sub = String::from_utf16_lossy(&buf[..len as usize]);
                let location = reg_value(h, &sub, "InstallLocation")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| {
                        let icon = reg_value(h, &sub, "DisplayIcon")?;
                        let path = PathBuf::from(icon.split(',').next()?.trim_matches('"'));
                        path.parent().map(Path::to_owned)
                    });
                if let Some(dir) = location.filter(|d| {
                    local(d)
                        && (gaming(d)
                            || d.join("UnityPlayer.dll").is_file()
                            || d.join("Engine").is_dir())
                }) {
                    if directory(&dir) {
                        out.registry.push(dir.clone());
                        out.roots.push(dir);
                    }
                }
            }
            unsafe {
                let _ = RegCloseKey(h);
            }
        }
    }
}

// Read only the stored target. Do not resolve links interactively or run arguments.
fn shortcut(path: &Path) -> windows::core::Result<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let mut raw = vec![0u16; 32768];
        link.GetPath(&mut raw, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        Ok(PathBuf::from(String::from_utf16_lossy(&raw[..end])))
    }
}
#[cfg(test)]
pub(super) fn links(out: &mut Hints, dirs: Vec<PathBuf>) {
    links_cached(out, dirs, &crate::Cache::default(), &AtomicBool::new(false));
}
fn links_cached(out: &mut Hints, mut dirs: Vec<PathBuf>, cache: &crate::Cache, stop: &AtomicBool) {
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return;
    }
    let mut seen = HashSet::new();
    while let Some(dir) = dirs.pop() {
        if stop.load(Ordering::Relaxed) || seen.len() >= 2048 {
            break;
        }
        if !seen.insert(key(&dir)) || !directory(&dir) {
            continue;
        }
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !real(&meta) {
                continue;
            }
            let path = entry.path();
            if meta.is_dir() {
                if !dir
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("Desktop"))
                {
                    dirs.push(path);
                }
                continue;
            }
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }
            let Some(target) = cache.memo("lnk", &path, || shortcut(&path).ok()) else {
                continue;
            };
            if !local(&target)
                || !target
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
            {
                continue;
            }
            let Some(parent) = target.parent() else {
                continue;
            };
            if !local(parent)
                || !gaming(parent)
                    && !parent.join("UnityPlayer.dll").is_file()
                    && !parent.join("Engine").is_dir()
            {
                continue;
            }
            if cache.executable(&target).is_none() {
                continue;
            }
            out.roots.push(parent.into());
            out.links.push((
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                target,
            ));
        }
    }
    unsafe {
        CoUninitialize();
    }
}
pub(super) fn saved_shortcuts(
    records: &[serde_json::Value],
    stop: &AtomicBool,
) -> Vec<(usize, PathBuf)> {
    let mut targets = Vec::new();
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return targets;
    }
    for (i, record) in records.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Some(path) = record["file"].as_str().map(Path::new) else {
            continue;
        };
        if local(path)
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Ok(target) = shortcut(path) {
                if local(&target) {
                    targets.push((i, target));
                }
            }
        }
    }
    unsafe {
        CoUninitialize();
    }
    targets
}
fn locations(include_missing: bool, stop: &AtomicBool) -> Hints {
    let mut out = Hints::default();
    let drives = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if stop.load(Ordering::Relaxed) {
            return out;
        }
        if drives & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i) as char);
        if unsafe { GetDriveTypeW(&HSTRING::from(&root)) } != 3 {
            continue;
        }
        for name in [
            "Games",
            "My Games",
            "GOG Games",
            "Epic Games",
            "HoYoPlay",
            "YostarGames",
        ] {
            let dir = Path::new(&root).join(name);
            if include_missing || directory(&dir) {
                out.roots.push(dir);
            }
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = env::var_os(var) {
            for folder in [
                "HoYoPlay",
                "YostarGames",
                "KuroGames Launcher",
                "SilverPalaceLauncherGlobal",
                "Epic Games",
            ] {
                let dir = PathBuf::from(&base).join(folder);
                if include_missing || directory(&dir) {
                    out.roots.push(dir);
                }
            }
        }
    }
    registry(&mut out, stop);
    out
}
fn shortcut_dirs() -> Vec<PathBuf> {
    [
        ("USERPROFILE", "Desktop"),
        ("PUBLIC", "Desktop"),
        ("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
        ("ProgramData", r"Microsoft\Windows\Start Menu\Programs"),
    ]
    .into_iter()
    .filter_map(|(var, dir)| env::var_os(var).map(|s| PathBuf::from(s).join(dir)))
    .collect()
}
pub fn watch_roots() -> Vec<PathBuf> {
    let mut roots = locations(true, &AtomicBool::new(false)).roots;
    roots.extend(shortcut_dirs());
    roots
}
pub(super) fn system(
    cache: &crate::Cache,
    installed: bool,
    shortcuts: bool,
    stop: &AtomicBool,
) -> Hints {
    let mut out = if installed {
        locations(false, stop)
    } else {
        Hints::default()
    };
    if shortcuts {
        links_cached(&mut out, shortcut_dirs(), cache, stop);
    }
    out
}

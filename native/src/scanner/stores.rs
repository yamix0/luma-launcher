use crate::files::key;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};
use windows::{
    core::w,
    Win32::{Foundation::*, System::Registry::*},
};
#[derive(Clone)]
pub struct Locations {
    pub steam: PathBuf,
    pub epic: PathBuf,
    pub roots: Vec<PathBuf>,
}

pub fn steam_root() -> PathBuf {
    let mut raw = vec![0u16; 32768];
    let mut size = (raw.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            Some(raw.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result == ERROR_SUCCESS {
        let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        let dir = PathBuf::from(String::from_utf16_lossy(&raw[..end]));
        if dir.is_absolute() {
            return dir;
        }
    }
    std::env::var_os("ProgramFiles(x86)")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
        .join("Steam")
}

impl Locations {
    pub fn system(roots: Vec<PathBuf>) -> Self {
        let epic = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join(r"Epic\EpicGamesLauncher\Data\Manifests");
        Self {
            steam: steam_root(),
            epic,
            roots,
        }
    }
}

fn read(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    if data.len() > 8 * 1024 * 1024 {
        return None;
    }
    Some(
        String::from_utf8(data)
            .ok()?
            .trim_start_matches('\u{feff}')
            .to_owned(),
    )
}

// Read quoted KeyValues pairs, ignoring comments and retaining escaped backslashes.
fn vdf(text: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut key = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'/') {
            for line in chars.by_ref() {
                if line == '\n' {
                    break;
                }
            }
        } else if c == '"' {
            let mut value = String::new();
            let mut closed = false;
            while let Some(c) = chars.next() {
                if c == '"' {
                    closed = true;
                    break;
                }
                if c == '\\' && matches!(chars.peek(), Some('\\' | '"')) {
                    value.push(chars.next().unwrap());
                } else {
                    value.push(c)
                }
            }
            if !closed {
                break;
            }
            if let Some(k) = key.take() {
                fields.push((k, value));
            } else {
                key = Some(value)
            }
        } else if c == '{' || c == '}' {
            key = None;
        }
    }
    fields
}

pub fn steam_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join("steamapps")];
    let mut seen = HashSet::from([key(&dirs[0])]);
    if let Some(data) = read(&dirs[0].join("libraryfolders.vdf")) {
        for (k, value) in vdf(&data) {
            let path = PathBuf::from(&value);
            if (k.eq_ignore_ascii_case("path") || k.bytes().all(|b| b.is_ascii_digit()))
                && path.is_absolute()
            {
                let dir = path.join("steamapps");
                if seen.insert(key(&dir)) {
                    dirs.push(dir);
                }
            }
        }
    }
    dirs
}

fn steam_game(cache: &crate::Cache, dir: &Path, name: &str) -> Option<Value> {
    let id = name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?;
    if id == "228980" || id.parse::<u32>().ok()? == 0 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let path = dir.join(name);
    let pairs: Vec<(String, String)> = cache.memo("acf", &path, || Some(vdf(&read(&path)?)))?;
    let field = |name: &str| {
        pairs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    let title = field("name")?.trim();
    let folder = field("installdir")?;
    let flags = field("StateFlags")?.parse::<u32>().ok()?;
    if title.is_empty()
        || flags & 4 == 0
        || folder.contains(['\\', '/', ':'])
        || matches!(folder, "." | ".." | "")
    {
        return None;
    }
    if field("appid").is_some_and(|value| value != id) {
        return None;
    }
    let file = dir.join("common").join(folder);
    file.is_dir()
        .then(|| json!({"steam":id,"title":title,"file":file}))
}

fn epic_game(cache: &crate::Cache, path: &Path) -> Option<Value> {
    let item: Value = cache.memo("epic", path, || {
        let raw: Value = serde_json::from_str(&read(path)?).ok()?;
        let mut item = json!({});
        for field in [
            "DisplayName",
            "AppName",
            "InstallLocation",
            "LaunchExecutable",
            "bIsIncompleteInstall",
            "bIsApplication",
        ] {
            item[field] = raw[field].clone();
        }
        Some(item)
    })?;
    if item["bIsIncompleteInstall"] == true || item["bIsApplication"] == false {
        return None;
    }
    let title = item["DisplayName"].as_str()?.trim();
    let id = item["AppName"].as_str()?;
    let root = Path::new(item["InstallLocation"].as_str()?);
    let exe = Path::new(item["LaunchExecutable"].as_str()?);
    if title.is_empty()
        || id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || !root.is_absolute()
        || !exe.extension()?.eq_ignore_ascii_case("exe")
        || exe
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let file = root.join(exe);
    if !file.is_file()
        || !fs::canonicalize(&file)
            .ok()?
            .starts_with(fs::canonicalize(root).ok()?)
    {
        return None;
    }
    Some(json!({"root":root,"epic":id,"title":title,"file":file}))
}

fn entries(dir: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(dir).into_iter().flatten().flatten()
}

pub fn scan(locations: &Locations) -> Vec<Value> {
    scan_cached(locations, &crate::Cache::default(), &AtomicBool::new(false))
}
pub(crate) fn scan_cached(
    locations: &Locations,
    cache: &crate::Cache,
    stop: &AtomicBool,
) -> Vec<Value> {
    let mut found = Vec::new();
    if !stop.load(Ordering::Relaxed) && !locations.steam.as_os_str().is_empty() {
        for dir in steam_dirs(&locations.steam) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            found.extend(
                entries(&dir)
                    .take_while(|_| !stop.load(Ordering::Relaxed))
                    .filter_map(|f| steam_game(cache, &dir, f.file_name().to_str()?)),
            );
        }
    }
    if !stop.load(Ordering::Relaxed) && !locations.epic.as_os_str().is_empty() {
        found.extend(
            entries(&locations.epic)
                .take_while(|_| !stop.load(Ordering::Relaxed))
                .filter(|f| {
                    f.path()
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("item"))
                })
                .filter_map(|f| epic_game(cache, &f.path())),
        );
    }
    found
}

use crate::files::{directory, key, real, FileId};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub struct Candidate {
    pub title: String,
    pub engine: &'static str,
    pub root: PathBuf,
    pub launch: PathBuf,
    pub watch: PathBuf,
    pub aliases: Vec<PathBuf>,
    pub id: Option<FileId>,
    pub score: u16,
    pub evidence: Vec<&'static str>,
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub(super) fn auxiliary(stem: &str) -> bool {
    let lower = stem.to_lowercase();
    if matches!(
        lower.as_str(),
        "steam"
            | "steamservice"
            | "galaxyclient"
            | "goggalaxy"
            | "ubisoftconnect"
            | "eadesktop"
            | "ealink"
            | "origin"
            | "battle.net"
            | "hoyoplay"
            | "epicgameslauncher"
            | "playnite"
            | "luma"
            | "discord"
            | "uninstall"
            | "uninstaller"
    ) {
        return true;
    }
    [
        "crashreport",
        "crashhandler",
        "unins",
        "installer",
        "vcredist",
        "redist",
        "setup",
        "updater",
        "anticheat",
        "helper",
        "benchmark",
        "dedicatedserver",
        "launcher",
        "prereq",
        "unitybug",
        "editor",
        "dxweb",
        "patcher",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn skip(name: &str) -> bool {
    name.ends_with("_data")
        || matches!(
            name,
            "windows"
                | "appdata"
                | "programdata"
                | "node_modules"
                | ".git"
                | "cache"
                | "logs"
                | "temp"
                | "engine"
                | "redist"
                | "_commonredist"
                | "installer"
                | "saved"
                | "crashreportclient"
                | "shadercache"
                | "webcache"
                | "downloading"
                | "depotcache"
                | "workshop"
                | "appcache"
                | "steamui"
                | "$recycle.bin"
                | "system volume information"
                | "kr_game_cache"
                | "launcherdownload"
        )
}

fn known_client(cache: &crate::Cache, dir: &Path, path: &Path) -> Option<Candidate> {
    let title = match name(path).to_ascii_lowercase().as_str() {
        "genshinimpact.exe" => "Genshin Impact",
        "starrail.exe" => "Honkai: Star Rail",
        "zenlesszonezero.exe" => "Zenless Zone Zero",
        "azurpromiliajp.exe" | "azurpromilia.exe" => "Azur Promilia",
        "endfield.exe" => "Arknights: Endfield",
        "bh3.exe" => "Honkai Impact 3rd",
        "petitplanet.exe" => "Petit Planet",
        "wuthering waves.exe" if !directory(&dir.join("Client")) => "Wuthering Waves",
        "silverpalaceclient.exe" if !directory(&dir.join("SilverPalace")) => "Silver Palace",
        _ => return None,
    };
    let id = cache.executable(path)?;
    Some(Candidate {
        title: title.into(),
        root: dir.into(),
        engine: "Local",
        launch: path.to_owned(),
        watch: path.to_owned(),
        aliases: vec![],
        id,
        score: 55,
        evidence: vec!["Known executable name"],
    })
}

fn unity(cache: &crate::Cache, dir: &Path, player: bool, path: &Path) -> Option<Candidate> {
    let title = path.file_stem()?.to_str()?;
    if !player || auxiliary(title) {
        return None;
    }
    let data = dir.join(format!("{title}_Data"));
    if !directory(&data) {
        return None;
    }
    let id = cache.executable(path)?;
    let mut score = 45;
    let mut evidence = vec!["UnityPlayer.dll + matching _Data"];
    if title.eq_ignore_ascii_case(&name(dir)) {
        score += 20;
        evidence.push("folder matches executable");
    }
    if data.join("globalgamemanagers").is_file() || data.join("resources.assets").is_file() {
        score += 20;
        evidence.push("Unity assets");
    }
    Some(Candidate {
        title: title.into(),
        engine: "Unity",
        root: dir.into(),
        launch: path.into(),
        watch: path.into(),
        aliases: vec![],
        id,
        score,
        evidence,
    })
}

fn bayonetta(cache: &crate::Cache, dir: &Path, path: &Path) -> Option<Candidate> {
    if !name(path).eq_ignore_ascii_case("Bayonetta.exe") {
        return None;
    }
    let data = dir.join("data");
    let archives = directory(&data)
        && fs::read_dir(data).ok()?.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("data") && n.ends_with(".cpk") && e.file_type().is_ok_and(|t| t.is_file())
        });
    if !archives && !name(dir).eq_ignore_ascii_case("Bayonetta") {
        return None;
    }
    let id = cache.executable(path)?;
    let (score, reason) = if archives {
        (110, "Bayonetta.exe + data archives")
    } else {
        (55, "Bayonetta folder only")
    };
    Some(Candidate {
        title: "Bayonetta".into(),
        engine: "Local",
        root: dir.into(),
        launch: path.into(),
        watch: path.into(),
        aliases: vec![],
        id,
        score,
        evidence: vec![reason],
    })
}

// A shipping process is a tracking target. Prefer a matching outer bootstrap for launch.
fn unreal(
    scope: Option<&Path>,
    cache: &crate::Cache,
    win64: &Path,
    path: &Path,
) -> Option<Candidate> {
    let binaries = win64.parent()?;
    if !name(win64).eq_ignore_ascii_case("win64")
        || !name(binaries).eq_ignore_ascii_case("binaries")
    {
        return None;
    }
    let project = binaries.parent()?;
    if scope.is_some_and(|s| !project.starts_with(s)) {
        return None;
    }
    let content = project.join("Content");
    if !directory(&content) || !directory(&content.join("Paks")) {
        return None;
    }
    let suffix = "-win64-shipping.exe";
    let filename = name(path);
    if !filename.to_lowercase().ends_with(suffix) {
        return None;
    }
    let stem = filename.get(..filename.len() - suffix.len())?;
    if stem.is_empty() || auxiliary(stem) {
        return None;
    }
    let id = cache.executable(path)?;
    let outer = project.parent()?;
    let project_name = name(project);
    let mut score = 45;
    let mut evidence = vec!["Win64 shipping process + Content/Paks"];
    let mut aliases = vec![];
    let mut title = stem.to_owned();
    let mut root = project;
    let mut launch = path.to_owned();
    let silver = stem.eq_ignore_ascii_case("SilverPalaceClient")
        && project_name.eq_ignore_ascii_case("SilverPalace");
    let waves = stem.eq_ignore_ascii_case("Client")
        && project_name.eq_ignore_ascii_case("Client")
        && name(outer).eq_ignore_ascii_case("Wuthering Waves Game");
    if (silver || waves) && scope.is_none_or(|s| outer.starts_with(s)) {
        root = outer;
        title = if silver {
            "Silver Palace"
        } else {
            "Wuthering Waves"
        }
        .into();
        let bootstrap = root.join(if silver {
            "SilverPalaceClient.exe"
        } else {
            "Wuthering Waves.exe"
        });
        if cache.executable(&bootstrap).is_some() {
            score += 90;
            launch = bootstrap.clone();
            aliases.push(bootstrap);
            evidence.push("known client and matching bootstrap");
        } else {
            evidence.push("missing or invalid bootstrap");
        }
        let publisher = if silver {
            crate::launcher::PublisherGame::Silver
        } else {
            crate::launcher::PublisherGame::Waves
        };
        if let Some(launcher) = publisher
            .launcher(root)
            .filter(|p| scope.is_none_or(|s| p.starts_with(s)) && cache.executable(p).is_some())
        {
            launch = launcher;
            evidence.push(if silver {
                "Silver Palace launcher"
            } else {
                "KURO GAMES launcher"
            });
        }
    } else {
        let bootstrap = outer.join(format!("{stem}.exe"));
        if project_name.eq_ignore_ascii_case(stem) && !stem.eq_ignore_ascii_case("client") {
            score += 20;
            evidence.push("project matches executable");
            if scope.is_none_or(|s| outer.starts_with(s)) && cache.executable(&bootstrap).is_some()
            {
                root = outer;
                launch = bootstrap;
                score += 20;
                evidence.push("matching bootstrap");
            }
        }
    }
    Some(Candidate {
        title,
        engine: "Unreal",
        root: root.into(),
        launch,
        watch: path.to_owned(),
        aliases,
        id,
        score,
        evidence,
    })
}

#[derive(Default)]
pub struct Scan {
    pub groups: BTreeMap<String, Vec<Candidate>>,
    pub unreadable: usize,
    pub truncated: bool,
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Listing {
    dirs: Vec<String>,
    exes: Vec<String>,
    player: bool,
    binaries: bool,
    #[serde(skip)]
    portable: super::portable::Signals,
}

fn listing(dir: &Path, stop: &AtomicBool, deep: bool) -> Option<Listing> {
    let mut listing = Listing::default();
    for entry in fs::read_dir(dir).ok()? {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let entry = entry.ok()?;
        let meta = entry.metadata().ok()?;
        if !real(&meta) {
            continue;
        }
        let original = entry.file_name().to_string_lossy().into_owned();
        let n = original.to_lowercase();
        if meta.is_dir() {
            listing.binaries |= n == "binaries";
            if !skip(&n) {
                listing.dirs.push(original);
            }
        } else if meta.is_file() {
            if n.ends_with(".exe") {
                listing.exes.push(original);
            }
            if deep && meta.len() > 0 {
                listing.portable.observe(&n);
            }
            listing.player |= n == "unityplayer.dll";
        }
    }
    Some(listing)
}
fn leaf(name: &str) -> bool {
    !name.contains(['/', '\\', ':']) && !matches!(name, "" | "." | "..")
}
#[cfg(test)]
pub fn scan(roots: Vec<PathBuf>, limit: usize) -> Scan {
    scan_cached(roots, limit, &crate::Cache::default())
}
pub fn scan_cached(roots: Vec<PathBuf>, limit: usize, cache: &crate::Cache) -> Scan {
    walk(
        roots,
        limit,
        cache,
        None,
        &Default::default(),
        &AtomicBool::new(false),
        |_| {},
    )
}

#[derive(Clone, Default, Debug)]
pub struct Progress {
    pub folders: usize,
    pub found: usize,
    pub unreadable: usize,
    pub current: PathBuf,
}

fn marker(dir: &Path, relative: &str) -> bool {
    let path = dir.join(relative);
    path.ancestors()
        .skip(1)
        .take_while(|p| *p != dir)
        .all(directory)
        && path
            .symlink_metadata()
            .is_ok_and(|m| real(&m) && m.is_file())
}

fn extra(cache: &crate::Cache, dir: &Path, path: &Path) -> Option<Candidate> {
    let stem = path.file_stem()?.to_str()?;
    if auxiliary(stem)
        || matches!(
            stem.to_ascii_lowercase().as_str(),
            "python" | "pythonw" | "renpy" | "nw" | "console"
        )
    {
        return None;
    }
    let pack = format!("{stem}.pck");
    let (engine, reason, title, score) = if marker(dir, &pack) && {
        let mut magic = [0; 4];
        fs::File::open(dir.join(pack))
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && &magic == b"GDPC"
    } {
        ("Godot", "Matching Godot pack", stem.to_owned(), 65)
    } else if stem.eq_ignore_ascii_case("game")
        && ((marker(dir, "www/data/System.json") && marker(dir, "www/js/rpg_core.js"))
            || (marker(dir, "data/System.json") && marker(dir, "js/rmmz_core.js"))
            || (marker(dir, "Game.ini")
                && ["Game.rgssad", "Game.rgss2a", "Game.rgss3a"]
                    .iter()
                    .any(|p| marker(dir, p))))
    {
        ("RPG Maker", "Game.exe + RPG Maker data", name(dir), 90)
    } else if directory(&dir.join("renpy"))
        && [
            "game/script.rpy",
            "game/script.rpyc",
            "game/scripts.rpa",
            "game/archive.rpa",
        ]
        .iter()
        .any(|p| marker(dir, p))
    {
        (
            "Ren'Py",
            "Ren'Py runtime + game scripts",
            stem.to_owned(),
            65,
        )
    } else {
        return None;
    };
    Some(Candidate {
        title,
        engine,
        root: dir.into(),
        launch: path.into(),
        watch: path.into(),
        aliases: vec![],
        id: cache.executable(path)?,
        score,
        evidence: vec![reason],
    })
}

pub fn walk(
    roots: Vec<PathBuf>,
    limit: usize,
    cache: &crate::Cache,
    scope: Option<&Path>,
    excluded: &super::files::Exclusions,
    stop: &AtomicBool,
    mut emit: impl FnMut(Progress),
) -> Scan {
    let mut report = Scan::default();
    let mut portable_games = super::portable::Stack::default();
    let mut folders = 0;
    let mut next = Instant::now();
    let mut pending: Vec<PathBuf> = roots.iter().map(|p| p.components().collect()).collect();
    pending.sort_unstable_by_key(|p| std::cmp::Reverse(key(p)));
    let mut seen = HashSet::new();
    while let Some(dir) = pending.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if excluded.contains(&dir) {
            continue;
        }
        if scope.is_none() && !seen.insert(key(&dir)) {
            continue;
        }
        if scope.is_some() {
            portable_games.flush(Some(&dir), cache, &mut report, stop);
        }
        if folders >= limit {
            report.truncated = true;
            break;
        }
        folders += 1;
        let listing = if scope.is_some() {
            if Instant::now() >= next {
                emit(Progress {
                    folders,
                    current: dir.clone(),
                    found: report.groups.len(),
                    unreadable: report.unreadable,
                });
                next = Instant::now() + Duration::from_millis(120);
            }
            // Drive walks stream directories, caching only executable checks.
            if directory(&dir) {
                listing(&dir, stop, true)
            } else {
                None
            }
        } else {
            cache.memo("folder", &dir, || listing(&dir, stop, false))
        };
        let Some(Listing {
            exes,
            mut dirs,
            player,
            binaries,
            portable,
        }) = listing
        else {
            report.unreadable += 1;
            continue;
        };
        let mut recognized = false;
        for file in &exes {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if !leaf(file) || !file.to_ascii_lowercase().ends_with(".exe") {
                continue;
            }
            let path = dir.join(file);
            if let Some(c) = bayonetta(cache, &dir, &path)
                .or_else(|| unreal(scope, cache, &dir, &path))
                .or_else(|| unity(cache, &dir, player, &path))
                .or_else(|| known_client(cache, &dir, &path))
                .or_else(|| scope.and_then(|_| extra(cache, &dir, &path)))
            {
                recognized = true;
                report.groups.entry(key(&c.root)).or_default().push(c);
            }
        }
        if let Some(root) = scope.filter(|_| !recognized) {
            portable_games.collect(&dir, root, portable, exes, stop);
        }
        if binaries || recognized {
            dirs.retain(|p| {
                let n = p.to_lowercase();
                !(binaries && n == "content"
                    || recognized && matches!(n.as_str(), "data" | "plugins" | "locales"))
            });
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if scope.is_some() {
            dirs.retain(|d| {
                !matches!(
                    d.to_ascii_lowercase().as_str(),
                    "windowsapps"
                        | "winsxs"
                        | "msocache"
                        | "$windows.~bt"
                        | ".vs"
                        | ".svn"
                        | ".gradle"
                        | ".cargo"
                        | "__pycache__"
                )
            });
            if dirs.len() + pending.len() > limit - folders {
                dirs.truncate((limit - folders).saturating_sub(pending.len()));
                report.truncated = true;
            }
        }
        dirs.sort_unstable();
        pending.extend(
            dirs.into_iter()
                .rev()
                .filter(|d| leaf(d))
                .map(|d| dir.join(d)),
        );
    }
    portable_games.flush(None, cache, &mut report, stop);
    if scope.is_some() && !stop.load(Ordering::Relaxed) {
        emit(Progress {
            folders,
            current: PathBuf::new(),
            found: report.groups.len(),
            unreadable: report.unreadable,
        });
    }
    report
}

//! Collect sibling binary and asset layouts during the existing depth-first walk.
use super::{
    detect::{auxiliary, Candidate, Scan},
    files::key,
    Cache,
};
use std::{
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct Signals {
    runtime: bool,
    assets: bool,
    pack: bool,
    archives: u8,
    data_win: bool,
}

impl Signals {
    pub fn observe(&mut self, file: &str) {
        match file {
            "media.zip" => self.archives |= 1,
            "meshcache.zip" => self.archives |= 2,
            "texturecache.zip" => self.archives |= 4,
            "fna.dll"
            | "monogame.framework.dll"
            | "microsoft.xna.framework.dll"
            | "binkw32.dll"
            | "bink2w32.dll"
            | "bink2w64.dll"
            | "binkw64.dll"
            | "steam_api.dll"
            | "steam_api64.dll"
            | "galaxypeer.dll"
            | "galaxy64.dll"
            | "eossdk-win64-shipping.dll"
            | "eossdk-win32-shipping.dll"
            | "gog_galaxy.dll" => self.runtime = true,
            "data.win" => self.data_win = true,
            "game.dxa" => self.assets = true,
            _ => match file.rsplit_once('.').map(|(_, ext)| ext) {
                Some(
                    "cpk" | "vpk" | "bik" | "bk2" | "rpf" | "ba2" | "bsa" | "wad" | "forge"
                    | "ucas" | "utoc" | "xnb" | "bnd4" | "bhd" | "rez",
                ) => self.assets = true,
                Some("pak" | "arc" | "bundle" | "big" | "bank" | "obb") => self.pack = true,
                _ => (),
            },
        }
    }
}

// A GameMaker data file starts with a FORM container and a GEN8 chunk.
fn gamemaker(root: &Path) -> bool {
    let mut header = [0; 12];
    std::fs::File::options()
        .read(true)
        .custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(root.join("data.win"))
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok()
        && &header[..4] == b"FORM"
        && &header[8..] == b"GEN8"
}

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

fn helper(stem: &str) -> bool {
    stem.ends_with("server")
        || auxiliary(stem)
        || matches!(
            stem,
            "oalinst"
                | "python"
                | "pythonw"
                | "nw"
                | "steamcmd"
                | "console"
                | "cmd"
                | "java"
                | "javaw"
                | "support"
                | "install"
                | "start"
                | "update"
                | "unpack"
                | "repair"
                | "chrome"
                | "electron"
                | "tool"
                | "tools"
                | "unrealcefsubprocess"
                | "dxdiag"
                | "dotnet"
                | "webview"
        )
        || [
            "config",
            "settings",
            "options",
            "dedicatedserver",
            "diagnostic",
            "crash",
            "reporter",
            "utility",
            "modmanager",
            "modtool",
            "toolkit",
            "viewer",
            "browser",
            "updatemanager",
            "unpacker",
            "testtool",
            "service",
            "converter",
            "profiler",
            "debug",
            "redistributable",
        ]
        .iter()
        .any(|s| stem.contains(s))
}

// Strip only well-known layout components, never a common games directory.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Layout {
    Root,
    Binary,
    Assets,
}

fn layout(dir: &Path, scope: &Path) -> (Layout, usize) {
    let mut kind = Layout::Root;
    let mut depth = 0;
    for p in dir.ancestors().take(3).take_while(|p| *p != scope) {
        let component = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let part = match component.as_str() {
            "bin" | "bin64" | "bin32" | "binaries" | "x64" | "x86" | "win64" | "win32"
            | "win_x64" | "win_x86" | "win64_shipping" | "retail" => Layout::Binary,
            "data" | "assets" | "content" | "paks" | "packs" | "archives" | "movies" | "video"
            | "videos" | "media" | "resources" | "bundles" | "base" => Layout::Assets,
            _ => break,
        };
        if depth > 0 && part != kind {
            break;
        }
        kind = part;
        depth += 1;
    }
    (kind, depth)
}

#[derive(Default)]
struct Installation {
    root: PathBuf,
    signals: Signals,
    exes: Vec<PathBuf>,
    crowded: bool,
}

#[derive(Default)]
pub(super) struct Stack(Vec<Installation>);
impl Stack {
    // Keep only ancestors of the current directory, even on drive-wide scans.
    pub fn flush(
        &mut self,
        next: Option<&Path>,
        cache: &Cache,
        report: &mut Scan,
        stop: &AtomicBool,
    ) {
        while self
            .0
            .last()
            .is_some_and(|g| next.is_none_or(|p| !p.starts_with(&g.root)))
        {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            self.0.pop().unwrap().resolve(cache, report, stop);
        }
    }

    pub fn collect(
        &mut self,
        dir: &Path,
        scope: &Path,
        signals: Signals,
        exes: Vec<String>,
        stop: &AtomicBool,
    ) {
        if exes.is_empty()
            && !signals.data_win
            && !signals.runtime
            && !signals.assets
            && !signals.pack
            && signals.archives == 0
        {
            return;
        }
        let (kind, depth) = layout(dir, scope);
        let root = dir.ancestors().nth(depth).unwrap();
        if root.parent().is_none() {
            return;
        }
        if self.0.last().is_none_or(|g| g.root != root) {
            self.0.push(Installation {
                root: root.into(),
                ..Default::default()
            });
        }
        let game = self.0.last_mut().unwrap();
        game.signals.data_win |= depth == 0 && signals.data_win;
        game.signals.runtime |= signals.runtime;
        game.signals.assets |= signals.assets;
        game.signals.pack |= signals.pack;
        game.signals.archives |= signals.archives;
        if kind == Layout::Assets {
            return;
        }
        for file in exes {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Some(stem) = Path::new(&file).file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if helper(&normalized(stem)) {
                continue;
            }
            // Do not guess from a partial list in directories full of utilities.
            if game.exes.len() >= 24 {
                game.crowded = true;
                break;
            }
            game.exes.push(dir.join(file));
        }
    }
}

impl Installation {
    fn resolve(self, cache: &Cache, report: &mut Scan, stop: &AtomicBool) {
        let s = self.signals;
        if self.exes.is_empty() || self.crowded {
            return;
        }
        let game_maker = s.data_win && gamemaker(&self.root);
        let strong = game_maker || s.archives == 7 || s.runtime && s.assets;
        if !(strong || s.runtime && s.pack) {
            return;
        }
        let id = key(&self.root);
        if report.groups.contains_key(&id) {
            return;
        }
        let folder = self.root.file_name().unwrap_or_default().to_string_lossy();
        let target = normalized(&folder);
        let mut candidates = Vec::new();
        for path in &self.exes {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let stem = path.file_stem().unwrap().to_string_lossy();
            let normalized = normalized(&stem);
            let mut base = normalized.as_str();
            for _ in 0..3 {
                let Some(short) = [
                    "shipping", "win64", "win32", "x64", "x86", "dx11", "dx12", "d3d11", "d3d12",
                    "vulkan", "64bit", "32bit",
                ]
                .iter()
                .find_map(|suffix| base.strip_suffix(suffix)) else {
                    break;
                };
                if short.len() < 3 {
                    break;
                }
                base = short;
            }
            let exact = normalized == target;
            let matched = !target.is_empty() && (exact || base == target);
            // Generic archives are common in desktop apps. Require a title match.
            if !matched && (!strong || self.exes.len() > 1) {
                continue;
            }
            let Some(file_id) = cache.executable(path) else {
                continue;
            };
            let mut evidence = vec![if game_maker {
                "GameMaker data header"
            } else if s.archives == 7 {
                "Media, mesh and texture archives"
            } else {
                "Game runtime and packaged assets"
            }];
            let mut score = 42;
            if matched {
                score += if exact { 28 } else { 19 };
                evidence.push("Executable matches game folder");
            }
            if normalized.ends_with("x64")
                || normalized.ends_with("win64")
                || path.parent().is_some_and(|p| {
                    p.file_name().is_some_and(|n| {
                        n.eq_ignore_ascii_case("x64") || n.eq_ignore_ascii_case("win64")
                    })
                })
            {
                score += 4;
            }
            candidates.push(Candidate {
                title: if matched {
                    folder.to_string()
                } else {
                    stem.to_string()
                },
                engine: "Portable",
                root: self.root.clone(),
                launch: path.clone(),
                watch: path.clone(),
                aliases: vec![],
                id: file_id,
                score,
                evidence,
            });
        }
        if !candidates.is_empty() {
            report.groups.insert(id, candidates);
        }
    }
}

use percent_encoding::percent_decode_str;
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedGame {
    id: String,
    title: String,
    file: String,
    cover: Option<String>,
    hero: Option<String>,
    badge: Option<String>,
    local_icon: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    luma_removed: bool,
    #[serde(default)]
    favorite: bool,
    last_played: Option<u64>,
    play_ms: Option<u64>,
    steam: Option<String>,
    epic: Option<String>,
    collection: Option<String>,
    launcher: Option<PathBuf>,
    watch: Option<PathBuf>,
    direct: Option<bool>,
    #[serde(rename = "lumaAutoStart")]
    auto_start: Option<bool>,
    #[serde(rename = "lumaAutoClose")]
    auto_close: Option<bool>,
    #[serde(default)]
    luma_portable: bool,
    logo: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trial {
    Direct,
    Launcher(PathBuf),
}

// Never walk arbitrary parents (possibly a shared games library).
pub fn nearby_launcher(file: &Path) -> Option<PathBuf> {
    let dir = file.parent()?;
    if !dir.is_absolute()
        || dir.parent().is_none()
        || file.file_name()?.eq_ignore_ascii_case("launcher.exe")
    {
        return None;
    }
    let root = dir
        .parent()
        .filter(|p| p.ends_with("Binaries") && dir.ends_with("Win64"))
        .and_then(Path::parent)
        .filter(|p| p.parent().is_some())
        .map(Path::to_owned);
    for folder in [Some(dir.to_owned()), Some(dir.join("Launcher")), root]
        .into_iter()
        .flatten()
    {
        let candidate = folder.join("Launcher.exe");
        if folder
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !m.is_symlink())
            && luma_native::files::executable(&candidate)
                .flatten()
                .is_some_and(|id| {
                    luma_native::files::existing_id(file).is_some_and(|game| game != id)
                })
        {
            return Some(candidate);
        }
    }
    None
}

#[derive(Clone)]
pub struct Game {
    pub portable: bool,
    pub nearby: Option<PathBuf>,
    pub trial: Option<Trial>,
    pub installed: Option<bool>,
    pub hidden: bool,
    pub removed: bool,
    pub id: String,
    pub file: PathBuf,
    pub steam: Option<String>,
    pub epic: Option<String>,
    pub collection: Option<String>,
    pub launcher: Option<PathBuf>,
    pub watch: Option<PathBuf>,
    pub direct: bool,
    pub auto_start: bool,
    pub auto_close: bool,
    pub play_ms: u64,
    pub hero: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub title: String,
    pub favorite: bool,
    pub image: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub initials: String,
    search: String,
    abbreviation: String,
    pub recent: u64,
}

pub(crate) fn image_path(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file:///")?;
    let path = percent_decode_str(path).decode_utf8().ok()?;
    let path = PathBuf::from(path.replace('/', "\\"));
    path.is_absolute().then_some(path)
}

pub fn image_url(path: &Path) -> Option<String> {
    let path = path.to_str()?.replace('\\', "/");
    const ESCAPE: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
        .add(b'%')
        .add(b'#')
        .add(b'?')
        .add(b' ');
    let encoded = percent_encoding::utf8_percent_encode(&path, ESCAPE);
    Some(format!("file:///{encoded}"))
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchRoute {
    Store,
    Publisher,
    Direct,
    Custom,
    AzurJp,
    Ask,
}

impl Game {
    // Use installation evidence only. Titles are editable and playtime may
    // have been recorded with a different launcher.
    pub fn automatic_route(&self) -> LaunchRoute {
        use LaunchRoute::*;
        if self.steam.is_some() || self.epic.is_some() {
            return Store;
        }
        if self.publisher_game().is_some() {
            return Publisher;
        }
        if self
            .file
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
        {
            return Direct;
        }
        let name = self
            .file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let folder = self
            .file
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let matches_folder = |names: &[&str]| names.contains(&folder.as_str());
        let hoyo = self.file.ancestors().skip(1).any(|dir| {
            dir.file_name()
                .is_some_and(|part| part.eq_ignore_ascii_case("HoYoPlay"))
        });
        let direct = match name.as_str() {
            "azurpromiliajp.exe" => return AzurJp,
            "genshinimpact.exe" | "yuanshen.exe" => {
                hoyo || matches_folder(&["genshin impact game", "genshin impact", "yuanshen"])
            }
            "starrail.exe" => {
                hoyo || matches_folder(&["star rail games", "honkai star rail", "starrail"])
            }
            "zenlesszonezero.exe" => {
                hoyo || matches_folder(&[
                    "zenlesszonezero game",
                    "zenless zone zero",
                    "zenlesszonezero",
                ])
            }
            "petitplanet.exe" => hoyo || matches_folder(&["petit planet game", "petit planet"]),
            "bh3.exe" => hoyo || matches_folder(&["honkai impact 3rd game", "honkai impact 3rd"]),
            "bayonetta.exe" => matches_folder(&["bayonetta"]),
            _ => false,
        };
        if direct {
            Direct
        } else {
            Ask
        }
    }

    pub fn launch_route(&self) -> LaunchRoute {
        match self.automatic_route() {
            // Old direct flags on publisher clients must never bypass the official route.
            route @ (LaunchRoute::Store | LaunchRoute::Publisher) => route,
            _ if self.direct => LaunchRoute::Direct,
            _ if self.launcher.is_some() => LaunchRoute::Custom,
            route => route,
        }
    }

    pub fn publisher_game(&self) -> Option<(luma_native::launcher::PublisherGame, &Path)> {
        if self.steam.is_some() || self.epic.is_some() {
            return None;
        }
        luma_native::launcher::PublisherGame::identify(&self.file)
    }
    pub fn from_record(record: &serde_json::Value) -> Option<Self> {
        serde_json::from_value::<SavedGame>(record.clone())
            .ok()
            .map(Self::new)
    }
    fn new(record: SavedGame) -> Self {
        let installed = Path::new(&record.file).try_exists().ok();
        Self::from_saved(record, installed)
    }
    fn from_saved(mut record: SavedGame, installed: Option<bool>) -> Self {
        let file = Path::new(&record.file);
        if record
            .title
            .eq_ignore_ascii_case(&file.file_stem().unwrap_or_default().to_string_lossy())
        {
            if let Some(name) = local_title(file) {
                record.title = name.into();
            }
        }
        let title_words = words(&record.title);
        let initials = title_words
            .iter()
            .filter_map(|word| word.chars().next())
            .collect::<String>();
        let icon = record
            .badge
            .as_deref()
            .and_then(image_path)
            .or_else(|| record.local_icon.as_deref().and_then(image_path));
        Self {
            nearby: None,
            portable: record.luma_portable,
            trial: None,
            installed,
            hidden: record.hidden,
            removed: record.luma_removed,
            id: record.id,
            file: record.file.into(),
            steam: record.steam,
            epic: record.epic,
            launcher: record.launcher,
            watch: record.watch,
            direct: record.direct.unwrap_or(false),
            auto_start: record.auto_start.unwrap_or(true),
            auto_close: record.auto_close.unwrap_or(true),
            collection: record.collection,
            play_ms: record.play_ms.unwrap_or(0),
            hero: record.hero.as_deref().and_then(image_path),
            logo: record.logo.as_deref().and_then(image_path),
            title: record.title,
            favorite: record.favorite,
            image: record.cover.as_deref().and_then(image_path),
            icon,
            search: title_words.join(" "),
            abbreviation: initials.clone(),
            initials: initials.chars().take(2).collect::<String>().to_uppercase(),
            recent: record.last_played.unwrap_or(0),
        }
    }

    pub fn source(&self) -> &'static str {
        if self.steam.is_some() {
            "Steam"
        } else if self.epic.is_some() {
            "Epic Games"
        } else {
            "Local"
        }
    }
}

pub fn local_title(file: &Path) -> Option<&'static str> {
    match file.file_name()?.to_str()?.to_ascii_lowercase().as_str() {
        "silverpalaceclient.exe" | "silverpalaceclient-win64-shipping.exe" => Some("Silver Palace"),
        "wuthering waves.exe" => Some("Wuthering Waves"),
        "client-win64-shipping.exe"
            if file.ancestors().any(|p| {
                p.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("Wuthering Waves Game"))
            }) =>
        {
            Some("Wuthering Waves")
        }
        _ => None,
    }
}

#[cfg(test)]
pub fn load(path: &Path) -> io::Result<Vec<Game>> {
    read_library(path).map(|(games, _)| games)
}
pub fn read_library(path: &Path) -> io::Result<(Vec<Game>, Option<String>)> {
    load_records(path, false)
}
pub fn load_records(path: &Path, defer: bool) -> io::Result<(Vec<Game>, Option<String>)> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((vec![], None)),
        Err(e) => return Err(e),
    };
    let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes)?;
    let total = items.len();
    let mut ids = HashSet::new();
    let mut games: Vec<_> = items
        .into_iter()
        .filter_map(|item| serde_json::from_value::<SavedGame>(item).ok())
        .filter(|g| !g.file.is_empty() && !g.id.is_empty() && ids.insert(g.id.clone()))
        .map(|r| {
            if defer {
                Game::from_saved(r, None)
            } else {
                Game::new(r)
            }
        })
        .collect();
    games.sort_by_key(|game| std::cmp::Reverse(game.recent));
    let skipped = total - games.len();
    Ok((
        games,
        (skipped > 0).then(|| {
            format!("{skipped} invalid or duplicate records skipped. Original data retained.")
        }),
    ))
}

pub fn search(games: &[Game], query: &str) -> Vec<usize> {
    let terms = words(query);
    let phrase = terms.join(" ");
    let mut matches = Vec::new();
    for (id, game) in games.iter().enumerate() {
        let rank = if phrase.is_empty() || game.search == phrase {
            0
        } else if game.search.starts_with(&phrase) {
            1
        } else if game.abbreviation == phrase {
            2
        } else if terms.iter().all(|s| game.search.contains(s)) {
            3
        } else {
            continue;
        };
        matches.push((rank, id));
    }
    matches.sort_unstable();
    matches.into_iter().map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_launcher_candidates_are_suggested() {
        let root = std::env::temp_dir().join(format!("luma-route-{}", std::process::id()));
        let dir = root.join("Game");
        fs::create_dir_all(dir.join("Launcher")).unwrap();
        let exe = dir.join("Game.exe");
        let binary = std::env::current_exe().unwrap();
        fs::copy(&binary, &exe).unwrap();
        fs::copy(&binary, root.join("Launcher.exe")).unwrap();
        assert!(nearby_launcher(&exe).is_none());
        fs::write(dir.join("Launcher/launcher.exe"), []).unwrap();
        assert!(nearby_launcher(&exe).is_none());
        fs::copy(&binary, dir.join("Launcher/launcher.exe")).unwrap();
        fs::hard_link(&exe, dir.join("Launcher.exe")).unwrap();
        assert_eq!(
            nearby_launcher(&exe),
            Some(dir.join("Launcher/Launcher.exe"))
        );
        fs::remove_file(dir.join("Launcher.exe")).unwrap();
        fs::copy(&binary, dir.join("LAUNCHER.EXE")).unwrap();
        assert_eq!(nearby_launcher(&exe), Some(dir.join("Launcher.exe")));
        assert!(nearby_launcher(&dir.join("launcher.exe")).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    fn route_game(file: &str) -> Game {
        Game::from_record(
            &serde_json::json!({"id":"1","file":file,"title":"Genshin Impact","playMs":90000}),
        )
        .unwrap()
    }
    #[test]
    fn direct_clients_require_matching_installation_evidence() {
        for file in [
            r"D:\Games\HoYoPlay\games\Petit Planet Game\PetitPlanet.exe",
            r"D:\Games\Genshin Impact game\GENSHINIMPACT.EXE",
            r"D:\Games\HoYoPlay\games\zzz\ZenlessZoneZero.exe",
            r"D:\Games\Star Rail Games\StarRail.exe",
            r"D:\Games\HoYoPlay\games\hi3\BH3.exe",
            r"D:\Games\Bayonetta\Bayonetta.exe",
        ] {
            assert_eq!(
                route_game(file).launch_route(),
                LaunchRoute::Direct,
                "{file}"
            );
        }
        for file in [
            r"C:\Tools\StarRail.exe",
            r"D:\HoYoPlay\launcher.exe",
            r"D:\HoYoPlay\GenshinImpactHelper.exe",
            r"D:\Arknights.exe",
            r"D:\Client-Win64-Shipping.exe",
        ] {
            assert_eq!(route_game(file).launch_route(), LaunchRoute::Ask, "{file}");
        }
    }
    #[test]
    fn explicit_overrides_do_not_bypass_stores_or_required_publishers() {
        let mut g = route_game(r"D:\HoYoPlay\genshinimpact.exe");
        g.launcher = Some("launcher.exe".into());
        assert_eq!(g.launch_route(), LaunchRoute::Custom);
        g.direct = true;
        g.launcher = None;
        for file in [
            r"D:\SilverPalaceClient.exe",
            r"D:\Wuthering Waves Game\Client\Binaries\Win64\Client-Win64-Shipping.exe",
        ] {
            g.file = file.into();
            assert_eq!(g.launch_route(), LaunchRoute::Publisher);
        }
        g.epic = Some("game".into());
        assert_eq!(g.launch_route(), LaunchRoute::Store);
        g.epic = None;
        g.steam = Some("1".into());
        assert_eq!(g.launch_route(), LaunchRoute::Store);
    }
    #[test]
    fn legacy_executable_titles_are_readable_without_overwriting_custom_names() {
        let mut record = serde_json::json!({"id":"a","title":"Client-Win64-Shipping",
            "file":r"D:\Wuthering Waves Game\Client\Binaries\Win64\Client-Win64-Shipping.exe"});
        assert_eq!(Game::from_record(&record).unwrap().title, "Wuthering Waves");
        record["title"] = "My game".into();
        assert_eq!(Game::from_record(&record).unwrap().title, "My game");
        assert_eq!(
            local_title(Path::new("SilverPalaceClient.exe")),
            Some("Silver Palace")
        );
        assert_eq!(local_title(Path::new("Client-Win64-Shipping.exe")), None);
    }
    #[test]
    fn matches_titles_and_initials() {
        let games = ["Honkai: Star Rail", "Star Rail", "Starbound", "Đấu Trường"].map(|title| {
            Game::new(
                serde_json::from_value(serde_json::json!({"title":title,"file":"x","id":"x"}))
                    .unwrap(),
            )
        });
        assert_eq!(search(&games, "hsr"), [0]);
        assert_eq!(search(&games, "STAR rail"), [1, 0]);
        assert_eq!(search(&games, "đẤu"), [3]);
        assert_eq!(search(&games, ""), [0, 1, 2, 3]);
    }
    #[test]
    fn decodes_local_urls_only() {
        let path = Path::new(r"C:\Ảnh game\a #1%.png");
        assert_eq!(image_path(&image_url(path).unwrap()).as_deref(), Some(path));
        assert_eq!(
            image_path("file:///C:/a%20b.png"),
            Some(PathBuf::from(r"C:\a b.png"))
        );
        assert!(image_path("https://example.org/image.png").is_none());
    }
}

#[test]
fn deferred_library_does_not_classify_unchecked_paths_as_missing() {
    let path = std::env::temp_dir().join(crate::profile::new_id().unwrap());
    fs::write(
        &path,
        br#"[{"id":"one","file":"missing-game.exe","title":"One"}]"#,
    )
    .unwrap();
    assert_eq!(load_records(&path, true).unwrap().0[0].installed, None);
    assert_eq!(read_library(&path).unwrap().0[0].installed, Some(false));
    fs::remove_file(path).unwrap();
}

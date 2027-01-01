mod publisher;
pub mod steamgrid;
use crate::discovery::steam_root;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

const LIMIT: usize = 12_000_000;
struct Internet(*mut c_void);
impl Internet {
    fn new(handle: *mut c_void) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle))
    }
}
impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn get(host: &str, path: &str, max: usize) -> Option<Vec<u8>> {
    get_with_headers(host, path, max, None)
}

fn get_with_headers(
    host: &str,
    path: &str,
    max: usize,
    headers: Option<&[u16]>,
) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let status = receive_response(host, path, max, false, headers, |chunk| {
        bytes.extend_from_slice(chunk);
        true
    })?;
    (status == 200).then_some(bytes)
}

pub fn request(
    host: &str,
    path: &str,
    max: usize,
    update: bool,
    receive: impl FnMut(&[u8]) -> bool,
) -> Option<u32> {
    receive_response(host, path, max, update, None, receive)
}

fn receive_response(
    host: &str,
    path: &str,
    max: usize,
    update: bool,
    headers: Option<&[u16]>,
    mut receive: impl FnMut(&[u8]) -> bool,
) -> Option<u32> {
    let start = Instant::now();
    let (policy, timeout) = if update {
        (WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, 900)
    } else {
        (WINHTTP_OPTION_REDIRECT_POLICY_NEVER, 15)
    };
    unsafe {
        let client = Internet::new(WinHttpOpen(
            &HSTRING::from(concat!("Luma/", env!("CARGO_PKG_VERSION"))),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(client.0, 4000, 4000, 5000, 6000).ok()?;
        let server = Internet::new(WinHttpConnect(client.0, &HSTRING::from(host), 443, 0))?;
        let request = Internet::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(path),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(request.0, headers, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let mut status = 0u32;
        let mut size = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return Some(status);
        }
        let mut total = 0;
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).ok()?;
            if n == 0 {
                return Some(status);
            }
            total += n as usize;
            if total > max || start.elapsed() > Duration::from_secs(timeout) {
                return None;
            }
            if !receive(&buf[..n as usize]) {
                return None;
            }
        }
    }
}

pub(crate) fn normalized(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn exact_match(title: &str, items: &Value) -> Option<String> {
    let key = normalized(title);
    if key.is_empty() {
        return None;
    }
    let mut ids = items
        .as_array()?
        .iter()
        .filter(|item| {
            item["type"] == "app"
                && item["name"]
                    .as_str()
                    .is_some_and(|name| normalized(name) == key)
        })
        .filter_map(|item| item["id"].as_u64());
    let id = ids.next()?;
    ids.next().is_none().then(|| id.to_string())
}

fn search(title: &str) -> Option<String> {
    let term = utf8_percent_encode(title, NON_ALPHANUMERIC);
    let data = get(
        "store.steampowered.com",
        &format!("/api/storesearch/?l=english&cc=us&term={term}"),
        1024 * 1024,
    )?;
    let result: Value = serde_json::from_slice(&data).ok()?;
    exact_match(title, &result["items"])
}

fn search_title(title: &str) -> String {
    let title = title.replace(['_', '-'], " ");
    let title = title.trim();
    for suffix in [" win64 shipping", " x64", " launcher"] {
        if title.to_ascii_lowercase().ends_with(suffix) {
            return title[..title.len() - suffix.len()].trim().to_owned();
        }
    }
    title.to_owned()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Cover,
    Hero,
    Logo,
    Icon,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Hero => "hero",
            Self::Logo => "logo",
            Self::Icon => "badge",
        }
    }
    fn files(self) -> &'static [&'static str] {
        match self {
            Self::Cover => &["cover", "library_header", "header"],
            Self::Hero => &["background", "hero", "library_hero"],
            Self::Logo => &["logo"],
            Self::Icon => &["icon"],
        }
    }
}

fn metadata(id: &str, kind: Kind) -> Option<String> {
    let query = json!({"ids":[{"appid":id.parse::<u32>().ok()?}],"context":{"language":"english","country_code":"US"},"data_request":{"include_assets":true}});
    let query = query.to_string();
    let query = utf8_percent_encode(&query, NON_ALPHANUMERIC);
    let bytes = get(
        "api.steampowered.com",
        &format!("/IStoreBrowseService/GetItems/v1/?input_json={query}"),
        1024 * 1024,
    )?;
    let response: Value = serde_json::from_slice(&bytes).ok()?;
    let item = response["response"]["store_items"]
        .as_array()?
        .iter()
        .find(|entry| entry["id"].as_u64() == id.parse().ok())?;
    let keys = match kind {
        Kind::Cover => ["header_2x", "header"],
        Kind::Hero => ["library_hero", "main_capsule"],
        Kind::Logo => ["logo", "logo_2x"],
        Kind::Icon => return None,
    };
    let assets = &item["assets"];
    let name = keys.iter().find_map(|key| assets[*key].as_str())?;
    if name.is_empty()
        || name.starts_with('/')
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
    {
        return None;
    }
    Some(name.to_owned())
}

fn local(dir: &Path, kind: Kind) -> Option<PathBuf> {
    for base in kind.files() {
        for suffix in ["_2x", ""] {
            for ext in ["jpg", "png", "webp", "jpeg"] {
                let path = dir.join(format!("{base}{suffix}.{ext}"));
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn steam_cache(cache: &Path, id: &str, kind: Kind) -> Option<PathBuf> {
    let app = cache.join(id);
    if let Some(path) = local(&app, kind) {
        return Some(path);
    }
    for name in kind.files() {
        let path = cache.join(format!("{id}_{name}.jpg"));
        if path.is_file() {
            return Some(path);
        }
    }
    // Recent Steam clients store each asset in a separate content-hash directory.
    fs::read_dir(app)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_dir()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .filter_map(|entry| local(&entry.path(), kind))
        .max_by_key(|path| {
            (
                fs::metadata(path).and_then(|m| m.modified()).ok(),
                path.clone(),
            )
        })
}

fn silver_art(root: &Path) -> Option<PathBuf> {
    let base = root.join("SilverPalaceLauncherGlobal/template/localization");
    for language in ["en_US", "zh_CN"] {
        let Ok(entries) = fs::read_dir(base.join(language).join("assets")) else {
            continue;
        };
        let mut files: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        files.sort();
        for size in ["2560x1440", "1920x1080", "启动器配图"] {
            if let Some(path) = files.iter().find(|path| {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                name.contains(size)
                    && path.extension().is_some_and(|ext| {
                        matches!(
                            ext.to_string_lossy().to_ascii_lowercase().as_str(),
                            "jpg" | "jpeg" | "png" | "webp"
                        )
                    })
                    && path.is_file()
            }) {
                return Some(path.clone());
            }
        }
    }
    None
}

fn steam_art(id: &str, kind: Kind) -> Option<Vec<u8>> {
    let default = match kind {
        Kind::Cover => "header.jpg",
        Kind::Hero => "library_hero.jpg",
        Kind::Logo => "logo.png",
        Kind::Icon => return None,
    };
    let download = |name: &str| {
        get(
            "shared.fastly.steamstatic.com",
            &format!("/store_item_assets/steam/apps/{id}/{name}"),
            LIMIT,
        )
    };
    download(default).or_else(|| {
        let name = metadata(id, kind)?;
        if name == default {
            return None;
        }
        download(&name)
    })
}

#[derive(Clone)]
pub struct Source {
    pub file: PathBuf,
    pub steam: Option<String>,
    pub epic: Option<String>,
    pub title: String,
}

impl Source {
    pub(crate) fn steam_id(&self) -> Option<&str> {
        if self.steam.is_some() || self.epic.is_some() {
            return self.steam.as_deref();
        }
        // These identifiers are exclusively for artwork. Launching still uses the local executable.
        match crate::library::local_title(&self.file) {
            Some("Wuthering Waves") => Some("3513350"),
            _ if normalized(&self.title) == "bayonetta"
                && self
                    .file
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("Bayonetta.exe")) =>
            {
                Some("460790")
            }
            _ => None,
        }
    }

    fn local_art(&self, kind: Kind, steam_id: Option<&str>) -> Option<PathBuf> {
        let root = if self.steam.is_some() {
            self.file.as_path()
        } else {
            self.file.parent()?
        };
        if let Some(path) = local(&root.join("artwork"), kind) {
            return Some(path);
        }
        let shared = root.file_name().is_none_or(|n| {
            matches!(
                n.to_string_lossy().to_lowercase().as_str(),
                "desktop"
                    | "downloads"
                    | "games"
                    | "portable"
                    | "program files"
                    | "program files (x86)"
            )
        });
        if !shared {
            if let Some(path) = local(root, kind) {
                return Some(path);
            }
        }
        if kind != Kind::Logo && crate::library::local_title(&self.file) == Some("Silver Palace") {
            if let Some(path) =
                std::env::var_os("APPDATA").and_then(|dir| silver_art(Path::new(&dir)))
            {
                return Some(path);
            }
        }
        let id = steam_id?;
        if !id.bytes().all(|b| b.is_ascii_digit()) || id.is_empty() {
            return None;
        }
        for dir in [
            self.steam
                .as_ref()
                .and_then(|_| root.ancestors().nth(3))
                .map(Path::to_owned),
            Some(steam_root()),
        ]
        .into_iter()
        .flatten()
        {
            let cache = dir.join("appcache/librarycache");
            if let Some(path) = steam_cache(&cache, id, kind) {
                return Some(path);
            }
        }
        None
    }

    pub fn image(&self, kind: Kind, cache: &Path, online: bool) -> Option<PathBuf> {
        self.resolve_image(kind, cache, online, false)
    }
    pub fn refresh(&self, kind: Kind, cache: &Path) -> Option<PathBuf> {
        self.resolve_image(kind, cache, true, true)
    }
    fn resolve_image(
        &self,
        kind: Kind,
        cache: &Path,
        online: bool,
        refresh: bool,
    ) -> Option<PathBuf> {
        let steam_id = self.steam_id();
        if let Some(path) = self.local_art(kind, steam_id) {
            return Some(path);
        }
        let title = search_title(&self.title);
        let file = self.cache_file(kind, cache)?;
        self.fetch_cached(kind, cache, online, refresh, file, title)
    }
    pub fn cache_file(&self, kind: Kind, cache: &Path) -> Option<PathBuf> {
        let steam_id = self.steam_id();
        let title = search_title(&self.title);
        let publisher = publisher::Publisher::identify(self);
        let key = if let Some(provider) = publisher {
            format!("publisher-{}", provider.key())
        } else if let Some(id) = steam_id {
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            format!("steam-{id}")
        } else if let Some(id) = &self.epic {
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return None;
            }
            format!("epic-{id}")
        } else {
            let name = normalized(&title);
            if name.is_empty()
                || !self.file.is_absolute()
                || !self.file.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk")
                })
            {
                return None;
            }
            format!("local-{:x}", Sha256::digest(name.as_bytes()))
        };
        Some(cache.join(format!("{key}-{}.img", kind.name())))
    }
    fn fetch_cached(
        &self,
        kind: Kind,
        cache: &Path,
        online: bool,
        refresh: bool,
        file: PathBuf,
        title: String,
    ) -> Option<PathBuf> {
        let publisher = publisher::Publisher::identify(self);
        let steam_id = self.steam_id();
        if !refresh && file.is_file() {
            return Some(file);
        }
        if !online {
            return None;
        }
        let mut origin = "Publisher";
        let bytes = publisher
            .and_then(|provider| provider.fetch(kind))
            .or_else(|| {
                origin = "Steam";
                match steam_id {
                    Some(id) => steam_art(id, kind),
                    None => search(&title).and_then(|id| steam_art(&id, kind)),
                }
            })
            .or_else(|| {
                origin = "SteamGridDB";
                steamgrid::automatic(self, &title, kind, cache, refresh)
            })?;
        if !matches!(
            image::guess_format(&bytes).ok()?,
            image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
        ) {
            return None;
        }
        fs::create_dir_all(cache).ok()?;
        let tmp = file.with_extension(format!("{}.part", crate::profile::new_id().ok()?));
        let mut f = fs::File::create_new(&tmp).ok()?;
        let saved = f.write_all(&bytes).and_then(|_| f.sync_all());
        drop(f);
        if saved.is_err()
            || crate::artwork::decode(&tmp, 512).is_none()
            || fs::rename(&tmp, &file).is_err()
        {
            let _ = fs::remove_file(tmp);
            return None;
        }
        let meta = file.with_extension("source");
        let tmp = tmp.with_extension("source-part");
        if let Ok(mut out) = fs::File::create_new(&tmp) {
            let written = out.write_all(origin.as_bytes());
            drop(out);
            if written.is_ok() {
                let _ = fs::rename(&tmp, meta);
            }
        }
        Some(file)
    }
}
impl From<&crate::library::Game> for Source {
    fn from(g: &crate::library::Game) -> Self {
        Self {
            file: g.file.clone(),
            title: g.title.clone(),
            steam: g.steam.clone(),
            epic: g.epic.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_fallback_accepts_only_safe_cdn_images() {
        let item = |url: &str| json!({"nsfw":false,"humor":false,"url":url});
        let images = json!([
            item("https://cdn.steamgriddb.com.example.org/a.jpg"),
            item("http://cdn.steamgriddb.com/b.jpg"),
            item("https://cdn.steamgriddb.com/../c.jpg"),
            {"nsfw":true,"humor":false,"url":"https://cdn.steamgriddb.com/d.jpg"},
            item("https://cdn2.steamgriddb.com/hero/abc.jpg")
        ]);
        assert_eq!(
            images
                .as_array()
                .unwrap()
                .iter()
                .find_map(|i| steamgrid::safe_url(i, "url")),
            Some(("cdn2.steamgriddb.com", "/hero/abc.jpg"))
        );
    }
    #[test]
    fn steam_cache_reads_hashed_assets_without_recursing_into_other_folders() {
        let cache = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let app = cache.join("3513350");
        let cover = app.join("a".repeat(40)).join("library_header.jpg");
        let hero = app.join("b".repeat(40)).join("library_hero.jpg");
        for path in [&cover, &hero] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"test").unwrap();
        }
        let unrelated = app.join("other");
        fs::create_dir_all(&unrelated).unwrap();
        fs::write(unrelated.join("logo.png"), b"other").unwrap();
        assert_eq!(steam_cache(&cache, "3513350", Kind::Cover), Some(cover));
        assert_eq!(steam_cache(&cache, "3513350", Kind::Hero), Some(hero));
        assert_eq!(steam_cache(&cache, "3513350", Kind::Logo), None);
        let flat = app.join("library_header.jpg");
        fs::write(&flat, b"flat").unwrap();
        assert_eq!(steam_cache(&cache, "3513350", Kind::Cover), Some(flat));
    }
    #[test]
    fn local_ids_are_artwork_only_and_do_not_match_unrelated_executables() {
        let mut game = Source {
            file: r"D:\Wuthering Waves Game\Client\Binaries\Win64\Client-Win64-Shipping.exe".into(),
            title: "Client-Win64-Shipping".into(),
            epic: None,
            steam: None,
        };
        assert_eq!(game.steam_id(), Some("3513350"));
        game.file = r"D:\Other\Client-Win64-Shipping.exe".into();
        assert_eq!(game.steam_id(), None);
        game.file = r"D:\Bayonetta\Bayonetta.exe".into();
        game.title = "Bayonetta".into();
        assert_eq!(game.steam_id(), Some("460790"));
        assert_eq!(search_title("My_Game-Win64-Shipping"), "My Game");
        game.steam = Some("123".into());
        assert_eq!(game.steam_id(), Some("123"));
    }

    #[test]
    fn silver_launcher_prefers_english_and_accepts_uppercase_resolution() {
        let root = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let base = root.join("SilverPalaceLauncherGlobal/template/localization");
        let en = base.join("en_US/assets");
        let zh = base.join("zh_CN/assets");
        fs::create_dir_all(&en).unwrap();
        fs::create_dir_all(&zh).unwrap();
        let fallback = zh.join("启动器配图.png");
        fs::write(&fallback, b"art").unwrap();
        fs::write(en.join("unrelated.png"), b"other").unwrap();
        assert_eq!(silver_art(&root), Some(fallback));
        let preferred = en.join("OB启动器底图-2560X1440_EN.jpg");
        fs::write(&preferred, b"art").unwrap();
        assert_eq!(silver_art(&root), Some(preferred));
    }

    #[test]
    #[ignore = "requires Steam CDN access"]
    fn bayonetta_local_artwork_download_and_offline_reuse() {
        let root = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let game = Source {
            file: root.join("Bayonetta.exe"),
            title: "Bayonetta".into(),
            steam: None,
            epic: None,
        };
        for kind in [Kind::Cover, Kind::Hero] {
            let path = game.image(kind, &root, true).expect("Bayonetta artwork");
            assert!(crate::artwork::decode(&path, 512).is_some());
            assert_eq!(game.image(kind, &root, false), Some(path));
        }
        println!("Artwork cache: {}", root.display());
    }
    #[test]
    #[ignore = "requires network access"]
    fn download_and_reuse_steam_cover() {
        let root = std::env::temp_dir().join(format!(
            "luma-cover-{}-{}",
            std::process::id(),
            crate::profile::now()
        ));
        let source = Source {
            file: root.join("Example"),
            steam: Some("620".into()),
            epic: None,
            title: "Portal 2".into(),
        };
        let file = source
            .image(Kind::Cover, &root, true)
            .expect("Steam cover download");
        let image = image::ImageReader::open(&file)
            .unwrap()
            .with_guessed_format()
            .unwrap()
            .decode()
            .unwrap();
        assert!(image.width() > 0);
        assert_eq!(source.image(Kind::Cover, &root, false), Some(file));
        let epic = Source {
            steam: None,
            epic: Some("demo".into()),
            ..source
        };
        let cover = epic
            .image(Kind::Cover, &root, true)
            .expect("Exact-title match for Epic");
        assert!(cover.is_file());
    }
    #[test]
    fn local_epic_art_precedes_cache_and_missing_stays_offline() {
        let dir = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let art = dir.join("artwork");
        let cache = dir.join("native");
        fs::create_dir_all(&art).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let source = Source {
            title: "Epic Demo".into(),
            file: dir.join("Demo.exe"),
            steam: None,
            epic: Some("demo".into()),
        };
        let cover = art.join("cover.png");
        fs::write(&cover, b"custom").unwrap();
        fs::write(cache.join("epic-demo-cover.img"), b"cached").unwrap();
        assert_eq!(source.image(Kind::Cover, &cache, false), Some(cover));
        assert_eq!(source.image(Kind::Hero, &cache, false), None);
    }
    #[test]
    fn refuses_ambiguous_or_fuzzy_matches() {
        let items = json!([{"name":"Star: Game","type":"app","id":123},{"name":"Star Game 2","type":"app","id":456}]);
        assert_eq!(exact_match("star game", &items).as_deref(), Some("123"));
        assert_eq!(exact_match("Star", &items), None);
        assert_eq!(exact_match("Star Game", &json!([items[0], items[0]])), None);
    }
}

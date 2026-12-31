use super::{get, normalized, receive_response, Kind, Source, LIMIT};
use crate::credentials;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rusqlite::{params, Connection};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use windows::core::HSTRING;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const NO_KEY: &str = "Add a SteamGridDB API key in Settings first.";
const FAILED: &str = "SteamGridDB is unavailable. Try again later.";
const EMPTY: &str = "No matches. Try a different title.";
const IMAGE_ERROR: &str = "Cannot load this image. Try another.";
pub struct Client {
    key: String,
    db: Option<Connection>,
    refresh: bool,
}
#[derive(Clone)]
pub struct Choice {
    pub name: String,
    pub id: u64,
}
#[derive(Clone)]
pub struct Picture {
    pub url: String,
    pub thumb: String,
    pub size: String,
    pub style: String,
}

pub(super) fn safe_url<'a>(item: &'a Value, field: &str) -> Option<(&'a str, &'a str)> {
    if item["nsfw"] != false || item["humor"] != false || item["epilepsy"] == true {
        return None;
    }
    cdn(item[field].as_str()?)
}
fn cdn(url: &str) -> Option<(&str, &str)> {
    let url = url.strip_prefix("https://")?;
    let (host, path) = url.split_once('/')?;
    let suffix = host.strip_prefix("cdn")?.strip_suffix(".steamgriddb.com")?;
    if path.is_empty()
        || !suffix.bytes().all(|b| b.is_ascii_digit())
        || path.contains("..")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
    {
        return None;
    }
    Some((host, &url[host.len()..]))
}
fn database(dir: &Path) -> Option<Connection> {
    fs::create_dir_all(dir).ok()?;
    let db = Connection::open(dir.join("steamgrid.db")).ok()?;
    db.busy_timeout(std::time::Duration::from_millis(80)).ok()?;
    db.execute_batch("PRAGMA trusted_schema=OFF; CREATE TABLE IF NOT EXISTS responses(k TEXT PRIMARY KEY, data BLOB, expires INTEGER); DELETE FROM responses WHERE expires<unixepoch();").ok()?;
    Some(db)
}

fn request(key: &str, endpoint: &str) -> Result<Value> {
    let mut bytes = Vec::new();
    let auth = HSTRING::from(format!("Authorization: Bearer {key}"));
    let status = receive_response(
        "www.steamgriddb.com",
        &format!("/api/v2/{endpoint}"),
        1024 * 1024,
        false,
        Some(&auth),
        |chunk| {
            bytes.extend_from_slice(chunk);
            true
        },
    )
    .ok_or(FAILED)?;
    match status {
        200 => {}
        401 | 403 => return Err("SteamGridDB rejected this key. Check it in Settings."),
        429 => return Err("SteamGridDB request limit reached. Try again later."),
        404 => return Err(EMPTY),
        _ => return Err(FAILED),
    }
    let mut response: Value = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
    if response["success"] != true {
        return Err(FAILED);
    }
    Ok(response["data"].take())
}

pub fn verify(key: &str) -> Result<()> {
    if !credentials::valid(key) {
        return Err("Enter a valid API key.");
    }
    request(key, "search/autocomplete/Portal").map(|_| ())
}

impl Client {
    pub fn new(dir: &Path, refresh: bool) -> Result<Self> {
        let key = credentials::token().ok_or(NO_KEY)?;
        Ok(Self {
            key,
            db: database(dir),
            refresh,
        })
    }

    fn query(&self, endpoint: &str) -> Result<Value> {
        let id = format!("{:x}", Sha256::digest(endpoint.as_bytes()));
        if let Some(db) = self.db.as_ref().filter(|_| !self.refresh) {
            let cached=db.query_row("SELECT data FROM responses WHERE k=? AND expires>unixepoch() AND length(data)<=1048576",[&id],|row|row.get::<_,Vec<u8>>(0));
            if let Ok(bytes) = cached {
                if let Ok(data) = serde_json::from_slice(&bytes) {
                    return Ok(data);
                }
            }
        }
        let value = request(&self.key, endpoint)?;
        if let Some(db) = &self.db {
            let _ = db.execute(
                "INSERT OR REPLACE INTO responses VALUES(?,?,unixepoch()+86400)",
                params![id, value.to_string().as_bytes()],
            );
        }
        Ok(value)
    }
    pub fn search(&self, title: &str) -> Result<Vec<Choice>> {
        let term = utf8_percent_encode(title.trim(), NON_ALPHANUMERIC);
        let data = self.query(&format!("search/autocomplete/{term}"))?;
        let games: Vec<_> = data
            .as_array()
            .ok_or(FAILED)?
            .iter()
            .filter_map(|g| {
                Some(Choice {
                    id: g["id"].as_u64()?,
                    name: g["name"].as_str()?.into(),
                })
            })
            .take(36)
            .collect();
        if games.is_empty() {
            Err(EMPTY)
        } else {
            Ok(games)
        }
    }
    pub fn images(&self, target: &str, kind: Kind) -> Result<Vec<Picture>> {
        let role = match kind {
            Kind::Cover => "grids",
            Kind::Hero => "heroes",
            Kind::Logo => "logos",
            Kind::Icon => "icons",
        };
        let data = self.query(&format!(
            "{role}/{target}?nsfw=false&humor=false&types=static"
        ))?;
        pictures(&data, kind)
    }
}

pub(crate) fn pictures(data: &Value, kind: Kind) -> Result<Vec<Picture>> {
    let mut rows: Vec<_> = data
        .as_array()
        .ok_or(FAILED)?
        .iter()
        .filter_map(|item| {
            safe_url(item, "url")?;
            safe_url(item, "thumb")?;
            let (w, h) = (item["width"].as_u64()?, item["height"].as_u64()?);
            if w == 0 || h == 0 || w > 16384 || h > 16384 || (kind == Kind::Cover && w <= h) {
                return None;
            }
            let rank = (
                if kind == Kind::Cover {
                    (9 * w).abs_diff(16 * h) * 100 / h
                } else {
                    0
                },
                std::cmp::Reverse(item["score"].as_i64().unwrap_or_default()),
                std::cmp::Reverse(w * h),
            );
            Some((
                rank,
                Picture {
                    url: item["url"].as_str()?.into(),
                    thumb: item["thumb"].as_str()?.into(),
                    size: format!("{w} × {h}"),
                    style: item["style"].as_str().unwrap_or("Other").replace('_', " "),
                },
            ))
        })
        .collect();
    if rows.is_empty() {
        return Err("No suitable images. Try another game or category.");
    }
    rows.sort_by_key(|r| r.0);
    Ok(rows.into_iter().map(|r| r.1).collect())
}

pub fn download(url: &str, preview: bool) -> Result<Vec<u8>> {
    let (host, path) = cdn(url).ok_or(IMAGE_ERROR)?;
    // Deliberately use the unauthenticated CDN client, including for thumbnails.
    get(host, path, if preview { 2_000_000 } else { LIMIT }).ok_or(IMAGE_ERROR)
}

pub fn automatic(
    source: &Source,
    title: &str,
    kind: Kind,
    cache: &Path,
    refresh: bool,
) -> Option<Vec<u8>> {
    let client = Client::new(cache, refresh).ok()?;
    let platform = source
        .steam_id()
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .map(|v| format!("steam/{v}"))
        .or_else(|| {
            source
                .epic
                .as_ref()
                .filter(|v| {
                    !v.is_empty()
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                })
                .map(|v| format!("egs/{v}"))
        });
    let fetch = |target: &str| {
        let images = client.images(target, kind).or_else(|err| {
            if kind == Kind::Cover && err.starts_with("No ") {
                client.images(target, Kind::Hero)
            } else {
                Err(err)
            }
        })?;
        download(&images[0].url, false)
    };
    if let Some(target) = platform {
        match fetch(&target) {
            Ok(bytes) => return Some(bytes),
            Err(err) if err.starts_with("No ") => {}
            Err(_) => return None,
        }
    }
    let results = client.search(title).ok()?;
    let name = normalized(title);
    let mut matches = results.iter().filter(|v| normalized(&v.name) == name);
    let id = matches.next()?.id;
    if matches.next().is_some() {
        return None;
    }
    fetch(&format!("game/{id}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn covers_are_safe_landscape_and_ranked_by_shape() {
        let row = |name: &str, w: u32, h: u32| json!({"width":w,"height":h,"nsfw":false,"humor":false,"thumb":"https://cdn2.steamgriddb.com/thumb.jpg","url":format!("https://cdn.steamgriddb.com/{name}.png")});
        let mut bad = row("bad", 1600, 900);
        bad["thumb"] = json!("https://cdn2.steamgriddb.com.evil.test/asset.png");
        let rows = json!([
            bad,
            row("vertical", 600, 900),
            row("wide", 920, 430),
            row("best", 1600, 900)
        ]);
        let covers = pictures(&rows, Kind::Cover).unwrap();
        assert_eq!(covers.len(), 2);
        assert!(covers[0].url.ends_with("best.png"));
        assert_eq!(pictures(&rows, Kind::Logo).unwrap().len(), 3);
    }
    #[test]
    fn cached_search_and_image_queries_need_no_network() {
        let dir = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let db = database(&dir).unwrap();
        let add = |path: &str, data: Value| {
            db.execute(
                "INSERT INTO responses VALUES(?,?,unixepoch()+3600)",
                params![
                    format!("{:x}", Sha256::digest(path.as_bytes())),
                    data.to_string().as_bytes()
                ],
            )
            .unwrap();
        };
        add(
            "search/autocomplete/Space%20Quest",
            json!([{"id":42,"name":"Space Quest"}]),
        );
        for role in ["grids", "heroes", "logos", "icons"] {
            add(
                &format!("{role}/game/42?nsfw=false&humor=false&types=static"),
                json!([{"nsfw":false,"humor":false,"width":920,"height":430,"thumb":"https://cdn2.steamgriddb.com/thumb.png","url":"https://cdn2.steamgriddb.com/full.png"}]),
            );
        }
        let client = Client {
            key: "fixture".into(),
            refresh: false,
            db: Some(db),
        };
        assert_eq!(client.search("Space Quest").unwrap()[0].id, 42);
        for role in [Kind::Cover, Kind::Hero, Kind::Logo, Kind::Icon] {
            assert_eq!(client.images("game/42", role).unwrap().len(), 1);
        }
    }
}

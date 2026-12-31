//! Public publisher artwork only. No launcher account data or installation paths are sent.
use super::{get, Kind, Source, Value, LIMIT};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Publisher {
    Hoyo(&'static str),
    ArknightsJp,
}

impl Publisher {
    pub fn identify(source: &Source) -> Option<Self> {
        if source.steam.is_some() || source.epic.is_some() {
            return None;
        }
        let file = source.file.file_name()?.to_str()?.to_ascii_lowercase();
        Some(match file.as_str() {
            "genshinimpact.exe" => Self::Hoyo("hk4e_global"),
            "petitplanet.exe" => Self::Hoyo("hyg_global"),
            "starrail.exe" => Self::Hoyo("hkrpg_global"),
            "zenlesszonezero.exe" => Self::Hoyo("nap_global"),
            "bh3.exe" => Self::Hoyo("bh3_global"),
            "arknights.exe"
                if source
                    .file
                    .parent()?
                    .file_name()?
                    .eq_ignore_ascii_case("Arknights_JP") =>
            {
                Self::ArknightsJp
            }
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::ArknightsJp => "arknights-jp",
            Self::Hoyo(biz) => biz,
        }
    }

    pub fn fetch(self, kind: Kind) -> Option<Vec<u8>> {
        match self {
            Self::ArknightsJp if kind == Kind::Logo => None,
            // The Japanese publisher's landscape social card includes the wordmark.
            Self::ArknightsJp => get(
                "webusstatic.oss-us-east-1.aliyuncs.com",
                "/ark_jp_web/pc/arknights_thumbnail.png",
                LIMIT,
            ),
            Self::Hoyo(biz) => {
                let catalog = catalog()?;
                let (host, path) = asset(&catalog, biz, kind)?;
                get(host, path, LIMIT)
            }
        }
    }
}

fn catalog() -> Option<Arc<Value>> {
    // Coalesce concurrent cover, hero and logo requests on the artwork workers.
    static CACHE: Mutex<Option<(Instant, Arc<Value>)>> = Mutex::new(None);
    let mut slot = CACHE.lock().ok()?;
    if let Some((time, data)) = slot.as_ref() {
        if time.elapsed() < Duration::from_secs(900) {
            return Some(data.clone());
        }
    }
    let bytes = get(
        "sg-hyp-api.hoyoverse.com",
        "/hyp/hyp-connect/api/getGames?launcher_id=VYTpXlbWo8&language=en-us",
        512 * 1024,
    )?;
    let data: Value = serde_json::from_slice(&bytes).ok()?;
    if data["retcode"] != 0 || !data["data"]["games"].is_array() {
        return None;
    }
    let data = Arc::new(data);
    *slot = Some((Instant::now(), data.clone()));
    Some(data)
}

fn asset<'a>(catalog: &'a Value, biz: &str, kind: Kind) -> Option<(&'a str, &'a str)> {
    let mut games = catalog["data"]["games"]
        .as_array()?
        .iter()
        .filter(|g| g["biz"] == biz);
    let display = &games.next()?["display"];
    if games.next().is_some() {
        return None;
    }
    let field = match kind {
        Kind::Cover => "thumbnail",
        Kind::Hero => "background",
        Kind::Logo => "logo",
        Kind::Icon => return None,
    };
    let url = display[field]["url"].as_str()?.strip_prefix("https://")?;
    let (host, path) = url.split_once('/')?;
    if !matches!(
        host,
        "launcher-webstatic.hoyoverse.com" | "fastcdn.hoyoverse.com"
    ) || path.is_empty()
        || path.contains("..")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
    {
        return None;
    }
    Some((host, &url[host.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_game_and_cdn_only() {
        let entry = |url: &str| json!({"biz":"hk4e_global","display":{"thumbnail":{"url":url}}});
        let game = entry("https://fastcdn.hoyoverse.com/img/a.jpg");
        let data = json!({"data":{"games":[game]}});
        assert_eq!(
            asset(&data, "hk4e_global", Kind::Cover),
            Some(("fastcdn.hoyoverse.com", "/img/a.jpg"))
        );
        assert!(asset(&data, "hk4e_global", Kind::Hero).is_none());
        assert!(asset(&data, "hyg_global", Kind::Cover).is_none());
        assert!(asset(
            &json!({"data":{"games":[game,game]}}),
            "hk4e_global",
            Kind::Cover
        )
        .is_none());
        for url in [
            "https://fastcdn.hoyoverse.com.evil.test/x",
            "https://fastcdn.hoyoverse.com/../x",
            "http://fastcdn.hoyoverse.com/x",
        ] {
            assert!(asset(
                &json!({"data":{"games":[entry(url)]}}),
                "hk4e_global",
                Kind::Cover
            )
            .is_none());
        }
    }

    #[test]
    fn publisher_is_independent_of_title_and_excludes_other_editions() {
        let mut game = Source {
            file: "Arknights_JP/Arknights.exe".into(),
            title: "Custom".into(),
            steam: None,
            epic: None,
        };
        assert_eq!(Publisher::identify(&game), Some(Publisher::ArknightsJp));
        for file in [
            "Arknights_EN/Arknights.exe",
            "Endfield.exe",
            "GenshinImpactHelper.exe",
        ] {
            game.file = file.into();
            assert_eq!(Publisher::identify(&game), None);
        }
        game.file = "PETITPLANET.exe".into();
        assert_eq!(
            Publisher::identify(&game),
            Some(Publisher::Hoyo("hyg_global"))
        );
        game.steam = Some("123".into());
        assert_eq!(Publisher::identify(&game), None);
    }

    #[test]
    #[ignore = "requires publisher CDN access"]
    fn publisher_download_and_offline_reuse() {
        let root = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let cache = root.join("art/native");
        println!("Publisher test profile {}", root.display());
        for file in [
            "Arknights_JP/Arknights.exe",
            "GenshinImpact.exe",
            "PetitPlanet.exe",
            "StarRail.exe",
            "ZenlessZoneZero.exe",
            "BH3.exe",
        ] {
            let game = Source {
                file: root.join(file),
                title: "Custom".into(),
                steam: None,
                epic: None,
            };
            for kind in [Kind::Cover, Kind::Hero] {
                let path = game
                    .image(kind, &cache, true)
                    .unwrap_or_else(|| panic!("{file} {}", kind.name()));
                assert!(path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("publisher-"));
                let (w, h, _) = crate::artwork::decode(&path, 1920).unwrap();
                println!("{file} {} {w}x{h}", kind.name());
                assert!(w > h);
                assert_eq!(game.image(kind, &cache, false), Some(path));
            }
        }
    }
}

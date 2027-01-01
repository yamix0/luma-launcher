use super::*;
use crate::{downloads::Source, library::image_path};
use luma_native::files::{directory, key, real};
use std::path::Path;

pub(super) fn art_source(
    record: &Value,
    kind: Kind,
    cache: &Path,
) -> Option<(PathBuf, &'static str)> {
    let game = Game::from_record(record)?;
    if let Some(path) = record[kind.name()]
        .as_str()
        .and_then(image_path)
        .filter(|p| crate::artwork::decode(p, 64).is_some())
    {
        let origin = if record[format!("lumaSource_{}", kind.name())] == "SteamGridDB" {
            "SteamGridDB"
        } else {
            "Custom"
        };
        return Some((path, origin));
    }
    let path = Source::from(&game).image(kind, cache, false)?;
    let label = if !path.starts_with(cache) {
        "Local"
    } else {
        match fs::read_to_string(path.with_extension("source")).as_deref() {
            Ok("Steam") => "Steam",
            Ok("SteamGridDB") => "SteamGridDB",
            Ok("Publisher") => "Publisher",
            _ => "Cached",
        }
    };
    Some((path, label))
}

fn references(value: &Value, keep: &mut HashSet<String>) {
    match value {
        Value::Array(a) => {
            for v in a {
                references(v, keep)
            }
        }
        Value::Object(o) => {
            for v in o.values() {
                references(v, keep)
            }
        }
        Value::String(s) => {
            if let Some(p) =
                image_path(s).or_else(|| Path::new(s).is_absolute().then(|| PathBuf::from(s)))
            {
                keep.insert(key(&p));
            }
        }
        _ => {}
    }
}
impl Profile {
    pub(super) fn maintenance(&self, task: Maintenance) -> io::Result<String> {
        let _guard = self.backed_up.lock().unwrap();
        let art = self.path.with_file_name("art");
        let cache = art.join("native");
        let (original, records) = self.read(false)?;
        if let Maintenance::Sources(id) = task {
            let record = records
                .iter()
                .find(|v| v["id"] == id)
                .ok_or_else(|| invalid("Unknown game"))?;
            let label = |k| art_source(record, k, &cache).map_or("Fallback", |(_, s)| s);
            return Ok(format!(
                "Cover · {}    Background · {}    Logo · {}",
                label(Kind::Cover),
                label(Kind::Hero),
                label(Kind::Logo)
            ));
        }
        if !directory(&art) || !directory(&cache) {
            return Ok("No downloaded artwork.".into());
        }
        let mut keep = HashSet::new();
        for rec in &records {
            references(rec, &mut keep);
            if !matches!(task, Maintenance::Clear) {
                let game = Game::from_record(rec)
                    .ok_or_else(|| invalid("Incomplete library. Cleanup cancelled."))?;
                let source = Source::from(&game);
                for k in [Kind::Cover, Kind::Hero, Kind::Logo, Kind::Icon] {
                    if let Some(p) = source.cache_file(k, &cache) {
                        keep.insert(key(&p));
                    }
                }
            }
        }
        let mut total = 0;
        let mut unused = Vec::new();
        for item in fs::read_dir(&cache)? {
            let p = item?.path();
            let meta = fs::symlink_metadata(&p)?;
            let name = p.file_name().unwrap().to_string_lossy();
            if !real(&meta)
                || !meta.is_file()
                || !["steam-", "epic-", "publisher-", "local-"]
                    .iter()
                    .any(|s| name.starts_with(s))
                || !["-cover.img", "-hero.img", "-logo.img", "-badge.img"]
                    .iter()
                    .any(|s| name.ends_with(s))
            {
                continue;
            }
            total += meta.len();
            if !keep.contains(&key(&p)) {
                unused.push(p)
            }
        }
        if matches!(task, Maintenance::Inspect) {
            return Ok(format!(
                "Artwork cache · {:.1} MB · {} unused",
                total as f64 / 1048576.,
                unused.len()
            ));
        }
        if fs::read(&self.path)? != original || !directory(&art) || !directory(&cache) {
            return Err(invalid("Library changed. Try again."));
        }
        for p in &unused {
            fs::remove_file(p)?;
            let meta = p.with_extension("source");
            if fs::symlink_metadata(&meta).is_ok_and(|m| m.is_file() && real(&m)) {
                let _ = fs::remove_file(meta);
            }
        }
        Ok(format!(
            "Removed {} cached images · Custom files kept",
            unused.len()
        ))
    }
}

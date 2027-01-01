use crate::discovery::{self, Changes};
use crate::{downloads::Kind, library::Game};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{mpsc, Arc, Mutex},
};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub enum Management {
    ClearArt(Option<Kind>),
    SyncArt(Kind),
    Relocate(PathBuf, PathBuf),
    Rename(String),
    Collection(String),
    Hide(bool),
    Remove,
    Launcher(PathBuf),
    Watch(PathBuf),
    ResetWatch,
    Direct(bool),
    AutoStart(bool),
    AutoClose(bool),
}
impl Management {
    fn apply(self, record: &mut Value) -> io::Result<()> {
        let watch = matches!(&self, Self::Watch(_));
        match self {
            Self::ClearArt(which) => {
                for kind in [Kind::Cover, Kind::Hero, Kind::Logo, Kind::Icon] {
                    if which.is_none_or(|k| k == kind) {
                        record[kind.name()] = Value::Null;
                        record[format!("lumaSource_{}", kind.name())] = Value::Null;
                    }
                }
            }
            Self::SyncArt(_) => return Err(invalid("No artwork available.")),
            Self::Relocate(old, new) => {
                if record["file"].as_str().map(std::path::Path::new) != Some(&old) {
                    return Err(invalid("Game changed. Reload before repairing."));
                }
                for field in ["watch", "launcher"] {
                    if let Some(p) = record[field].as_str().map(std::path::Path::new) {
                        if let (Some(from), Some(to)) = (old.parent(), new.parent()) {
                            if let Ok(relative) = p.strip_prefix(from) {
                                let dest = if p == old {
                                    new.clone()
                                } else {
                                    to.join(relative)
                                };
                                if dest.is_file() {
                                    record[field] = serde_json::to_value(dest)?;
                                }
                            }
                        }
                    }
                }
                record["file"] = serde_json::to_value(new)?;
            }
            Self::Rename(title) => {
                let title = title.trim();
                if title.is_empty() || title.chars().count() > 64 {
                    return Err(invalid("Enter a name of up to 64 characters."));
                }
                record["title"] = title.into();
            }
            Self::Collection(name) => {
                let name = name.trim();
                if name.chars().count() > 32 {
                    return Err(invalid("Collection names can have up to 32 characters."));
                }
                record["collection"] = name.into();
            }
            Self::Remove => {
                // A reversible tombstone also prevents automatic re-import.
                record["hidden"] = true.into();
                record["lumaRemoved"] = true.into();
            }
            Self::Hide(hidden) => {
                record["hidden"] = hidden.into();
                if !hidden {
                    record.as_object_mut().unwrap().remove("lumaRemoved");
                }
            }
            Self::Launcher(path) | Self::Watch(path) => {
                if !path.is_absolute()
                    || !path.is_file()
                    || !path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("exe") || (!watch && e.eq_ignore_ascii_case("lnk"))
                    })
                {
                    return Err(invalid("Choose a valid executable."));
                }
                record[if watch { "watch" } else { "launcher" }] = serde_json::to_value(path)?;
                if !watch {
                    record["direct"] = false.into();
                }
            }
            Self::ResetWatch => record["watch"] = Value::Null,
            Self::AutoStart(on) => record["lumaAutoStart"] = on.into(),
            Self::AutoClose(on) => record["lumaAutoClose"] = on.into(),
            Self::Direct(on) => {
                record["launcher"] = Value::Null;
                record["direct"] = on.into();
            }
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Profile {
    pub grid: bool,
    pub welcome: bool,
    pub tips: u8,
    pub update_reminder: Option<(String, u64)>,
    pub path: PathBuf,
    pub motion: bool,
    pub fullscreen: bool,
    pub return_after: bool,
    pub online: bool,
    pub scanned_logos: bool,
    pub tray: bool,
    pub ask: bool,
    backed_up: Arc<Mutex<bool>>,
    pub auto: bool,
    pub live: bool,
    pub excluded: Vec<PathBuf>,
    pub roots: Vec<PathBuf>,
    ignored: HashSet<String>,
}

pub enum Change {
    Artwork { kind: Kind, path: PathBuf },
    Downloaded { kind: Kind, bytes: Vec<u8> },
    Manage(Management),
    Add(Value),
    Favorite(bool),
    Playtime { started: u64, elapsed: u64 },
}

pub enum Edit {
    ArtworkInfo(String),
    Settings(Option<Box<Profile>>),
    Reload(usize, Option<Box<Game>>),
    Probe(usize, PathBuf, bool, Option<PathBuf>),
    Add(Box<crate::library::Game>),
    Favorite(usize, bool),
    Playtime(usize, u64),
}

// The scanner and this worker share Profile's read/merge/write lock.
pub enum Maintenance {
    Sources(String),
    Inspect,
    Clean,
    Clear,
}
enum Job {
    Artwork(Maintenance),
    Settings(crate::settings::Change),
    Save(String, Change, Edit),
    Probe(usize, PathBuf, bool),
}
pub struct Writer {
    send: mpsc::Sender<Job>,
    receive: mpsc::Receiver<(Edit, io::Result<u64>)>,
    pending: usize,
}

impl Writer {
    pub fn new(profile: Profile, wake: impl Fn() + Send + 'static) -> Self {
        let (send, inbox) = mpsc::channel::<Job>();
        let (done, receive) = mpsc::channel();
        std::thread::spawn(move || {
            for job in inbox {
                let (id, change, mut edit) = match job {
                    Job::Artwork(task) => {
                        let result = profile.maintenance(task);
                        let msg = result.as_ref().ok().cloned().unwrap_or_default();
                        if done
                            .send((Edit::ArtworkInfo(msg), result.map(|_| 0)))
                            .is_err()
                        {
                            break;
                        }
                        wake();
                        continue;
                    }
                    Job::Settings(change) => {
                        let result = crate::settings::save(&profile.path, change);
                        let next = result.as_ref().ok().map(|_| {
                            let mut next = Profile::open(profile.path.clone());
                            next.backed_up = profile.backed_up.clone();
                            Box::new(next)
                        });
                        if done
                            .send((Edit::Settings(next), result.map(|_| 0)))
                            .is_err()
                        {
                            break;
                        }
                        wake();
                        continue;
                    }
                    Job::Save(id, change, edit) => (id, change, edit),
                    Job::Probe(id, file, retry) => {
                        let candidate = crate::library::nearby_launcher(&file);
                        if done
                            .send((Edit::Probe(id, file, retry, candidate), Ok(0)))
                            .is_err()
                        {
                            break;
                        }
                        wake();
                        continue;
                    }
                };
                let mut updated = None;
                let result = profile.commit(&id, change, &mut updated);
                if let Edit::Reload(_, game) = &mut edit {
                    *game = updated;
                }
                if done.send((edit, result)).is_err() {
                    break;
                }
                wake();
            }
        });
        Self {
            send,
            receive,
            pending: 0,
        }
    }

    pub fn submit(&mut self, id: String, change: Change, edit: Edit) -> io::Result<()> {
        self.enqueue(Job::Save(id, change, edit))
    }
    pub fn maintenance(&mut self, task: Maintenance) -> io::Result<()> {
        self.enqueue(Job::Artwork(task))
    }
    pub fn settings(&mut self, change: crate::settings::Change) -> io::Result<()> {
        self.enqueue(Job::Settings(change))
    }
    pub fn probe(&mut self, id: usize, file: PathBuf, retry: bool) -> io::Result<()> {
        self.enqueue(Job::Probe(id, file, retry))
    }
    fn enqueue(&mut self, job: Job) -> io::Result<()> {
        self.send
            .send(job)
            .map_err(|_| io::Error::other("Profile writer stopped"))?;
        self.pending += 1;
        Ok(())
    }

    pub fn busy(&self) -> bool {
        self.pending != 0
    }

    pub fn result(&mut self) -> Option<(Edit, io::Result<u64>)> {
        let result = self.receive.try_recv().ok()?;
        self.pending -= 1;
        Some(result)
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

struct StagedImage(Option<PathBuf>);
impl Drop for StagedImage {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}
mod maintenance;
use maintenance::art_source;
impl Profile {
    pub fn open(path: PathBuf) -> Self {
        let first = matches!(path.try_exists(), Ok(false))
            && matches!(path.with_file_name("settings.json").try_exists(), Ok(false));
        let settings = fs::read(path.with_file_name("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or_default();
        let auto = settings["auto"].as_bool().unwrap_or(true) && settings["welcome"] != true;
        let strings = |name: &str| {
            settings[name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        Self {
            path,
            welcome: first,
            update_reminder: settings["updateReminder"]["version"]
                .as_str()
                .zip(settings["updateReminder"]["until"].as_u64())
                .map(|(v, t)| (v.to_owned(), t)),
            tips: settings["guideTips"].as_u64().unwrap_or_default().min(63) as u8,
            grid: settings["gridOnStart"] == true,
            motion: settings["motion"].as_bool().unwrap_or(true),
            fullscreen: settings["fullscreen"].as_bool().unwrap_or(false),
            return_after: settings["returnAfterGame"].as_bool().unwrap_or(true),
            online: settings["autoArtwork"].as_bool().unwrap_or(true),
            scanned_logos: settings["scannedLogos"].as_bool().unwrap_or(false),
            tray: settings["closeMode"] == "tray",
            ask: settings["closeMode"] != "exit",
            backed_up: Arc::new(Mutex::new(false)),
            auto,
            live: settings["liveDiscovery"].as_bool().unwrap_or(auto)
                && settings["welcome"] != true,
            excluded: strings("excludedFolders")
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            roots: strings("roots").into_iter().map(PathBuf::from).collect(),
            ignored: strings("ignored")
                .into_iter()
                .map(|s| discovery::key(std::path::Path::new(&s)))
                .collect(),
        }
    }

    // Preserve hidden games, unrecognized providers, unknown settings and old media fields.
    // Always merge into the latest disk copy, never serialize the filtered UI model.
    #[cfg(test)]
    pub fn import(&self, found: Vec<Value>) -> io::Result<Changes> {
        self.merge_found(found, false)
    }

    #[cfg(test)]
    pub fn review_skipped(&self, found: Vec<Value>) -> io::Result<Changes> {
        self.merge_found(found, true)
    }

    pub fn skipped(&self, record: &Value) -> bool {
        self.ignored.contains(&discovery::file_key(record))
    }
    pub fn confirm(&self, found: Vec<Value>, reviewing: bool) -> io::Result<Changes> {
        if found.is_empty() {
            return Err(invalid("Nothing selected."));
        }
        for record in &found {
            let file = PathBuf::from(
                record["file"]
                    .as_str()
                    .ok_or_else(|| invalid("Missing game path"))?,
            );
            if !file.is_absolute()
                || (if record["steam"].is_string() {
                    !file.is_dir()
                } else {
                    !file.is_file()
                })
            {
                return Err(invalid("Game moved or missing. Scan again."));
            }
            if record["steam"].is_null()
                && (!file
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                    || luma_native::files::executable(&file).is_none())
            {
                return Err(invalid("Choose a valid EXE or reset the selection."));
            }
            for field in ["watch", "launcher"] {
                if let Some(path) = record[field].as_str() {
                    if luma_native::files::executable(std::path::Path::new(path)).is_none() {
                        return Err(invalid("Game client or launcher changed. Scan again."));
                    }
                }
            }
        }
        self.merge_checked(found, reviewing, true)
    }
    #[cfg(test)]
    fn merge_found(&self, found: Vec<Value>, reviewing: bool) -> io::Result<Changes> {
        self.merge_checked(found, reviewing, false)
    }
    fn merge_checked(
        &self,
        mut found: Vec<Value>,
        reviewing: bool,
        confirmed: bool,
    ) -> io::Result<Changes> {
        let count = found.len();
        if reviewing {
            if !confirmed {
                found.retain(|g| self.ignored.contains(&discovery::file_key(g)));
            }
            for game in &mut found {
                game["hidden"] = true.into();
                game["lumaRemoved"] = true.into();
            }
        }
        let mut backup = self.backed_up.lock().unwrap();
        let (bytes, mut entries) = self.read(true)?;
        if confirmed {
            let mut paths = HashSet::new();
            let mut ids = HashSet::new();
            for (i, entry) in entries.iter().chain(&found).enumerate() {
                let mut own = HashSet::new();
                for field in ["file", "watch"] {
                    let Some(path) = entry[field].as_str().map(std::path::Path::new) else {
                        continue;
                    };
                    let key = discovery::key(path);
                    if !own.insert(key.clone()) {
                        continue;
                    }
                    let duplicate = !paths.insert(key)
                        || luma_native::files::existing_id(path).is_some_and(|id| !ids.insert(id));
                    if duplicate && i >= entries.len() {
                        return Err(invalid("Duplicate EXE. Reset it or deselect that game."));
                    }
                }
            }
        }
        let empty = HashSet::new();
        let mut changes = discovery::merge(
            &mut entries,
            found,
            if reviewing { &empty } else { &self.ignored },
        )?;
        if confirmed && (!changes.moved.is_empty() || changes.added.len() != count) {
            return Err(invalid(
                "Library changed or selection overlaps. Scan again.",
            ));
        }
        changes.reviewing = reviewing;
        if !changes.added.is_empty() || !changes.moved.is_empty() {
            self.write(&bytes, &entries, &mut backup)?;
        }
        drop(backup);
        changes.availability = entries
            .iter()
            .filter_map(|e| {
                let path = PathBuf::from(e["file"].as_str()?);
                Some((e["id"].as_str()?.to_owned(), path.clone(), path.exists()))
            })
            .collect();
        Ok(changes)
    }

    fn read(&self, allow_new: bool) -> io::Result<(Vec<u8>, Vec<Value>)> {
        let bytes = match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && allow_new => {
                if let Some(dir) = self.path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                    fs::create_dir_all(dir)?;
                }
                Vec::new()
            }
            result => result?,
        };
        let entries: Vec<Value> = if bytes.is_empty() && !self.path.exists() {
            vec![]
        } else {
            serde_json::from_slice(&bytes)?
        };
        Ok((bytes, entries))
    }

    #[cfg(test)]
    pub fn save(&self, id: &str, change: Change) -> io::Result<u64> {
        self.commit(id, change, &mut None)
    }

    fn commit(&self, id: &str, change: Change, updated: &mut Option<Box<Game>>) -> io::Result<u64> {
        let mut backup = self.backed_up.lock().unwrap();
        let (bytes, mut entries) = self.read(matches!(change, Change::Add(_)))?;
        if let Change::Manage(Management::Relocate(_, path)) = &change {
            use luma_native::files::{executable, existing_id, key};
            let steam = entries
                .iter()
                .any(|g| g["id"] == id && g["steam"].is_string());
            let valid = if steam {
                path.parent().is_some() && luma_native::files::directory(path)
            } else {
                path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("exe") && executable(path).is_some()
                        || ext.eq_ignore_ascii_case("lnk") && path.is_file()
                })
            };
            if !path.is_absolute() || !valid {
                return Err(invalid("Choose a valid game location."));
            }
            let identity = existing_id(path);
            if entries.iter().filter(|g| g["id"] != id).any(|g| {
                ["file", "watch"]
                    .iter()
                    .filter_map(|k| g[*k].as_str())
                    .map(std::path::Path::new)
                    .any(|p| {
                        key(p) == key(path) || identity.is_some() && existing_id(p) == identity
                    })
            }) {
                return Err(invalid("Another game already uses that file."));
            }
        }
        let change = if let Change::Manage(Management::SyncArt(kind)) = change {
            let rec = entries
                .iter()
                .find(|v| v["id"] == id)
                .ok_or_else(|| invalid("Unknown game"))?;
            let (path, _) = art_source(rec, kind, &self.path.with_file_name("art/native"))
                .ok_or_else(|| invalid("Load this artwork first."))?;
            Change::Artwork {
                kind: if kind == Kind::Cover {
                    Kind::Hero
                } else {
                    Kind::Cover
                },
                path,
            }
        } else {
            change
        };
        let mut staged = StagedImage(None);
        let total = if let Change::Add(record) = change {
            if entries.iter().any(|g| {
                g["file"].as_str().is_some_and(|path| {
                    discovery::key(std::path::Path::new(path)) == discovery::file_key(&record)
                })
            }) {
                return Err(invalid("This game is already in the library."));
            }
            entries.push(record);
            0
        } else {
            let mut matching = entries
                .iter_mut()
                .filter(|record| record["id"].as_str() == Some(id));
            let record = matching
                .next()
                .ok_or_else(|| invalid("Game removed from library"))?;
            if matching.next().is_some() {
                return Err(invalid("Duplicate game ID"));
            }
            let time = match &record["playMs"] {
                Value::Null => 0,
                value => value.as_u64().ok_or_else(|| invalid("Invalid playtime"))?,
            };
            match change {
                Change::Add(_) => unreachable!(),
                Change::Artwork { kind, .. } | Change::Downloaded { kind, .. } => {
                    record[format!("lumaSource_{}", kind.name())] =
                        if matches!(change, Change::Downloaded { .. }) {
                            "SteamGridDB".into()
                        } else {
                            "Custom".into()
                        };
                    let mut src: Box<dyn io::Read> = match change {
                        Change::Artwork { path, .. } => Box::new(fs::File::open(path)?),
                        Change::Downloaded { bytes, .. } => Box::new(io::Cursor::new(bytes)),
                        _ => unreachable!(),
                    };
                    let dir = self.path.with_file_name("art").join("custom");
                    fs::create_dir_all(&dir)?;
                    let file = dir.join(format!("{}.img", new_id()?));

                    let mut dest = fs::File::create_new(&file)?;
                    staged.0 = Some(file.clone());
                    let limit = 32 * 1024 * 1024;
                    if io::copy(&mut io::Read::take(&mut src, limit + 1), &mut dest)? > limit {
                        return Err(invalid("Choose an image under 32 MB."));
                    }
                    dest.sync_all()?;
                    drop(dest);
                    if crate::artwork::decode(&file, 512).is_none() {
                        return Err(invalid("Cannot read this image"));
                    }
                    let url = crate::library::image_url(&file)
                        .ok_or_else(|| invalid("Invalid image path"))?;
                    record[kind.name()] = url.into();
                    *updated = Some(Box::new(
                        Game::from_record(record).ok_or_else(|| invalid("Invalid game"))?,
                    ));
                    time
                }
                Change::Manage(action) => {
                    action.apply(record)?;
                    *updated = Some(Box::new(
                        Game::from_record(record).ok_or_else(|| invalid("Invalid game"))?,
                    ));
                    time
                }
                Change::Favorite(on) => {
                    record["favorite"] = on.into();
                    time
                }
                Change::Playtime { started, elapsed } => {
                    let total = time
                        .checked_add(elapsed)
                        .ok_or_else(|| invalid("Playtime overflow"))?;
                    record["playMs"] = total.into();
                    record["lastPlayed"] = started
                        .max(record["lastPlayed"].as_u64().unwrap_or(0))
                        .into();
                    total
                }
            }
        };
        self.write(&bytes, &entries, &mut backup)?;
        staged.0 = None;
        Ok(total)
    }

    fn write(&self, bytes: &[u8], entries: &[Value], backed_up: &mut bool) -> io::Result<()> {
        let stamp = format!("{}-{}", now(), std::process::id());
        if !*backed_up && !bytes.is_empty() {
            let backup = self
                .path
                .with_file_name(format!("games.json.before-native-{stamp}.bak"));
            let mut f = fs::File::create_new(backup)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            *backed_up = true;
        }
        let tmp = self
            .path
            .with_file_name(format!("games.json.native-{stamp}.tmp"));
        let mut f = fs::File::create_new(&tmp)?;
        let result = (|| {
            serde_json::to_writer_pretty(&mut f, entries)?;
            f.sync_all()?;
            drop(f);
            let changed = if bytes.is_empty() {
                self.path.exists()
            } else {
                fs::read(&self.path)? != bytes
            };
            if changed {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Library modified by another app",
                ));
            }
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

pub fn new_id() -> io::Result<String> {
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    Ok(format!("{guid:?}").trim_matches(['{', '}']).to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repair_preserves_identity_and_refuses_duplicates_and_stale_changes() {
        let p = temporary_profile();
        let old = p.path.with_file_name("missing.exe");
        let new = std::env::current_exe().unwrap();
        let mut record = serde_json::json!({"id":"a","title":"Game","file":old,"watch":old,"playMs":987,"unknown":1,"cover":"file:///C:/pic.jpg"});
        let save = || {
            p.save(
                "a",
                Change::Manage(Management::Relocate(old.clone(), new.clone())),
            )
        };
        fs::write(
            &p.path,
            serde_json::json!([record,{"id":"b","file":new,"hidden":true}]).to_string(),
        )
        .unwrap();
        assert!(save().is_err());
        fs::write(&p.path, serde_json::json!([record]).to_string()).unwrap();
        save().unwrap();
        assert!(save().is_err());
        record["file"] = serde_json::json!(new);
        record["watch"] = serde_json::json!(new);
        assert_eq!(p.read(false).unwrap().1[0], record);
    }
    #[test]
    fn artwork_sync_reset_and_cleanup_keep_manual_files_and_hidden_games() {
        let p = temporary_profile();
        let dir = p.path.with_file_name("art/native");
        fs::create_dir_all(&dir).unwrap();
        let src = p.path.with_file_name("user.png");
        image::RgbaImage::new(8, 8).save(&src).unwrap();
        let data = serde_json::json!([{"file":"C:/Games/a.exe","title":"A","id":"a","playMs":123},{"file":"C:/Games/b","title":"B","id":"b","steam":"11","hidden":true}]);
        fs::write(&p.path, data.to_string()).unwrap();
        p.save(
            "a",
            Change::Artwork {
                kind: Kind::Cover,
                path: src.clone(),
            },
        )
        .unwrap();
        p.save("a", Change::Manage(Management::SyncArt(Kind::Cover)))
            .unwrap();
        let rec = &p.read(false).unwrap().1[0];
        assert_eq!(
            fs::read(crate::library::image_path(rec["hero"].as_str().unwrap()).unwrap()).unwrap(),
            fs::read(&src).unwrap()
        );
        p.save("a", Change::Manage(Management::ClearArt(Some(Kind::Cover))))
            .unwrap();
        assert!(p.read(false).unwrap().1[0]["hero"].is_string());
        p.save("a", Change::Manage(Management::ClearArt(None)))
            .unwrap();
        let rec = &p.read(false).unwrap().1[0];
        assert!(rec["hero"].is_null() && rec["cover"].is_null());
        assert_eq!(rec["playMs"], 123);
        for name in ["steam-11-hero.img", "steam-12-hero.img", "user.img"] {
            fs::copy(&src, dir.join(name)).unwrap();
        }
        p.maintenance(Maintenance::Clean).unwrap();
        assert!(dir.join("steam-11-hero.img").exists() && !dir.join("steam-12-hero.img").exists());
        p.maintenance(Maintenance::Clear).unwrap();
        assert!(
            src.exists()
                && dir.join("user.img").exists()
                && !dir.join("steam-11-hero.img").exists()
        );
    }
    fn temporary_profile() -> Profile {
        let dir = std::env::temp_dir().join(new_id().unwrap());
        fs::create_dir(&dir).unwrap();
        Profile::open(dir.join("games.json"))
    }
    #[test]
    fn reversible_edits_preserve_legacy_data_and_game_files() {
        let p = temporary_profile();
        let file = p.path.with_file_name("demo.exe");
        fs::write(&file, b"original game").unwrap();
        let record = serde_json::json!({"id":"a","file":file,"title":"Demo","favorite":true,"lastPlayed":321,"playMs":1234,"cover":"file:///C:/cover.png","logo":"file:///C:/logo.png","unknown":{"a":7}});
        let other = serde_json::json!({"id":"bad","file":3,"other":true});
        fs::write(
            &p.path,
            serde_json::json!([record, other, null]).to_string(),
        )
        .unwrap();
        let mut expected = record.clone();
        expected["title"] = "Renamed".into();
        expected["collection"] = "RPG".into();
        expected["hidden"] = false.into();
        for action in [
            Management::Rename(" Renamed ".into()),
            Management::Collection("RPG".into()),
            Management::Hide(true),
            Management::Hide(false),
            Management::Remove,
        ] {
            p.save("a", Change::Manage(action)).unwrap();
        }
        let found = vec![serde_json::json!({"file":file,"title":"Demo"})];
        assert!(p.import(found).unwrap().added.is_empty());
        let (games, warning) = crate::library::read_library(&p.path).unwrap();
        assert!(games[0].removed && games[0].hidden && warning.unwrap().starts_with("2 "));
        p.save("a", Change::Manage(Management::Hide(false)))
            .unwrap();
        assert_eq!(p.read(false).unwrap().1, vec![expected, other, Value::Null]);
        assert_eq!(fs::read(file).unwrap(), b"original game");
        assert!(fs::read_dir(p.path.parent().unwrap())
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".bak")));
    }
    #[test]
    fn launch_choice_is_committed_for_one_game_and_can_be_reset() {
        use crate::library::LaunchRoute;
        let p = temporary_profile();
        let launcher = p.path.with_file_name("publisher.exe");
        fs::write(&launcher, b"fixture").unwrap();
        for id in ["a", "b"] {
            p.save(id, Change::Add(serde_json::json!({"id":id,"file":format!("{id}.exe"),"title":"Demo","extra":5,"playMs":700,"cover":"custom.png"}))).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        let mut writer = Writer::new(p.clone(), move || {
            let _ = tx.send(());
        });
        for (action, route) in [
            (Management::Direct(true), LaunchRoute::Direct),
            (Management::Launcher(launcher), LaunchRoute::Custom),
            (Management::Direct(false), LaunchRoute::Ask),
        ] {
            writer
                .submit("a".into(), Change::Manage(action), Edit::Reload(0, None))
                .unwrap();
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            let (Edit::Reload(0, Some(game)), Ok(_)) = writer.result().unwrap() else {
                panic!()
            };
            assert_eq!(game.launch_route(), route);
            let saved = p.read(false).unwrap().1;
            assert_eq!(Game::from_record(&saved[0]).unwrap().launch_route(), route);
            assert_eq!(
                Game::from_record(&saved[1]).unwrap().launch_route(),
                LaunchRoute::Ask
            );
            assert_eq!(saved[0]["extra"], 5);
            assert_eq!(saved[0]["playMs"], 700);
            assert_eq!(saved[0]["cover"], "custom.png");
        }
    }
    #[test]
    fn launch_preferences_and_failed_edits_are_independent() {
        let p = temporary_profile();
        let path = p.path.with_file_name("launch.exe");
        fs::write(&path, b"fixture").unwrap();
        p.save(
            "a",
            Change::Add(serde_json::json!({"id":"a","title":"Demo","file":"game.exe","extra":7})),
        )
        .unwrap();
        assert!(crate::library::load(&p.path).unwrap()[0].auto_start);
        assert!(crate::library::load(&p.path).unwrap()[0].auto_close);
        p.save("a", Change::Manage(Management::AutoClose(false)))
            .unwrap();
        let prefs = crate::library::load(&p.path).unwrap().remove(0);
        assert!(!prefs.auto_close && prefs.auto_start);
        for a in [
            Management::AutoStart(false),
            Management::Launcher(path.clone()),
            Management::Watch(path.clone()),
        ] {
            p.save("a", Change::Manage(a)).unwrap();
        }
        let g = crate::library::load(&p.path).unwrap().remove(0);
        assert_eq!(g.launcher.as_ref(), Some(&path));
        assert!(!g.auto_start);
        assert_eq!(g.watch, Some(path));
        let bytes = fs::read(&p.path).unwrap();
        for a in [
            Management::Rename("   ".into()),
            Management::Watch("wrong.lnk".into()),
            Management::Collection("x".repeat(33)),
        ] {
            assert!(p.save("a", Change::Manage(a)).is_err());
            assert_eq!(fs::read(&p.path).unwrap(), bytes);
        }
        for a in [Management::Direct(true), Management::ResetWatch] {
            p.save("a", Change::Manage(a)).unwrap();
        }
        let g = crate::library::load(&p.path).unwrap().remove(0);
        assert!(g.direct && g.launcher.is_none() && g.watch.is_none());
        assert!(!g.auto_start);
        p.save("a", Change::Manage(Management::AutoStart(true)))
            .unwrap();
        assert!(crate::library::load(&p.path).unwrap()[0].auto_start);
    }
    #[test]
    fn review_skipped_requires_restore_and_leaves_settings_untouched() {
        let p = temporary_profile();
        let path = p.path.with_file_name("skipped.exe");
        let settings = p.path.with_file_name("settings.json");
        let raw = serde_json::json!({"ignored":[path],"other":11}).to_string();
        fs::write(&settings, &raw).unwrap();
        let p = Profile::open(p.path);
        let found = vec![serde_json::json!({"file":path,"title":"Skipped"})];
        assert!(p.import(found.clone()).unwrap().added.is_empty());
        let added = p.review_skipped(found.clone()).unwrap().added;
        assert!(added[0].removed);
        p.save(&added[0].id, Change::Manage(Management::Hide(false)))
            .unwrap();
        fs::write(&path, b"fixture").unwrap();
        let again = p.review_skipped(found).unwrap();
        assert!(again.added.is_empty() && again.availability[0].2);
        assert!(!crate::library::load(&p.path).unwrap()[0].removed);
        assert_eq!(fs::read_to_string(settings).unwrap(), raw);
    }
    #[test]
    fn background_edits_preserve_order_and_report_failed_writes() {
        let dir =
            std::env::temp_dir().join(format!("luma-writer-{}-{}", std::process::id(), now()));
        fs::create_dir(&dir).unwrap();
        let profile = Profile::open(dir.join("games.json"));
        let (tx, rx) = mpsc::channel();
        let mut writer = Writer::new(profile.clone(), move || {
            let _ = tx.send(());
        });
        let record = serde_json::json!({"id":"x","file":"x.exe","title":"Demo","extra":42});
        let game = crate::library::Game::from_record(&record).unwrap();
        writer
            .submit("x".into(), Change::Add(record), Edit::Add(Box::new(game)))
            .unwrap();
        writer
            .submit("x".into(), Change::Favorite(true), Edit::Favorite(0, true))
            .unwrap();
        writer
            .submit(
                "missing".into(),
                Change::Favorite(false),
                Edit::Favorite(1, false),
            )
            .unwrap();
        for expected in [true, true, false] {
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert_eq!(writer.result().unwrap().1.is_ok(), expected);
        }
        assert!(!writer.busy());
        let saved = profile.read(false).unwrap().1;
        assert_eq!(saved[0]["extra"], 42);
        assert_eq!(saved[0]["favorite"], true);
    }
    #[test]
    fn initializes_library_and_blocks_duplicate_paths() {
        let dir = std::env::temp_dir().join(format!("luma-new-{}-{}", std::process::id(), now()));
        fs::create_dir(&dir).unwrap();
        let profile = Profile::open(dir.join("games.json"));
        let game = serde_json::json!({"id":"x","file":"C:\\GAME.exe","title":"Demo"});
        profile.save("x", Change::Add(game.clone())).unwrap();
        assert!(profile
            .save(
                "y",
                Change::Add(serde_json::json!({"id":"y","file":"c:\\game.exe"}))
            )
            .is_err());
        assert_eq!(crate::library::load(&profile.path).unwrap().len(), 1);
        fs::write(&profile.path, b"{").unwrap();
        assert!(profile.save("x", Change::Favorite(true)).is_err());
        assert_eq!(fs::read(&profile.path).unwrap(), b"{");
    }
    #[test]
    fn custom_artwork_preserves_playtime_and_rejects_corrupt_images() {
        let dir = std::env::temp_dir().join(format!("luma-art-{}-{}", std::process::id(), now()));
        fs::create_dir(&dir).unwrap();
        let profile = Profile::open(dir.join("games.json"));
        let record = serde_json::json!({"id":"a","title":"Demo","file":"demo.exe","playMs":30000,"extra":true});
        profile.save("a", Change::Add(record)).unwrap();
        let path = dir.join("cover #1.png");
        image::RgbaImage::new(10, 10).save(&path).unwrap();
        profile
            .save(
                "a",
                Change::Artwork {
                    kind: Kind::Cover,
                    path: path.clone(),
                },
            )
            .unwrap();
        let before = fs::read(&profile.path).unwrap();
        let invalid = dir.join("bad.png");
        fs::write(&invalid, b"bad").unwrap();
        assert!(profile
            .save(
                "a",
                Change::Artwork {
                    kind: Kind::Hero,
                    path: invalid
                }
            )
            .is_err());
        assert_eq!(fs::read(&profile.path).unwrap(), before);
        let game = crate::library::load(&profile.path).unwrap().remove(0);
        fs::remove_file(path).unwrap();
        let copied = game.image.unwrap();
        assert!(copied.starts_with(dir.join("art/custom")));
        assert!(crate::artwork::decode(&copied, 512).is_some());
        assert_eq!(fs::read_dir(dir.join("art/custom")).unwrap().count(), 1);
        assert_eq!(game.play_ms, 30000);
        profile
            .save(
                "a",
                Change::Downloaded {
                    kind: Kind::Icon,
                    bytes: fs::read(&copied).unwrap(),
                },
            )
            .unwrap();
        let reloaded = crate::library::load(&profile.path).unwrap().remove(0);
        assert_eq!(reloaded.image.as_ref(), Some(&copied));
        assert!(reloaded.icon.unwrap().is_file());
        assert_eq!(reloaded.play_ms, 30000);
        let original = fs::read(&profile.path).unwrap();
        assert!(profile
            .save(
                "a",
                Change::Downloaded {
                    kind: Kind::Cover,
                    bytes: vec![0; 20]
                }
            )
            .is_err());
        assert_eq!(original, fs::read(&profile.path).unwrap());
        assert_eq!(profile.read(false).unwrap().1[0]["extra"], true);
    }
    #[test]
    fn updates_only_requested_fields() {
        let dir =
            std::env::temp_dir().join(format!("luma-profile-{}-{}", std::process::id(), now()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("games.json");
        let settings = br#"{"language":"vi","motion":false,"closeMode":"tray","other":true}"#;
        fs::write(dir.join("settings.json"), settings).unwrap();
        let before = serde_json::json!([
            {"id":"x","file":"D:\\Game.exe","title":"Đấu Trường","playMs":42000,"video":"file:///old.webm","plugin":{"v":12345678901234567890u64}},
            {"id":"hidden","hidden":true,"playMs":77},null
        ]);
        fs::write(&file, before.to_string()).unwrap();
        let p = Profile::open(file.clone());
        assert!(!p.motion && p.tray);
        assert_eq!(
            p.save(
                "x",
                Change::Playtime {
                    started: 200,
                    elapsed: 1500
                }
            )
            .unwrap(),
            43500
        );
        p.save("x", Change::Favorite(true)).unwrap();
        assert!(p.save("missing", Change::Favorite(false)).is_err());
        let mut expected = before.clone();
        expected[0]["playMs"] = 43500.into();
        expected[0]["lastPlayed"] = 200.into();
        expected[0]["favorite"] = true.into();
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap(),
            expected
        );
        assert_eq!(fs::read(dir.join("settings.json")).unwrap(), settings);
        let backup = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|entry| entry.path().extension().is_some_and(|ext| ext == "bak"))
            .unwrap();
        assert_eq!(
            fs::read_to_string(backup.path()).unwrap(),
            before.to_string()
        );
    }
}

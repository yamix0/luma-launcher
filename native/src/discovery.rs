use crate::{library::Game, profile::Profile};
#[cfg(test)]
mod tests;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
};
mod live;
#[cfg(test)]
use {serde_json::json, std::fs};

#[cfg(test)]
use luma_native::stores::scan;
pub use luma_native::{
    files::key,
    stores::{steam_dirs, steam_root, Locations},
};
pub struct Changes {
    pub added: Vec<Game>,
    pub availability: Vec<(String, PathBuf, bool)>,
    pub reviewing: bool,
    pub moved: Vec<(String, PathBuf)>,
}

fn identity(record: &Value) -> Option<(&'static str, String)> {
    ["steam", "epic"]
        .into_iter()
        .find_map(|kind| record[kind].as_str().map(|s| (kind, s.to_lowercase())))
}

pub(crate) fn file_key(record: &Value) -> String {
    record["file"]
        .as_str()
        .map(|s| key(Path::new(s)))
        .unwrap_or_default()
}

pub fn merge(
    entries: &mut Vec<Value>,
    found: Vec<Value>,
    ignored: &HashSet<String>,
) -> io::Result<Changes> {
    let mut changes = Changes {
        added: vec![],
        availability: vec![],
        reviewing: false,
        moved: vec![],
    };
    let mut seen = ignored.clone();
    let mut by_id = HashMap::new();
    let mut folders = HashSet::new();
    let mut parents = HashSet::new();
    for (i, game) in entries.iter().enumerate() {
        let path = file_key(game);
        seen.insert(path.clone());
        for parent in Path::new(&path).ancestors().skip(1) {
            parents.insert(key(parent));
        }
        if game["steam"].is_string() {
            folders.insert(path);
        }
        if let Some(id) = identity(game) {
            by_id.entry(id).or_insert(i);
        }
    }
    let installed: HashSet<_> = found.iter().map(file_key).collect();
    for mut game in found {
        let path = file_key(&game);
        if path.is_empty() || seen.contains(&path) {
            continue;
        }
        if game["steam"].is_string() && parents.contains(&path) {
            continue;
        }
        let id = identity(&game);
        if Path::new(&path)
            .ancestors()
            .skip(1)
            .any(|p| folders.contains(&key(p)))
        {
            continue;
        }
        if let Some(&index) = id.as_ref().and_then(|k| by_id.get(k)) {
            let old = &mut entries[index];
            let previous = file_key(old);
            if game["lumaRemoved"] == true || installed.contains(&previous) || previous.is_empty() {
                continue;
            }
            if let Some(old_id) = old["id"].as_str() {
                changes
                    .moved
                    .push((old_id.into(), PathBuf::from(game["file"].as_str().unwrap())));
                old["file"] = game["file"].take();
                if old["steam"].is_string() {
                    folders.remove(&previous);
                    folders.insert(path.clone());
                }
                seen.insert(path);
            }
            continue;
        }
        if game["steam"].is_string() {
            folders.insert(path.clone());
        }
        seen.insert(path);
        if let Some(id) = id {
            by_id.insert(id, entries.len());
        }
        game["id"] = crate::profile::new_id()?.into();
        if let Some(parsed) = Game::from_record(&game) {
            changes.added.push(parsed);
            entries.push(game);
        }
    }
    Ok(changes)
}

pub enum Outcome {
    Preview(
        Vec<crate::review::Row>,
        String,
        HashMap<String, (PathBuf, bool)>,
    ),
    Saved(Changes),
}
#[derive(Default)]
struct DeepJob {
    stop: AtomicBool,
    progress: Mutex<luma_native::Progress>,
}
pub struct Scanner {
    deep: Option<Arc<DeepJob>>,
    stop: Arc<AtomicBool>,
    pub saving: bool,
    pub reviewing: bool,
    rx: mpsc::Receiver<io::Result<Outcome>>,
    _watch: Option<live::Watch>,
    cache_enabled: bool,
    pub busy: bool,
    pub pending: bool,
    send: mpsc::Sender<io::Result<Outcome>>,
    locations: Locations,
    wake: std::sync::Arc<dyn Fn(bool) + Send + Sync>,
}
impl Scanner {
    pub fn configure(&mut self, locations: Locations, excluded: Vec<PathBuf>, live: bool) {
        if let Some(old) = self._watch.take() {
            std::thread::spawn(move || drop(old));
        }
        self.locations = locations;
        self._watch =
            live.then(|| live::Watch::start(self.locations.clone(), excluded, self.wake.clone()));
        if !live {
            self.pending = false;
        }
    }
    pub fn new(
        locations: Locations,
        excluded: Vec<PathBuf>,
        live: bool,
        cache_enabled: bool,
        wake: impl Fn(bool) + Send + Sync + 'static,
    ) -> Self {
        let (send, rx) = mpsc::channel();
        let wake = std::sync::Arc::new(wake);
        let watch = if live {
            Some(live::Watch::start(
                locations.clone(),
                excluded,
                wake.clone(),
            ))
        } else {
            None
        };
        Self {
            deep: None,
            stop: Default::default(),
            rx,
            _watch: watch,
            cache_enabled,
            send,
            locations,
            wake,
            busy: false,
            saving: false,
            reviewing: false,
            pending: false,
        }
    }
    pub fn start(&mut self, profile: Profile, reviewing: bool) {
        self.preview(profile, reviewing, None, luma_native::Sources::ALL)
    }
    pub fn deep_scan(&mut self, profile: Profile, path: Vec<PathBuf>) {
        self.preview(profile, false, Some(path), luma_native::Sources::ALL)
    }
    pub fn cancel_preview(&self) {
        if !self.saving && self.busy {
            self.stop.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.deep {
            job.stop.store(true, Ordering::Relaxed);
        }
    }
    pub fn scanning_deep(&self) -> bool {
        self.deep.is_some()
    }
    pub fn progress(&self) -> Option<luma_native::Progress> {
        let job = self.deep.as_ref()?;
        Some(job.progress.lock().ok()?.clone())
    }
    pub fn setup_scan(&mut self, profile: Profile, sources: luma_native::Sources) {
        self.preview(profile, false, None, sources)
    }
    fn preview(
        &mut self,
        profile: Profile,
        reviewing: bool,
        path: Option<Vec<PathBuf>>,
        sources: luma_native::Sources,
    ) {
        if self.busy {
            return;
        }
        self.deep = path.as_ref().map(|_| Arc::new(DeepJob::default()));
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let deep = self.deep.clone();
        let wake = self.wake.clone();
        self.reviewing = reviewing;
        let locations = self.locations.clone();
        let cache_enabled = self.cache_enabled;
        self.run(false, move || {
            let library = match luma_native::Library::read_until(&profile.path, &stop) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => luma_native::Library::default(),
                other => other?,
            };
            let cache = if cache_enabled {
                luma_native::Cache::open(&profile.path.with_file_name("cache"))
            } else {
                luma_native::Cache::default()
            };
            let mut report = if let Some((path, job)) = path.zip(deep) {
                luma_native::deep_scan_many(
                    &path,
                    &profile.excluded,
                    &library,
                    &cache,
                    &job.stop,
                    |progress| {
                        *job.progress.lock().unwrap() = progress;
                        wake(false);
                    },
                )?
            } else {
                luma_native::discover_selected(
                    &locations,
                    &library,
                    &cache,
                    &profile.excluded,
                    sources,
                    &stop,
                )
            };
            if stop.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let cache_status = cache.finish();
            let warning = if report["truncated"] == true {
                "Scan limit reached. Choose a smaller folder for complete results.".into()
            } else if report["unreadable"] != 0 {
                "Some folders could not be scanned.".into()
            } else if cache_enabled && cache_status["enabled"] != true {
                "Cache unavailable. Results are from a fresh scan.".into()
            } else {
                String::new()
            };
            let rows = report["installations"]
                .as_array_mut()
                .unwrap()
                .drain(..)
                .filter(|g| profile.skipped(&g["record"]) == reviewing)
                .map(crate::review::Row::new)
                .collect();
            Ok(Outcome::Preview(rows, warning, library.availability(&stop)))
        })
    }
    pub fn commit(&mut self, profile: Profile, selection: Vec<Value>, reviewing: bool) {
        self.run(true, move || {
            profile.confirm(selection, reviewing).map(Outcome::Saved)
        })
    }
    fn run(&mut self, saving: bool, job: impl FnOnce() -> io::Result<Outcome> + Send + 'static) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.saving = saving;
        if !saving && self.deep.is_none() {
            self.pending = false;
        }
        let send = self.send.clone();
        let wake = self.wake.clone();
        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                .unwrap_or_else(|_| Err(io::Error::other("Scanner stopped.")));
            let _ = send.send(result);
            wake(false);
        });
    }
    pub fn result(&mut self) -> Option<io::Result<Outcome>> {
        let result = self.rx.try_recv().ok()?;
        self.busy = false;
        self.saving = false;
        let cancelled = self.stop.swap(false, Ordering::Relaxed);
        if self
            .deep
            .take()
            .is_some_and(|job| job.stop.load(Ordering::Relaxed))
            || cancelled
        {
            return Some(Err(io::ErrorKind::Interrupted.into()));
        }
        Some(result)
    }
}

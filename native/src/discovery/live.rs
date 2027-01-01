//! Windows directory notifications are hints. The scan worker verifies all results.
use super::{steam_dirs, Locations};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use RecursiveMode::{NonRecursive, Recursive};

const QUIET: Duration = Duration::from_secs(2);
const MAX_DELAY: Duration = Duration::from_secs(15);
const RECONCILE: Duration = Duration::from_secs(30 * 60);

fn relevant(event: &Event) -> bool {
    if event.need_rescan() || event.paths.is_empty() {
        return true;
    }
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    event.paths.iter().any(|path| {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if matches!(
            name.as_str(),
            "unityplayer.dll" | "globalgamemanagers" | "resources.assets" | "libraryfolders.vdf"
        ) {
            return true;
        }
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if matches!(ext.as_str(), "exe" | "acf" | "item" | "lnk" | "cpk") {
            return true;
        }
        // Ignore ordinary log writes, downloads, saved games and the scanner's own SQLite journal.
        !matches!(
            event.kind,
            EventKind::Modify(notify::event::ModifyKind::Any | notify::event::ModifyKind::Data(_))
        ) && (ext.is_empty() || path.is_dir())
    })
}

fn targets(locations: &Locations) -> HashMap<PathBuf, RecursiveMode> {
    let mut dirs = locations.roots.clone();
    dirs.push(locations.epic.clone());
    dirs.extend(steam_dirs(&locations.steam));
    dirs.extend(luma_native::watch_roots());
    let mut result = HashMap::new();
    for dir in dirs {
        if !dir.is_absolute() || dir.parent().is_none() {
            continue;
        }
        // Follow creation of a previously missing library one parent at a time.
        if let Some(parent) = dir.ancestors().find(|p| p.is_dir()) {
            let mode = if dir == parent
                && !dir
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("Desktop"))
            {
                Recursive
            } else {
                NonRecursive
            };
            result
                .entry(parent.to_owned())
                .and_modify(|m| {
                    if mode == Recursive {
                        *m = mode
                    }
                })
                .or_insert(mode);
        }
    }
    let recursive: Vec<_> = result
        .iter()
        .filter(|(_, m)| **m == Recursive)
        .map(|(p, _)| p.clone())
        .collect();
    result.retain(|p, _| {
        !recursive
            .iter()
            .any(|root| root != p && p.starts_with(root))
    });
    result
}

pub(super) struct Watch {
    stop: Arc<AtomicBool>,
    signal: mpsc::SyncSender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Watch {
    pub fn start(
        locations: Locations,
        excluded: Vec<PathBuf>,
        wake: Arc<dyn Fn(bool) + Send + Sync>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (signal, rx) = mpsc::sync_channel(1);
        let changed = signal.clone();
        let stopped = stop.clone();
        // Tests create files immediately after construction. Wait for the
        // subscriptions there only, keeping production startup asynchronous.
        #[cfg(test)]
        let (ready, subscribed) = mpsc::channel();
        let worker = thread::spawn(move || {
            let excluded = luma_native::files::Exclusions::new(&excluded);
            let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
                if event.as_ref().map_or(true, |e| {
                    relevant(e)
                        && (e.need_rescan()
                            || e.paths.is_empty()
                            || e.paths.iter().any(|p| !excluded.contains(p)))
                }) {
                    let _ = changed.try_send(());
                }
            })
            .ok();
            let mut current = HashMap::new();
            let mut refresh = |path: &Path, mode| {
                watcher
                    .as_mut()
                    .is_some_and(|w| w.watch(path, mode).is_ok())
            };
            for (dir, mode) in targets(&locations) {
                if stopped.load(Ordering::Relaxed) {
                    return;
                }
                if refresh(&dir, mode) {
                    current.insert(dir, mode);
                }
            }
            #[cfg(test)]
            ready.send(()).unwrap();
            while !stopped.load(Ordering::Relaxed) {
                if rx.recv_timeout(RECONCILE).is_ok() {
                    let start = Instant::now();
                    while !stopped.load(Ordering::Relaxed)
                        && start.elapsed() < MAX_DELAY
                        && rx.recv_timeout(QUIET).is_ok()
                    {}
                }
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(w) = watcher.as_mut() {
                    let next = targets(&locations);
                    current.retain(|dir, mode| {
                        if next.get(dir) == Some(mode) {
                            return true;
                        }
                        let _ = w.unwatch(dir);
                        false
                    });
                    for (dir, mode) in next {
                        if !current.contains_key(&dir) && w.watch(&dir, mode).is_ok() {
                            current.insert(dir, mode);
                        }
                    }
                }
                wake(true);
            }
        });
        #[cfg(test)]
        subscribed
            .recv_timeout(Duration::from_secs(10))
            .expect("watch subscriptions");
        Self {
            stop,
            signal,
            worker: Some(worker),
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.signal.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

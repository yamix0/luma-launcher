//! Standalone, read-only preview. No dependency on launcher UI, profile writer or downloader.
mod cache;
pub use cache::Cache;
mod detect;
pub mod files;
pub mod launcher;
mod portable;
mod sources;
pub use sources::watch_roots;
pub mod stores;
#[cfg(test)]
mod tests;

use detect::Candidate;
pub use detect::Progress;
use files::{existing_id, FileId};
use std::sync::atomic::{AtomicBool, Ordering};
// Shell links and store manifests can use an 8.3 alias for the same installation.
fn key(path: &Path) -> String {
    if path.is_absolute() && path.as_os_str().as_encoded_bytes().contains(&b'~') {
        if let Ok(long) = path.canonicalize() {
            return files::key(&long);
        }
    }
    files::key(path)
}
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Library {
    paths: HashMap<String, Vec<usize>>,
    identities: HashMap<FileId, Vec<usize>>,
    stores: HashMap<String, Vec<usize>>,
    records: Vec<Value>,
    skipped: usize,
}

impl Library {
    pub fn availability(&self, stop: &AtomicBool) -> HashMap<String, (PathBuf, bool)> {
        self.records
            .iter()
            .take_while(|_| !stop.load(Ordering::Relaxed))
            .filter_map(|record| {
                let file = PathBuf::from(record["file"].as_str()?);
                let installed = file.exists();
                Some((record["id"].as_str()?.to_owned(), (file, installed)))
            })
            .collect()
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_until(path, &AtomicBool::new(false))
    }
    pub fn read_until(path: &Path, stop: &AtomicBool) -> io::Result<Self> {
        let records: Vec<Value> = serde_json::from_slice(&fs::read(path)?)?;
        let mut lib = Self::default();
        for (i, record) in records.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let Some(file) = record["file"].as_str().filter(|s| !s.is_empty()) else {
                lib.skipped += 1;
                continue;
            };
            if record["steam"].is_string() {
                lib.stores.entry(key(Path::new(file))).or_default().push(i);
            }
            // A custom launcher can be shared by several different games.
            for value in [Some(file), record["watch"].as_str()].into_iter().flatten() {
                let path = Path::new(value);
                lib.paths.entry(key(path)).or_default().push(i);
                if let Some(id) = existing_id(path) {
                    lib.identities.entry(id).or_default().push(i);
                }
            }
        }
        for (i, target) in sources::saved_shortcuts(&records, stop) {
            lib.paths.entry(key(&target)).or_default().push(i);
        }
        lib.records = records;
        Ok(lib)
    }
    fn matches(&self, c: &Candidate) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        for path in [&c.launch, &c.watch].into_iter().chain(&c.aliases) {
            if let Some(indices) = self.paths.get(&key(path)) {
                found.extend(indices);
            }
        }
        if let Some(ids) = c.id.and_then(|id| self.identities.get(&id)) {
            found.extend(ids);
        }
        for parent in c.root.ancestors() {
            if let Some(ids) = self.stores.get(&key(parent)) {
                found.extend(ids);
            }
        }
        found
    }
}

pub fn preview(roots: Vec<PathBuf>, library: &Library) -> Value {
    preview_cached(roots, library, &Cache::default())
}
pub fn preview_cached(roots: Vec<PathBuf>, library: &Library, cache: &Cache) -> Value {
    resolve(detect::scan_cached(roots, 50_000, cache), library)
}

pub fn deep_scan(
    path: &Path,
    library: &Library,
    cache: &Cache,
    stop: &AtomicBool,
    emit: impl FnMut(Progress),
) -> io::Result<Value> {
    deep_scan_many(&[path.to_owned()], &[], library, cache, stop, emit)
}
pub fn deep_scan_many(
    paths: &[PathBuf],
    exclusions: &[PathBuf],
    library: &Library,
    cache: &Cache,
    stop: &AtomicBool,
    mut emit: impl FnMut(Progress),
) -> io::Result<Value> {
    let check = || {
        if stop.load(Ordering::Relaxed) {
            Err(io::Error::from(io::ErrorKind::Interrupted))
        } else {
            Ok(())
        }
    };
    check()?;

    let excluded = files::Exclusions::new(exclusions);
    let mut roots = Vec::new();
    for p in paths {
        check()?;
        match files::deep_root(p) {
            Ok(root) => roots.push(root),
            Err(e) if paths.len() == 1 => return Err(e),
            Err(_) => {}
        }
    }
    if roots.is_empty() {
        return Err(io::Error::other("No selected folder is available."));
    }
    let missing = paths.len() - roots.len();
    roots.sort_by_key(|p| p.components().count());
    let mut visited = Vec::new();
    let mut scan = detect::Scan {
        unreadable: missing,
        ..Default::default()
    };
    let mut folders = 0;
    for root in roots {
        check()?;
        if visited
            .iter()
            .any(|p: &PathBuf| Path::new(&key(&root)).starts_with(key(p)))
        {
            continue;
        }
        let base = folders;
        let part = detect::walk(
            vec![root.clone()],
            250_000,
            cache,
            Some(&root),
            &excluded,
            stop,
            |mut p| {
                p.folders += base;
                folders = p.folders;
                p.found += scan.groups.len();
                p.unreadable += scan.unreadable;
                emit(p)
            },
        );
        scan.groups.extend(part.groups);
        scan.unreadable += part.unreadable;
        scan.truncated |= part.truncated;
        visited.push(root);
    }
    check()?;
    let mut report = resolve(scan, library);
    let games = report["installations"].as_array_mut().unwrap();
    for game in games.iter_mut() {
        check()?;
        prepare_local(game);
    }
    games.sort_by_key(|g| {
        (
            g["status"] == "existing",
            g["title"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    check()?;
    Ok(report)
}

fn resolve(mut scan: detect::Scan, library: &Library) -> Value {
    let mut results = Vec::new();
    // A shared binary is not sufficient evidence to merge two independent roots.
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    for candidates in scan.groups.values_mut() {
        candidates.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.watch.cmp(&b.watch)));
        let mut ids = HashSet::new();
        candidates.retain(|c| c.id.is_none_or(|id| ids.insert(id)));
        for id in ids {
            if !seen.insert(id) {
                shared.insert(id);
            }
        }
    }
    for candidates in scan.groups.into_values() {
        let best = &candidates[0];
        let ambiguous = candidates
            .get(1)
            .is_some_and(|other| best.score - other.score <= 20);
        let mut matches = library.matches(best);
        let direct = matches.len();
        matches.extend(candidates.iter().skip(1).flat_map(|c| library.matches(c)));
        let existing: Vec<_> = matches
            .iter()
            .map(|&i| {
                let record = &library.records[i];
                json!({
                    "id":record["id"],
                    "hidden":record["hidden"]==true,
                    "removed":record["lumaRemoved"]==true,
                    "customLaunch":record["launcher"].is_string()||record["direct"]==true,
                    "customTracking":record["watch"].is_string()
                })
            })
            .collect();
        let mut reasons = vec![];
        if ambiguous {
            reasons.push("close executable scores");
        }
        if best.score < 80 && direct == 0 {
            reasons.push("insufficient evidence");
        }
        if existing.len() > 1 {
            reasons.push("multiple library entries");
        }
        if best.id.is_some_and(|id| shared.contains(&id)) {
            reasons.push("binary shared by multiple installations");
        }
        if matches.len() > direct {
            reasons.push("library entry matches an alternative");
        }
        let status = if !reasons.is_empty() {
            "review"
        } else if existing.is_empty() {
            "new"
        } else {
            "existing"
        };
        let alternatives: Vec<_> = candidates
            .iter()
            .skip(1)
            .map(|c| json!({"launch":c.launch,"watch":c.watch,"score":c.score}))
            .collect();
        results.push(json!({
            "title":best.title,"engine":best.engine,"root":best.root,
            "launch":best.launch,"watch":best.watch,"score":best.score,
            "evidence":best.evidence,"alternatives":alternatives,"existing":existing,
            "status":status,"reviewReasons":reasons
        }));
    }
    json!({"readOnly":true,"truncated":scan.truncated,"unreadable":scan.unreadable,
        "invalidLibraryEntries":library.skipped,"installations":results})
}

fn prepare_local(game: &mut Value) {
    let root = Path::new(game["root"].as_str().unwrap());
    let mut record = json!({"title":game["title"],"file":game["launch"]});
    if game["engine"] == "Portable" {
        record["lumaPortable"] = true.into();
    }
    if game["watch"] != game["launch"] {
        record["watch"] = game["watch"].clone();
        // Keep the game path as the identity when a separate launcher is used.
        if Path::new(game["launch"].as_str().unwrap())
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("launcher.exe"))
        {
            if let Some((publisher, _)) =
                launcher::PublisherGame::identify(Path::new(game["watch"].as_str().unwrap()))
            {
                let bootstrap = root.join(publisher.bootstrap());
                record["file"] = if files::executable(&bootstrap).is_some() {
                    json!(bootstrap)
                } else {
                    game["watch"].clone()
                };
                record["launcher"] = game["launch"].clone();
            }
        }
    }
    game["record"] = record;
    game["source"] = json!("Local");
}
use sources::Hints;
use stores::Locations;

pub fn discover(locations: &Locations, library: &Library, system: bool) -> Value {
    discover_cached(locations, library, system, &Cache::default())
}
pub fn discover_cached(
    locations: &Locations,
    library: &Library,
    system: bool,
    cache: &Cache,
) -> Value {
    discover_filtered(locations, library, system, cache, &[])
}
pub fn discover_filtered(
    locations: &Locations,
    library: &Library,
    system: bool,
    cache: &Cache,
    excluded: &[PathBuf],
) -> Value {
    if !system {
        return combine_cached(
            locations,
            library,
            Hints::default(),
            cache,
            &files::Exclusions::new(excluded),
            &AtomicBool::new(false),
        );
    }
    discover_selected(
        locations,
        library,
        cache,
        excluded,
        Sources::ALL,
        &AtomicBool::new(false),
    )
}

#[derive(Clone, Copy)]
pub struct Sources {
    pub steam: bool,
    pub epic: bool,
    pub installed: bool,
    pub shortcuts: bool,
}
impl Sources {
    pub const ALL: Self = Self {
        steam: true,
        epic: true,
        installed: true,
        shortcuts: true,
    };
}

pub fn discover_selected(
    locations: &Locations,
    library: &Library,
    cache: &Cache,
    excluded: &[PathBuf],
    sources: Sources,
    stop: &AtomicBool,
) -> Value {
    let mut filtered = locations.clone();
    if !sources.installed {
        filtered.roots.clear();
    }
    if !sources.steam {
        filtered.steam.clear();
    }
    if !sources.epic {
        filtered.epic.clear();
    }
    let locations = &filtered;
    let hints = sources::system(cache, sources.installed, sources.shortcuts, stop);
    combine_cached(
        locations,
        library,
        hints,
        cache,
        &files::Exclusions::new(excluded),
        stop,
    )
}

#[cfg(test)]
fn combine(locations: &Locations, library: &Library, hints: Hints) -> Value {
    combine_cached(
        locations,
        library,
        hints,
        &Cache::default(),
        &Default::default(),
        &AtomicBool::new(false),
    )
}
fn combine_cached(
    locations: &Locations,
    library: &Library,
    hints: Hints,
    cache: &Cache,
    excluded: &files::Exclusions,
    stop: &AtomicBool,
) -> Value {
    let mut roots = locations.roots.clone();
    roots.extend(hints.roots);
    let mut seen = HashSet::new();
    roots = roots
        .iter()
        .filter_map(|path| files::root(path).ok())
        .filter(|path| seen.insert(key(path)))
        .collect();
    let mut report = resolve(
        detect::walk(roots, 50_000, cache, None, excluded, stop, |_| {}),
        library,
    );
    if stop.load(Ordering::Relaxed) {
        return report;
    }
    let official_records = stores::scan_cached(locations, cache, stop);
    if stop.load(Ordering::Relaxed) {
        return report;
    }
    let results = report["installations"].as_array_mut().unwrap();
    let mut paths = HashMap::new();
    let mut stores_by_id = HashMap::new();
    for (i, g) in library.records.iter().enumerate() {
        for provider in ["steam", "epic"] {
            if let Some(id) = g[provider].as_str() {
                stores_by_id
                    .entry((provider, id.to_lowercase()))
                    .or_insert_with(Vec::new)
                    .push(i);
            }
        }
    }
    for (path, indices) in &library.paths {
        for parent in Path::new(path).ancestors().skip(1) {
            paths
                .entry(key(parent))
                .or_insert_with(Vec::new)
                .extend(indices);
        }
    }
    let mut official = Vec::new();
    let mut known = HashSet::new();
    let mut store_roots = HashMap::new();
    for mut record in official_records {
        if stop.load(Ordering::Relaxed) {
            return report;
        }
        let steam = record["steam"].is_string();
        let (provider, source) = if steam {
            ("steam", "Steam")
        } else {
            ("epic", "Epic Games")
        };
        let file = PathBuf::from(record["file"].as_str().unwrap());
        if excluded.contains(&file) {
            continue;
        }
        let root = if steam {
            file.clone()
        } else {
            PathBuf::from(record["root"].take().as_str().unwrap())
        };
        record.as_object_mut().unwrap().remove("root");
        let id = (provider, record[provider].as_str().unwrap().to_lowercase());
        if !known.insert(id.clone()) || store_roots.contains_key(&key(&root)) {
            continue;
        }
        let mut matched = BTreeSet::<usize>::new();
        for m in [
            library.paths.get(&key(&file)),
            paths.get(&key(&root)),
            stores_by_id.get(&id),
        ]
        .into_iter()
        .flatten()
        {
            matched.extend(m);
        }
        let existing: Vec<_> = matched.iter().map(|&i| &library.records[i]["id"]).collect();
        let status = if existing.is_empty() {
            "new"
        } else {
            "existing"
        };
        let launch = if steam {
            format!("steam://rungameid/{}", id.1)
        } else {
            file.to_string_lossy().into_owned()
        };
        store_roots.insert(key(&root), official.len());
        official.push(json!({"title":record["title"],"launch":launch,"watch":file,"root":root,"score":100,"status":status,"existing":existing,"source":source,"record":record,"evidence":["Installed store manifest"],"alternatives":[]}));
    }
    let mut owners = HashMap::new();
    let mut occupied = HashSet::new();
    let mut parents = HashSet::new();
    let registry: HashSet<_> = hints.registry.iter().map(|p| key(p)).collect();
    let mut all = official;
    for mut game in results.drain(..) {
        let root = Path::new(game["root"].as_str().unwrap());
        if let Some(&i) = root.ancestors().find_map(|p| store_roots.get(&key(p))) {
            all[i]["alternatives"]
                .as_array_mut()
                .unwrap()
                .push(json!({"launch":game["launch"],"watch":game["watch"]}));
            continue;
        }
        prepare_local(&mut game);
        all.push(game);
    }
    for (i, g) in all.iter_mut().enumerate() {
        for path in [&g["launch"], &g["watch"], &g["record"]["file"]] {
            if let Some(p) = path.as_str() {
                owners.insert(key(Path::new(p)), i);
            }
        }
        let root = Path::new(g["root"].as_str().unwrap());
        occupied.insert(key(root));
        parents.extend(root.ancestors().skip(1).map(key));
        if root.ancestors().any(|dir| registry.contains(&key(dir))) {
            g["evidence"]
                .as_array_mut()
                .unwrap()
                .push(json!("Registry"));
            if g["source"] == "Local" {
                g["source"] = json!("Registry");
            }
        }
    }
    for (title, target) in hints.links {
        if excluded.contains(&target) {
            continue;
        }
        let Some(root) = target.parent() else {
            continue;
        };
        if let Some(&i) = owners
            .get(&key(&target))
            .or_else(|| root.ancestors().find_map(|p| store_roots.get(&key(p))))
        {
            let evidence = all[i]["evidence"].as_array_mut().unwrap();
            if !evidence.iter().any(|e| e == "Shortcut") {
                evidence.push(json!("Shortcut"));
            }
            continue;
        }
        if parents.contains(&key(root)) || root.ancestors().any(|p| occupied.contains(&key(p))) {
            continue;
        }
        let Some(stem) = target.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if detect::auxiliary(stem) || title.is_empty() {
            continue;
        }
        let matched = library.paths.get(&key(&target));
        let status = if matched.is_some() {
            "existing"
        } else {
            "review"
        };
        occupied.insert(key(root));
        owners.insert(key(&target), all.len());
        all.push(json!({"title":title,"root":root,"launch":target,"watch":target,"source":"Shortcut","status":status,"score":55,"evidence":["Shortcut"],"alternatives":[],"record":{"title":title,"file":target}}));
    }
    all.sort_by_key(|g| {
        (
            g["status"] == "existing",
            g["title"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    *results = all;
    report
}

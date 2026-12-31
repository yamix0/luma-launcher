use luma_native::{discover_cached, files, preview_cached, stores::Locations, Cache, Library};
use std::{env, io, path::PathBuf};
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let mut roots = vec![];
    let mut profile = None;
    let mut standalone = false;
    let mut deep = false;
    let mut system = false;
    let mut cache_dir = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--library") => {
                profile = Some(PathBuf::from(args.next().ok_or("Missing library path")?))
            }
            Some("--deep") => deep = true,
            Some("--system") => system = true,
            Some("--cache-dir") => {
                cache_dir = Some(PathBuf::from(args.next().ok_or("Missing cache folder")?))
            }
            Some("--no-library") => standalone = true,
            Some("--help" | "-h") => {
                println!("luma-scan [--system | --deep] [--cache-dir folder] [--library games.json | --no-library] <folder> ...\nJSON preview. Only --cache-dir writes a disposable SQLite cache. No game imports.");
                return Ok(());
            }
            Some(s) if s.starts_with('-') => return Err("Unknown option".into()),
            _ => roots.push(PathBuf::from(arg)),
        }
    }
    if !system && roots.is_empty() {
        return Err("Provide at least one game folder. See --help.".into());
    }
    if deep {
        if system || roots.len() != 1 {
            return Err("Use --deep with exactly one drive or folder, without --system".into());
        }
    } else {
        for root in &mut roots {
            *root = files::root(root)?;
        }
    }
    let library = match (profile, standalone) {
        (Some(_), true) => return Err("Conflicting library options".into()),
        (Some(path), false) => Library::read(&path)?,
        (None, true) => Library::default(),
        (None, false) => {
            let path = PathBuf::from(env::var_os("APPDATA").ok_or("APPDATA unavailable")?)
                .join("Luma/games.json");
            match Library::read(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Library::default(),
                result => result?,
            }
        }
    };
    let cache = cache_dir.as_deref().map(Cache::open).unwrap_or_default();
    let mut report = if deep {
        luma_native::deep_scan(
            &roots[0],
            &library,
            &cache,
            &std::sync::atomic::AtomicBool::new(false),
            |p| {
                eprintln!(
                    "{} folders, {} found, {} unreadable",
                    p.folders, p.found, p.unreadable
                );
            },
        )?
    } else if system {
        discover_cached(&Locations::system(roots), &library, true, &cache)
    } else {
        preview_cached(roots, &library, &cache)
    };
    if cache_dir.is_some() {
        report["cache"] = cache.finish();
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Scan failed: {error}");
        std::process::exit(1);
    }
}

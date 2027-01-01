use super::*;
use std::env;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "luma-preview-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn put(&self, name: &str, contents: &[u8]) -> PathBuf {
        let path = self.0.join(name.replace('/', r"\"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }
    fn exe(&self, name: &str) -> PathBuf {
        // Only the header fields used by the classifier. Never runnable.
        let mut bytes = [0u8; 384];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[84] = 224;
        bytes[86] = 2;
        bytes[88..90].copy_from_slice(&0x10bu16.to_le_bytes());
        self.put(name, &bytes)
    }
    fn unreal(&self, dir: &str, stem: &str) -> PathBuf {
        self.put(&format!("{dir}/Content/Paks/demo.pak"), b"");
        self.exe(&format!("{dir}/Binaries/Win64/{stem}-Win64-Shipping.exe"))
    }
    fn unity(&self, dir: &str, stem: &str) -> PathBuf {
        self.put(&format!("{dir}/UnityPlayer.dll"), b"");
        self.put(&format!("{dir}/{stem}_Data/globalgamemanagers"), b"");
        self.exe(&format!("{dir}/{stem}.exe"))
    }
    fn results(&self) -> Vec<Value> {
        preview(vec![self.0.clone()], &Library::default())["installations"]
            .as_array()
            .unwrap()
            .clone()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn silver_palace_groups_bootstrap_launcher_and_shipping_without_writes() {
    let f = Fixture::new();
    let launcher = f.exe("SilverPalaceLauncherGlobal/Launcher.exe");
    let client = f.exe("SilverPalaceLauncherGlobal/Silver Palace/SilverPalaceClient.exe");
    let shipping = f.unreal(
        "SilverPalaceLauncherGlobal/Silver Palace/SilverPalace",
        "SilverPalaceClient",
    );
    f.exe("SilverPalaceLauncherGlobal/Uninstaller.exe");
    let raw=json!([{"id":"a","file":client,"title":"User title","launcher":"my.exe","watch":shipping,"hidden":true,"playMs":1234,"unknown":42}]).to_string();
    let library = f.put("games.json", raw.as_bytes());
    let settings = f.put("settings.json", b"untouched");
    let lib = Library::read(&library).unwrap();
    let report = preview(
        vec![f.0.clone(), client.parent().unwrap().into(), f.0.join(".")],
        &lib,
    );
    let games = report["installations"].as_array().unwrap();
    assert_eq!(games.len(), 1);
    let g = &games[0];
    assert_eq!(g["title"], "Silver Palace");
    assert_eq!(g["launch"], json!(launcher));
    assert_eq!(g["watch"], json!(shipping));
    assert_eq!(g["status"], "existing");
    assert_eq!(g["existing"][0]["hidden"], true);
    assert_eq!(g["existing"][0]["customLaunch"], true);
    assert_eq!(fs::read_to_string(library).unwrap(), raw);
    assert_eq!(fs::read(settings).unwrap(), b"untouched");
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 3);
}

#[test]
fn waves_requires_project_context_and_does_not_claim_other_clients() {
    let f = Fixture::new();
    let bootstrap = f.exe("KuroGames Launcher/Wuthering Waves Game/Wuthering Waves.exe");
    let watch = f.unreal("KuroGames Launcher/Wuthering Waves Game/Client", "Client");
    f.unreal("Other/Client", "Client");
    f.exe("Misc/Client-Win64-Shipping.exe");
    let games = f.results();
    assert_eq!(games.len(), 2);
    let game = games
        .iter()
        .find(|v| v["title"] == "Wuthering Waves")
        .unwrap();
    assert_eq!(game["launch"], json!(bootstrap));
    assert_eq!(game["watch"], json!(watch));
    assert_eq!(game["status"], "new");
    assert_eq!(games.iter().filter(|v| v["status"] == "review").count(), 1);
    fs::remove_file(bootstrap).unwrap();
    assert!(f.results().iter().all(|g| g["status"] == "review"));
}

#[test]
fn bayonetta_keeps_separate_copies_and_recognizes_store_and_removed_entries() {
    let f = Fixture::new();
    for dir in ["A/Bayonetta/Bayonetta", "B/Bayonetta"] {
        f.exe(&format!("{dir}/Bayonetta.exe"));
        f.put(&format!("{dir}/data/data01.cpk"), b"");
    }
    f.exe("Other/Bayonetta.exe");
    let lib=Library::read(&f.put("games.json",json!([
        {"id":"1","file":f.0.join("A/Bayonetta"),"steam":"460790"},
        {"id":"2","file":f.0.join("B/Bayonetta/Bayonetta.exe").to_string_lossy().to_uppercase(),"lumaRemoved":true}
    ]).to_string().as_bytes())).unwrap();
    let report = preview(vec![f.0.clone()], &lib);
    let games = report["installations"].as_array().unwrap();
    assert_eq!(games.len(), 2);
    assert!(games
        .iter()
        .all(|g| g["status"] == "existing" && g["launch"] == g["watch"]));
    assert_eq!(games[1]["existing"][0]["removed"], true);
}

#[test]
fn unity_excludes_tools_and_invalid_files_and_reports_close_scores() {
    let f = Fixture::new();
    f.unity("Demo", "Demo");
    f.unity("Demo", "UnityCrashHandler64");
    f.unity("Demo", "setup");
    f.unity("Demo", "Updater");
    f.unity("Demo", "Invalid");
    f.put("Demo/Invalid.exe", b"MZ");
    f.unity("Demo", "Wrong");
    let path = f.0.join("Demo/Wrong.exe");
    let mut bytes = fs::read(&path).unwrap();
    bytes[87] = 0x20; // PE DLL flag
    fs::write(path, bytes).unwrap();
    let games = f.results();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0]["status"], "new");
    assert_eq!(games[0]["alternatives"], json!([]));
    f.unity("Demo", "Second");
    let game = &f.results()[0];
    assert_eq!(game["status"], "review");
    assert_eq!(game["alternatives"].as_array().unwrap().len(), 1);
}

#[test]
fn generic_unreal_pairs_bootstrap_and_ignores_shared_launcher_names() {
    let f = Fixture::new();
    let bootstrap = f.exe("Outer/Project.exe");
    let shipping = f.unreal("Outer/Project", "Project");
    f.unreal("Outer/Project", "CrashReportClient");
    let lib = Library::read(
        &f.put(
            "games.json",
            json!([{"id":"other","file":"other.exe","launcher":bootstrap}])
                .to_string()
                .as_bytes(),
        ),
    )
    .unwrap();
    let report = preview(vec![f.0.clone()], &lib);
    let g = &report["installations"][0];
    assert_eq!(g["launch"], json!(bootstrap));
    assert_eq!(g["watch"], json!(shipping));
    assert_eq!(g["status"], "new");
}

#[test]
fn file_identity_and_multiple_existing_records_require_review() {
    let f = Fixture::new();
    let path = f.unity("Demo", "Demo");
    let alias = f.0.join("Demo/old.exe");
    fs::hard_link(&path, &alias).unwrap();
    let lib = Library::read(
        &f.put(
            "games.json",
            json!([{"id":"a","file":path},{"id":"b","file":alias},null])
                .to_string()
                .as_bytes(),
        ),
    )
    .unwrap();
    let report = preview(vec![f.0.clone()], &lib);
    assert_eq!(report["invalidLibraryEntries"], 1);
    assert_eq!(report["installations"][0]["status"], "review");
    assert_eq!(
        report["installations"][0]["existing"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn shared_binary_in_distinct_installations_requires_review() {
    let f = Fixture::new();
    let original = f.unity("A/Demo", "Demo");
    f.put("B/Demo/UnityPlayer.dll", b"");
    f.put("B/Demo/Demo_Data/globalgamemanagers", b"");
    fs::hard_link(original, f.0.join("B/Demo/Demo.exe")).unwrap();
    let games = f.results();
    assert_eq!(games.len(), 2);
    assert!(games.iter().all(|g| g["status"] == "review"
        && g["reviewReasons"][0] == "binary shared by multiple installations"));
}

#[test]
fn bounded_scan_reports_truncation_and_never_accepts_a_drive_root() {
    let f = Fixture::new();
    f.unity("One/Two/Three/Four/Five/Deep", "Deep");
    assert!(detect::scan(vec![f.0.clone()], 1).truncated);
    assert_eq!(f.results().len(), 1);
    assert!(files::root(f.0.ancestors().last().unwrap()).is_err());
    assert!(Library::read(&f.put("broken.json", b"not json")).is_err());
}

#[test]
fn merge_store_registry_and_shortcut_evidence_without_importing() {
    let f = Fixture::new();
    let steam = f.0.join("Steam");
    let epic = f.0.join("Epic");
    let exe = f.unity("Steam/steamapps/common/Demo", "Demo");
    f.put("Steam/steamapps/appmanifest_42.acf",br#""AppState" { "appid" "42" "installdir" "Demo" "name" "Official name" "StateFlags" "4" }"#);
    let epic_exe = f.unity("EpicDemo", "EpicDemo");
    let manifest = json!({"InstallLocation":epic_exe.parent().unwrap(),"AppName":"Epic_ID","LaunchExecutable":"EpicDemo.exe","DisplayName":"Epic title"});
    f.put("Epic/demo.item", manifest.to_string().as_bytes());
    let other = f.unity("Games/Local", "Local");
    let steam_client = f.exe("Games/Steam/Steam.exe");
    let hints = Hints {
        roots: vec![f.0.clone()],
        registry: vec![other.parent().unwrap().into()],
        links: vec![
            ("Demo shortcut".into(), exe),
            ("Epic".into(), epic_exe),
            ("Local".into(), other),
            ("Steam".into(), steam_client),
        ],
    };
    let file = f.put(
        "games.json",
        br#"[{"id":"hidden","steam":"42","file":"C:\\old","hidden":true,"playMs":12}]"#,
    );
    let before = fs::read(&file).unwrap();
    let locations = Locations {
        steam,
        epic,
        roots: vec![],
    };
    for (steam, epic, count) in [
        (true, false, 1),
        (false, true, 1),
        (false, false, 0),
        (true, true, 2),
    ] {
        let selected = discover_selected(
            &locations,
            &Library::default(),
            &Cache::default(),
            &[],
            Sources {
                steam,
                epic,
                installed: false,
                shortcuts: false,
            },
            &AtomicBool::new(false),
        );
        assert_eq!(selected["installations"].as_array().unwrap().len(), count);
    }
    let report = combine(&locations, &Library::read(&file).unwrap(), hints);
    let rows = report["installations"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{rows:#?}");
    let store = rows.iter().find(|r| r["source"] == "Steam").unwrap();
    assert_eq!(store["status"], "existing");
    assert_eq!(store["record"]["steam"], "42");
    assert_eq!(store["alternatives"].as_array().unwrap().len(), 1);
    let epic = rows.iter().find(|r| r["source"] == "Epic Games").unwrap();
    assert_eq!(epic["record"]["epic"], "Epic_ID");
    assert_eq!(epic["status"], "new");
    assert!(rows.iter().any(|r| r["source"] == "Registry"));
    for row in rows {
        assert!(row["evidence"]
            .as_array()
            .unwrap()
            .contains(&json!("Shortcut")));
    }
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn shortcut_reads_stored_target_without_running_arguments() {
    use windows::{
        core::{Interface, HSTRING},
        Win32::{System::Com::*, UI::Shell::*},
    };
    let f = Fixture::new();
    let target = f.exe("Games/Custom/game.exe");
    let link_file = f.0.join("Custom.lnk");
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
            link.SetArguments(&HSTRING::from("--should-not-be-imported"))
                .unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(&HSTRING::from(link_file.as_os_str()), true)
                .unwrap();
        }
        let mut hints = Hints::default();
        sources::links(&mut hints, vec![f.0.clone()]);
        CoUninitialize();
        assert_eq!(hints.links.len(), 1);
        assert_eq!(
            hints.links[0].1.canonicalize().unwrap(),
            target.canonicalize().unwrap()
        );
        let locations = Locations {
            steam: f.0.join("Steam"),
            epic: f.0.join("Epic"),
            roots: vec![],
        };
        let report = combine(&locations, &Library::default(), hints);
        assert_eq!(report["installations"][0]["status"], "review");
        assert!(!report.to_string().contains("should-not-be-imported"));
    }
}

#[test]
fn cache_reuses_unchanged_inputs_but_detects_deep_installs_replacements_and_removals() {
    let f = Fixture::new();
    let path = f.unity("Games/First", "First");
    fs::create_dir_all(f.0.join("Games/Outer/Inner")).unwrap();
    let scan = || {
        let cache = Cache::open(&f.0.join("cache"));
        let report = preview_cached(vec![f.0.join("Games")], &Library::default(), &cache);
        (report, cache.finish())
    };
    let (first, cold) = scan();
    assert_eq!(cold["enabled"], true);
    assert_eq!(cold["hits"], 0);
    assert_eq!(first["installations"].as_array().unwrap().len(), 1);
    let (again, warm) = scan();
    assert_eq!(first, again);
    assert_eq!(warm["misses"], 0);
    assert_eq!(warm["hits"], cold["misses"]);
    f.unity("Games/Outer/Inner/Second", "Second");
    let (updated, stats) = scan();
    assert!(stats["hits"].as_u64().unwrap() > 0 && stats["misses"].as_u64().unwrap() > 0);
    assert_eq!(updated["installations"].as_array().unwrap().len(), 2);
    fs::write(&path, b"not a game").unwrap();
    assert_eq!(scan().0["installations"].as_array().unwrap().len(), 1);
    fs::remove_file(&path).unwrap();
    fs::remove_dir_all(f.0.join("Games/Outer/Inner/Second")).unwrap();
    assert!(scan().0["installations"].as_array().unwrap().is_empty());
}

#[test]
fn cached_manifests_recheck_installations_and_profile_on_every_scan() {
    let f = Fixture::new();
    let loc = Locations {
        steam: f.0.join("Steam"),
        epic: f.0.join("Epic"),
        roots: vec![],
    };
    let steam_path = loc.steam.join("steamapps/common/Demo");
    fs::create_dir_all(&steam_path).unwrap();
    let manifest = f.put(
        "Steam/steamapps/appmanifest_12.acf",
        br#""AppState" { "appid" "12" "installdir" "Demo" "name" "Demo" "StateFlags" "4" }"#,
    );
    let epic = f.exe("Title/play.exe");
    f.put("Epic/Title.item",json!({"DisplayName":"Title","AppName":"game12","InstallLocation":epic.parent(),"LaunchExecutable":"play.exe"}).to_string().as_bytes());
    let scan = |lib: &Library| {
        let cache = Cache::open(&f.0.join("cache"));
        let report = discover_cached(&loc, lib, false, &cache);
        (report, cache.finish())
    };
    assert_eq!(
        scan(&Library::default()).0["installations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let file = f.put(
        "games.json",
        json!([{"id":"existing","steam":"12","file":steam_path,"hidden":true}])
            .to_string()
            .as_bytes(),
    );
    let lib = Library::read(&file).unwrap();
    let (report, warm) = scan(&lib);
    assert_eq!(warm["hits"], 2);
    assert!(report["installations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["status"] == "existing"));
    fs::remove_file(epic).unwrap();
    assert_eq!(scan(&lib).0["installations"].as_array().unwrap().len(), 1);
    fs::write(manifest, b"partial manifest").unwrap();
    assert!(scan(&lib).0["installations"].as_array().unwrap().is_empty());
}

#[test]
fn a_cached_review_candidate_is_existing_after_manual_import() {
    let f = Fixture::new();
    let game = f.unity("Games/Edition", "Demo");
    let cache = Cache::open(&f.0.join("cache"));
    let scan = |lib: &Library| preview_cached(vec![f.0.join("Games")], lib, &cache);
    assert_eq!(
        scan(&Library::default())["installations"][0]["status"],
        "review"
    );
    let library = f.put(
        "games.json",
        json!([{"id":"a","file":game,"title":"Custom"}])
            .to_string()
            .as_bytes(),
    );
    let report = scan(&Library::read(&library).unwrap());
    assert_eq!(report["installations"][0]["status"], "existing");
    assert!(cache.finish()["hits"].as_u64().unwrap() > 0);
}

#[test]
fn invalid_cache_falls_back_without_touching_library() {
    let f = Fixture::new();
    f.unity("Games/Test", "Test");
    let db = f.put("cache/discovery.db", b"damaged");
    let path = f.put("games.json", b"[]");
    let cache = Cache::open(db.parent().unwrap());
    let report = preview_cached(
        vec![f.0.join("Games")],
        &Library::read(&path).unwrap(),
        &cache,
    );
    assert_eq!(cache.finish()["enabled"], false);
    assert_eq!(report["installations"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read(path).unwrap(), b"[]");
    assert_eq!(fs::read(db).unwrap(), b"damaged");
}

#[test]
fn deep_scopes_local_engines_and_requires_matching_assets() {
    let f = Fixture::new();
    f.unity("Outside", "Outside");
    f.unity("Chosen/Windows/Hidden", "Hidden");
    f.exe("Chosen/Novel/Story.exe");
    f.exe("Chosen/Novel/Updater.exe");
    f.put("Chosen/Novel/renpy/init.py", b"");
    f.put("Chosen/Novel/game/script.rpyc", b"");
    f.exe("Chosen/Retro/Game.exe");
    f.put("Chosen/Retro/www/data/System.json", b"{}");
    f.put("Chosen/Retro/www/js/rpg_core.js", b"");
    f.exe("Chosen/Star/Star.exe");
    f.put("Chosen/Star/Star.pck", b"GDPC");
    f.exe("Chosen/Tool/Tool.exe");
    f.put("Chosen/Tool/Tool.pck", b"junk");
    f.put("Chosen/Bad/Bad.exe", b"not PE");
    f.put("Chosen/Bad/Bad.pck", b"GDPC");
    let root = f.0.join("Chosen");
    let mut events = vec![];
    let report = deep_scan(
        &root,
        &Library::default(),
        &Cache::default(),
        &AtomicBool::new(false),
        |p| events.push(p),
    )
    .unwrap();
    let games = report["installations"].as_array().unwrap();
    assert_eq!(games.len(), 3);
    assert_eq!(games[0]["engine"], "RPG Maker");
    assert_eq!(games[0]["title"], "Retro");
    assert_eq!(games[1]["engine"], "Godot");
    assert_eq!(games[1]["status"], "review");
    assert_eq!(games[2]["engine"], "Ren'Py");
    assert_eq!(games[2]["alternatives"], json!([]));
    assert!(games.iter().all(|g| g["record"]["file"] == g["launch"]));
    assert_eq!(events.last().unwrap().found, 3);
    assert!(events.len() >= 2);
    assert!(report["readOnly"] == true);
    let drive = root.ancestors().last().unwrap();
    assert!(files::root(drive).is_err());
    assert!(files::deep_root(drive).is_ok());
}

#[test]
fn deep_cancel_discards_even_a_completed_walk_and_limits_are_reported() {
    let f = Fixture::new();
    f.unity("Star", "Star");
    f.unity("Moon", "Moon");
    let stop = AtomicBool::new(false);
    let cache = Cache::default();
    let scan = detect::walk(
        vec![f.0.clone()],
        2,
        &cache,
        Some(&f.0),
        &Default::default(),
        &stop,
        |_| {},
    );
    assert!(scan.truncated);
    let error = deep_scan(&f.0, &Library::default(), &cache, &stop, |p| {
        if p.found > 0 {
            stop.store(true, Ordering::Relaxed);
        }
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(deep_scan(&f.0, &Library::default(), &cache, &stop, |_| panic!()).is_err());
}

#[test]
fn deep_never_launches_a_bootstrap_above_the_selection() {
    let f = Fixture::new();
    f.unreal("Star", "Star");
    f.exe("Star.exe");
    let report = deep_scan(
        &f.0.join("Star"),
        &Library::default(),
        &Cache::default(),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let game = &report["installations"][0];
    assert_eq!(game["engine"], "Unreal");
    assert_eq!(game["watch"], game["launch"]);
}

#[test]
fn portable_games_need_real_executables_assets_and_review() {
    let f = Fixture::new();
    for folder in ["Bundle/MudRunner", "Invalid", "Incomplete"] {
        for name in ["Media.zip", "MeshCache.zip", "TextureCache.zip"] {
            if folder != "Incomplete" || name != "TextureCache.zip" {
                f.put(&format!("{folder}/{name}"), b"fixture");
            }
        }
    }
    let exe = f.exe("Bundle/MudRunner/MudRunner.exe");
    f.exe("Bundle/MudRunner/Setup.exe");
    f.put("Invalid/MudRunner.exe", b"not an exe");
    f.exe("Incomplete/MudRunner.exe");
    f.exe("Demo Game/DemoGame.exe");
    f.exe("Demo Game/Options.exe");
    f.put("Demo Game/bink2w64.dll", b"dll");
    f.put("Demo Game/intro.bik", b"video");
    f.exe("Tool/Tool.exe");
    f.put("Tool/steam_api64.dll", b"dll");
    f.put("Tool/files.zip", b"generic");
    f.exe("Installer/Setup.exe");
    f.put("Installer/steam_api.dll", b"dll");
    f.put("Installer/intro.bik", b"video");
    assert!(f.results().is_empty());
    let scan = |library: &Library| {
        deep_scan(
            &f.0,
            library,
            &Cache::default(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
    };
    let report = scan(&Library::default());
    let games = report["installations"].as_array().unwrap();
    assert_eq!(games.len(), 2);
    assert_eq!(games[0]["title"], "Demo Game");
    assert_eq!(games[1]["title"], "MudRunner");
    assert!(games.iter().all(|g| g["engine"] == "Portable"
        && g["record"]["lumaPortable"] == true
        && g["status"] == "review"
        && g["alternatives"] == json!([])));
    let path = f.put(
        "games.json",
        json!([{"file":exe,"id":"existing"}]).to_string().as_bytes(),
    );
    let report = scan(&Library::read(&path).unwrap());
    assert_eq!(report["installations"][1]["status"], "existing");
}

fn portable_preview(f: &Fixture) -> Vec<Value> {
    deep_scan(
        &f.0,
        &Library::default(),
        &Cache::default(),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap()["installations"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn portable_ranks_architecture_variants_and_skips_utilities() {
    let f = Fixture::new();
    for suffix in ["x86", "x64"] {
        f.exe(&format!("Night Run/bin/{suffix}/NightRun_{suffix}.exe"));
    }
    f.exe("Night Run/CrashReporter.exe");
    f.exe("Night Run/bin/Configuration.exe");
    f.put("Night Run/bin/x64/steam_api64.dll", b"runtime");
    f.put("Night Run/Content/Paks/world.pak", b"data");
    let games = portable_preview(&f);
    assert_eq!(games.len(), 1);
    assert_eq!(games[0]["title"], "Night Run");
    assert!(games[0]["launch"]
        .as_str()
        .unwrap()
        .ends_with("NightRun_x64.exe"));
    assert_eq!(games[0]["alternatives"].as_array().unwrap().len(), 1);
    assert_eq!(games[0]["status"], "review");
    assert!(games[0]["reviewReasons"]
        .as_array()
        .unwrap()
        .contains(&json!("close executable scores")));
}

#[test]
fn portable_sibling_assets_stay_scoped_and_engine_matches_win() {
    let f = Fixture::new();
    f.exe("One/bin/One.exe");
    f.put("One/steam_api.dll", b"dll");
    f.put("Two/Data/movie.bik", b"asset");
    f.exe("Utility/Viewer.exe");
    f.put("Utility/steam_api.dll", b"dll");
    f.put("Utility/data/movie.bik", b"movie");
    f.exe("App/browser.exe");
    f.put("App/steam_api64.dll", b"dll");
    f.put("App/Content/resources.pak", b"pak");
    f.unity("Planet", "Planet");
    f.exe("Planet/bin/Planet_x64.exe");
    f.put("Planet/bin/steam_api64.dll", b"dll");
    f.put("Planet/media/intro.bik", b"movie");
    let games = portable_preview(&f);
    assert_eq!(games.len(), 1);
    assert_eq!(games[0]["engine"], "Unity");
    assert_eq!(games[0]["alternatives"], json!([]));
}

#[test]
fn portable_prefers_exact_title_and_keeps_different_installs_separate() {
    let f = Fixture::new();
    for folder in ["A", "B"] {
        f.exe(&format!("{folder}/Orbit/Orbit.exe"));
        f.exe(&format!("{folder}/Orbit/Bin64/Orbit-DX12.exe"));
        f.exe(&format!("{folder}/Orbit/Options.exe"));
        f.put(&format!("{folder}/Orbit/Bin64/bink2w64.dll"), b"dll");
        f.put(&format!("{folder}/Orbit/Data/Assets/base.rpf"), b"data");
    }
    let games = portable_preview(&f);
    assert_eq!(games.len(), 2);
    assert!(games
        .iter()
        .all(|g| g["launch"].as_str().unwrap().ends_with("Orbit.exe") && g["status"] == "review"));
}

#[test]
fn portable_indie_engines_need_distinctive_evidence_without_store_dlls() {
    let f = Fixture::new();
    f.exe("Forest/Forest.exe");
    f.put("Forest/data.win", b"FORM\0\0\0\0GEN8");
    f.exe("Fake/Fake.exe");
    f.put("Fake/data.win", b"not a game");
    f.exe("Star/Star.exe");
    f.put("Star/FNA.dll", b"fixture");
    f.put("Star/Content/world.xnb", b"data");
    f.exe("App/App.exe");
    f.put("App/resources.pak", b"pack");
    f.exe("App/Helper.exe");
    let games = portable_preview(&f);
    assert_eq!(games.len(), 2);
    assert_eq!(games[0]["title"], "Forest");
    assert_eq!(games[1]["title"], "Star");
    assert!(games.iter().all(|g| g["status"] == "review"));
}

#[test]
fn waves_scans_launcher_but_keeps_game_identity_and_respects_scope() {
    let f = Fixture::new();
    let launcher = f.exe("KuroGames Launcher/launcher.exe");
    let bootstrap = f.exe("KuroGames Launcher/Wuthering Waves Game/Wuthering Waves.exe");
    let watch = f.unreal("KuroGames Launcher/Wuthering Waves Game/Client", "Client");
    let preview = |root: &Path| {
        deep_scan(
            root,
            &Library::default(),
            &Cache::default(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()["installations"][0]
            .clone()
    };
    let game = preview(&f.0);
    let same = |v: &Value, path: &Path| assert_eq!(key(Path::new(v.as_str().unwrap())), key(path));
    same(&game["launch"], &launcher);
    same(&game["record"]["file"], &bootstrap);
    same(&game["record"]["watch"], &watch);
    same(&game["record"]["launcher"], &launcher);
    let scoped = preview(bootstrap.parent().unwrap());
    assert!(scoped["record"]["launcher"].is_null());
    fs::remove_file(bootstrap).unwrap();
    let missing = preview(&f.0);
    same(&missing["record"]["file"], &watch);
    assert_eq!(missing["status"], "review");
}

#[test]
fn scan_many_respects_nested_exclusions_without_hiding_siblings() {
    let f = Fixture::new();
    f.unity("A/Hidden", "Star");
    f.unity("A/Hidden2", "Moon");
    f.unity("B/Mars", "Mars");
    let report = deep_scan_many(
        &[f.0.join("B"), f.0.join("A"), f.0.join("A/Hidden2")],
        &[f.0.join("a/HIDDEN")],
        &Library::default(),
        &Cache::default(),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let games = report["installations"].as_array().unwrap();
    assert_eq!(games.len(), 2, "{report}");
    assert!(!report.to_string().contains("Star.exe"));
}

#[test]
fn cancelled_preview_skips_manifest_and_availability_work() {
    let f = Fixture::new();
    f.unity("Steam/steamapps/common/Demo", "Demo");
    f.put(
        "Steam/steamapps/appmanifest_42.acf",
        br#""AppState" { "appid" "42" "installdir" "Demo" "name" "Demo" "StateFlags" "4" }"#,
    );
    let locations = Locations {
        steam: f.0.join("Steam"),
        epic: PathBuf::new(),
        roots: vec![],
    };
    let stop = AtomicBool::new(true);
    assert!(stores::scan_cached(&locations, &Cache::default(), &stop).is_empty());
    let path = f.put("games.json", br#"[{"id":"test","file":"missing.exe"}]"#);
    assert_eq!(
        Library::read_until(&path, &stop).err().unwrap().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert!(Library::read(&path).unwrap().availability(&stop).is_empty());
    stop.store(false, Ordering::Relaxed);
    assert_eq!(
        stores::scan_cached(&locations, &Cache::default(), &stop).len(),
        1
    );
}

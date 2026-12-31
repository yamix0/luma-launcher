use super::*;
use std::time::Instant;

fn fixture() -> Locations {
    let base =
        std::env::temp_dir().join(format!("luma-scan-{}", crate::profile::new_id().unwrap()));
    fs::create_dir(&base).unwrap();
    let steam = base.join("Steam");
    let epic = base.join("Manifests");
    fs::create_dir_all(steam.join("steamapps/common")).unwrap();
    fs::create_dir(&epic).unwrap();
    Locations {
        steam,
        epic,
        roots: vec![],
    }
}

fn steam(root: &Path, id: u32) {
    let dir = root.join("steamapps");
    fs::create_dir_all(dir.join("common").join(format!("Game {id}"))).unwrap();
    fs::write(dir.join(format!("appmanifest_{id}.acf")),format!(r#""AppState" {{ "appid" "{id}" "name" "Game {id}" "StateFlags" "4" "installdir" "Game {id}" }}"#)).unwrap();
}

fn epic(root: &Path, id: u32) {
    let game = root.with_file_name(format!("Epic {id}"));
    fs::create_dir(&game).unwrap();
    fs::write(game.join("play.exe"), b"").unwrap();
    let manifest = json!({"DisplayName":format!("Epic {id}"),"InstallLocation":game,"LaunchExecutable":"play.exe","AppName":format!("app{id}"),"bIsApplication":true});
    fs::write(root.join(format!("{id}.item")), manifest.to_string()).unwrap();
}

#[test]
fn scans_libraries_and_rejects_invalid_manifests() {
    let locations = fixture();
    let second = locations.steam.with_file_name("New Library");
    steam(&second, 42);
    steam(&locations.steam, 228980);
    let path = second.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        locations.steam.join("steamapps/libraryfolders.vdf"),
        format!(r#""libraryfolders" {{ "1" {{ "path" "{path}" }} }}"#),
    )
    .unwrap();
    epic(&locations.epic, 13);
    let valid: Value =
        serde_json::from_slice(&fs::read(locations.epic.join("13.item")).unwrap()).unwrap();
    for (i, field, value) in [
        (1, "bIsIncompleteInstall", json!(true)),
        (2, "bIsApplication", json!(false)),
        (3, "LaunchExecutable", json!("..\\Epic 13\\play.exe")),
    ] {
        let mut item = valid.clone();
        item[field] = value;
        fs::write(locations.epic.join(format!("{i}.item")), item.to_string()).unwrap();
    }
    let games = scan(&locations);
    assert_eq!(games.len(), 2);
    assert_eq!(games[0]["steam"], "42");
    assert_eq!(games[1]["epic"], "app13");
    let root = locations.steam.parent().unwrap();
    let library = root.join("games.json");
    let original = json!([
        {"id":"custom","steam":"42","title":"Custom title","file":"C:\\Old","cover":"file:///C:/my.png","favorite":true,"hidden":true,"playMs":56000,"extra":true},
        {"id":"hidden","file":"C:\\other.exe","hidden":true}
    ]);
    fs::write(&library, original.to_string()).unwrap();
    let settings = json!({"auto":false,"liveDiscovery":true,"ignored":[games[1]["file"]]});
    fs::write(root.join("settings.json"), settings.to_string()).unwrap();
    let profile = Profile::open(library.clone());
    assert!(!profile.auto && profile.live);
    let changes = profile.import(games.clone()).unwrap();
    assert_eq!(changes.moved.len(), 1);
    assert!(changes.added.is_empty());
    let mut expected = original;
    expected[0]["file"] = games[0]["file"].clone();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&library).unwrap()).unwrap(),
        expected
    );
    assert_eq!(
        fs::read_to_string(root.join("settings.json")).unwrap(),
        settings.to_string()
    );
    let bytes = fs::read(&library).unwrap();
    let again = profile.import(scan(&locations)).unwrap();
    assert!(again.added.is_empty() && again.moved.is_empty());
    assert_eq!(fs::read(&library).unwrap(), bytes);
}

#[test]
fn preserves_existing_path_for_duplicates() {
    let original = json!({"steam":"11","file":"C:\\Games\\A","title":"My title","id":"original"});
    let mut entries = vec![
        original.clone(),
        json!({"id":"manual","file":"D:\\Games\\B\\game.exe"}),
    ];
    let changes = merge(
        &mut entries,
        vec![
            json!({"steam":"11","file":"D:\\Games\\A","title":"A"}),
            original.clone(),
            json!({"steam":"12","file":"D:\\Games\\B","title":"B"}),
        ],
        &HashSet::new(),
    )
    .unwrap();
    assert!(changes.added.is_empty() && changes.moved.is_empty());
    assert_eq!(entries[0], original);
}

#[test]
fn watches_new_installations_without_polling() {
    let locations = fixture();
    let (tx, rx) = mpsc::channel();
    let scanner = Scanner::new(locations.clone(), true, true, move |changed| {
        let _ = tx.send(changed);
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    epic(&locations.epic, 8);
    assert!(rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap());
    assert_eq!(scan(&locations).len(), 1);
    drop(scanner);
}

#[test]
#[ignore = "creates a large temporary library"]
fn large_library() {
    let locations = fixture();
    for id in 1..=2500 {
        steam(&locations.steam, id);
        epic(&locations.epic, id);
    }
    let path = locations.steam.with_file_name("games.json");
    let profile = Profile::open(path.clone());
    for i in 0..4 {
        let start = Instant::now();
        let found = scan(&locations);
        let read = start.elapsed();
        assert_eq!(found.len(), 5000);
        let result = profile.import(found).unwrap();
        let total = start.elapsed();
        assert_eq!(result.added.len(), if i == 0 { 5000 } else { 0 });
        assert!(result.moved.is_empty());
        println!(
            "run {i}: read {:.1} ms, merge + persist {:.1} ms, total {:.1} ms",
            read.as_secs_f64() * 1000.,
            (total - read).as_secs_f64() * 1000.,
            total.as_secs_f64() * 1000.
        );
    }
    assert_eq!(crate::library::load(&path).unwrap().len(), 5000);
    println!("Fixture: {}", path.display());
}

#[test]
fn confirmed_import_is_atomic_and_rechecks_changed_paths() {
    let locations = fixture();
    let root = locations.steam.parent().unwrap();
    let path = root.join("games.json");
    let original = json!({"title":"Mine","id":"existing","file":root.join("Mine.exe"),"favorite":true,"hidden":true,"playMs":999,"unknown":{"keep":true}});
    let before = json!([original]).to_string();
    fs::write(&path, &before).unwrap();
    let profile = Profile::open(path.clone());
    let exe = root.join("New.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let new = json!({"title":"New","file":exe,"direct":true});
    assert!(profile.confirm(vec![], false).is_err());
    assert!(profile
        .confirm(vec![new.clone(), new.clone()], false)
        .is_err());
    assert!(profile
        .confirm(
            vec![
                new.clone(),
                json!({"title":"Gone","file":root.join("Gone.exe")})
            ],
            false
        )
        .is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    let added = profile.confirm(vec![new.clone()], false).unwrap();
    assert_eq!(added.added.len(), 1);
    let records: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(records[0], original);
    assert_eq!(records[1]["direct"], true);
    assert!(profile.confirm(vec![new], false).is_err());
}

#[test]
fn live_install_in_existing_nested_folder_only_proposes_until_confirmed() {
    let mut locations = fixture();
    let root = locations.steam.with_file_name("Games");
    let inner = root.join("old").join("deep");
    fs::create_dir_all(&inner).unwrap();
    let game = inner.join("Bayonetta");
    let file = game.join("Bayonetta.exe");
    let library = root.with_file_name("games.json");
    fs::write(&library, b"[]").unwrap();
    let profile = Profile::open(library.clone());
    locations.roots.push(root);
    let (tx, rx) = mpsc::channel();
    let mut scanner = Scanner::new(locations, true, true, move |event| {
        let _ = tx.send(event);
    });
    scanner.start(profile.clone(), false);
    let wait = |expected: bool| {
        let start = Instant::now();
        while start.elapsed().as_secs() < 15 {
            if rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap() == expected {
                return;
            }
        }
        panic!("timeout waiting for scan notification")
    };
    wait(false);
    let Outcome::Preview(rows, _, _) = scanner.result().unwrap().unwrap() else {
        panic!()
    };
    let matches = |r: &crate::review::Row| {
        r.record["file"].as_str().is_some_and(|s| {
            Path::new(s).canonicalize().ok() == file.canonicalize().ok() && file.exists()
        })
    };
    assert!(!rows.iter().any(matches));
    fs::create_dir_all(game.join("data")).unwrap();
    fs::copy(std::env::current_exe().unwrap(), &file).unwrap();
    fs::write(game.join("data/data01.cpk"), b"fixture").unwrap();
    wait(true);
    scanner.start(profile.clone(), false);
    wait(false);
    let Outcome::Preview(rows, _, _) = scanner.result().unwrap().unwrap() else {
        panic!()
    };
    let selected = rows.iter().find(|row| matches(row)).unwrap();
    assert_eq!(fs::read(&library).unwrap(), b"[]");
    assert!(library.with_file_name("cache/discovery.db").is_file());
    scanner.commit(profile, vec![selected.record.clone()], false);
    wait(false);
    let Outcome::Saved(changes) = scanner.result().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(changes.added.len(), 1);
    assert_eq!(crate::library::load(&library).unwrap().len(), 1);
}

#[test]
fn deep_scan_cancel_and_preview_leave_profile_untouched_until_commit() {
    let locations = fixture();
    let root = locations.steam.with_file_name("Chosen");
    fs::create_dir_all(&root).unwrap();
    let library = root.with_file_name("games.json");
    fs::write(&library, b"[]").unwrap();
    fs::copy(std::env::current_exe().unwrap(), root.join("Novel.exe")).unwrap();
    fs::write(root.join("Novel.pck"), b"GDPC").unwrap();
    let profile = Profile::open(library.clone());
    let (tx, rx) = mpsc::channel();
    let mut scanner = Scanner::new(locations, false, true, move |_| {
        let _ = tx.send(());
    });
    let wait = |s: &mut Scanner| loop {
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        if let Some(result) = s.result() {
            break result;
        }
    };
    scanner.deep_scan(profile.clone(), root.clone());
    scanner.cancel_deep();
    assert!(matches!(wait(&mut scanner),Err(e) if e.kind()==io::ErrorKind::Interrupted));
    assert_eq!(fs::read(&library).unwrap(), b"[]");
    scanner.deep_scan(profile.clone(), root);
    let Outcome::Preview(rows, _, _) = wait(&mut scanner).unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(fs::read(&library).unwrap(), b"[]");
    scanner.commit(profile, vec![rows[0].record.clone()], false);
    assert!(matches!(wait(&mut scanner), Ok(Outcome::Saved(_))));
    assert_eq!(crate::library::load(&library).unwrap().len(), 1);
}

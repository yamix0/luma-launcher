use super::*;
use serde_json::json;

fn fixture() -> Value {
    json!({
        "tag_name": "v1.2.3",
        "draft": false,
        "prerelease": false,
        "assets": [{
            "name": "Luma-Setup-1.2.3-x64.exe",
            "state": "uploaded",
            "size": 3,
            "digest": format!("sha256:{:x}", Sha256::digest(b"abc")),
            "browser_download_url": "https://example.invalid/ignored"
        }]
    })
}

fn temp_path() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "luma-updater-{}-{:?}",
        std::process::id(),
        thread::current().id()
    ));
    fs::create_dir(&dir).unwrap();
    dir.join("Luma-Setup.exe")
}

#[test]
fn stable_build_replaces_same_version_candidate_only() {
    assert!(newer_stable([1, 0, 0], "1.0.0-rc.1"));
    assert!(!newer_stable([1, 0, 0], "1.0.0"));
    assert!(!newer_stable([0, 1, 8], "1.0.0-rc.1"));
    assert!(newer_stable([1, 0, 1], "1.0.0-rc.1"));
    assert!(version("1.0.0-rc.1").is_none());
}

#[test]
fn accepts_only_new_stable_releases() {
    let mut json = fixture();
    assert_eq!(latest(&json).unwrap().unwrap().version, "1.2.3");
    for tag in [
        "v0.1.6",
        "v0.1.7",
        concat!("v", env!("CARGO_PKG_VERSION")),
        "v1.2.3-beta",
        "v1.2.3/../x",
        "v1.2",
        "v1.2.03",
    ] {
        json["tag_name"] = json!(tag);
        assert!(latest(&json).unwrap().is_none());
    }
    for flag in ["draft", "prerelease"] {
        let mut json = fixture();
        json[flag] = json!(true);
        assert!(latest(&json).unwrap().is_none());
    }
    assert!(version("0.1.10") > version("0.1.9"));
}

#[test]
fn rejects_missing_or_inconsistent_assets() {
    for (key, value) in [
        ("digest", json!("sha256:123")),
        ("digest", Value::Null),
        ("size", json!(MAX_SIZE + 1)),
        ("size", json!(0)),
        ("name", json!("Luma-Setup-1.2.3-arm64.exe")),
        ("state", json!("open")),
    ] {
        let mut json = fixture();
        json["assets"][0][key] = value;
        assert!(latest(&json).is_err());
    }
}

#[test]
fn interrupted_or_invalid_downloads_preserve_previous_cache() {
    let path = temp_path();
    let release = latest(&fixture()).unwrap().unwrap();
    let cancel = AtomicBool::new(false);
    fs::write(&path, b"previous").unwrap();
    for bytes in [b"ab".as_slice(), b"xyz", b"abcd", b"abc"] {
        cancel.store(bytes == b"abc", Ordering::Relaxed);
        assert!(release
            .stage(&path, &cancel, |file| file.write_all(bytes).map_err(|_| ()))
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        assert!(!path.with_extension("exe.part").exists());
    }
    cancel.store(false, Ordering::Relaxed);
    assert!(release
        .stage(&path, &cancel, |file| {
            file.write_all(b"ab").unwrap();
            Err(())
        })
        .is_err());
    assert!(!path.with_extension("exe.part").exists());
    release
        .stage(&path, &cancel, |file| {
            file.write_all(b"abc").map_err(|_| ())
        })
        .unwrap();
    let lock = release.verify(&path).unwrap();
    assert!(fs::write(&path, b"xyz").is_err());
    drop(lock);
    fs::write(&path, b"xyz").unwrap();
    assert!(release.verify(&path).is_none());
    fs::remove_file(&path).unwrap();
    fs::remove_dir(path.parent().unwrap()).unwrap();
}

#[test]
fn checking_does_not_cancel_or_download() {
    let (send, receive) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut updater = Updater {
        path: PathBuf::new(),
        state: State::Downloading(cancel.clone(), 15),
        send,
        receive,
        wake: |_| {},
        handle: 0,
    };
    updater.refresh();
    assert!(updater.offer().is_none());
    assert!(!cancel.load(Ordering::Relaxed));
    updater.activate(&updater.label());
    assert!(cancel.load(Ordering::Relaxed));
    updater.state = State::Available(latest(&fixture()).unwrap().unwrap());
    assert_eq!(updater.offer(), Some(("1.2.3", 3)));
    assert_eq!(
        updater.release_notes().unwrap(),
        format!("https://github.com/{REPO}/releases/tag/v1.2.3")
    );
    updater.check();
    assert!(matches!(updater.state, State::Available(_)));
}
#[test]
fn rechecks_before_install_and_blocks_busy_sessions() {
    let path = temp_path();
    let release = latest(&fixture()).unwrap().unwrap();
    let (send, receive) = mpsc::channel();
    let mut updater = Updater {
        path: path.clone(),
        state: State::Ready(release.clone()),
        send,
        receive,
        wake: |_| {},
        handle: 0,
    };
    fs::write(&path, b"xyz").unwrap();
    updater.check();
    updater.activate("Check for updates");
    updater.activate("Download 1.2.3");
    assert!(matches!(updater.state, State::Ready(_)));
    updater.activate(&updater.label());
    assert!(updater.installing());
    let state = updater
        .receive
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert!(matches!(state, State::Failed));
    fs::write(&path, b"abc").unwrap();
    updater
        .send
        .send(State::Verified(release.verify(&path).unwrap()))
        .unwrap();
    assert!(!updater.finish(true));
    assert!(matches!(updater.state, State::Failed));
    fs::remove_file(&path).unwrap();
    fs::remove_dir(path.parent().unwrap()).unwrap();
}

#[test]
#[ignore = "requires GitHub access"]
fn github_release_lookup() {
    let result = check().expect("GitHub release lookup");
    println!("Latest eligible update: {:?}", result.map(|r| r.version));
}

#[test]
fn failed_refresh_preserves_only_verified_installer() {
    let path = temp_path();
    let r = latest(&fixture()).unwrap().unwrap();
    fs::write(&path, b"abc").unwrap();
    assert!(matches!(
        Updater::checked(Err(()), Some(r.clone()), &path),
        State::Ready(_)
    ));
    assert!(matches!(
        Updater::checked(Ok(None), Some(r.clone()), &path),
        State::Current
    ));
    fs::write(&path, b"xyz").unwrap();
    assert!(matches!(
        Updater::checked(Err(()), Some(r), &path),
        State::Failed
    ));
    fs::remove_file(&path).unwrap();
    fs::remove_dir(path.parent().unwrap()).unwrap();
}

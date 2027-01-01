use super::*;

#[test]
fn transient_locks_retry_but_corruption_stops_immediately() {
    let mut attempts = 0;
    retry_file_access(|| {
        attempts += 1;
        if attempts == 1 {
            Err(io::Error::from_raw_os_error(5))
        } else {
            Ok(())
        }
    })
    .unwrap();
    assert_eq!(attempts, 2);
    let result = retry_file_access(|| {
        attempts += 1;
        Err(io::Error::other("checksum"))
    });
    assert!(result.is_err());
    assert_eq!(attempts, 3);
}

#[test]
#[ignore = "Starts two verified Windows builds in a private profile"]
fn real_explorer_update_and_rollback() {
    use std::process::Command;
    use std::time::{Duration, Instant};
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("Modules/Luce Explorer");
    let exe = dir.join("Luce Explorer.exe");
    let profile = dir.join("Luce Profile");
    fs::create_dir_all(&profile).unwrap();
    let prefs = profile.join("settings.toml");
    fs::write(
        &prefs,
        "run_in_background = true\nhide_tray_icon = false\ncatch_explorer_windows = false\n",
    )
    .unwrap();
    let source = std::env::var_os("LUCE_TEST_OLD_EXPLORER").unwrap();
    fs::copy(source, &exe).unwrap();
    let old = digest(&exe).unwrap();
    assert_eq!(
        hex(old),
        "6376f91f2dae75c084fcfbe3f062c2aa4b188b17f5837d5e1b69324f32c2083a"
    );
    // A local rebuild has a different digest. Require a known input before
    // launching either executable in this opt-in integration test.
    let expected = std::env::var("LUCE_TEST_NEW_SHA256").unwrap_or_else(|_| LEGACY.to_owned());
    assert_eq!(hex(HASH), expected.to_ascii_lowercase());
    assert_ne!(old, HASH, "The update test needs two different builds");
    save(
        &dir,
        Receipt {
            bundle: old,
            previous: None,
            pinned: false,
        },
    )
    .unwrap();
    let command = |arg: &str| {
        let mut cmd = Command::new(&exe);
        cmd.current_dir(&dir).arg(arg).env(
            "RUSTYFILES_INSTANCE",
            format!("luce-check-{}", std::process::id()),
        );
        cmd
    };
    let wait = |condition: &mut dyn FnMut() -> bool| {
        let start = Instant::now();
        while !condition() {
            if start.elapsed() > Duration::from_secs(35) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        true
    };
    for (i, hash) in [old, HASH, old].into_iter().enumerate() {
        verify(&exe, hash).unwrap();
        let mut child = command("--background").spawn().unwrap();
        std::thread::sleep(Duration::from_secs(4));
        let alive = child.try_wait().unwrap().is_none();
        let deferred = if i == 0 {
            update_installed_explorer(root.path());
            wait(&mut || update_pending(&exe)) && verify(&exe, old).is_ok()
        } else {
            true
        };
        if alive {
            let mut quit = command("--quit-for-update").spawn().unwrap();
            if !wait(&mut || quit.try_wait().unwrap().is_some()) {
                let _ = quit.kill();
            }
            if !wait(&mut || child.try_wait().unwrap().is_some()) {
                let _ = child.kill();
                panic!("Test process failed to exit normally");
            }
        }
        assert!(alive && child.wait().unwrap().success());
        println!("{} started in background and exited normally", hex(hash));
        assert!(deferred);
        let saved = fs::read(&prefs).unwrap();
        assert!(!saved.is_empty());
        match i {
            0 => {
                assert!(wait(&mut || !update_pending(&exe)));
                verify(&exe, HASH).unwrap();
                verify(&backup(&dir, old), old).unwrap();
            }
            1 => Recovery::Rollback.apply(&exe).unwrap(),
            _ => {
                assert_eq!(BUNDLE.ensure(&exe, false).unwrap(), Outcome::Pinned);
                verify(&exe, old).unwrap();
            }
        }
        assert_eq!(saved, fs::read(&prefs).unwrap());
    }
}

#[test]
fn pending_update_is_visible_to_another_process_only_for_this_copy() {
    const KEY: &str = "LUCE_TEST_PENDING_EXE";
    if let Some(path) = std::env::var_os(KEY) {
        assert!(update_pending(Path::new(&path)));
        assert!(!update_pending(&Path::new(&path).with_extension("other")));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("Встроенный Explorer.exe");
    let owner = ExitSignal::create(&pending_name(&exe)).unwrap();
    assert!(std::process::Command::new(std::env::current_exe().unwrap())
        .env(KEY, &exe)
        .arg("pending_update_is_visible_to_another_process_only_for_this_copy")
        .status()
        .unwrap()
        .success());
    drop(owner);
    assert!(!update_pending(&exe));
}

fn compressed(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn package<'a>(data: &[u8], gzip: &'a [u8]) -> Package<'a> {
    Package {
        hash: ring::digest::digest(&SHA256, data)
            .as_ref()
            .try_into()
            .unwrap(),
        gzip,
    }
}

#[test]
fn update_rollback_hold_retry_and_next_release() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("Modules/Luce Explorer");
    let exe = dir.join("Luce Explorer.exe");
    let (v1, v2, v3) = (compressed(b"one"), compressed(b"two"), compressed(b"three"));
    let a = package(b"one", &v1);
    let b = package(b"two", &v2);
    let c = package(b"three", &v3);
    a.ensure(&exe, false).unwrap();
    let profile = dir.join("Luce Profile");
    fs::create_dir(&profile).unwrap();
    let prefs = profile.join("settings.toml");
    fs::write(&prefs, "theme = 'dark'").unwrap();
    let busy = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&exe)
        .unwrap();
    assert_eq!(b.ensure(&exe, false).unwrap(), Outcome::Deferred);
    verify(&exe, a.hash).unwrap();
    drop(busy);
    assert_eq!(b.ensure(&exe, false).unwrap(), Outcome::Updated);
    verify(&exe, b.hash).unwrap();
    verify(&backup(&dir, a.hash), a.hash).unwrap();
    rollback(&exe, b.hash).unwrap();
    assert_eq!(b.ensure(&exe, false).unwrap(), Outcome::Pinned);
    verify(&exe, a.hash).unwrap();
    assert_eq!(b.ensure(&exe, true).unwrap(), Outcome::Updated);
    assert_eq!(c.ensure(&exe, false).unwrap(), Outcome::Updated);
    assert!(!backup(&dir, a.hash).exists());
    rollback(&exe, c.hash).unwrap();
    verify(&exe, b.hash).unwrap();
    assert_eq!(fs::read_to_string(prefs).unwrap(), "theme = 'dark'");
}

#[test]
fn corrupted_updates_and_backups_never_replace_the_executable() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("Modules/Luce Explorer");
    let exe = dir.join("Luce Explorer.exe");
    let (v1, v2) = (compressed(b"one"), compressed(b"two"));
    let a = package(b"one", &v1);
    let b = package(b"two", &v2);
    a.ensure(&exe, false).unwrap();
    assert!(package(b"two", &v1).ensure(&exe, false).is_err());
    verify(&exe, a.hash).unwrap();
    let guard = lock(&dir).unwrap();
    assert!(b.ensure(&exe, false).is_err());
    drop(guard);
    b.ensure(&exe, false).unwrap();
    fs::write(backup(&dir, a.hash), b"bad backup").unwrap();
    assert!(rollback(&exe, b.hash).is_err());
    verify(&exe, b.hash).unwrap();
}

#[test]
fn embedded_payload_can_be_rolled_back_and_reinstalled() {
    let root = tempfile::tempdir().unwrap();
    let exe = root.path().join("Modules/Luce Explorer/Luce Explorer.exe");
    let gzip = compressed(b"old build");
    let old = package(b"old build", &gzip);
    old.ensure(&exe, false).unwrap();
    install(&exe).unwrap();
    assert_eq!(recovery(&exe), Some(Recovery::Rollback));
    Recovery::Rollback.apply(&exe).unwrap();
    install(&exe).unwrap();
    verify(&exe, old.hash).unwrap();
    assert_eq!(recovery(&exe), Some(Recovery::Retry));
    Recovery::Retry.apply(&exe).unwrap();
    verify(&exe, HASH).unwrap();
}

#[test]
fn unpack_and_reopen_preserves_profile_and_refuses_unknown_exe() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("Modules/Luce Explorer");
    let path = dir.join("Luce Explorer.exe");
    install(&path).unwrap();
    verify(&path, HASH).unwrap();
    assert_eq!(fs::read(dir.join("LICENSE")).unwrap(), LICENSE);
    assert_eq!(
        fs::read(dir.join("THIRD-PARTY-NOTICES.md")).unwrap(),
        NOTICES
    );
    let profile = dir.join("Luce Profile");
    fs::create_dir(&profile).unwrap();
    let settings = profile.join("settings.toml");
    fs::write(&settings, b"test").unwrap();
    install(&path).unwrap();
    assert_eq!(fs::read(settings).unwrap(), b"test");
    fs::write(&path, b"other").unwrap();
    assert!(install(&path).is_err());
    assert_eq!(fs::read(path).unwrap(), b"other");
}

#[test]
fn restart_is_scoped_to_the_module_and_requires_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("Luce Explorer.exe");
    fs::write(&exe, b"placeholder").unwrap();
    let profile = dir.path().join("Luce Profile/Core Restart");
    fs::create_dir_all(&profile).unwrap();
    assert!(!saved_session(&exe));
    fs::write(profile.join("123.tmp"), b"").unwrap();
    fs::write(profile.join("other.json"), b"").unwrap();
    assert!(!saved_session(&exe));
    fs::write(profile.join("123.json"), b"{}").unwrap();
    assert!(saved_session(&exe));
    let event = request_restart(&exe).unwrap();
    assert!(event.wait(0).unwrap());
    assert!(!update_pending(&exe));
    assert!(reopen(&exe, [0; 32]).is_err());
}

#[test]
#[ignore = "Runs a verified handoff-capable Explorer in a temporary profile"]
fn real_window_handoff() {
    use std::time::{Duration, Instant};
    let instance = std::env::var("RUSTYFILES_INSTANCE").unwrap();
    assert!(instance.starts_with("luce-test-"));
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("Modules/Luce Explorer");
    let profile = dir.join("Luce Profile");
    let snapshots = profile.join("Core Restart");
    fs::create_dir_all(&snapshots).unwrap();
    let exe = dir.join("Luce Explorer.exe");
    fs::copy(std::env::var_os("LUCE_TEST_EXPLORER").unwrap(), &exe).unwrap();
    let hash = digest(&exe).unwrap();
    assert_eq!(hex(hash), std::env::var("LUCE_TEST_SHA256").unwrap());
    let prefs = profile.join("settings.toml");
    fs::write(&prefs,"run_in_background = true\nhide_tray_icon = true\ncatch_explorer_windows = false\nshow_hidden = true\n").unwrap();
    let a = root.path().join("a");
    let b = root.path().join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    for windowed in [false, true] {
        if windowed {
            let data = serde_json::json!({"windows":[
                {"session":{"tabs":[a,b],"active":1}},
                {"session":{"tabs":[b],"active":0}}
            ]});
            fs::write(snapshots.join("10.json"), data.to_string()).unwrap();
        }
        for _ in 0..2 {
            let mut child = reopen(&exe, hash).unwrap();
            let now = Instant::now();
            while (saved_session(&exe) || now.elapsed() < Duration::from_secs(5))
                && now.elapsed() < Duration::from_secs(20)
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            let restored = !saved_session(&exe);
            let signal = request_restart(&exe).unwrap();
            let now = Instant::now();
            while child.try_wait().unwrap().is_none() && now.elapsed() < Duration::from_secs(25) {
                std::thread::sleep(Duration::from_millis(100));
            }
            drop(signal);
            if child.try_wait().unwrap().is_none() {
                let _ = std::process::Command::new(&exe)
                    .arg("--quit-for-update")
                    .status();
                panic!("Test process did not honor the update request");
            }
            assert!(child.wait().unwrap().success());
            assert!(restored);
            let snapshot = snapshots.join(format!("{}.json", child.id()));
            let data: serde_json::Value =
                serde_json::from_slice(&fs::read(&snapshot).unwrap()).unwrap();
            let windows = data["windows"].as_array().unwrap();
            assert_eq!(windows.len(), if windowed { 2 } else { 0 });
            if windowed {
                assert!(
                    windows
                        .iter()
                        .any(|w| w["session"]["tabs"] == serde_json::json!([a, b])
                            && w["session"]["active"] == 1),
                    "{data}"
                );
                assert!(windows
                    .iter()
                    .any(|w| w["session"]["tabs"] == serde_json::json!([b])));
            }
            assert!(fs::read_to_string(&prefs)
                .unwrap()
                .contains("show_hidden = true"));
        }
    }
}

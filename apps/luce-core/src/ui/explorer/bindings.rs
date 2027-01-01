//! Match Luce Explorer's luce_folders.rs. No settings file is authoritative here.
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_registry::{Key, CURRENT_USER};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{CommitTransaction, CreateTransaction},
    System::Registry::*,
    UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
};

const KEYS: [&str; 3] = [
    r"Software\Classes\Folder\shell\open\command",
    r"Software\Classes\Folder\shell\explore\command",
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Off,
    On,
    Partial,
    Conflict,
}

fn commands(path: &Path) -> io::Result<[String; 3]> {
    let exe = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let folder = format!(r#""{exe}" "%1""#);
    Ok([folder.clone(), folder, format!(r#""{exe}""#)])
}

fn matches(key: &Key, cmd: &str) -> bool {
    key.get_string("").is_ok_and(|v| v == cmd)
        && key
            .get_string("DelegateExecute")
            .is_ok_and(|v| v.is_empty())
        && key.values().is_ok_and(|v| v.count() == 2)
        && key.keys().is_ok_and(|mut k| k.next().is_none())
}

fn inspect(
    path: &Path,
    mut check: impl FnMut(&str, &str) -> io::Result<Option<bool>>,
) -> io::Result<State> {
    let mut owned = 0;
    for (name, cmd) in KEYS.into_iter().zip(commands(path)?) {
        match check(name, &cmd)? {
            Some(true) => owned += 1,
            Some(false) => return Ok(State::Conflict),
            None => {}
        }
    }
    Ok(match owned {
        0 => State::Off,
        3 => State::On,
        _ => State::Partial,
    })
}

pub(super) fn read(path: &Path) -> io::Result<State> {
    inspect(path, |name, cmd| match CURRENT_USER.open(name) {
        Ok(key) => Ok(Some(matches(&key, cmd))),
        Err(e) if e.code().0 as u32 == 0x80070002 => Ok(None),
        Err(e) => Err(io::Error::other(e.to_string())),
    })
}

fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

// A single registry transaction prevents partial updates if a handler changes
// between the UI refresh and the click. Closing it without a commit rolls back.
pub(super) fn set(path: &Path, on: bool) -> io::Result<()> {
    change(
        KEYS,
        path,
        if on { Change::Enable } else { Change::Disable },
    )?;
    notify();
    Ok(())
}

fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
}

#[cfg(feature = "portable")]
pub(super) fn transfer(from: &Path, to: &Path) -> io::Result<()> {
    change(KEYS, from, Change::Transfer(to.to_owned()))?;
    notify();
    Ok(())
}

enum Change {
    Enable,
    Disable,
    #[cfg(feature = "portable")]
    Transfer(std::path::PathBuf),
}

fn change(keys: [&str; 3], path: &Path, action: Change) -> io::Result<()> {
    let on = matches!(action, Change::Enable);
    let new = match &action {
        Change::Enable => Some(path),
        Change::Disable => None,
        #[cfg(feature = "portable")]
        Change::Transfer(to) => Some(to.as_path()),
    };
    if new.is_some_and(|p| !p.is_absolute() || !p.is_file()) {
        return Err(io::ErrorKind::NotFound.into());
    }
    let replacement = new.map(commands).transpose()?;
    let raw = unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, null()) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateTransaction returned a new handle owned by this call.
    let tx = unsafe { OwnedHandle::from_raw_handle(raw) };
    for (i, (name, cmd)) in keys.into_iter().zip(commands(path)?).enumerate() {
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        let mut handle = null_mut();
        let mut disposition = 0;
        // SAFETY: the key name is NUL-terminated, and output pointers and tx
        // stay valid through the calls. Never open a foreign key for writes.
        let result = unsafe {
            if on {
                RegCreateKeyTransactedW(
                    HKEY_CURRENT_USER,
                    wide.as_ptr(),
                    0,
                    null(),
                    0,
                    KEY_READ | KEY_SET_VALUE,
                    null(),
                    &mut handle,
                    &mut disposition,
                    tx.as_raw_handle(),
                    null(),
                )
            } else {
                RegOpenKeyTransactedW(
                    HKEY_CURRENT_USER,
                    wide.as_ptr(),
                    0,
                    if new.is_some() {
                        KEY_READ | KEY_SET_VALUE
                    } else {
                        KEY_READ
                    },
                    &mut handle,
                    tx.as_raw_handle(),
                    null(),
                )
            }
        };
        if new.is_none() && result == ERROR_FILE_NOT_FOUND {
            continue;
        }
        check(result)?;
        // SAFETY: on success both functions return an owned HKEY.
        let key = unsafe { Key::from_raw(handle) };
        if on {
            if disposition != REG_CREATED_NEW_KEY {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            key.set_string("", &cmd)
                .and_then(|_| key.set_string("DelegateExecute", ""))
                .map_err(|e| io::Error::other(e.to_string()))?;
        } else {
            if !matches(&key, &cmd) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            if let Some(ref next) = replacement {
                key.set_string("", &next[i])
                    .map_err(|e| io::Error::other(e.to_string()))?;
                continue;
            }
            drop(key);
            check(unsafe {
                RegDeleteKeyTransactedW(
                    HKEY_CURRENT_USER,
                    wide.as_ptr(),
                    0,
                    0,
                    tx.as_raw_handle(),
                    null(),
                )
            })?;
        }
    }
    if unsafe { CommitTransaction(tx.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, feature = "portable"))]
#[allow(dead_code)]
#[path = "../../../../luce-explorer/crates/rf-app/src/luce_folders.rs"]
mod explorer_handlers;

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "portable")]
    #[test]
    fn same_handlers_in_both_apps() {
        let path = Path::new(r"C:\Мои программы\Luce Explorer.exe");
        let (names, cmds) = explorer_handlers::contract(path.to_str().unwrap());
        assert_eq!(names, KEYS);
        assert_eq!(cmds, commands(path).unwrap());
    }
    #[cfg(feature = "portable")]
    #[test]
    #[ignore = "Uses three temporary, non-shell HKCU test keys on Windows"]
    fn isolated_registry_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Отдельный Explorer.exe");
        let target = dir.path().join("Встроенный Explorer.exe");
        std::fs::write(&source, b"old").unwrap();
        std::fs::write(&target, b"new").unwrap();
        let root = format!(
            r"Software\LuceCoreTest-{}",
            dir.path().file_name().unwrap().to_string_lossy()
        );
        let names = ["open", "explore", "win-e"].map(|n| format!(r"{root}\{n}"));
        let keys = names.each_ref().map(String::as_str);
        assert!(CURRENT_USER.open(&root).is_err());
        let toggle = |path: &Path, on| {
            explorer_handlers::test_toggle(path.to_str().unwrap(), on, keys).unwrap();
        };
        toggle(&source, true);
        let check_all = |path: &Path| {
            for (key, cmd) in keys.into_iter().zip(commands(path).unwrap()) {
                assert!(matches(&CURRENT_USER.open(key).unwrap(), &cmd));
            }
        };
        check_all(&source);
        change(keys, &source, Change::Transfer(target.clone())).unwrap();
        check_all(&target);
        // The standalone copy cannot remove the embedded copy's bindings.
        toggle(&source, false);
        check_all(&target);
        toggle(&target, false);
        assert!(keys.iter().all(|name| CURRENT_USER.open(*name).is_err()));
        change(keys, &target, Change::Enable).unwrap();
        check_all(&target);
        change(keys, &target, Change::Transfer(source.clone())).unwrap();
        check_all(&source);
        // A competing handler changes only the last verb. The first two
        // writes must disappear when the transaction is dropped.
        let last = CURRENT_USER.create(keys[2]).unwrap();
        last.set_string("", "foreign").unwrap();
        assert!(change(keys, &source, Change::Transfer(target)).is_err());
        assert_eq!(last.get_string("").unwrap(), "foreign");
        last.set_string("", &commands(&source).unwrap()[2]).unwrap();
        drop(last);
        check_all(&source);
        change(keys, &source, Change::Disable).unwrap();
        assert!(keys.iter().all(|name| CURRENT_USER.open(*name).is_err()));
        CURRENT_USER.remove_tree(&root).unwrap();
    }
    #[test]
    fn observes_external_changes_without_claiming_another_copy() {
        let path = Path::new(r"C:\Мои программы\Luce Explorer.exe");
        let mut map = std::collections::HashMap::<&str, String>::new();
        let state = |m: &std::collections::HashMap<&str, String>| {
            inspect(path, |k, cmd| Ok(m.get(k).map(|v| v == cmd))).unwrap()
        };
        assert_eq!(state(&map), State::Off);
        map.insert(KEYS[0], format!(r#""{}" "%1""#, path.display()));
        assert_eq!(state(&map), State::Partial);
        map.insert(KEYS[1], map[KEYS[0]].clone());
        map.insert(KEYS[2], format!(r#""{}""#, path.display()));
        assert_eq!(state(&map), State::On);
        map.insert(KEYS[1], "other".into());
        assert_eq!(state(&map), State::Conflict);
        map.clear();
        assert_eq!(state(&map), State::Off);
        assert!(inspect(path, |_, _| Err(io::ErrorKind::PermissionDenied.into())).is_err());
    }
}

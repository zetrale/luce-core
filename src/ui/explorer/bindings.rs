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
    if on && (!path.is_absolute() || !path.is_file()) {
        return Err(io::ErrorKind::NotFound.into());
    }
    let raw = unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, null()) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateTransaction returned a new handle owned by this call.
    let tx = unsafe { OwnedHandle::from_raw_handle(raw) };
    for (name, cmd) in KEYS.into_iter().zip(commands(path)?) {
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
                    KEY_READ,
                    &mut handle,
                    tx.as_raw_handle(),
                    null(),
                )
            }
        };
        if !on && result == ERROR_FILE_NOT_FOUND {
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
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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

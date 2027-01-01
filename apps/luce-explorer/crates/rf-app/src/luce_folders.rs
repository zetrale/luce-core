//! Only the current user's three verbs. No shell, archive or desktop changes.
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_registry::CURRENT_USER;
pub(crate) static FAILED: AtomicBool = AtomicBool::new(false);

const PATHS: [&str; 3] = [
    r"Software\Classes\Folder\shell\open\command",
    r"Software\Classes\Folder\shell\explore\command",
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command",
];

fn commands(exe: &str) -> [String; 3] {
    let folder = format!("\"{exe}\" \"%1\"");
    [folder.clone(), folder, format!("\"{exe}\"")]
}

fn read(path: &str) -> Result<Option<String>> {
    match CURRENT_USER.open(path) {
        Ok(k) => Ok(Some(k.get_string("").unwrap_or_default())),
        Err(e) if e.code().0 as u32 == 0x80070002 => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn change(path: &str, cmd: &str, on: bool) -> Result<()> {
    let now = read(path)?;
    if on {
        ensure!(now.is_none(), "handler already exists");
        let k = CURRENT_USER.create(path)?;
        ensure!(
            k.values()?.next().is_none() && k.keys()?.next().is_none(),
            "handler changed"
        );
        k.set_string("", cmd)?;
        k.set_string("DelegateExecute", "")?;
    } else if now.as_deref() == Some(cmd) {
        let k = CURRENT_USER.open(path)?;
        ensure!(
            k.keys()?.next().is_none()
                && k.values()?
                    .all(|(name, _)| name.is_empty() || name == "DelegateExecute"),
            "handler changed"
        );
        ensure!(
            k.get_string("DelegateExecute")
                .unwrap_or_default()
                .is_empty(),
            "delegate changed"
        );
        let (parent, name) = path.rsplit_once('\\').unwrap();
        CURRENT_USER
            .options()
            .read()
            .write()
            .open(parent)?
            .remove_tree(name)?;
    }
    Ok(())
}

fn apply(
    exe: &str,
    on: bool,
    read: impl Fn(&str) -> Result<Option<String>>,
    mut write: impl FnMut(&str, &str, bool) -> Result<()>,
) -> Result<()> {
    let cmds = commands(exe);
    let pairs = PATHS.into_iter().zip(cmds.iter());
    if on {
        for (p, _) in pairs.clone() {
            ensure!(read(p)?.is_none(), "existing folder handler");
        }
        for (i, (p, c)) in pairs.clone().enumerate() {
            if let Err(e) = write(p, c, true) {
                for (path, cmd) in pairs.clone().take(i + 1).rev() {
                    let _ = write(path, cmd, false);
                }
                return Err(e);
            }
        }
    } else {
        let mut result = Ok(());
        for (p, c) in pairs {
            if let Err(e) = write(p, c, false) {
                result = Err(e);
            }
        }
        result?;
    }
    Ok(())
}

pub(crate) fn active() -> bool {
    // A partial registration also offers the user a way to switch it off.
    std::env::current_exe().is_ok_and(|exe| {
        PATHS
            .into_iter()
            .zip(commands(&exe.to_string_lossy()))
            .any(|(p, c)| read(p).ok().flatten().as_ref() == Some(&c))
    })
}
pub(crate) fn set(on: bool) {
    let result = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .and_then(|exe| apply(&exe.to_string_lossy(), on, read, change));
    FAILED.store(result.is_err(), Ordering::Relaxed);
    #[cfg(not(test))]
    if result.is_ok() {
        use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        // Association change takes no item pointers.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
    if let Err(e) = result {
        log::warn!("Luce Explorer: {e:#}");
    }
}

// Core compiles these adapters only in its cross-application tests.
#[cfg(test)]
pub(crate) fn contract(exe: &str) -> ([&'static str; 3], [String; 3]) {
    (PATHS, commands(exe))
}

#[cfg(test)]
pub(crate) fn test_toggle(exe: &str, on: bool, keys: [&str; 3]) -> Result<()> {
    ensure!(keys.iter().all(|k| k.starts_with(r"Software\LuceCoreTest-")));
    let mapped = |p: &str| keys[PATHS.iter().position(|&name| name == p).unwrap()];
    apply(exe, on, |p| read(mapped(p)), |p, cmd, add| change(mapped(p), cmd, add))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};
    #[test]
    fn simulated_toggle() {
        let data = RefCell::new(HashMap::<String, String>::new());
        let exe = r"E:\Мои файлы\Luce Explorer.exe";
        let run = |on, fail: bool| {
            apply(
                exe,
                on,
                |p| Ok(data.borrow().get(p).cloned()),
                |p, c, add| {
                    let mut map = data.borrow_mut();
                    if add {
                        map.insert(p.into(), c.into());
                        ensure!(!fail || p != PATHS[1], "simulated");
                    } else if map.get(p).map(String::as_str) == Some(c) {
                        map.remove(p);
                    }
                    Ok(())
                },
            )
        };
        assert!(run(true, true).is_err());
        assert!(data.borrow().is_empty());
        run(true, false).unwrap();
        assert_eq!(data.borrow()[PATHS[0]], format!("\"{exe}\" \"%1\""));
        assert_eq!(data.borrow()[PATHS[2]], format!("\"{exe}\""));
        data.borrow_mut().insert(PATHS[1].into(), "other".into());
        run(false, false).unwrap();
        assert_eq!(data.borrow().len(), 1);
        assert!(run(true, false).is_err());
        assert_eq!(data.borrow()[PATHS[1]], "other");
    }
}

use super::{Saved, SavedWindow};
use gpui::App;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

// Shared with Core's bundle worker. Only this session and this exact installation.
fn channel(exe: &Path) -> String {
    let hash = Sha256::digest(exe.to_string_lossy().to_lowercase().as_bytes());
    format!(r"Local\LuceExplorerSave-{hash:x}")
}

fn requested(name: &[u16]) -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
    };
    unsafe {
        let Ok(event) = OpenEventW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            windows::core::PCWSTR(name.as_ptr()),
        ) else {
            return false;
        };
        let requested = WaitForSingleObject(event, 0) == WAIT_OBJECT_0;
        let _ = CloseHandle(event);
        requested
    }
}

// Separate files for independent window processes. An empty list means tray only.
fn snapshot(dir: &Path, windows: Vec<SavedWindow>, pid: u32) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{pid}.json"));
    let tmp = dir.join(format!("{pid}.tmp"));
    let data = serde_json::to_vec(&Saved {
        windows,
        at_ms: chrono::Utc::now().timestamp_millis(),
    })?;
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub(crate) fn watch(cx: &mut App) {
    let Ok(exe) = std::env::current_exe().and_then(fs::canonicalize) else {
        return;
    };
    let Some(profile) = crate::settings::app_dir() else {
        return;
    };
    let name: Vec<_> = channel(&exe).encode_utf16().chain([0]).collect();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if !requested(&name) {
                continue;
            }
            let done = cx.update(|cx| {
                if crate::running_work(cx) != 0
                    || crate::background::quitting()
                    || crate::hyperdrive::mount::active_for_update()
                {
                    return false;
                }
                let count = crate::workspace::main_windows(cx).len();
                if count != crate::workspace::browser_windows(cx).len() {
                    return false;
                }
                let windows = crate::workspace::windows_to_save(cx);
                if windows.len() != count || windows.iter().any(|w| w.session.tabs.is_empty()) {
                    return false;
                }
                if !rf_win::handover::GATE.try_leave_for_update() {
                    return false;
                }
                if let Err(err) =
                    snapshot(&profile.join("Core Restart"), windows, std::process::id())
                {
                    rf_win::handover::GATE.stay();
                    log::warn!("Core update: could not save windows: {err}");
                    return false;
                }
                crate::save_and_quit(cx);
                true
            });
            if done {
                break;
            }
        }
    })
    .detach();
}

fn restore(dir: &Path, mut open: impl FnMut(SavedWindow) -> bool) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|s| s != "json") {
            continue;
        }
        let Some(pid) = path
            .file_stem()
            .and_then(|s| s.to_str()?.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(data) = fs::read(&path) else { continue };
        let Ok(mut saved) = serde_json::from_slice::<Saved>(&data) else {
            continue;
        };
        let claimed = path.with_extension("opening");
        if fs::rename(&path, &claimed).is_err() {
            continue;
        }
        saved.windows.retain(|w| {
            if open(w.clone()) {
                count += 1;
                false
            } else {
                true
            }
        });
        if saved.windows.is_empty() {
            let _ = fs::remove_file(&claimed);
        } else if snapshot(dir, saved.windows, pid).is_ok() {
            let _ = fs::remove_file(&claimed);
        } else {
            let _ = fs::rename(&claimed, path);
        }
    }
    count
}

pub(crate) fn reopen(cx: &mut App) -> usize {
    crate::settings::app_dir().map_or(0, |dir| {
        restore(&dir.join("Core Restart"), |w| {
            crate::open_saved_window(w, cx)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_keeps_processes_and_retries_only_failed_windows() {
        let dir = std::env::temp_dir().join(format!(
            "luce-handoff-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        let mut one = SavedWindow::default();
        one.session.tabs = vec![r"C:\one".into(), r"C:\two".into()];
        one.session.active = 1;
        let mut two = one.clone();
        two.session.active = 0;
        snapshot(&dir, vec![one.clone(), two.clone()], 12).unwrap();
        snapshot(&dir, vec![], 13).unwrap();
        snapshot(&dir, vec![one.clone()], 14).unwrap();
        assert_eq!(restore(&dir, |w| w == one), 2);
        assert_eq!(restore(&dir, |w| w == two), 1);
        assert_eq!(restore(&dir, |_| panic!("already restored")), 0);
        fs::remove_dir(dir).unwrap();
    }
}

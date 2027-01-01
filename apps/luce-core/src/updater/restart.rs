//! Start the verified replacement before asking this copy's tray to exit.
use crate::exit_signal::{ExitSignal, DAEMON_MUTEX, UI_MUTEX};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn channel(exe: &Path) -> String {
    let bytes: Vec<u8> = exe
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let hash = ring::digest::digest(&ring::digest::SHA256, &bytes);
    let key: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!(r"Local\LuceCoreRestart-{key}")
}

pub fn listen() -> io::Result<ExitSignal> {
    ExitSignal::create(&channel(&std::env::current_exe()?))
}

fn ready_name(pid: u32) -> String {
    format!(r"Local\LuceCoreUpdateReady-{pid}")
}

pub fn launch(exe: &Path, tray: &ExitSignal) -> io::Result<()> {
    let pid = std::process::id();
    let ready = ExitSignal::create(&ready_name(pid))?;
    let mut child = Command::new(exe)
        .arg("--after-update")
        .arg(pid.to_string())
        .spawn()?;
    await_ready(&ready, &mut child, tray)
}

fn await_ready(
    ready: &ExitSignal,
    child: &mut std::process::Child,
    tray: &ExitSignal,
) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let signalled = ready.wait(100)?;
        if child.try_wait()?.is_some() {
            return Err(io::Error::other("Новая версия завершилась при запуске."));
        }
        if signalled {
            return tray.notify();
        }
        if start.elapsed() >= Duration::from_secs(30) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Новая версия не ответила.",
            ));
        }
    }
}

pub fn sender(exe: &Path) -> io::Result<ExitSignal> {
    ExitSignal::sender(&channel(exe))
}

fn still_running(name: &str) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let handle = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return if error.kind() == io::ErrorKind::NotFound {
            Ok(false)
        } else {
            Err(error)
        };
    }
    unsafe { CloseHandle(handle) };
    Ok(true)
}

pub fn resume(pid: u32) -> io::Result<()> {
    resume_after(pid, DAEMON_MUTEX, UI_MUTEX)
}

fn resume_after(pid: u32, daemon: &str, window: &str) -> io::Result<()> {
    ExitSignal::sender(&ready_name(pid))?.notify()?;
    // An abandoned mutex can still exist while the UI watches the tray.
    // Wait for both names to disappear, without taking ownership of either.
    let start = Instant::now();
    while still_running(daemon)? || still_running(window)? {
        if start.elapsed() > Duration::from_secs(30) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Закройте прежний Core через трей и запустите новый EXE.",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_waits_for_tray_and_window() {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        const CHILD: &str = "LUCE_TEST_RESTART_HANDOFF";
        let parent = std::env::var(CHILD).ok().map(|s| s.parse::<u32>().unwrap());
        let pid = parent.unwrap_or_else(std::process::id);
        let daemon = format!(r"Local\LuceTestTray-{pid}");
        let window = format!(r"Local\LuceTestWindow-{pid}");
        if parent.is_some() {
            resume_after(pid, &daemon, &window).unwrap();
            return;
        }
        let hold = |name: &str| {
            let name: Vec<_> = name.encode_utf16().chain([0]).collect();
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            assert!(!handle.is_null());
            unsafe { OwnedHandle::from_raw_handle(handle) }
        };
        let tray_lock = hold(&daemon);
        let ui_lock = hold(&window);
        let tray = ExitSignal::create(&format!("{daemon}-stop")).unwrap();
        let ready = ExitSignal::create(&ready_name(pid)).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("replacement_waits_for_tray_and_window")
            .env(CHILD, pid.to_string())
            .spawn()
            .unwrap();
        await_ready(&ready, &mut child, &tray).unwrap();
        assert!(tray.wait(0).unwrap());
        drop(tray_lock);
        std::thread::sleep(Duration::from_millis(250));
        assert!(child.try_wait().unwrap().is_none());
        drop(ui_lock);
        assert!(child.wait().unwrap().success());
    }
    #[test]
    fn restart_only_reaches_the_matching_copy() {
        let base = std::env::temp_dir().join(format!("luce-test-{}", std::process::id()));
        let current = base.join("Core.exe");
        let other = base.join("other/Core.exe");
        let tray = ExitSignal::create(&channel(&current)).unwrap();
        let previous = ExitSignal::create(&channel(&other)).unwrap();
        sender(&current).unwrap().notify().unwrap();
        assert!(tray.wait(0).unwrap());
        assert!(!previous.wait(0).unwrap());
        assert!(!still_running(&channel(&base)).unwrap());
    }
}

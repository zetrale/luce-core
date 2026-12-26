//! The tray and settings window live in separate processes in the same Windows session.
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
};

pub const NAME: &str = r"Local\LuceCoreExitEvent";
pub struct ExitSignal(OwnedHandle);

impl ExitSignal {
    fn from_handle(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Both CreateEventW and OpenEventW return an owned handle on success.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    pub fn create(name: &str) -> io::Result<Self> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // Manual reset keeps the signal visible to windows still starting up.
        Self::from_handle(unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) })
    }

    pub fn open(name: &str) -> io::Result<Self> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        Self::from_handle(unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) })
    }

    pub fn notify(&self) -> io::Result<()> {
        if unsafe { SetEvent(self.0.as_raw_handle()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn wait(&self, timeout_ms: u32) -> io::Result<bool> {
        match unsafe { WaitForSingleObject(self.0.as_raw_handle(), timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_window_does_not_stop_tray_and_exit_reaches_reopened_window() {
        let name = format!(r"Local\LuceTestExit{}", std::process::id());
        let tray = ExitSignal::create(&name).unwrap();
        drop(ExitSignal::open(&name).unwrap());
        assert!(!tray.wait(0).unwrap());
        let window = ExitSignal::open(&name).unwrap();
        let waiter = std::thread::spawn(move || window.wait(2000).unwrap());
        tray.notify().unwrap();
        assert!(waiter.join().unwrap());
        assert!(ExitSignal::open(&name).unwrap().wait(0).unwrap());
        drop(tray);
        assert!(!ExitSignal::create(&name).unwrap().wait(0).unwrap());
    }
}

//! The tray and settings window live in separate processes in the same Windows session.
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_ABANDONED_0, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CreateEventW, OpenEventW, OpenMutexW, ReleaseMutex, SetEvent, WaitForMultipleObjects,
    MUTEX_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE,
};

pub const NAME: &str = r"Local\LuceCoreExitEvent";
pub const DAEMON_MUTEX: &str = r"Local\LuceCoreDaemonMutex";
pub const UI_MUTEX: &str = r"Local\LuceCoreUiMutex";
pub struct ExitSignal {
    event: OwnedHandle,
    owner: Option<OwnedHandle>,
}

impl ExitSignal {
    fn from_handle(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Both CreateEventW and OpenEventW return an owned handle on success.
        Ok(Self {
            event: unsafe { OwnedHandle::from_raw_handle(handle) },
            owner: None,
        })
    }

    pub fn watch_owner(mut self, mutex: &str) -> io::Result<Self> {
        let wide: Vec<_> = mutex.encode_utf16().chain([0]).collect();
        let handle = unsafe {
            OpenMutexW(
                SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
                0,
                wide.as_ptr(),
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.owner = Some(unsafe { OwnedHandle::from_raw_handle(handle) });
        Ok(self)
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

    #[cfg(feature = "portable")]
    pub fn sender(name: &str) -> io::Result<Self> {
        use windows_sys::Win32::System::Threading::EVENT_MODIFY_STATE;
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        Self::from_handle(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) })
    }

    pub fn notify(&self) -> io::Result<()> {
        if unsafe { SetEvent(self.event.as_raw_handle()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn wait(&self, timeout_ms: u32) -> io::Result<bool> {
        let handles = [
            self.event.as_raw_handle(),
            self.owner
                .as_ref()
                .map_or(std::ptr::null_mut(), |h| h.as_raw_handle()),
        ];
        let count = if self.owner.is_some() { 2 } else { 1 };
        match unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            n if n == WAIT_ABANDONED_0 + 1 || n == WAIT_OBJECT_0 + 1 => {
                // Both outcomes transfer ownership to the waiting thread.
                unsafe {
                    ReleaseMutex(handles[1]);
                }
                Ok(true)
            }
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_detects_tray_thread_crash_without_exit_notification() {
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name = format!(r"Local\LuceTestOwner{}", std::process::id());
        let signal = ExitSignal::create(&format!("{name}Exit")).unwrap();
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        let (send, recv) = std::sync::mpsc::channel();
        let tray = std::thread::spawn(move || {
            let handle = unsafe { CreateMutexW(std::ptr::null(), 1, wide.as_ptr()) };
            assert!(!handle.is_null());
            send.send(unsafe { OwnedHandle::from_raw_handle(handle) })
                .unwrap();
            std::thread::park_timeout(std::time::Duration::from_secs(5));
        });
        let _held = recv.recv().unwrap();
        let window = signal.watch_owner(&name).unwrap();
        assert!(!window.wait(0).unwrap());
        tray.thread().unpark();
        tray.join().unwrap();
        assert!(window.wait(2000).unwrap());
    }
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

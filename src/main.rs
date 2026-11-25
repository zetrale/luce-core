#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aomei;
mod autostart;
mod config;
mod daemon;
mod icon;
mod network;
mod sentinel;
mod ui;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn acquire_single_instance(name: &str) -> bool {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
        if handle.is_null() {
            return true;
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let is_ui = args.iter().any(|a| a == "--ui");
    let is_minimized = args.iter().any(|a| a == "--minimized");

    if is_ui {
        // Не открываем 10 окон одновременно
        if !acquire_single_instance("Local\\LuceCoreUiMutex") {
            return;
        }
        let _ = ui::run_ui();
        return;
    }

    // Если фоновый сторож уже запущен — просто открываем окно и выходим
    if !acquire_single_instance("Local\\LuceCoreDaemonMutex") {
        if !is_minimized {
            daemon::spawn_ui_process();
        }
        return;
    }

    daemon::run_daemon(!is_minimized);
}

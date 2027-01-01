#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aomei;
mod autostart;
mod cleaner;
mod config;
mod daemon;
mod devices;
mod drivers;
mod exit_signal;
mod history;
mod icon;
mod network;
mod release_dates;
mod sentinel;
mod smart;
mod telegram;
mod toast;
mod ui;
mod updater;
mod uptime;
#[cfg(feature = "portable")]
mod version_info;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn acquire_single_instance(name: &str) -> bool {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    unsafe {
        // The tray thread owns its mutex for its lifetime. Windows reports
        // abandonment to the UI even if the daemon cannot signal a clean exit.
        let handle = CreateMutexW(std::ptr::null(), 1, wide.as_ptr());
        if handle.is_null() {
            return false;
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(feature = "portable")]
    if args.get(1).is_some_and(|s| s == "--after-update") {
        let Some(pid) = args.get(2).and_then(|s| s.parse::<u32>().ok()) else {
            return;
        };
        if let Err(e) = updater::restart::resume(pid) {
            if e.kind() != std::io::ErrorKind::NotFound {
                report_error(&format!("Не удалось перезапустить Core: {e}"));
            }
            return;
        }
    }
    let is_ui = args.iter().any(|a| a == "--ui");
    let is_minimized = args.iter().any(|a| a == "--minimized");

    if is_ui {
        if !acquire_single_instance(exit_signal::UI_MUTEX) {
            return;
        }
        let exit = match exit_signal::ExitSignal::open(exit_signal::NAME)
            .and_then(|signal| signal.watch_owner(exit_signal::DAEMON_MUTEX))
        {
            Ok(signal) => Some(signal),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if args.iter().any(|a| a == "--from-tray") {
                    return;
                }
                None
            }
            Err(e) => {
                report_error(&format!("Ошибка подключения к трею: {e}"));
                return;
            }
        };
        if let Err(e) = ui::run_ui(exit) {
            report_error(&e.to_string());
        }
        return;
    }

    if !acquire_single_instance(exit_signal::DAEMON_MUTEX) {
        if !is_minimized {
            daemon::spawn_ui_process();
        }
        return;
    }

    daemon::run_daemon(!is_minimized);
}

pub fn report_error(message: &str) {
    config::append_log(&config::get_app_dir().join("luce-core.log"), message);
    rfd::MessageDialog::new()
        .set_title("Luce Core")
        .set_level(rfd::MessageLevel::Error)
        .set_description(message)
        .show();
}

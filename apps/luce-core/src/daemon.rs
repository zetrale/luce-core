use crate::aomei::{check_aomei_backups, AomeiState};
use crate::config::{
    append_log, edit_status, get_app_dir, load_or_create_config, load_status, RuntimeStatus,
};
use crate::drivers::check_driver_updates;
use crate::icon::{ensure_icon_png, tray_icon};
use crate::network::{send_heartbeat, send_shutdown};
use crate::sentinel::{check_windows_events, SentinelState};
use crate::smart::check_smart_disks;
use crate::toast::send_windows_toast;
use crate::updater::CURRENT_VERSION;
use crate::uptime::check_uptime_alert;
use chrono::Local;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, PeekMessageW, RegisterClassW,
    TranslateMessage, MSG, PM_REMOVE, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

static SHUTDOWN_NOTIFIED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn shutdown_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_QUERYENDSESSION {
        return 1;
    }
    if msg == WM_ENDSESSION && wparam != 0 {
        if !SHUTDOWN_NOTIFIED.swap(true, Ordering::SeqCst) {
            let app_dir = get_app_dir();
            let config_path = app_dir.join("config.json");
            let log_path = app_dir.join("luce-core.log");
            if let Ok((cfg, _)) = load_or_create_config(&config_path) {
                send_shutdown(&cfg, &log_path);
            }
        }
        return 1;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn create_shutdown_listener_window() {
    let mut class_name: Vec<u16> = "LuceCoreShutdownWnd".encode_utf16().collect();
    class_name.push(0);

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(shutdown_wndproc);
        wc.hInstance = hinstance;
        wc.lpszClassName = class_name.as_ptr();

        RegisterClassW(&wc);

        let _ = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
    }
}

pub fn spawn_ui_process() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).args(["--ui", "--from-tray"]).spawn();
    }
}

#[derive(PartialEq, Debug)]
enum TimerAction {
    Wait,
    Warn(i64, bool),
    Restart,
    Shutdown,
    Expired,
}
pub fn set_timer(st: &mut RuntimeStatus, target: i64) {
    st.restart = false;
    st.shutdown_at_ts = target;
    st.shutdown_warned = false;
}
fn tick_timer(st: &mut RuntimeStatus, now: i64) -> TimerAction {
    if st.shutdown_at_ts <= 0 {
        return TimerAction::Wait;
    }
    let left = st.shutdown_at_ts.saturating_sub(now);
    if left <= 0 {
        let restart = st.restart;
        set_timer(st, 0);
        if left < -30 {
            TimerAction::Expired
        } else if restart {
            TimerAction::Restart
        } else {
            TimerAction::Shutdown
        }
    } else if left <= 300 && !st.shutdown_warned {
        st.shutdown_warned = true;
        TimerAction::Warn((left + 59) / 60, st.restart)
    } else {
        TimerAction::Wait
    }
}

// UI и таймер могут измениться, пока выполняются сетевые проверки.
fn merge_checks(current: &mut RuntimeStatus, mut checks: RuntimeStatus, sent: u32) {
    checks.history = std::mem::take(&mut current.history);
    checks.restart = current.restart;
    for (title, old, new) in [
        (
            "Диски",
            &current.disk_health_summary,
            &checks.disk_health_summary,
        ),
        ("Драйверы", &current.driver_status, &checks.driver_status),
        (
            "Резервные копии",
            &current.aomei_status,
            &checks.aomei_status,
        ),
    ] {
        if old != new && !new.is_empty() && new != "Отключено" {
            checks
                .history
                .add(Local::now().timestamp(), &format!("{title} · {new}"), None);
        }
    }
    checks.errors_sent_count = current.errors_sent_count.saturating_add(sent);
    checks.shutdown_at_ts = current.shutdown_at_ts;
    checks.shutdown_warned = current.shutdown_warned;
    checks.last_cache_cleanup = current.last_cache_cleanup.take();
    checks.refresh_requested = current.refresh_requested;
    *current = checks;
}

pub fn run_daemon(open_ui_on_start: bool) {
    let exit = match crate::exit_signal::ExitSignal::create(crate::exit_signal::NAME) {
        Ok(signal) => signal,
        Err(e) => {
            crate::report_error(&format!("Ошибка создания сигнала выхода: {e}"));
            return;
        }
    };
    let app_dir = get_app_dir();
    #[cfg(feature = "portable")]
    let restart = crate::updater::restart::listen().ok();
    let config_path = app_dir.join("config.json");
    let status_path = app_dir.join("status.json");
    let log_path = app_dir.join("luce-core.log");

    crate::devices::spawn(app_dir.clone());
    let _ = ensure_icon_png(&app_dir);

    let created = match load_or_create_config(&config_path) {
        Ok((_, created)) => created,
        Err(e) => {
            crate::report_error(&format!("Ошибка config.json: {e}"));
            return;
        }
    };
    if let Err(e) = edit_status(&status_path, |st| {
        set_timer(st, 0);
        st.history
            .add(Local::now().timestamp(), "Мониторинг запущен", None);
        st.refreshing = false;
    }) {
        crate::report_error(&format!("Ошибка status.json: {e}"));
        return;
    }
    append_log(
        &log_path,
        &format!(
            "=== Запуск Luce Core v{} (Фоновый режим) ===",
            CURRENT_VERSION
        ),
    );
    if let Some(sync_msg) = crate::autostart::sync_path_if_enabled() {
        append_log(&log_path, &sync_msg);
    }
    if created {
        append_log(&log_path, "Создан новый файл настроек config.json.");
    }
    #[cfg(feature = "portable")]
    crate::ui::update_installed_explorer(&app_dir);

    create_shutdown_listener_window();

    let tray_menu = Menu::new();
    let open_item = MenuItem::new("Открыть Luce Core", true, None);
    let quit_item = MenuItem::new("Выход", true, None);
    let open_id = open_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = tray_menu.append(&open_item);
    let _ = tray_menu.append(&quit_item);

    let icon = tray_icon();
    let _tray = match TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("Luce Core")
        .with_icon(icon)
        .build()
    {
        Ok(tray) => tray,
        Err(e) => {
            crate::report_error(&format!("Не удалось создать значок в трее: {e}"));
            return;
        }
    };

    let timer_dir = app_dir.clone();
    thread::spawn(move || {
        let path = timer_dir.join("status.json");
        let log = timer_dir.join("luce-core.log");
        loop {
            let snapshot = load_status(&path);
            let now = Local::now().timestamp();
            let mut action = TimerAction::Wait;
            if snapshot.shutdown_at_ts > 0
                && (snapshot.shutdown_at_ts <= now
                    || (!snapshot.shutdown_warned && snapshot.shutdown_at_ts <= now + 300))
            {
                match edit_status(&path, |st| action = tick_timer(st, now)) {
                    Err(e) => append_log(&log, &format!("Ошибка таймера: {e}")),
                    Ok(()) => match action {
                        TimerAction::Restart | TimerAction::Shutdown => {
                            let mut cmd = Command::new("shutdown.exe");
                            cmd.args([
                                if matches!(action, TimerAction::Restart) {
                                    "/r"
                                } else {
                                    "/s"
                                },
                                "/t",
                                "0",
                            ])
                            .creation_flags(CREATE_NO_WINDOW);
                            if !cmd.status().is_ok_and(|s| s.success()) {
                                append_log(&log, "Не удалось выключить компьютер");
                            }
                        }
                        TimerAction::Warn(mins, restart) => {
                            send_windows_toast(
                                &timer_dir,
                                "Luce Core — Таймер",
                                &format!(
                                    "{} примерно через {mins} мин.",
                                    if restart {
                                        "Перезагрузка"
                                    } else {
                                        "Выключение"
                                    }
                                ),
                            );
                        }
                        TimerAction::Expired => append_log(&log, "Просроченный таймер отменён"),
                        TimerAction::Wait => {}
                    },
                }
            }
            thread::sleep(Duration::from_secs(1));
        }
    });

    let app_dir_bg = app_dir.clone();
    let cfg_path_bg = config_path.clone();
    let status_path_bg = status_path.clone();
    let log_path_bg = log_path.clone();

    thread::spawn(move || {
        let mut sentinel_state = SentinelState::new();
        let mut aomei_state = AomeiState::new();
        let mut last_heartbeat: Option<Instant> = None;
        let mut heartbeat_settings = None;
        let mut last_sentinel: Option<Instant> = None;
        let mut last_aomei: Option<Instant> = None;
        let mut last_drivers: Option<Instant> = None;
        let mut last_uptime: Option<Instant> = None;
        let mut last_smart: Option<Instant> = None;

        loop {
            let mut status = load_status(&status_path_bg);
            let mut sent_count = 0;
            let mut status_dirty = status.refreshing;
            let cfg = match load_or_create_config(&cfg_path_bg) {
                Ok((cfg, _)) => cfg,
                Err(e) => {
                    append_log(&log_path_bg, &format!("Ошибка config.json: {e}"));
                    thread::sleep(Duration::from_secs(30));
                    continue;
                }
            };
            if status.refresh_requested {
                if let Err(e) = edit_status(&status_path_bg, |s| {
                    s.refresh_requested = false;
                    s.refreshing = true;
                }) {
                    append_log(&log_path_bg, &format!("Ошибка status.json: {e}"));
                    thread::sleep(Duration::from_secs(5));
                    continue;
                }
                last_heartbeat = None;
                last_smart = None;
                last_drivers = None;
                last_aomei = None;
                last_uptime = None;
            }
            status.refreshing = false;
            // Сразу сообщаем новый интервал, даже если предыдущий был длиннее.
            let settings = (
                cfg.heartbeat_interval_minutes,
                cfg.offline_alerts_enabled,
                cfg.server_url.clone(),
                cfg.device_token.clone(),
            );
            if heartbeat_settings.as_ref() != Some(&settings) {
                last_heartbeat = None;
                heartbeat_settings = Some(settings);
            }
            if cfg.device_token.trim().is_empty() {
                status_dirty |=
                    status.last_heartbeat.is_some() || status.last_heartbeat_ok.is_some();
                status.last_heartbeat = None;
                status.last_heartbeat_ok = None;
            }

            // 1. Проверка связи (Heartbeat)
            if !cfg.device_token.trim().is_empty() {
                let hb_interval = Duration::from_secs(if status.last_heartbeat_ok == Some(false) {
                    60
                } else {
                    cfg.heartbeat_interval_minutes.max(1) * 60
                });
                let need_hb = match last_heartbeat {
                    None => true,
                    Some(t) => t.elapsed() >= hb_interval,
                };
                if need_hb {
                    let ok = send_heartbeat(&cfg, &log_path_bg);
                    status.last_heartbeat = Some(Local::now().format("%d.%m.%Y %H:%M").to_string());
                    status.last_heartbeat_ok = Some(ok);
                    status_dirty = true;
                    last_heartbeat = Some(Instant::now());
                }
            }
            {
                // 2. Мониторинг критических ошибок Windows
                let sentinel_interval = Duration::from_secs(cfg.sentinel_check_seconds.max(15));
                let need_sentinel = match last_sentinel {
                    None => true,
                    Some(t) => t.elapsed() >= sentinel_interval,
                };
                if need_sentinel {
                    let sent = check_windows_events(&cfg, &mut sentinel_state, &log_path_bg);
                    if sent > 0 {
                        sent_count = sent;
                        status_dirty = true;
                    }
                    last_sentinel = Some(Instant::now());
                }
            }

            // 3. Здоровье дисков S.M.A.R.T. (при старте и далее раз в 6 часов)
            let smart_interval = Duration::from_secs(6 * 3600);
            let need_smart = match last_smart {
                None => true,
                Some(t) => t.elapsed() >= smart_interval,
            };
            if need_smart {
                check_smart_disks(&cfg, &mut status, &log_path_bg);
                status_dirty = true;
                last_smart = Some(Instant::now());
            }

            // 4. AOMEI Backupper (проверка раз в 10 минут)
            let aomei_interval = Duration::from_secs(10 * 60);
            let need_aomei = match last_aomei {
                None => true,
                Some(t) => t.elapsed() >= aomei_interval,
            };
            if need_aomei {
                let aomei_text = check_aomei_backups(&cfg, &mut aomei_state, &log_path_bg);
                if status.aomei_status != aomei_text {
                    status.aomei_status = aomei_text;
                    status_dirty = true;
                }
                last_aomei = Some(Instant::now());
            }

            // 5. Проверка новых драйверов (при старте и далее раз в 6 часов)
            let drivers_interval = Duration::from_secs(6 * 3600);
            let need_drivers = match last_drivers {
                None => true,
                Some(t) => t.elapsed() >= drivers_interval,
            };
            if need_drivers {
                check_driver_updates(&cfg, &app_dir_bg, &mut status, &log_path_bg);
                status_dirty = true;
                last_drivers = Some(Instant::now());
            }

            // 6. Накопившаяся усталость Windows (раз в 1 час)
            let uptime_interval = Duration::from_secs(3600);
            let need_uptime = match last_uptime {
                None => true,
                Some(t) => t.elapsed() >= uptime_interval,
            };
            if need_uptime {
                if check_uptime_alert(&cfg, &app_dir_bg, &mut status, &log_path_bg) {
                    status_dirty = true;
                }
                last_uptime = Some(Instant::now());
            }

            crate::history::weekly(&cfg, &status, &log_path_bg);
            if status_dirty {
                if let Err(e) =
                    edit_status(&status_path_bg, |st| merge_checks(st, status, sent_count))
                {
                    append_log(&log_path_bg, &format!("Ошибка записи status.json: {e}"));
                }
            }

            thread::sleep(Duration::from_secs(2));
        }
    });

    if open_ui_on_start {
        spawn_ui_process();
    }

    let menu_rx = MenuEvent::receiver();
    let tray_rx = TrayIconEvent::receiver();

    loop {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        #[cfg(feature = "portable")]
        if restart.as_ref().is_some_and(|signal| signal.wait(0).unwrap_or(false)) {
            append_log(&log_path, "Обновление установлено. Перезапуск Luce Core.");
            let _ = exit.notify();
            return;
        }
        while let Ok(event) = menu_rx.try_recv() {
            if event.id == open_id {
                spawn_ui_process();
            } else if event.id == quit_id {
                if let Err(e) = exit.notify() {
                    crate::report_error(&format!("Не удалось закрыть окно Luce Core: {e}"));
                    continue;
                }
                let _ = edit_status(&status_path, |st| set_timer(st, 0));
                if let Ok((cfg, _)) = load_or_create_config(&config_path) {
                    send_shutdown(&cfg, &log_path);
                }
                append_log(&log_path, "Выход из Luce Core через меню трея.");
                return;
            }
        }

        while let Ok(event) = tray_rx.try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                spawn_ui_process();
            }
        }

        // Tray callbacks run on this message pump. Wake immediately on input
        // instead of polling both channels forty times per second while idle.
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT,
        };
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), 1000, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if result == windows_sys::Win32::Foundation::WAIT_FAILED {
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_checks_cannot_revive_timer() {
        let mut st = RuntimeStatus::default();
        set_timer(&mut st, 999);
        let checks = st.clone();
        set_timer(&mut st, 0);
        st.refresh_requested = true;
        st.last_cache_cleanup = Some("done".into());
        merge_checks(&mut st, checks, 3);
        assert_eq!(st.shutdown_at_ts, 0);
        assert!(st.refresh_requested);
        assert_eq!(st.errors_sent_count, 3);
        assert_eq!(st.last_cache_cleanup.as_deref(), Some("done"));
    }
    #[test]
    fn timer_warns_and_fires_once() {
        let mut st = RuntimeStatus::default();
        set_timer(&mut st, 1000);
        assert_eq!(tick_timer(&mut st, 699), TimerAction::Wait);
        assert_eq!(tick_timer(&mut st, 700), TimerAction::Warn(5, false));
        assert_eq!(tick_timer(&mut st, 998), TimerAction::Wait);
        assert_eq!(tick_timer(&mut st, 1000), TimerAction::Shutdown);
        assert_eq!(tick_timer(&mut st, 1001), TimerAction::Wait);
    }
    #[test]
    fn restart_once() {
        let mut st = RuntimeStatus::default();
        set_timer(&mut st, 1500);
        st.restart = true;
        merge_checks(&mut st, RuntimeStatus::default(), 0);
        assert_eq!(tick_timer(&mut st, 1300), TimerAction::Warn(4, true));
        assert_eq!(tick_timer(&mut st, 1500), TimerAction::Restart);
        assert!(!st.restart);
        assert_eq!(tick_timer(&mut st, 1501), TimerAction::Wait);
    }
    #[test]
    fn late_timer_expires() {
        let mut st = RuntimeStatus::default();
        set_timer(&mut st, 1000);
        assert_eq!(tick_timer(&mut st, 1031), TimerAction::Expired);
        assert_eq!(st.shutdown_at_ts, 0);
    }
}

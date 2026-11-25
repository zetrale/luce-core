use crate::aomei::{check_aomei_backups, AomeiState};
use crate::config::{
    append_log, get_app_dir, load_or_create_config, load_status, save_status,
};
use crate::icon::generate_luce_icon_rgba;
use crate::network::send_heartbeat;
use crate::sentinel::{check_windows_events, SentinelState};
use chrono::Local;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};

pub fn spawn_ui_process() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("--ui").spawn();
    }
}

pub fn run_daemon(open_ui_on_start: bool) {
    let app_dir = get_app_dir();
    let config_path = app_dir.join("config.json");
    let status_path = app_dir.join("status.json");
    let log_path = app_dir.join("luce-core.log");

    let (_, created) = load_or_create_config(&config_path);
    append_log(&log_path, "=== Запуск Luce Core v0.8.0 (Фоновый режим) ===");
    if created {
        append_log(&log_path, "Создан новый файл настроек config.json.");
    }

    // Создаём иконку в трее на главном потоке (обязательно для Windows!)
    let tray_menu = Menu::new();
    let open_item = MenuItem::new("Открыть Luce Core", true, None);
    let quit_item = MenuItem::new("Выход", true, None);
    let open_id = open_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = tray_menu.append(&open_item);
    let _ = tray_menu.append(&quit_item);

    let icon = Icon::from_rgba(generate_luce_icon_rgba(), 32, 32).expect("tray icon");
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("Luce Core")
        .with_icon(icon)
        .build()
        .expect("tray build");

    // Запускаем фоновый поток мониторинга (Heartbeat + Sentinel + AOMEI)
    let cfg_path_bg = config_path.clone();
    let status_path_bg = status_path.clone();
    let log_path_bg = log_path.clone();

    thread::spawn(move || {
        let mut sentinel_state = SentinelState::new();
        let mut aomei_state = AomeiState::new();
        let mut last_heartbeat: Option<Instant> = None;
        let mut last_sentinel: Option<Instant> = None;
        let mut last_aomei: Option<Instant> = None;
        let mut status = load_status(&status_path_bg);

        loop {
            let (cfg, _) = load_or_create_config(&cfg_path_bg);

            // 1. Heartbeat
            if !cfg.device_token.trim().is_empty() {
                let hb_interval = Duration::from_secs(cfg.heartbeat_interval_minutes.max(1) * 60);
                let need_hb = match last_heartbeat {
                    None => true,
                    Some(t) => t.elapsed() >= hb_interval,
                };
                if need_hb {
                    let ok = send_heartbeat(&cfg, &log_path_bg);
                    status.last_heartbeat = Some(Local::now().format("%d.%m.%Y %H:%M").to_string());
                    status.last_heartbeat_ok = Some(ok);
                    save_status(&status_path_bg, &status);
                    last_heartbeat = Some(Instant::now());
                }

                // 2. Luce Sentinel (ошибки Windows)
                let sentinel_interval = Duration::from_secs(cfg.sentinel_check_seconds.max(15));
                let need_sentinel = match last_sentinel {
                    None => true,
                    Some(t) => t.elapsed() >= sentinel_interval,
                };
                if need_sentinel {
                    let sent = check_windows_events(&cfg, &mut sentinel_state, &log_path_bg);
                    if sent > 0 {
                        status.errors_sent_count += sent;
                        save_status(&status_path_bg, &status);
                    }
                    last_sentinel = Some(Instant::now());
                }
            }

            // 3. AOMEI Backupper (проверка раз в 10 минут)
            let aomei_interval = Duration::from_secs(10 * 60);
            let need_aomei = match last_aomei {
                None => true,
                Some(t) => t.elapsed() >= aomei_interval,
            };
            if need_aomei {
                let aomei_text = check_aomei_backups(&cfg, &mut aomei_state, &log_path_bg);
                if status.aomei_status != aomei_text {
                    status.aomei_status = aomei_text;
                    save_status(&status_path_bg, &status);
                }
                last_aomei = Some(Instant::now());
            }

            thread::sleep(Duration::from_secs(2));
        }
    });

    if open_ui_on_start {
        spawn_ui_process();
    }

    // Главный цикл сообщений Windows (благодаря ему клики и меню в трее работают на 100%)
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

        while let Ok(event) = menu_rx.try_recv() {
            if event.id == open_id {
                spawn_ui_process();
            } else if event.id == quit_id {
                append_log(&log_path, "Выход из Luce Core через меню трея.");
                std::process::exit(0);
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

        thread::sleep(Duration::from_millis(25));
    }
}

use crate::autostart;
use crate::cleaner::{format_bytes, scan_cache, Scan, Selection, CATEGORIES};
use crate::cleaner::{run_cache_cleanup, run_recycle_bin_cleanup, run_windows_update_cleanup};
use crate::config::{
    append_log, edit_status, get_app_dir, load_or_create_config, load_status, read_recent_logs,
    request_refresh, save_config, Config, DiskInfo, RuntimeStatus,
};
use crate::network::{
    format_network_error, get_retry, open_url, post_json_retry, send_notify, send_unlink,
    PairStartResponse, PairStatusResponse,
};
use crate::toast::send_windows_toast;
use crate::updater::{check_github_update, UpdateInfo, CURRENT_VERSION};
use crate::uptime::{format_uptime, get_uptime_duration};
use chrono::Local;
use eframe::egui;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const GITHUB_RELEASES_URL: &str = "https://github.com/zetrale/luce-core/releases";

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Home,
    Notifications,
    Logs,
    Disks,
    Cleanup,
    Timer,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum CleanupKind {
    Scan,
    Cache(Selection),
    WindowsUpdate,
    RecycleBin,
}

#[derive(Clone, Copy)]
struct Palette {
    bg: egui::Color32,
    sidebar_bg: egui::Color32,
    card_bg: egui::Color32,
    inner_bg: egui::Color32,
    border: egui::Color32,
    divider: egui::Color32,
    text: egui::Color32,
    muted: egui::Color32,
    primary_bg: egui::Color32,
    primary_fg: egui::Color32,
    sec_bg: egui::Color32,
    sec_fg: egui::Color32,
    sec_border: egui::Color32,
    green: egui::Color32,
    red: egui::Color32,
    amber: egui::Color32,
    gray_dot: egui::Color32,
}

impl Palette {
    fn from_light(light: bool) -> Self {
        if light {
            Self {
                bg: egui::Color32::from_rgb(245, 245, 247),
                sidebar_bg: egui::Color32::from_rgb(255, 255, 255),
                card_bg: egui::Color32::from_rgb(255, 255, 255),
                inner_bg: egui::Color32::from_rgb(248, 248, 250),
                border: egui::Color32::from_rgb(224, 224, 228),
                divider: egui::Color32::from_rgb(232, 232, 236),
                text: egui::Color32::from_rgb(20, 20, 22),
                muted: egui::Color32::from_rgb(108, 108, 114),
                primary_bg: egui::Color32::from_rgb(20, 20, 22),
                primary_fg: egui::Color32::from_rgb(255, 255, 255),
                sec_bg: egui::Color32::from_rgb(240, 240, 243),
                sec_fg: egui::Color32::from_rgb(24, 24, 27),
                sec_border: egui::Color32::from_rgb(208, 208, 214),
                green: egui::Color32::from_rgb(22, 163, 74),
                red: egui::Color32::from_rgb(220, 38, 38),
                amber: egui::Color32::from_rgb(217, 119, 6),
                gray_dot: egui::Color32::from_rgb(156, 163, 175),
            }
        } else {
            Self {
                bg: egui::Color32::from_rgb(11, 11, 12),
                sidebar_bg: egui::Color32::from_rgb(14, 14, 15),
                card_bg: egui::Color32::from_rgb(18, 18, 20),
                inner_bg: egui::Color32::from_rgb(14, 14, 16),
                border: egui::Color32::from_rgb(38, 38, 42),
                divider: egui::Color32::from_rgb(28, 28, 32),
                text: egui::Color32::from_rgb(242, 242, 242),
                muted: egui::Color32::from_rgb(138, 138, 146),
                primary_bg: egui::Color32::from_rgb(242, 242, 242),
                primary_fg: egui::Color32::from_rgb(11, 11, 12),
                sec_bg: egui::Color32::from_rgb(26, 26, 29),
                sec_fg: egui::Color32::from_rgb(235, 235, 238),
                sec_border: egui::Color32::from_rgb(56, 56, 62),
                green: egui::Color32::from_rgb(74, 222, 128),
                red: egui::Color32::from_rgb(248, 113, 113),
                amber: egui::Color32::from_rgb(250, 204, 21),
                gray_dot: egui::Color32::from_rgb(120, 120, 128),
            }
        }
    }
}

struct UiShared {
    config: Config,
    is_pairing: bool,
    pairing_status: String,
    is_sending_test: bool,
    win_toast_sent_at: Option<Instant>,
    active_cleanup: Option<CleanupKind>,
    scan: Option<Scan>,
    cleanup_result: Option<(String, bool)>,
    available_update: Option<UpdateInfo>,
    update_dismissed: bool,
    is_checking_updates: bool,
    update_check_notice: Option<String>,
}

struct LuceApp {
    app_dir: PathBuf,
    config_path: PathBuf,
    status_path: PathBuf,
    log_path: PathBuf,
    shared: Arc<Mutex<UiShared>>,
    status: RuntimeStatus,
    logs: Vec<String>,
    last_refresh: Instant,
    active_tab: Tab,

    // Таймер выключения
    selected: Selection,
    shutdown_custom_mins: String,

    // Основные настройки
    edit_device_name: String,
    edit_heartbeat_str: String,
    edit_sentinel_str: String,
    edit_silent_mode: bool,
    edit_check_updates: bool,
    autostart_enabled: bool,

    // Усталость Windows
    edit_uptime_enabled: bool,
    edit_uptime_days_str: String,
    edit_uptime_win: bool,
    edit_uptime_tg: bool,

    // Драйверы
    edit_track_nv_gpu: bool,
    edit_track_amd_gpu: bool,
    edit_track_intel_chip: bool,
    edit_track_amd_chip: bool,
    edit_driver_delay_3d: bool,
    edit_driver_win: bool,
    edit_driver_tg: bool,

    // AOMEI Backupper
    edit_aomei_enabled: bool,
    edit_aomei_dir: String,
    edit_aomei_days_str: String,

    settings_notice: String,
    logs_notice: String,
    show_bug_report: bool,
    show_drivers: bool,
    driver_notice: String,
}

impl LuceApp {
    fn new(cc: &eframe::CreationContext<'_>, cfg: Config) -> Self {
        setup_fonts(&cc.egui_ctx);

        let app_dir = get_app_dir();
        let config_path = app_dir.join("config.json");
        let status_path = app_dir.join("status.json");
        let log_path = app_dir.join("luce-core.log");

        setup_visuals(&cc.egui_ctx, cfg.light_theme);

        let status = load_status(&status_path);
        let logs = read_recent_logs(&log_path, 200);
        let edit_device_name = cfg.device_name.clone();
        let edit_heartbeat_str = cfg.heartbeat_interval_minutes.to_string();
        let edit_sentinel_str = cfg.sentinel_check_seconds.to_string();
        let edit_silent_mode = !cfg.offline_alerts_enabled;
        let edit_check_updates = cfg.check_updates_enabled;

        let edit_uptime_enabled = cfg.uptime_alert_enabled;
        let edit_uptime_days_str = cfg.uptime_max_days.to_string();
        let edit_uptime_win = cfg.uptime_notify_windows;
        let edit_uptime_tg = cfg.uptime_notify_telegram;

        let edit_track_nv_gpu = cfg.track_nvidia_gpu;
        let edit_track_amd_gpu = cfg.track_amd_gpu;
        let edit_track_intel_chip = cfg.track_intel_chipset;
        let edit_track_amd_chip = cfg.track_amd_chipset;
        let edit_driver_delay_3d = cfg.driver_delay_3_days;
        let edit_driver_win = cfg.driver_notify_windows;
        let edit_driver_tg = cfg.driver_notify_telegram;

        let edit_aomei_enabled = cfg.aomei_enabled;
        let edit_aomei_dir = cfg.aomei_backup_dir.clone();
        let edit_aomei_days_str = cfg.aomei_max_age_days.to_string();

        let initial_cleanup_res = status.last_cache_cleanup.clone().map(|s| {
            let ok = !s.starts_with("Не удалось");
            (s, ok)
        });
        let cfg_for_bg = cfg.clone();

        let shared = Arc::new(Mutex::new(UiShared {
            config: cfg,
            is_pairing: false,
            pairing_status: String::new(),
            is_sending_test: false,
            win_toast_sent_at: None,
            active_cleanup: None,
            scan: None,
            cleanup_result: initial_cleanup_res,
            available_update: None,
            update_dismissed: false,
            is_checking_updates: false,
            update_check_notice: None,
        }));

        let shared_bg = Arc::clone(&shared);
        thread::spawn(move || {
            if cfg_for_bg.check_updates_enabled {
                if let Ok(Some(upd)) = check_github_update() {
                    shared_bg.lock().unwrap().available_update = Some(upd);
                }
            }
        });

        Self {
            app_dir,
            config_path,
            status_path,
            log_path,
            shared,
            status,
            logs,
            last_refresh: Instant::now(),
            active_tab: Tab::Home,
            selected: [false; CATEGORIES.len()],
            shutdown_custom_mins: "60".to_string(),
            edit_device_name,
            edit_heartbeat_str,
            edit_sentinel_str,
            edit_silent_mode,
            edit_check_updates,
            autostart_enabled: autostart::is_enabled(),
            edit_uptime_enabled,
            edit_uptime_days_str,
            edit_uptime_win,
            edit_uptime_tg,
            edit_track_nv_gpu,
            edit_track_amd_gpu,
            edit_track_intel_chip,
            edit_track_amd_chip,
            edit_driver_delay_3d,
            edit_driver_win,
            edit_driver_tg,
            edit_aomei_enabled,
            edit_aomei_dir,
            edit_aomei_days_str,
            settings_notice: String::new(),
            logs_notice: String::new(),
            show_bug_report: false,
            show_drivers: false,
            driver_notice: String::new(),
        }
    }

    fn apply_loaded_config_to_edits(&mut self, cfg: &Config) {
        self.edit_device_name = cfg.device_name.clone();
        self.edit_heartbeat_str = cfg.heartbeat_interval_minutes.to_string();
        self.edit_sentinel_str = cfg.sentinel_check_seconds.to_string();
        self.edit_silent_mode = !cfg.offline_alerts_enabled;
        self.edit_check_updates = cfg.check_updates_enabled;

        self.edit_uptime_enabled = cfg.uptime_alert_enabled;
        self.edit_uptime_days_str = cfg.uptime_max_days.to_string();
        self.edit_uptime_win = cfg.uptime_notify_windows;
        self.edit_uptime_tg = cfg.uptime_notify_telegram;

        self.edit_track_nv_gpu = cfg.track_nvidia_gpu;
        self.edit_track_amd_gpu = cfg.track_amd_gpu;
        self.edit_track_intel_chip = cfg.track_intel_chipset;
        self.edit_track_amd_chip = cfg.track_amd_chipset;
        self.edit_driver_delay_3d = cfg.driver_delay_3_days;
        self.edit_driver_win = cfg.driver_notify_windows;
        self.edit_driver_tg = cfg.driver_notify_telegram;

        self.edit_aomei_enabled = cfg.aomei_enabled;
        self.edit_aomei_dir = cfg.aomei_backup_dir.clone();
        self.edit_aomei_days_str = cfg.aomei_max_age_days.to_string();
    }

    fn set_shutdown_timer(&mut self, minutes: u64) {
        let mins = minutes.clamp(1, 1440);
        let target = Local::now().timestamp() + (mins as i64) * 60;
        if let Err(e) = edit_status(&self.status_path, |s| crate::daemon::set_timer(s, target)) {
            crate::report_error(&format!("Таймер не изменён: {e}"));
            return;
        }
        self.status = load_status(&self.status_path);
        append_log(
            &self.log_path,
            &format!("Установлен таймер выключения ПК: через {} мин.", mins),
        );
    }

    fn cancel_shutdown_timer(&mut self) {
        if let Err(e) = edit_status(&self.status_path, |s| crate::daemon::set_timer(s, 0)) {
            crate::report_error(&format!("Таймер не изменён: {e}"));
            return;
        }
        self.status = load_status(&self.status_path);
        append_log(&self.log_path, "Таймер выключения ПК отменён.");
    }

    fn trigger_cleanup(&self, kind: CleanupKind) {
        let shared = Arc::clone(&self.shared);
        let log_path = self.log_path.clone();
        let status_path = self.status_path.clone();

        {
            let mut st = shared.lock().unwrap();
            if st.active_cleanup.is_some() {
                return;
            }
            st.active_cleanup = Some(kind);
        }

        thread::spawn(move || {
            let result = match kind {
                CleanupKind::Scan => {
                    let result = scan_cache();
                    let mut st = shared.lock().unwrap();
                    st.active_cleanup = None;
                    st.cleanup_result = None;
                    st.scan = match result {
                        Ok(scan) => Some(scan),
                        Err(e) => {
                            st.cleanup_result = Some((e, false));
                            None
                        }
                    };
                    return;
                }
                CleanupKind::Cache(selection) => {
                    let scan = shared.lock().unwrap().scan.take().unwrap_or_default();
                    run_cache_cleanup(&log_path, scan, selection)
                }
                CleanupKind::WindowsUpdate => run_windows_update_cleanup(&log_path),
                CleanupKind::RecycleBin => run_recycle_bin_cleanup(&log_path),
            };
            let is_ok = !result.starts_with("Требуются права")
                && !result.starts_with("Не удалось")
                && !result.starts_with("Файлы обновлений заняты");

            if let Err(e) = edit_status(&status_path, |s| {
                s.last_cache_cleanup = Some(result.clone())
            }) {
                append_log(&log_path, &format!("Ошибка записи status.json: {e}"));
            }
            let mut st = shared.lock().unwrap();
            st.cleanup_result = Some((result, is_ok));
            st.active_cleanup = None;
        });
    }

    fn trigger_manual_refresh(&self) {
        request_refresh(&self.status_path);
    }

    fn trigger_manual_update_check(&self) {
        let shared = Arc::clone(&self.shared);

        {
            let mut st = shared.lock().unwrap();
            if st.is_checking_updates {
                return;
            }
            st.is_checking_updates = true;
            st.update_check_notice = None;
        }

        thread::spawn(move || {
            let res = check_github_update();
            let mut st = shared.lock().unwrap();
            st.is_checking_updates = false;
            match res {
                Ok(Some(upd)) => {
                    st.update_check_notice = Some(format!(
                        "Доступна новая версия v{} (установлена v{})",
                        upd.latest_version, CURRENT_VERSION
                    ));
                    st.available_update = Some(upd);
                    st.update_dismissed = false;
                }
                Err(e) => st.update_check_notice = Some(format!("Ошибка проверки: {e}")),
                Ok(None) => {
                    st.available_update = None;
                    st.update_check_notice = Some(format!(
                        "Установлена актуальная версия (v{})",
                        CURRENT_VERSION
                    ));
                }
            }
        });
    }

    fn start_pairing(&self) {
        let shared = Arc::clone(&self.shared);
        let config_path = self.config_path.clone();
        let status_path = self.status_path.clone();
        let log_path = self.log_path.clone();

        {
            let mut st = shared.lock().unwrap();
            if st.is_pairing {
                return;
            }
            st.is_pairing = true;
            st.pairing_status = "Запрос ссылки у сервера...".to_string();
        }

        thread::spawn(move || {
            let (server_url, device_name) = {
                let st = shared.lock().unwrap();
                (st.config.server_url.clone(), st.config.device_name.clone())
            };

            append_log(&log_path, "Начинаю привязку Telegram...");
            let start_url = format!("{}/pair/start", server_url.trim().trim_end_matches('/'));
            let payload = ureq::json!({ "device": device_name });

            let start_resp: PairStartResponse = match post_json_retry(&start_url, None, payload, 3)
            {
                Ok(resp) => match resp.into_json() {
                    Ok(data) => data,
                    Err(e) => {
                        append_log(&log_path, &format!("Ошибка ответа сервера: {}", e));
                        let mut st = shared.lock().unwrap();
                        st.is_pairing = false;
                        st.pairing_status = "Ошибка ответа сервера".to_string();
                        return;
                    }
                },
                Err(e) => {
                    let msg = format_network_error(&e);
                    append_log(&log_path, &format!("Нет связи с сервером: {}", msg));
                    let mut st = shared.lock().unwrap();
                    st.is_pairing = false;
                    st.pairing_status = "Нет связи с сервером (подробности в Журнале)".to_string();
                    return;
                }
            };

            {
                let mut st = shared.lock().unwrap();
                st.pairing_status = "Нажми «Запустить» (Start) в Telegram...".to_string();
            }
            if !start_resp.bot_url.starts_with("https://t.me/")
                || start_resp.bot_url.chars().any(char::is_whitespace)
            {
                let mut st = shared.lock().unwrap();
                st.is_pairing = false;
                st.pairing_status = "Некорректная ссылка Telegram".into();
                return;
            }
            open_url(&start_resp.bot_url);

            let status_url = format!(
                "{}/pair/status?code={}",
                server_url.trim().trim_end_matches('/'),
                url::form_urlencoded::byte_serialize(start_resp.code.as_bytes())
                    .collect::<String>()
            );

            for _ in 0..90 {
                thread::sleep(Duration::from_secs(2));
                if let Ok(resp) = get_retry(&status_url, 2) {
                    if let Ok(status) = resp.into_json::<PairStatusResponse>() {
                        if status.linked {
                            if let (Some(chat_id), Some(token)) =
                                (status.chat_id, status.device_token)
                            {
                                let mut st = shared.lock().unwrap();
                                st.is_pairing = false;
                                if st.config.server_url != server_url
                                    || token.trim().is_empty()
                                    || chat_id.trim().is_empty()
                                {
                                    st.pairing_status =
                                        "Привязка отменена. Проверьте сервер.".into();
                                    return;
                                }
                                let mut next = st.config.clone();
                                next.device_token = token;
                                next.chat_id = chat_id;
                                if let Err(e) = save_config(&config_path, &next) {
                                    st.pairing_status = format!("Ошибка записи: {e}");
                                    return;
                                }
                                st.config = next;
                                st.pairing_status = "Telegram успешно подключён".into();
                                drop(st);
                                append_log(&log_path, "Telegram успешно привязан!");
                                request_refresh(&status_path);
                                return;
                            }
                        }
                    }
                }
            }

            let mut st = shared.lock().unwrap();
            st.is_pairing = false;
            st.pairing_status = "Время ожидания вышло. Попробуй снова.".to_string();
        });
    }

    fn send_telegram_test(&self) {
        let shared = Arc::clone(&self.shared);
        let log_path = self.log_path.clone();

        let cfg = {
            let mut st = shared.lock().unwrap();
            if st.is_sending_test || st.config.device_token.trim().is_empty() {
                return;
            }
            st.is_sending_test = true;
            st.config.clone()
        };

        thread::spawn(move || {
            let now = Local::now().format("%d.%m.%Y %H:%M");
            let msg = format!(
                "🟢 <b>TEST</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nСвязь с Luce Core работает исправно.",
                crate::sentinel::escape_html(&cfg.device_name), now
            );
            send_notify(&cfg, &log_path, &msg);
            shared.lock().unwrap().is_sending_test = false;
        });
    }

    fn send_windows_test(&self) {
        if !send_windows_toast(
            &self.app_dir,
            "Luce Core — Тест уведомлений",
            "Всплывающие уведомления Windows работают исправно.",
        ) {
            crate::report_error("Не удалось запустить уведомление");
            return;
        }
        append_log(&self.log_path, "Отправлено тестовое уведомление Windows.");
        self.shared.lock().unwrap().win_toast_sent_at = Some(Instant::now());
    }

    fn clear_logs_and_errors(&mut self) {
        if let Err(e) = fs::write(&self.log_path, "")
            .and_then(|_| edit_status(&self.status_path, |s| s.errors_sent_count = 0))
        {
            self.logs_notice = format!("Ошибка очистки: {e}");
            return;
        }
        self.logs.clear();
        self.status.errors_sent_count = 0;
        self.logs_notice = "Логи и счётчик ошибок очищены".to_string();
    }

    fn save_logs_to_desktop(&mut self) {
        let desktop_dir = std::env::var("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Desktop"))
            .unwrap_or_else(|_| get_app_dir());

        let filename = format!(
            "luce-core-logs-{}.txt",
            Local::now().format("%Y-%m-%d_%H-%M-%S")
        );
        let dest = desktop_dir.join(&filename);
        match fs::copy(&self.log_path, &dest) {
            Ok(_) => {
                self.logs_notice = format!("Сохранено на Рабочий стол: {}", filename);
            }
            Err(e) => {
                self.logs_notice = format!("Ошибка сохранения: {}", e);
            }
        }
    }

    fn export_config_dialog(&mut self) {
        let cfg = self.shared.lock().unwrap().config.for_export();
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("luce-core-config.json")
            .add_filter("JSON", &["json"])
            .save_file()
        {
            if [&self.config_path, &self.status_path].iter().any(|p| {
                p.to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
                    || path
                        .canonicalize()
                        .is_ok_and(|dest| p.canonicalize().ok() == Some(dest))
            }) {
                self.settings_notice = "Выберите другой файл".into();
                return;
            }
            match serde_json::to_string_pretty(&cfg) {
                Ok(json) => match fs::write(&path, json) {
                    Ok(_) => {
                        self.settings_notice = format!(
                            "Без данных Telegram · {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                        append_log(&self.log_path, "Настройки экспортированы в JSON.");
                    }
                    Err(e) => {
                        self.settings_notice = format!("Ошибка записи: {}", e);
                    }
                },
                Err(e) => {
                    self.settings_notice = format!("Ошибка экспорта: {}", e);
                }
            }
        }
    }

    fn import_config_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .pick_file()
        {
            match fs::read_to_string(&path) {
                Ok(raw) => match serde_json::from_str::<Config>(&raw) {
                    Ok(mut imported) => {
                        {
                            let mut st = self.shared.lock().unwrap();
                            if st.is_pairing {
                                self.settings_notice = "Сначала завершите привязку Telegram".into();
                                return;
                            }
                            imported.server_url = st.config.server_url.clone();
                            imported.device_token = st.config.device_token.clone();
                            imported.chat_id = st.config.chat_id.clone();
                            if let Err(e) = save_config(&self.config_path, &imported) {
                                self.settings_notice = format!("Ошибка импорта: {e}");
                                return;
                            }
                            st.config = imported.clone();
                        }
                        self.apply_loaded_config_to_edits(&imported);
                        setup_visuals(ctx, imported.light_theme);
                        request_refresh(&self.status_path);
                        self.settings_notice = "Настройки импортированы и применены".to_string();
                        append_log(&self.log_path, "Настройки импортированы из JSON.");
                    }
                    Err(e) => {
                        self.settings_notice = format!("Неверный формат файла: {}", e);
                    }
                },
                Err(e) => {
                    self.settings_notice = format!("Ошибка чтения: {}", e);
                }
            }
        }
    }
}

fn draw_nav_icon(ui: &mut egui::Ui, tab: Tab, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.4_f32, color);
    let c = rect.center();

    match tab {
        Tab::Home => {
            // Домик
            let pts = [
                egui::pos2(c.x, rect.top() + 2.5),
                egui::pos2(rect.right() - 2.0, c.y),
                egui::pos2(rect.left() + 2.0, c.y),
            ];
            painter.line_segment([egui::pos2(rect.left() + 2.0, c.y + 0.5), pts[0]], stroke);
            painter.line_segment([pts[0], egui::pos2(rect.right() - 2.0, c.y + 0.5)], stroke);
            painter.rect_stroke(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 4.0, c.y),
                    egui::pos2(rect.right() - 4.0, rect.bottom() - 2.0),
                ),
                egui::Rounding::same(1.0),
                stroke,
            );
        }
        Tab::Notifications => {
            // Колокольчик
            painter.circle_stroke(egui::pos2(c.x, c.y - 0.5), 4.2, stroke);
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 3.0, c.y + 3.5),
                    egui::pos2(rect.right() - 3.0, c.y + 3.5),
                ],
                stroke,
            );
        }
        Tab::Logs => {
            // Лист документа
            painter.rect_stroke(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 3.5, rect.top() + 2.0),
                    egui::pos2(rect.right() - 3.5, rect.bottom() - 2.0),
                ),
                egui::Rounding::same(1.5),
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 5.5, rect.top() + 6.0),
                    egui::pos2(rect.right() - 5.5, rect.top() + 6.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 5.5, rect.top() + 9.0),
                    egui::pos2(rect.right() - 6.5, rect.top() + 9.0),
                ],
                stroke,
            );
        }
        Tab::Disks => {
            // Диск / накопитель
            painter.rect_stroke(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 2.5, rect.top() + 3.5),
                    egui::pos2(rect.right() - 2.5, rect.bottom() - 3.5),
                ),
                egui::Rounding::same(2.0),
                stroke,
            );
            painter.circle_filled(egui::pos2(rect.right() - 5.0, c.y + 0.5), 1.4, color);
        }
        Tab::Cleanup => {
            // Метла / очистка
            painter.line_segment(
                [
                    egui::pos2(rect.right() - 3.0, rect.top() + 3.0),
                    egui::pos2(c.x, c.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - 1.0, c.y),
                    egui::pos2(rect.left() + 3.0, rect.bottom() - 3.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 3.0, rect.bottom() - 3.0),
                    egui::pos2(c.x + 2.0, rect.bottom() - 3.0),
                ],
                stroke,
            );
        }
        Tab::Timer => {
            // Часы / таймер
            painter.circle_stroke(c, 5.5, stroke);
            painter.line_segment([c, egui::pos2(c.x, rect.top() + 4.5)], stroke);
            painter.line_segment([c, egui::pos2(c.x + 3.0, c.y + 1.5)], stroke);
        }
        Tab::Settings => {
            // Шестерёнка
            painter.circle_stroke(c, 4.8, stroke);
            painter.circle_filled(c, 1.6, color);
        }
    }
}

#[derive(Clone, Copy)]
enum DashboardAction {
    Page(Tab),
    Drivers,
}

fn driver_summary(status: &RuntimeStatus) -> (&str, bool) {
    let msg = status.driver_status.as_str();
    if !status.driver_updates.is_empty() || msg.starts_with("Доступно: ") {
        return ("Доступно обновление", true);
    }
    let text = if msg.is_empty() {
        "Ожидание проверки"
    } else if msg.starts_with("Обновлений не найдено") {
        "Обновлений нет"
    } else if msg.contains("нет связи с сервером") {
        "Нет связи"
    } else if msg.contains("ошибка ответа сервера") {
        "Ошибка сервера"
    } else if msg.starts_with("Проверка хотфиксов") {
        "Проверка хотфиксов"
    } else {
        msg
    };
    (text, false)
}

fn dashboard(
    ui: &mut egui::Ui,
    p: Palette,
    cfg: &Config,
    status: &RuntimeStatus,
) -> Option<DashboardAction> {
    use DashboardAction::{Drivers, Page};
    let (driver_text, has_update) = driver_summary(status);
    let mut target = None;
    let mode = if cfg.offline_alerts_enabled {
        "24/7"
    } else {
        "Тихий режим"
    };
    let (connection, color) = if cfg.device_token.trim().is_empty() {
        ("Нет привязки", p.muted)
    } else {
        match status.last_heartbeat_ok {
            Some(true) => ("На связи", p.green),
            Some(false) => ("Ошибка сети", p.red),
            None => ("Ожидание", p.muted),
        }
    };
    let left = status
        .shutdown_at_ts
        .saturating_sub(Local::now().timestamp());
    let timer = if left > 0 {
        format_remaining_hms(left)
    } else {
        "Выключен".into()
    };
    let uptime = format_uptime(get_uptime_duration());
    let link = format!("{connection} · {mode}");
    let errors = status.errors_sent_count.to_string();
    let pending = "Ожидание проверки";
    let disks = if status.disks.is_empty() {
        pending.to_owned()
    } else {
        format!(
            "Без ошибок · {} из {}",
            status.disks.iter().filter(|d| d.healthy).count(),
            status.disks.len()
        )
    };
    let computer = [
        ("Имя ПК", cfg.device_name.as_str(), p.text, None),
        ("Сервер", &link, color, Some(Page(Tab::Notifications))),
        ("Без перезагрузки", &uptime, p.text, None),
        (
            "Таймер",
            &timer,
            if left > 0 { p.amber } else { p.muted },
            Some(Page(Tab::Timer)),
        ),
    ];
    let modules = [
        (
            "Отправлено ошибок",
            errors.as_str(),
            p.text,
            Some(Page(Tab::Logs)),
        ),
        (
            "Диски",
            if status.disks.is_empty() && !status.disk_health_summary.is_empty() {
                status.disk_health_summary.as_str()
            } else {
                &disks
            },
            if !status.disk_health_ok {
                p.amber
            } else {
                p.text
            },
            Some(Page(Tab::Disks)),
        ),
        (
            "Драйверы",
            driver_text,
            if has_update { p.red } else { p.text },
            Some(Drivers),
        ),
        (
            "Бэкапы AOMEI",
            if !cfg.aomei_enabled {
                "Отключено"
            } else if status.aomei_status.is_empty() {
                pending
            } else {
                &status.aomei_status
            },
            if cfg.aomei_enabled { p.text } else { p.muted },
            Some(Page(Tab::Settings)),
        ),
    ];
    let cards = [("КОМПЬЮТЕР И СЕАНС", computer), ("МОНИТОРИНГ", modules)];
    let mut draw = |ui: &mut egui::Ui, index: usize| {
        let (title, rows) = cards[index];
        card_frame(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(title)
                    .size(11.5)
                    .strong()
                    .color(p.muted),
            );
            ui.add_space(6.0);
            for (i, (key, value, fg, tab)) in rows.into_iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 32.0),
                    if tab.is_some() {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                if response.hovered() && tab.is_some() {
                    ui.painter().rect_filled(rect, 5.0, p.sec_bg);
                }
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                row.style_mut().interaction.selectable_labels = false;
                if matches!(tab, Some(Drivers)) && has_update {
                    let phase = ui.input(|i| (i.time * 3.0).sin() as f32);
                    let (dot, _) =
                        row.allocate_exact_size(egui::vec2(10.0, 12.0), egui::Sense::hover());
                    row.painter().circle_filled(
                        dot.center(),
                        3.5 + phase * 0.8,
                        p.red.gamma_multiply(0.8 + phase * 0.2),
                    );
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                }
                row.label(egui::RichText::new(key).size(12.5).color(p.muted));
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tab.is_some() {
                        ui.label(egui::RichText::new("›").color(p.muted));
                    }
                    ui.add(
                        egui::Label::new(egui::RichText::new(value).size(13.0).strong().color(fg))
                            .truncate(),
                    );
                });
                if response.clicked() {
                    target = tab;
                }
                response.on_hover_text(value);
            }
        });
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 4.0);
        if ui.available_width() >= 620.0 {
            ui.columns(2, |cols| {
                draw(&mut cols[0], 0);
                draw(&mut cols[1], 1);
            });
        } else {
            draw(ui, 0);
            ui.add_space(8.0);
            draw(ui, 1);
        }
    });
    target
}

fn render_disk_item(ui: &mut egui::Ui, p: Palette, disk: &DiskInfo) {
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            egui::RichText::new(&disk.name)
                .size(15.0)
                .strong()
                .color(p.text),
        );
        let meta = [&disk.media_type, &disk.bus_type, &disk.size_label]
            .into_iter()
            .filter(|v| !v.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                if disk.healthy { p.green } else { p.red },
                &disk.status_label,
            );
            ui.colored_label(p.muted, meta);
        });
    });
}

fn log_line_color(line: &str, p: Palette) -> egui::Color32 {
    let lower = line.to_lowercase();
    if lower.contains("тревога")
        || lower.contains("критическая ошибка")
        || lower.contains("ошибка")
        || lower.contains("не удалось")
        || lower.contains("нет связи")
        || lower.contains("сброшена")
    {
        p.red
    } else if lower.contains("успешно")
        || lower.contains("отправлен")
        || lower.contains("очищено")
        || lower.contains("очищен")
        || lower.contains("обновлены")
        || lower.contains("обновлён")
        || lower.contains("включён")
        || lower.contains("обнаружен новый бэкап")
        || lower.contains("выполнено")
        || lower.contains("скачиваю обновление")
    {
        p.green
    } else {
        p.text
    }
}

fn format_short_event_line(line: &str) -> (String, String) {
    // Ожидаем формат "[YYYY-MM-DD HH:MM:SS] Сообщение"
    if let Some(rest) = line.strip_prefix('[') {
        if let Some(close_idx) = rest.find(']') {
            let ts = &rest[..close_idx];
            let msg = rest[close_idx + 1..].trim();
            let short_time = ts
                .split_whitespace()
                .nth(1)
                .and_then(|t| t.get(..5))
                .unwrap_or(ts);
            return (format!("[{}]", short_time), msg.to_string());
        }
    }
    (String::new(), line.to_string())
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(font_data) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(font_data));
        if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            vec.insert(0, "segoe_ui".to_owned());
        }
    }
    if let Ok(mono_data) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".to_owned(), egui::FontData::from_owned(mono_data));
        if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            vec.insert(0, "consolas".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

fn setup_visuals(ctx: &egui::Context, light: bool) {
    let p = Palette::from_light(light);
    let mut v = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };

    v.panel_fill = p.bg;
    v.window_fill = p.card_bg;
    v.window_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.extreme_bg_color = p.inner_bg;
    v.faint_bg_color = p.inner_bg;
    v.override_text_color = Some(p.text);

    v.widgets.noninteractive.bg_fill = p.card_bg;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.rounding = egui::Rounding::same(8.0);

    v.widgets.inactive.bg_fill = p.sec_bg;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.rounding = egui::Rounding::same(8.0);

    v.widgets.hovered.bg_fill = p.sec_bg;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.muted);
    v.widgets.hovered.rounding = egui::Rounding::same(8.0);

    v.widgets.active.bg_fill = p.primary_bg;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.active.rounding = egui::Rounding::same(8.0);

    v.selection.bg_fill = p.primary_bg;
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.primary_fg);

    ctx.set_visuals(v);
}

fn card_frame(p: Palette) -> egui::Frame {
    egui::Frame::none()
        .fill(p.card_bg)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::same(16.0))
}

fn primary_button(text: &str, p: Palette) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(p.primary_fg).strong())
        .fill(p.primary_bg)
        .rounding(egui::Rounding::same(7.0))
}

fn secondary_button(text: &str, p: Palette) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(p.sec_fg).strong())
        .fill(p.sec_bg)
        .stroke(egui::Stroke::new(1.0_f32, p.sec_border))
        .rounding(egui::Rounding::same(7.0))
}

fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(text)
            .color(egui::Color32::WHITE)
            .strong(),
    )
    .fill(egui::Color32::from_rgb(175, 42, 42))
    .stroke(egui::Stroke::new(
        1.0_f32,
        egui::Color32::from_rgb(210, 65, 65),
    ))
    .rounding(egui::Rounding::same(7.0))
}

fn number_input_with_arrows(
    ui: &mut egui::Ui,
    value_str: &mut String,
    min: u64,
    max: u64,
    step: u64,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        let resp = ui.add(
            egui::TextEdit::singleline(value_str)
                .desired_width(64.0)
                .horizontal_align(egui::Align::Center),
        );

        if resp.changed() {
            value_str.retain(|c| c.is_ascii_digit());
        }

        let current = value_str.parse::<u64>().unwrap_or(min).clamp(min, max);

        if ui.add_sized([24.0, 22.0], egui::Button::new("▼")).clicked() {
            let next = current.saturating_sub(step).max(min);
            *value_str = next.to_string();
        }

        if ui.add_sized([24.0, 22.0], egui::Button::new("▲")).clicked() {
            let next = (current + step).min(max);
            *value_str = next.to_string();
        }
    });
}

fn timer_minutes(value: &str) -> Option<u64> {
    value.parse::<u64>().ok().filter(|m| (1..=1440).contains(m))
}

fn shutdown_label(now: chrono::DateTime<Local>, target: i64) -> String {
    let Some(at) = chrono::DateTime::from_timestamp(target, 0).map(|dt| dt.with_timezone(&Local))
    else {
        return "—".into();
    };
    let when = if at.date_naive() == now.date_naive() {
        "Сегодня"
    } else {
        "Завтра"
    };
    format!("{when} в {}", at.format("%H:%M"))
}

fn clock_badge(ui: &mut egui::Ui, accent: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(60.0, 60.0), egui::Sense::hover());
    let c = rect.center();
    let painter = ui.painter();
    painter.circle_filled(c, 30.0, accent.gamma_multiply(0.1));
    let line = egui::Stroke::new(2.2_f32, accent);
    painter.circle_stroke(c, 17.0, line);
    painter.line_segment([c, c + egui::vec2(0.0, -10.0)], line);
    painter.line_segment([c, c + egui::vec2(8.0, 5.0)], line);
    painter.circle_filled(c, 1.8, accent);
}

impl LuceApp {
    fn update_controls(&mut self, ui: &mut egui::Ui, p: Palette, busy: bool, notice: Option<&str>) {
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(
                egui::RichText::new(format!("Текущая версия  v{CURRENT_VERSION}"))
                    .strong()
                    .color(p.text),
            );
            let label = if busy {
                "Проверка…"
            } else {
                "Проверить сейчас"
            };
            if ui
                .add_enabled(
                    !busy,
                    secondary_button(label, p).min_size(egui::vec2(140.0, 30.0)),
                )
                .clicked()
            {
                self.trigger_manual_update_check();
            }
        });
        ui.add_space(4.0);
        visible_checkbox(
            ui,
            &mut self.edit_check_updates,
            "Проверять обновления при открытии окна",
        );
        if let Some(text) = notice {
            ui.add_space(5.0);
            let failed = text.starts_with("Ошибка");
            ui.colored_label(if failed { p.amber } else { p.green }, text);
            if failed && ui.link("Открыть релизы на GitHub").clicked() {
                open_url(GITHUB_RELEASES_URL);
            }
        }
    }

    fn timer_page(&mut self, ui: &mut egui::Ui, p: Palette) {
        ui.label(
            egui::RichText::new("Таймер выключения")
                .size(22.0)
                .strong()
                .color(p.text),
        );
        ui.add_space(16.0);
        let now = Local::now();
        let remaining = self.status.shutdown_at_ts.saturating_sub(now.timestamp());
        let active = remaining > 0;
        let minutes = timer_minutes(&self.shutdown_custom_mins);
        let accent = if ui.visuals().dark_mode {
            egui::Color32::from_rgb(101, 242, 186)
        } else {
            egui::Color32::from_rgb(0, 115, 80)
        };
        let target = if active {
            Some(self.status.shutdown_at_ts)
        } else {
            minutes.map(|m| now.timestamp() + m as i64 * 60)
        };
        egui::ScrollArea::vertical()
            .id_salt("timer_page")
            .show(ui, |ui| {
                card_frame(p)
                    .inner_margin(egui::Margin::same(22.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            clock_badge(ui, accent);
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.colored_label(
                                    p.muted,
                                    if active {
                                        "Осталось до выключения"
                                    } else {
                                        "Выбранный интервал"
                                    },
                                );
                                let display = if active {
                                    format_remaining_hms(remaining)
                                } else {
                                    minutes
                                        .map(|m| match (m / 60, m % 60) {
                                            (0, m) => format!("{m} мин"),
                                            (h, 0) => format!("{h} ч"),
                                            (h, m) => format!("{h} ч {m} мин"),
                                        })
                                        .unwrap_or_else(|| "—".into())
                                };
                                ui.label(
                                    egui::RichText::new(display)
                                        .size(28.0)
                                        .strong()
                                        .color(p.text),
                                );
                            });
                            if let Some(ts) = target {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(shutdown_label(now, ts))
                                                .size(15.0)
                                                .strong()
                                                .color(accent),
                                        );
                                    },
                                );
                            }
                        });
                        ui.add_space(14.0);
                        ui.separator();
                        ui.add_space(12.0);
                        if active {
                            ui.horizontal(|ui| {
                                ui.colored_label(accent, "Таймер запущен");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_sized(
                                                [162.0, 36.0],
                                                danger_button("Отменить таймер"),
                                            )
                                            .clicked()
                                        {
                                            self.cancel_shutdown_timer();
                                        }
                                    },
                                );
                            });
                        } else {
                            ui.colored_label(p.muted, "ВЫБЕРИТЕ ИНТЕРВАЛ");
                            ui.add_space(6.0);
                            ui.columns(4, |cols| {
                                for (col, (mins, label)) in cols.iter_mut().zip([
                                    (15, "15 мин"),
                                    (30, "30 мин"),
                                    (60, "1 час"),
                                    (120, "2 часа"),
                                ]) {
                                    let button = if minutes == Some(mins) {
                                        egui::Button::new(
                                            egui::RichText::new(label).strong().color(accent),
                                        )
                                        .rounding(7.0)
                                        .fill(accent.gamma_multiply(0.09))
                                        .stroke(egui::Stroke::new(1.0_f32, accent))
                                    } else {
                                        secondary_button(label, p)
                                    };
                                    if col
                                        .add_sized([col.available_width(), 38.0], button)
                                        .clicked()
                                    {
                                        self.shutdown_custom_mins = mins.to_string();
                                    }
                                }
                            });
                            ui.add_space(18.0);
                            ui.colored_label(p.muted, "СВОЙ ИНТЕРВАЛ В МИНУТАХ");
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ui
                                    .add_sized([40.0, 36.0], secondary_button("−", p))
                                    .on_hover_text("Уменьшить на 5 минут")
                                    .clicked()
                                {
                                    self.shutdown_custom_mins =
                                        minutes.unwrap_or(60).saturating_sub(5).max(1).to_string();
                                }
                                let field =
                                    egui::TextEdit::singleline(&mut self.shutdown_custom_mins)
                                        .desired_width(74.0)
                                        .horizontal_align(egui::Align::Center)
                                        .vertical_align(egui::Align::Center)
                                        .font(egui::TextStyle::Monospace);
                                if ui.add_sized([88.0, 36.0], field).changed() {
                                    self.shutdown_custom_mins.retain(|c| c.is_ascii_digit());
                                }
                                if ui
                                    .add_sized([40.0, 36.0], secondary_button("+", p))
                                    .on_hover_text("Увеличить на 5 минут")
                                    .clicked()
                                {
                                    self.shutdown_custom_mins =
                                        (minutes.unwrap_or(60) + 5).min(1440).to_string();
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let parsed = timer_minutes(&self.shutdown_custom_mins);
                                        let start = primary_button("Запустить таймер", p)
                                            .min_size(egui::vec2(166.0, 36.0));
                                        if ui.add_enabled(parsed.is_some(), start).clicked() {
                                            if let Some(m) = parsed {
                                                self.set_shutdown_timer(m);
                                            }
                                        }
                                    },
                                );
                            });
                            if timer_minutes(&self.shutdown_custom_mins).is_none() {
                                ui.colored_label(p.red, "Введите от 1 до 1440 минут.");
                            }
                        }
                    });
                ui.add_space(10.0);
                ui.colored_label(
                    p.muted,
                    "Окно можно закрыть. Таймер продолжит работать в трее.",
                );
                ui.colored_label(p.muted, "Выход из Luce Core отменит выключение.");
            });
    }
}

fn format_remaining_hms(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if h > 0 {
        format!("{:02}:{:02}:{:02}", h, m, sec)
    } else {
        format!("{:02}:{:02}", m, sec)
    }
}

impl eframe::App for LuceApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(250));

        if self.last_refresh.elapsed() >= Duration::from_secs(1) {
            self.status = load_status(&self.status_path);
            self.logs = read_recent_logs(&self.log_path, 200);
            self.last_refresh = Instant::now();
        }

        let (
            cfg,
            is_pairing,
            pairing_status,
            is_sending_test,
            win_toast_recent,
            active_cleanup,
            cleanup_result,
            available_update,
            update_dismissed,
            is_checking_updates,
            update_check_notice,
        ) = {
            let st = self.shared.lock().unwrap();
            let toast_recent = st
                .win_toast_sent_at
                .map(|t| t.elapsed() < Duration::from_secs(2))
                .unwrap_or(false);
            (
                st.config.clone(),
                st.is_pairing,
                st.pairing_status.clone(),
                st.is_sending_test,
                toast_recent,
                st.active_cleanup,
                st.cleanup_result.clone(),
                st.available_update.clone(),
                st.update_dismissed,
                st.is_checking_updates,
                st.update_check_notice.clone(),
            )
        };

        let p = Palette::from_light(cfg.light_theme);
        let is_linked = !cfg.device_token.trim().is_empty();

        // Боковая панель в стиле референса
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(194.0)
            .frame(
                egui::Frame::none()
                    .fill(p.sidebar_bg)
                    .inner_margin(egui::Margin::symmetric(12.0, 16.0))
                    .stroke(egui::Stroke::new(1.0_f32, p.border)),
            )
            .show(ctx, |ui| {
                let nav_group_1 = [
                    (Tab::Home, "Главная"),
                    (Tab::Notifications, "Уведомления"),
                    (Tab::Logs, "Журнал"),
                ];
                let nav_group_2 = [
                    (Tab::Disks, "Диски"),
                    (Tab::Cleanup, "Очистка"),
                    (Tab::Timer, "Таймер"),
                ];

                let mut render_nav_item = |ui: &mut egui::Ui, tab: Tab, label: &str| {
                    let selected = self.active_tab == tab;
                    let fill = if selected {
                        p.primary_bg
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let fg = if selected { p.primary_fg } else { p.text };

                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 34.0),
                        egui::Sense::click(),
                    );
                    if resp.hovered() && !selected {
                        ui.painter()
                            .rect_filled(rect, egui::Rounding::same(8.0), p.sec_bg);
                    }
                    if selected {
                        ui.painter()
                            .rect_filled(rect, egui::Rounding::same(8.0), fill);
                    }

                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect.shrink2(egui::vec2(10.0, 0.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    child.spacing_mut().item_spacing.x = 10.0;
                    draw_nav_icon(&mut child, tab, fg);
                    child.add(
                        egui::Label::new(egui::RichText::new(label).size(13.0).color(fg))
                            .selectable(false),
                    );

                    if resp.clicked() {
                        self.active_tab = tab;
                        self.settings_notice.clear();
                        self.logs_notice.clear();
                    }
                };

                for (tab, label) in nav_group_1 {
                    render_nav_item(ui, tab, label);
                    ui.add_space(2.0);
                }

                ui.add_space(6.0);
                ui.painter().hline(
                    ui.available_rect_before_wrap().x_range(),
                    ui.cursor().top(),
                    egui::Stroke::new(1.0_f32, p.divider),
                );
                ui.add_space(8.0);

                for (tab, label) in nav_group_2 {
                    render_nav_item(ui, tab, label);
                    ui.add_space(2.0);
                }

                ui.add_space(6.0);
                ui.painter().hline(
                    ui.available_rect_before_wrap().x_range(),
                    ui.cursor().top(),
                    egui::Stroke::new(1.0_f32, p.divider),
                );
                ui.add_space(8.0);

                render_nav_item(ui, Tab::Settings, "Настройки");

                // Нижняя часть сайдбара: статус Telegram + Bug Report + тема
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    let bug_btn = egui::Button::new(
                        egui::RichText::new("Bug Report")
                            .size(12.0)
                            .color(p.amber)
                            .strong(),
                    )
                    .fill(p.sec_bg)
                    .stroke(egui::Stroke::new(1.0_f32, p.sec_border))
                    .rounding(egui::Rounding::same(7.0));

                    if ui
                        .add_sized([ui.available_width(), 30.0], bug_btn)
                        .clicked()
                    {
                        self.show_bug_report = !self.show_bug_report;
                    }

                    ui.add_space(6.0);

                    let (tg_dot, tg_label) = if is_linked {
                        (p.green, "Telegram подключён")
                    } else if is_pairing {
                        (p.amber, "Подключение...")
                    } else {
                        (p.gray_dot, "Telegram не подключён")
                    };

                    let tg_resp = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        ui.label(egui::RichText::new("●").size(9.0).color(tg_dot));
                        ui.label(egui::RichText::new(tg_label).size(12.0).color(p.muted));
                    });
                    if tg_resp.response.interact(egui::Sense::click()).clicked() {
                        self.active_tab = Tab::Notifications;
                    }
                });
            });

        // Основная область
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(22.0, 18.0)),
            )
            .show(ctx, |ui| match self.active_tab {
                Tab::Home => {
                    // Заголовок страницы и кнопка Обновить
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Главная")
                                .size(22.0)
                                .strong()
                                .color(p.text),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let is_refreshing_data = self.status.refresh_requested || self.status.refreshing;
                            let refresh_label = if is_refreshing_data {
                                "Обновление..."
                            } else {
                                "↻ Обновить"
                            };
                            if ui
                                .add_enabled_ui(!is_refreshing_data, |ui| {
                                    ui.add_sized(
                                        [104.0, 30.0],
                                        secondary_button(refresh_label, p),
                                    )
                                })
                                .inner
                                .clicked()
                            {
                                self.trigger_manual_refresh();
                            }
                        });
                    });

                    ui.add_space(16.0);

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            match dashboard(ui,p,&cfg,&self.status){
                                Some(DashboardAction::Page(tab))=>self.active_tab=tab,
                                Some(DashboardAction::Drivers)=>{self.driver_notice.clear();self.show_drivers=true;}
                                None=>{}
                            }
                            ui.add_space(12.0);
                            // Нижняя карточка: ПОСЛЕДНИЕ СОБЫТИЯ
                            card_frame(p).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    egui::RichText::new("ПОСЛЕДНИЕ СОБЫТИЯ")
                                        .size(11.0)
                                        .strong()
                                        .color(p.muted),
                                );
                                ui.add_space(10.0);

                                let recent: Vec<&String> = self
                                    .logs
                                    .iter()
                                    .rev()
                                    .take(4)
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .rev()
                                    .collect();

                                if recent.is_empty() {
                                    ui.label(
                                        egui::RichText::new("Событий пока нет.")
                                            .size(12.5)
                                            .color(p.muted),
                                    );
                                } else {
                                    for (idx, line) in recent.iter().enumerate() {
                                        if idx > 0 {
                                            ui.add_space(6.0);
                                        }
                                        let (time_tag, msg_text) = format_short_event_line(line);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            if !time_tag.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(time_tag)
                                                        .monospace()
                                                        .size(12.0)
                                                        .color(p.muted),
                                                );
                                            }
                                            ui.add(egui::Label::new(egui::RichText::new(msg_text).size(12.5).color(p.text)).wrap());
                                        });
                                    }
                                }
                            });
                        });
                }

                Tab::Notifications => {
                    ui.label(
                        egui::RichText::new("Уведомления")
                            .size(22.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.add_space(16.0);

                    card_frame(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("TELEGRAM И WINDOWS")
                                    .size(11.0)
                                    .strong()
                                    .color(p.muted),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (sc, st_txt) = if is_linked {
                                        (p.green, "TELEGRAM ПОДКЛЮЧЁН")
                                    } else if is_pairing {
                                        (p.amber, "ПОДКЛЮЧЕНИЕ...")
                                    } else {
                                        (p.red, "TELEGRAM ОТКЛЮЧЁН")
                                    };
                                    ui.label(
                                        egui::RichText::new(st_txt)
                                            .size(11.0)
                                            .strong()
                                            .color(sc),
                                    );
                                    ui.label(egui::RichText::new("●").size(10.0).color(sc));
                                },
                            );
                        });

                        ui.add_space(12.0);

                        let win_test_label = if win_toast_recent {
                            "Отправлено!"
                        } else {
                            "Тест уведомлений Windows"
                        };

                        if !is_linked {
                            ui.label(
                                egui::RichText::new(
                                    "Нажми «Подключить Telegram» — откроется бот, нажми там «Запустить» (Start), и всё настроится само.",
                                )
                                .color(p.muted),
                            );
                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                let btn_text = if is_pairing {
                                    "Ожидание Telegram..."
                                } else {
                                    "Подключить Telegram"
                                };
                                if ui
                                    .add_enabled_ui(!is_pairing, |ui| {
                                        ui.add_sized([180.0, 32.0], primary_button(btn_text, p))
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.start_pairing();
                                }

                                if ui
                                    .add_sized([200.0, 32.0], secondary_button(win_test_label, p))
                                    .clicked()
                                {
                                    self.send_windows_test();
                                }
                            });
                            if !pairing_status.is_empty() {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(&pairing_status)
                                        .size(12.0)
                                        .color(p.muted),
                                );
                            }
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                let tg_test_label = if is_sending_test {
                                    "Отправка..."
                                } else {
                                    "Тест Telegram"
                                };
                                if ui
                                    .add_enabled_ui(!is_sending_test, |ui| {
                                        ui.add_sized(
                                            [145.0, 32.0],
                                            primary_button(tg_test_label, p),
                                        )
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.send_telegram_test();
                                }

                                if ui
                                    .add_sized([200.0, 32.0], secondary_button(win_test_label, p))
                                    .clicked()
                                {
                                    self.send_windows_test();
                                }

                                if ui
                                    .add_sized(
                                        [160.0, 32.0],
                                        danger_button("Отвязать Telegram"),
                                    )
                                    .clicked()
                                {
                                    let (old_url, old_token) = {
                                        let mut st = self.shared.lock().unwrap();
                                        let u = st.config.server_url.clone();
                                        let t = st.config.device_token.clone();
                                        st.config.device_token.clear();
                                        st.config.chat_id.clear();
                                        if let Err(e) = save_config(&self.config_path, &st.config) {
                                            st.config = cfg.clone();
                                            crate::report_error(&e);
                                            return;
                                        }
                                        st.pairing_status.clear();
                                        request_refresh(&self.status_path);
                                        (u, t)
                                    };
                                    append_log(
                                        &self.log_path,
                                        "Привязка Telegram сброшена пользователем.",
                                    );
                                    let log_p = self.log_path.clone();
                                    thread::spawn(move || {
                                        send_unlink(&old_url, &old_token, &log_p);
                                    });
                                }
                            });
                        }
                    });
                }

                Tab::Disks => self.disks_page(ui,p),
                Tab::Cleanup => self.cleanup_page(ui,p,active_cleanup,cleanup_result),
                Tab::Timer => self.timer_page(ui,p),

                Tab::Logs => {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Журнал")
                                .size(22.0)
                                .strong()
                                .color(p.text),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_sized(
                                    [180.0, 28.0],
                                    secondary_button("Очистить логи и ошибки", p),
                                )
                                .clicked()
                            {
                                self.clear_logs_and_errors();
                            }

                            ui.add_space(6.0);

                            if ui
                                .add_sized(
                                    [205.0, 28.0],
                                    primary_button("Сохранить в .txt на Рабочий стол", p),
                                )
                                .clicked()
                            {
                                self.save_logs_to_desktop();
                            }
                        });
                    });

                    if !self.logs_notice.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(&self.logs_notice)
                                .size(12.0)
                                .color(p.green),
                        );
                    }

                    ui.add_space(12.0);

                    card_frame(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_height(ui.available_height());
                        egui::ScrollArea::vertical()
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for line in &self.logs {
                                    ui.label(
                                        egui::RichText::new(line)
                                            .monospace()
                                            .size(12.0)
                                            .color(log_line_color(line, p)),
                                    );
                                }
                            });
                    });
                }

                Tab::Settings => {
                    self.settings_header(ui,ctx,p,&cfg);
                    ui.add_space(14.0);

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                card_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("ОСНОВНЫЕ ПАРАМЕТРЫ")
                                            .size(11.0)
                                            .strong()
                                            .color(p.muted),
                                    );
                                    ui.add_space(10.0);

                                    egui::Grid::new("settings_grid")
                                        .num_columns(2)
                                        .spacing([20.0, 8.0])
                                        .show(ui, |ui| {
                                            ui.label("Имя компьютера:");
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.edit_device_name,
                                                )
                                                .desired_width(290.0),
                                            );
                                            ui.end_row();

                                            ui.label("Проверка связи (мин):");
                                            number_input_with_arrows(
                                                ui,
                                                &mut self.edit_heartbeat_str,
                                                1,
                                                1440,
                                                5,
                                            );
                                            ui.end_row();

                                            ui.label("Поиск критических ошибок (сек):");
                                            number_input_with_arrows(
                                                ui,
                                                &mut self.edit_sentinel_str,
                                                15,
                                                3600,
                                                15,
                                            );
                                            ui.end_row();
                                        });

                                    ui.add_space(10.0);

                                    visible_checkbox(ui,
                                        &mut self.edit_silent_mode,
                                        "Тихий режим (без уведомлений о пропаже связи)",
                                    );

                                    let prev_autostart = self.autostart_enabled;
                                    visible_checkbox(ui,
                                        &mut self.autostart_enabled,
                                        "Запускать Luce Core вместе с Windows (тихо в трей)",
                                    );
                                    if self.autostart_enabled != prev_autostart {
                                        match autostart::set_enabled(self.autostart_enabled) {
                                            Ok(_) => {
                                                let msg = if self.autostart_enabled {
                                                    "Автозапуск с Windows включён."
                                                } else {
                                                    "Автозапуск с Windows выключен."
                                                };
                                                self.settings_notice = msg.to_string();
                                                append_log(&self.log_path, msg);
                                            }
                                            Err(e) => {
                                                self.autostart_enabled = prev_autostart;
                                                self.settings_notice = e;
                                            }
                                        }
                                    }

                                    self.update_controls(ui,p,is_checking_updates,update_check_notice.as_deref());
                                });

                                ui.add_space(10.0);

                                card_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("ПРОВЕРКА ОБНОВЛЕНИЙ ДРАЙВЕРОВ")
                                            .size(11.0)
                                            .strong()
                                            .color(p.muted),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Обнаружено на ПК: {}",
                                            self.status.detected_drivers
                                        ))
                                        .size(12.0)
                                        .color(p.muted),
                                    );
                                    ui.add_space(8.0);
                                    egui::Grid::new("drivers_checks_grid")
                                        .num_columns(2)
                                        .spacing([28.0, 6.0])
                                        .show(ui, |ui| {
                                            visible_checkbox(ui,
                                                &mut self.edit_track_nv_gpu,
                                                "NVIDIA видеодрайвер",
                                            );
                                            visible_checkbox(ui,
                                                &mut self.edit_track_intel_chip,
                                                "Intel чипсет драйвер",
                                            );
                                            ui.end_row();
                                            visible_checkbox(ui,
                                                &mut self.edit_track_amd_gpu,
                                                "AMD видеодрайвер",
                                            );
                                            visible_checkbox(ui,
                                                &mut self.edit_track_amd_chip,
                                                "AMD чипсет драйвер",
                                            );
                                            ui.end_row();
                                        });
                                    ui.add_space(8.0);
                                    visible_checkbox(ui,
                                        &mut self.edit_driver_delay_3d,
                                        "Отложить на 3 дня после выхода (проверка на хотфиксы)",
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Куда присылать:")
                                                .color(p.muted),
                                        );
                                        visible_checkbox(ui,
                                            &mut self.edit_driver_win,
                                            "Уведомление Windows",
                                        );
                                        visible_checkbox(ui, &mut self.edit_driver_tg, "Telegram бот");
                                    });
                                });

                                ui.add_space(10.0);

                                card_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("НАКОПИВШАЯСЯ УСТАЛОСТЬ WINDOWS")
                                            .size(11.0)
                                            .strong()
                                            .color(p.muted),
                                    );
                                    ui.add_space(8.0);
                                    visible_checkbox(ui,
                                        &mut self.edit_uptime_enabled,
                                        "Напоминать о перезагрузке при долгой работе без рестарта",
                                    );
                                    if self.edit_uptime_enabled {
                                        ui.add_space(8.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                "Напоминать, если без перезагрузки больше (дней):",
                                            );
                                            number_input_with_arrows(
                                                ui,
                                                &mut self.edit_uptime_days_str,
                                                1,
                                                60,
                                                1,
                                            );
                                        });
                                        ui.add_space(8.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("Куда присылать:")
                                                    .color(p.muted),
                                            );
                                            visible_checkbox(ui,
                                                &mut self.edit_uptime_win,
                                                "Уведомление Windows",
                                            );
                                            visible_checkbox(ui, &mut self.edit_uptime_tg, "Telegram бот");
                                        });
                                    }
                                });

                                ui.add_space(10.0);

                                card_frame(p).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("КОНТРОЛЬ БЭКАПОВ (AOMEI BACKUPPER)")
                                            .size(11.0)
                                            .strong()
                                            .color(p.muted),
                                    );
                                    ui.add_space(8.0);
                                    visible_checkbox(ui,
                                        &mut self.edit_aomei_enabled,
                                        "Следить за папкой резервных копий AOMEI (.adi / .afi)",
                                    );
                                    if self.edit_aomei_enabled {
                                        ui.add_space(8.0);
                                        egui::Grid::new("aomei_grid")
                                            .num_columns(2)
                                            .spacing([20.0, 10.0])
                                            .show(ui, |ui| {
                                                ui.label("Папка с бэкапами:");
                                                ui.horizontal(|ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(
                                                            &mut self.edit_aomei_dir,
                                                        )
                                                        .hint_text("Не выбрана")
                                                        .desired_width(220.0),
                                                    );
                                                    if ui
                                                        .add_sized(
                                                            [120.0, 24.0],
                                                            secondary_button("Выбрать папку...", p),
                                                        )
                                                        .clicked()
                                                    {
                                                        if let Some(folder) =
                                                            rfd::FileDialog::new().pick_folder()
                                                        {
                                                            self.edit_aomei_dir = folder
                                                                .to_string_lossy()
                                                                .to_string();
                                                        }
                                                    }
                                                });
                                                ui.end_row();
                                                ui.label("Напоминать, если нет копии (дней):");
                                                number_input_with_arrows(
                                                    ui,
                                                    &mut self.edit_aomei_days_str,
                                                    1,
                                                    90,
                                                    1,
                                                );
                                                ui.end_row();
                                            });
                                    }
                                });

                                ui.add_space(12.0);

                                self.json_panel(ui,ctx,p);
                                ui.add_space(12.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add_sized(
                                            [165.0, 32.0],
                                            primary_button("Сохранить настройки", p),
                                        )
                                        .clicked()
                                    {
                                        let clean_name = self.edit_device_name.trim().to_string();
                                        let hb_val = self
                                            .edit_heartbeat_str
                                            .parse::<u64>()
                                            .unwrap_or(60)
                                            .clamp(1, 1440);
                                        let sent_val = self
                                            .edit_sentinel_str
                                            .parse::<u64>()
                                            .unwrap_or(60)
                                            .clamp(15, 3600);
                                        let days_val = self
                                            .edit_aomei_days_str
                                            .parse::<u64>()
                                            .unwrap_or(7)
                                            .clamp(1, 90);
                                        let uptime_days_val = self
                                            .edit_uptime_days_str
                                            .parse::<u64>()
                                            .unwrap_or(10)
                                            .clamp(1, 60);

                                        self.edit_heartbeat_str = hb_val.to_string();
                                        self.edit_sentinel_str = sent_val.to_string();
                                        self.edit_aomei_days_str = days_val.to_string();
                                        self.edit_uptime_days_str = uptime_days_val.to_string();

                                        if !clean_name.is_empty() {
                                            let cfg_to_sync = {
                                                let mut st = self.shared.lock().unwrap();
                                                let previous = st.config.clone();
                                                st.config.device_name = clean_name;
                                                st.config.heartbeat_interval_minutes = hb_val;
                                                st.config.sentinel_check_seconds = sent_val;
                                                st.config.offline_alerts_enabled =
                                                    !self.edit_silent_mode;
                                                st.config.check_updates_enabled =
                                                    self.edit_check_updates;

                                                st.config.uptime_alert_enabled =
                                                    self.edit_uptime_enabled;
                                                st.config.uptime_max_days = uptime_days_val;
                                                st.config.uptime_notify_windows =
                                                    self.edit_uptime_win;
                                                st.config.uptime_notify_telegram =
                                                    self.edit_uptime_tg;

                                                st.config.track_nvidia_gpu = self.edit_track_nv_gpu;
                                                st.config.track_amd_gpu = self.edit_track_amd_gpu;
                                                st.config.track_intel_chipset =
                                                    self.edit_track_intel_chip;
                                                st.config.track_amd_chipset =
                                                    self.edit_track_amd_chip;
                                                st.config.driver_delay_3_days =
                                                    self.edit_driver_delay_3d;
                                                st.config.driver_notify_windows =
                                                    self.edit_driver_win;
                                                st.config.driver_notify_telegram =
                                                    self.edit_driver_tg;

                                                st.config.aomei_enabled = self.edit_aomei_enabled;
                                                st.config.aomei_backup_dir =
                                                    self.edit_aomei_dir.trim().to_string();
                                                st.config.aomei_max_age_days = days_val;

                                                match save_config(&self.config_path, &st.config) {
                                                    Ok(_) => {
                                                        self.settings_notice =
                                                            "Настройки сохранены".to_string();
                                                        append_log(
                                                            &self.log_path,
                                                            "Настройки обновлены через интерфейс.",
                                                        );
                                                        Some(st.config.clone())
                                                    }
                                                    Err(e) => {
                                                        st.config = previous;
                                                        self.settings_notice =
                                                            format!("Ошибка сохранения: {}", e);
                                                        None
                                                    }
                                                }
                                            };

                                            if cfg_to_sync.is_some() {
                                                request_refresh(&self.status_path);
                                            }
                                        } else {
                                            self.settings_notice = "Введите имя ПК".into();
                                        }
                                    }

                                    if !self.settings_notice.is_empty() {
                                        ui.label(
                                            egui::RichText::new(&self.settings_notice)
                                                .size(12.0)
                                                .color(p.green),
                                        );
                                    }
                                });
                            });
                        });
                }
            });

        // Окно уведомления об обновлении с GitHub
        if let Some(ref upd) = available_update {
            if !update_dismissed {
                egui::Window::new("Доступно обновление")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .fixed_size([380.0, 200.0])
                    .show(ctx, |ui| {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "Вышла новая версия Luce Core v{} (установлена v{})",
                                upd.latest_version, CURRENT_VERSION
                            ))
                            .strong()
                            .size(13.0)
                            .color(p.text),
                        );

                        if !upd.release_notes.is_empty() {
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .max_height(85.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(&upd.release_notes)
                                            .size(12.0)
                                            .color(p.muted),
                                    );
                                });
                        } else {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(
                                    "Рекомендуется обновиться для получения новых функций и исправлений.",
                                )
                                .size(12.0)
                                .color(p.muted),
                            );
                        }

                        ui.add_space(12.0);

                        ui.horizontal(|ui| {
                            if ui
                                .add_sized([175.0, 32.0], primary_button("Скачать на GitHub", p))
                                .clicked()
                            {
                                open_url(GITHUB_RELEASES_URL);
                                self.shared.lock().unwrap().update_dismissed = true;
                            }

                            ui.add_space(8.0);

                            if ui
                                .add_sized([100.0, 32.0], secondary_button("Позже", p))
                                .clicked()
                            {
                                self.shared.lock().unwrap().update_dismissed = true;
                            }
                        });
                    });
            }
        }

        // Модальное окно Bug Report
        if self.show_drivers {
            self.driver_dialog(ctx, p);
        }
        if self.show_bug_report {
            let mut open = self.show_bug_report;
            egui::Window::new("Bug Report")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([360.0, 210.0])
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "Нашли ошибку или есть предложение по Luce Core? Свяжитесь с разработчиком:",
                        )
                        .color(p.muted),
                    );
                    ui.add_space(14.0);

                    if ui
                        .add_sized(
                            [ui.available_width(), 34.0],
                            primary_button("Telegram: @zetrale", p),
                        )
                        .clicked()
                    {
                        open_url("https://t.me/zetrale");
                    }

                    ui.add_space(8.0);

                    if ui
                        .add_sized(
                            [ui.available_width(), 34.0],
                            secondary_button("GitHub Issues: zetrale/luce-core", p),
                        )
                        .clicked()
                    {
                        open_url("https://github.com/zetrale/luce-core/issues");
                    }

                    ui.add_space(8.0);

                    if ui
                        .add_sized(
                            [ui.available_width(), 34.0],
                            secondary_button("Почта: a.galimov901@gmail.com", p),
                        )
                        .clicked()
                    {
                        open_url(
                            "mailto:a.galimov901@gmail.com?subject=Luce%20Core%20Bug%20Report",
                        );
                    }
                });
            self.show_bug_report = open;
        }
    }
}

const WINDOW_SIZE: egui::Vec2 = egui::vec2(1080.0, 760.0);

fn fit_window(work_area: egui::Vec2, dpi: u32) -> egui::Vec2 {
    let logical = work_area * (96.0 / dpi.max(96) as f32);
    // Reserve room for the native title bar, borders and a little desktop margin.
    (logical - egui::vec2(32.0, 64.0))
        .max(egui::vec2(1.0, 1.0))
        .min(WINDOW_SIZE)
        .floor()
}

fn startup_viewport() -> egui::ViewportBuilder {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForSystem, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};

    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // Query both values in physical pixels before winit sets up DPI awareness.
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE) };
    let dpi = unsafe { GetDpiForSystem() };
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, std::ptr::addr_of_mut!(area).cast(), 0)
    };
    if !previous.is_null() {
        unsafe { SetThreadDpiAwarenessContext(previous) };
    }
    let size = if ok != 0 && area.right > area.left && area.bottom > area.top {
        let work = egui::vec2(
            (area.right - area.left) as f32,
            (area.bottom - area.top) as f32,
        );
        fit_window(work, dpi)
    } else {
        WINDOW_SIZE
    };
    egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_resizable(false)
        .with_maximize_button(false)
        .with_title("Luce Core")
        .with_icon(crate::icon::window_icon())
}

pub fn run_ui(exit: Option<crate::exit_signal::ExitSignal>) -> eframe::Result<()> {
    if exit.as_ref().is_some_and(|e| e.wait(0).unwrap_or(false)) {
        return Ok(());
    }
    let cfg = match load_or_create_config(&get_app_dir().join("config.json")) {
        Ok((cfg, _)) => cfg,
        Err(e) => {
            crate::report_error(&format!("Ошибка config.json: {e}"));
            return Ok(());
        }
    };
    let options = eframe::NativeOptions {
        viewport: startup_viewport(),
        centered: true,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "Luce Core",
        options,
        Box::new(move |cc| {
            if let Some(signal) = exit {
                let ctx = cc.egui_ctx.clone();
                thread::Builder::new()
                    .name("tray-exit".into())
                    .spawn(move || {
                        let result = signal.wait(u32::MAX);
                        drop(signal);
                        match result {
                            Ok(true) => {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                ctx.request_repaint();
                                // A native file dialog can block the egui event loop.
                                // Limit the fallback to this UI process only.
                                thread::sleep(Duration::from_secs(3));
                                std::process::exit(0);
                            }
                            Err(e) => append_log(
                                &get_app_dir().join("luce-core.log"),
                                &format!("Ошибка ожидания выхода: {e}"),
                            ),
                            Ok(false) => {}
                        }
                    })?;
            }
            Ok(Box::new(LuceApp::new(cc, cfg)))
        }),
    )
}

impl LuceApp {
    fn disks_page(&mut self, ui: &mut egui::Ui, p: Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Диски")
                    .size(22.0)
                    .strong()
                    .color(p.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.status.disks.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("Накопителей: {}", self.status.disks.len()))
                            .size(12.0)
                            .color(p.muted),
                    );
                }
            });
        });
        ui.add_space(16.0);

        egui::ScrollArea::vertical()
            .id_salt("disk_scroll")
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let busy = self.status.refreshing || self.status.refresh_requested;
                    if ui
                        .add_enabled(
                            !busy,
                            secondary_button(
                                if busy {
                                    "Обновление…"
                                } else {
                                    "Обновить данные"
                                },
                                p,
                            )
                            .min_size(egui::vec2(138.0, 30.0)),
                        )
                        .clicked()
                    {
                        self.trigger_manual_refresh();
                    }
                    if !self.status.disks_checked.is_empty() {
                        ui.colored_label(
                            p.muted,
                            format!("Проверка {}", self.status.disks_checked),
                        );
                    }
                });
                ui.add_space(8.0);
                if !self.status.volumes.is_empty() {
                    card_frame(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.colored_label(p.muted, "ЛОКАЛЬНЫЕ ТОМА");
                        for volume in &self.status.volumes {
                            let used = volume.total.saturating_sub(volume.free);
                            let fraction = used as f32 / volume.total.max(1) as f32;
                            let color = if fraction >= 0.95 {
                                p.red
                            } else if fraction >= 0.85 {
                                p.amber
                            } else {
                                p.green
                            };
                            ui.add_space(5.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.strong(&volume.drive);
                                ui.colored_label(
                                    color,
                                    format!("Свободно {}", format_bytes(volume.free)),
                                );
                                ui.colored_label(
                                    p.muted,
                                    format!(
                                        "Занято {} из {}  ·  {:.0}%",
                                        format_bytes(used),
                                        format_bytes(volume.total),
                                        fraction * 100.0
                                    ),
                                );
                            });
                            ui.add(
                                egui::ProgressBar::new(fraction)
                                    .desired_height(6.0)
                                    .fill(color),
                            );
                        }
                    });
                }
                ui.add_space(12.0);
                ui.colored_label(p.muted, "ФИЗИЧЕСКИЕ НАКОПИТЕЛИ");
                if self.status.disks.is_empty() {
                    ui.label(if self.status.disk_health_summary.is_empty() {
                        "Сканирование накопителей…"
                    } else {
                        &self.status.disk_health_summary
                    });
                }
                for disk in &self.status.disks {
                    ui.add_space(6.0);
                    render_disk_item(ui, p, disk);
                }
            });
    }
}

impl LuceApp {
    fn cleanup_page(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        active_cleanup: Option<CleanupKind>,
        cleanup_result: Option<(String, bool)>,
    ) {
        ui.label(
            egui::RichText::new("Очистка")
                .size(22.0)
                .strong()
                .color(p.text),
        );
        ui.add_space(16.0);

        egui::ScrollArea::vertical().id_salt("cleanup_scroll").show(ui,|ui|{
                        let busy=active_cleanup.is_some();
                        card_frame(p).show(ui,|ui|{
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui|{
                                let label=if active_cleanup==Some(CleanupKind::Scan){"Поиск файлов…"}else{"Оценить объём"};
                                if ui.add_enabled(!busy,secondary_button(label,p).min_size(egui::vec2(130.0,30.0))).clicked(){
                                    self.selected.fill(false);
                                    self.trigger_cleanup(CleanupKind::Scan);
                                }
                                ui.colored_label(p.muted,"Только файлы старше 7 дней");
                            });
                            ui.add_space(6.0);
                            let preview=self.shared.lock().unwrap().scan.as_ref().map(|s|(s.sizes,s.skipped));
                            if let Some((sizes,skipped))=preview{
                                for (i,name) in CATEGORIES.iter().enumerate(){
                                    ui.separator();
                                    ui.horizontal(|ui|{
                                        ui.add_enabled_ui(!busy && sizes[i]>0,|ui|{visible_checkbox(ui,&mut self.selected[i],name);});
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                                            ui.colored_label(if sizes[i]>0{p.text}else{p.muted},format_bytes(sizes[i]));
                                        });
                                    });
                                }
                                if skipped>0{ui.colored_label(p.amber,format!("Не удалось проверить объектов: {skipped}"));}
                                let bytes=self.shared.lock().unwrap().scan.as_ref().map_or(0,|s|s.selected_bytes(self.selected));
                                ui.add_space(10.0);
                                let label=if matches!(active_cleanup,Some(CleanupKind::Cache(_))){"Удаление…".to_string()}else{format!("Удалить выбранное · {}",format_bytes(bytes))};
                                if ui.add_enabled(!busy && bytes>0,primary_button(&label,p).min_size(egui::vec2(190.0,32.0))).clicked(){
                                    let confirmed=rfd::MessageDialog::new().set_title("Подтвердите очистку")
                                        .set_description(format!("Удалить выбранные файлы без корзины? Объём до {}. Изменённые и недоступные файлы будут пропущены.",format_bytes(bytes)))
                                        .set_buttons(rfd::MessageButtons::YesNo).show();
                                    if confirmed==rfd::MessageDialogResult::Yes{self.trigger_cleanup(CleanupKind::Cache(self.selected));}
                                }
                            }else{
                                ui.label(if matches!(active_cleanup,Some(CleanupKind::Cache(_))){"Очистка выбранных файлов…"}else{"Проверьте временные файлы, дампы сбоев, эскизы, шейдеры и веб-кэш Chrome и Edge. После оценки выберите категории для удаления."});
                            }
                            ui.add_space(6.0);
                            ui.colored_label(p.muted,"Перед очисткой закройте браузеры и игры.");
                            egui::Frame::none().fill(p.red.gamma_multiply(0.09)).rounding(6.0).inner_margin(10.0).show(ui,|ui|{
                                ui.label(egui::RichText::new("После удаления кэша некоторые игры будут заново компилировать шейдеры. Первый запуск может занять больше времени.").strong().color(p.red));
                            });
                            if let Some((ref message,ok))=cleanup_result{ui.colored_label(if ok{p.green}else{p.amber},message);}
                        });
                        ui.add_space(10.0);
                        card_frame(p).show(ui,|ui|{
                            ui.set_width(ui.available_width());
                            ui.colored_label(p.muted,"СРЕДСТВА WINDOWS");
                            ui.label("В разделе «Временные файлы» можно проверить старые обновления и предыдущие установки Windows.");ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui|{
                                if ui.add_enabled(!busy,secondary_button("Хранилище Windows",p).min_size(egui::vec2(158.0,30.0))).clicked(){self.trigger_cleanup(CleanupKind::WindowsUpdate);}
                                if ui.add_enabled(!busy,secondary_button("Очистить корзину…",p).min_size(egui::vec2(154.0,30.0))).clicked(){self.trigger_cleanup(CleanupKind::RecycleBin);}
                            });
                        });
                    });
    }
}

impl LuceApp {
    fn settings_header(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        p: Palette,
        cfg: &Config,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Настройки")
                    .size(22.0)
                    .strong()
                    .color(p.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if cfg.light_theme {
                    "Тёмная тема"
                } else {
                    "Светлая тема"
                };
                if ui
                    .add_sized([132.0, 30.0], secondary_button(label, p))
                    .clicked()
                {
                    let mut st = self.shared.lock().unwrap();
                    let mut next = st.config.clone();
                    next.light_theme = !next.light_theme;
                    match save_config(&self.config_path, &next) {
                        Ok(()) => {
                            setup_visuals(ctx, next.light_theme);
                            st.config = next;
                            ctx.request_repaint();
                        }
                        Err(e) => self.settings_notice = format!("Не удалось сохранить тему: {e}"),
                    }
                }
            });
        });
    }
}

fn visible_checkbox(ui: &mut egui::Ui, checked: &mut bool, label: &str) {
    let response = ui.checkbox(checked, label);
    let (_, rect) = ui.spacing().icon_rectangles(response.rect);
    let p = Palette::from_light(!ui.visuals().dark_mode);
    let fill = if *checked { p.primary_bg } else { p.inner_bg };
    let border = if *checked || response.hovered() {
        p.text
    } else {
        p.muted
    };
    let painter = ui.painter();
    painter.rect(rect, 3.0, fill, egui::Stroke::new(1.4_f32, border));
    if *checked {
        let point = |x: f32, y: f32| {
            egui::pos2(
                rect.left() + rect.width() * x,
                rect.top() + rect.height() * y,
            )
        };
        painter.add(egui::Shape::line(
            vec![point(0.2, 0.51), point(0.42, 0.73), point(0.81, 0.28)],
            egui::Stroke::new(2.2_f32, p.primary_fg),
        ));
    }
}

fn installed_row(entry: &str) -> (&str, &str) {
    let entry = entry.trim();
    for (prefix, label) in [
        ("NVIDIA ", "Видеокарта NVIDIA"),
        ("AMD GPU ", "Видеокарта AMD"),
        ("AMD Chipset ", "Чипсет AMD"),
        ("Intel Chipset ", "Чипсет Intel"),
    ] {
        if let Some(version) = entry.strip_prefix(prefix) {
            return (label, version.trim());
        }
    }
    (entry, "")
}

fn driver_section<'a>(
    ui: &mut egui::Ui,
    p: Palette,
    title: &str,
    rows: impl Iterator<Item = (&'a str, &'a str)>,
) {
    ui.label(egui::RichText::new(title).size(11.0).color(p.muted));
    ui.add_space(3.0);
    egui::Frame::none()
        .fill(p.inner_bg)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .rounding(8.0)
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, (label, value)) in rows.enumerate() {
                if index > 0 {
                    ui.separator();
                }
                if value.is_empty() {
                    ui.label(label);
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(label).color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(value)
                                    .monospace()
                                    .strong()
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                });
            }
        });
    ui.add_space(7.0);
}

impl LuceApp {
    fn driver_dialog(&mut self, ctx: &egui::Context, p: Palette) {
        let mut open = true;
        egui::Window::new("Обновления драйверов")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.add_space(8.0);
                let status = &self.status;
                let (summary, available) = driver_summary(status);
                let tone = if available {
                    p.red
                } else if summary == "Обновлений нет" {
                    p.green
                } else {
                    p.amber
                };
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 12.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, tone);
                    ui.label(
                        egui::RichText::new(summary)
                            .size(15.0)
                            .strong()
                            .color(p.text),
                    );
                });
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("driver_versions")
                    .max_height(232.0)
                    .show(ui, |ui| {
                        if !status.driver_updates.is_empty() {
                            driver_section(
                                ui,
                                p,
                                "ДОСТУПНЫЕ ВЕРСИИ",
                                status.driver_updates.iter().map(|entry| {
                                    let (name, versions) =
                                        entry.split_once('·').unwrap_or((entry, ""));
                                    (name.trim(), versions.trim())
                                }),
                            );
                        } else if let Some(old) = status.driver_status.strip_prefix("Доступно: ")
                        {
                            driver_section(
                                ui,
                                p,
                                "ДОСТУПНЫЕ ВЕРСИИ",
                                old.split(", ").map(|s| (s, "")),
                            );
                        }
                        if !status.driver_waiting.is_empty() {
                            driver_section(
                                ui,
                                p,
                                "ОТЛОЖЕННЫЕ ОБНОВЛЕНИЯ",
                                status.driver_waiting.iter().map(|s| (s.as_str(), "")),
                            );
                        } else if let Some(old) =
                            status.driver_status.strip_prefix("Проверка хотфиксов: ")
                        {
                            driver_section(
                                ui,
                                p,
                                "ОТЛОЖЕННЫЕ ОБНОВЛЕНИЯ",
                                old.split(", ").map(|s| (s, "")),
                            );
                        }
                        if !status.detected_drivers.is_empty()
                            && status.detected_drivers != "Проверка отключена"
                        {
                            driver_section(
                                ui,
                                p,
                                "УСТАНОВЛЕНО",
                                status.detected_drivers.split('·').map(installed_row),
                            );
                        }
                    });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("ПРИЛОЖЕНИЯ ВИДЕОКАРТ")
                        .size(11.0)
                        .color(p.muted),
                );
                ui.add_space(4.0);
                for (name, nvidia) in [("AMD Adrenalin", false), ("NVIDIA App", true)] {
                    if ui
                        .add_sized([ui.available_width(), 32.0], secondary_button(name, p))
                        .clicked()
                    {
                        self.driver_notice = crate::drivers::open_vendor_app(nvidia)
                            .err()
                            .unwrap_or_default();
                    }
                }
                if !self.driver_notice.is_empty() {
                    ui.colored_label(p.red, &self.driver_notice);
                }
                ui.add_space(4.0);
            });
        self.show_drivers = open;
    }

    fn json_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: Palette) {
        card_frame(p).show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui|{
                let width=(ui.available_width()-168.0).max(180.0);
                ui.vertical(|ui|{
                    ui.set_width(width);
                    ui.colored_label(p.muted,"ПЕРЕНОС НАСТРОЕК");
                    ui.add_space(5.0);
                    ui.label("JSON — текстовый формат для хранения настроек. Экспорт сохраняет их в файл, а импорт применяет настройки из файла сразу.");
                    ui.colored_label(p.muted,"Привязка Telegram остаётся на этом компьютере.");
                });
                ui.vertical(|ui|{
                    if ui.add_sized([150.0,32.0],secondary_button("Экспорт JSON",p)).clicked(){self.export_config_dialog();}
                    ui.add_space(4.0);
                    if ui.add_sized([150.0,32.0],secondary_button("Импорт JSON",p)).clicked(){self.import_config_dialog(ctx);}
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_window_fits_work_area() {
        assert_eq!(fit_window(egui::vec2(1920.0, 1040.0), 96), WINDOW_SIZE);
        assert_eq!(
            fit_window(egui::vec2(1366.0, 728.0), 96),
            egui::vec2(1080.0, 664.0)
        );
        assert_eq!(
            fit_window(egui::vec2(1536.0, 960.0), 144),
            egui::vec2(992.0, 576.0)
        );
        let viewport = startup_viewport();
        assert_eq!(viewport.resizable, Some(false));
        assert_eq!(viewport.maximize_button, Some(false));
    }
    #[test]
    fn timer_rejects_invalid_intervals() {
        for bad in ["", "0", "1441", "-1", "12.5", "18446744073709551616"] {
            assert_eq!(timer_minutes(bad), None);
        }
        assert_eq!(timer_minutes("1"), Some(1));
        assert_eq!(timer_minutes("1440"), Some(1440));
    }
    #[test]
    fn timer_preview_handles_midnight() {
        use chrono::TimeZone;
        let now = Local.with_ymd_and_hms(2026, 12, 26, 23, 45, 0).unwrap();
        assert_eq!(shutdown_label(now, now.timestamp() + 60), "Сегодня в 23:46");
        assert_eq!(shutdown_label(now, now.timestamp() + 900), "Завтра в 00:00");
    }
    #[test]
    fn installed_versions_stay_with_their_device() {
        let rows: Vec<_> = "NVIDIA 621.47 · AMD GPU 26.20.31.05 · AMD Chipset 8.11.26.148"
            .split('·')
            .map(installed_row)
            .collect();
        assert_eq!(
            rows,
            [
                ("Видеокарта NVIDIA", "621.47"),
                ("Видеокарта AMD", "26.20.31.05"),
                ("Чипсет AMD", "8.11.26.148")
            ]
        );
        assert_eq!(
            installed_row("Драйверы из списка не найдены"),
            ("Драйверы из списка не найдены", "")
        );
    }
    #[test]
    fn driver_badge_distinguishes_errors_and_updates() {
        let mut st = RuntimeStatus::default();
        assert_eq!(driver_summary(&st), ("Ожидание проверки", false));
        st.driver_status = "Обновлений не найдено (проверено: 2)".into();
        assert_eq!(driver_summary(&st), ("Обновлений нет", false));
        st.driver_status = "AMD (нет связи с сервером)".into();
        assert_eq!(driver_summary(&st), ("Нет связи", false));
        st.driver_status = "Проверка хотфиксов".into();
        assert!(!driver_summary(&st).1);
        st.driver_updates.push("NVIDIA 1 → 2".into());
        assert_eq!(driver_summary(&st), ("Доступно обновление", true));
    }
}

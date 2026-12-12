use crate::aomei::inspect_aomei_status;
use crate::autostart;
use crate::cleaner::{run_cache_cleanup, run_recycle_bin_cleanup, run_windows_update_cleanup};
use crate::config::{
    append_log, get_app_dir, load_or_create_config, load_status, read_recent_logs, save_config,
    save_status, Config, DiskInfo, RuntimeStatus,
};
use crate::drivers::{check_driver_updates, detect_installed_drivers, format_detected_summary};
use crate::icon::generate_luce_icon_rgba;
use crate::network::{
    format_network_error, get_retry, open_url, post_json_retry, send_heartbeat, send_notify,
    send_unlink, PairStartResponse, PairStatusResponse,
};
use crate::smart::check_smart_disks;
use crate::toast::send_windows_toast;
use crate::updater::{
    check_github_update, download_and_apply_update, UpdateInfo, CURRENT_VERSION,
};
use crate::uptime::{format_uptime, get_uptime_duration};
use chrono::Local;
use eframe::egui;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Overview,
    Logs,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum CleanupKind {
    Cache,
    WindowsUpdate,
    RecycleBin,
}

struct UiShared {
    config: Config,
    is_pairing: bool,
    pairing_status: String,
    is_sending_test: bool,
    win_toast_sent_at: Option<Instant>,
    active_cleanup: Option<CleanupKind>,
    cleanup_result: Option<(String, bool)>,
    is_refreshing_data: bool,
    available_update: Option<UpdateInfo>,
    update_dismissed: bool,
    is_updating: bool,
    update_error: String,
}

struct HelpPopup {
    id: &'static str,
    title: &'static str,
    body: &'static str,
    pos: egui::Pos2,
}

struct LuceApp {
    app_dir: PathBuf,
    config_path: PathBuf,
    status_path: PathBuf,
    log_path: PathBuf,
    shared: Arc<Mutex<UiShared>>,
    status: RuntimeStatus,
    logs: Vec<String>,
    detected_drivers_summary: String,
    last_refresh: Instant,
    active_tab: Tab,

    // Автоподстройка окна
    auto_size_frames: u8,
    last_sized_disk_count: usize,
    last_sized_linked: bool,

    // Основные настройки
    edit_device_name: String,
    edit_server_url: String,
    edit_heartbeat_str: String,
    edit_sentinel_str: String,
    edit_silent_mode: bool,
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
    active_help: Option<HelpPopup>,
    help_clicked_this_frame: bool,
}

impl LuceApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        setup_visuals(&cc.egui_ctx);

        let app_dir = get_app_dir();
        let config_path = app_dir.join("config.json");
        let status_path = app_dir.join("status.json");
        let log_path = app_dir.join("luce-core.log");

        let (cfg, _) = load_or_create_config(&config_path);
        let status = load_status(&status_path);
        let logs = read_recent_logs(&log_path, 200);
        let detected = detect_installed_drivers();
        let detected_drivers_summary = format_detected_summary(&detected);

        let edit_device_name = cfg.device_name.clone();
        let edit_server_url = cfg.server_url.clone();
        let edit_heartbeat_str = cfg.heartbeat_interval_minutes.to_string();
        let edit_sentinel_str = cfg.sentinel_check_seconds.to_string();
        let edit_silent_mode = !cfg.offline_alerts_enabled;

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

        let initial_cleanup_res = status
            .last_cache_cleanup
            .clone()
            .map(|s| (s, true));
        let initial_disk_count = status.disks.len();
        let initial_linked = !cfg.device_token.trim().is_empty();
        let retry_hb_on_start = initial_linked && status.last_heartbeat_ok == Some(false);
        let cfg_for_bg = cfg.clone();

        let shared = Arc::new(Mutex::new(UiShared {
            config: cfg,
            is_pairing: false,
            pairing_status: String::new(),
            is_sending_test: false,
            win_toast_sent_at: None,
            active_cleanup: None,
            cleanup_result: initial_cleanup_res,
            is_refreshing_data: false,
            available_update: None,
            update_dismissed: false,
            is_updating: false,
            update_error: String::new(),
        }));

        // В фоне при открытии окна: обновляем S.M.A.R.T., при необходимости перепроверяем связь и релизы GitHub
        let shared_bg = Arc::clone(&shared);
        let status_path_bg = status_path.clone();
        let log_path_bg = log_path.clone();
        thread::spawn(move || {
            let mut st_disk = load_status(&status_path_bg);
            if retry_hb_on_start {
                let ok = send_heartbeat(&cfg_for_bg, &log_path_bg);
                st_disk.last_heartbeat = Some(Local::now().format("%d.%m.%Y %H:%M").to_string());
                st_disk.last_heartbeat_ok = Some(ok);
            }
            check_smart_disks(&cfg_for_bg, &mut st_disk, &log_path_bg);
            save_status(&status_path_bg, &st_disk);

            if let Some(upd) = check_github_update() {
                shared_bg.lock().unwrap().available_update = Some(upd);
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
            detected_drivers_summary,
            last_refresh: Instant::now(),
            active_tab: Tab::Overview,
            auto_size_frames: 3,
            last_sized_disk_count: initial_disk_count,
            last_sized_linked: initial_linked,
            edit_device_name,
            edit_server_url,
            edit_heartbeat_str,
            edit_sentinel_str,
            edit_silent_mode,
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
            active_help: None,
            help_clicked_this_frame: false,
        }
    }

    fn render_help_badge(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        title: &'static str,
        body: &'static str,
    ) {
        let is_open = self.active_help.as_ref().map(|h| h.id == id).unwrap_or(false);
        let bg = if is_open {
            egui::Color32::from_rgb(235, 235, 235)
        } else {
            egui::Color32::from_rgb(36, 36, 36)
        };
        let fg = if is_open {
            egui::Color32::from_rgb(12, 12, 12)
        } else {
            egui::Color32::from_rgb(210, 210, 210)
        };

        let badge = egui::Button::new(egui::RichText::new("!").size(11.0).strong().color(fg))
            .fill(bg)
            .stroke(egui::Stroke::new(
                1.0_f32,
                egui::Color32::from_rgb(85, 85, 85),
            ))
            .rounding(egui::Rounding::same(9.0));

        let resp = ui.add_sized([18.0, 18.0], badge).on_hover_text(body);

        if resp.clicked() {
            self.help_clicked_this_frame = true;
            if is_open {
                self.active_help = None;
            } else {
                let mut pos = resp.rect.left_bottom() + egui::vec2(0.0, 6.0);
                let max_x = ui.ctx().screen_rect().max.x - 340.0;
                if pos.x > max_x {
                    pos.x = max_x.max(16.0);
                }
                self.active_help = Some(HelpPopup {
                    id,
                    title,
                    body,
                    pos,
                });
            }
        }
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
                CleanupKind::Cache => run_cache_cleanup(&log_path),
                CleanupKind::WindowsUpdate => run_windows_update_cleanup(&log_path),
                CleanupKind::RecycleBin => run_recycle_bin_cleanup(&log_path),
            };
            let is_ok = !result.starts_with("Требуются права")
                && !result.starts_with("Не удалось")
                && !result.starts_with("Файлы обновлений заняты");

            let mut disk_st = load_status(&status_path);
            disk_st.last_cache_cleanup = Some(result.clone());
            save_status(&status_path, &disk_st);

            let mut st = shared.lock().unwrap();
            st.cleanup_result = Some((result, is_ok));
            st.active_cleanup = None;
        });
    }

    fn trigger_manual_refresh(&self) {
        let shared = Arc::clone(&self.shared);
        let app_dir = self.app_dir.clone();
        let status_path = self.status_path.clone();
        let log_path = self.log_path.clone();

        let cfg = {
            let mut st = shared.lock().unwrap();
            if st.is_refreshing_data {
                return;
            }
            st.is_refreshing_data = true;
            st.config.clone()
        };

        thread::spawn(move || {
            let mut st_disk = load_status(&status_path);
            if !cfg.device_token.trim().is_empty() {
                let ok = send_heartbeat(&cfg, &log_path);
                st_disk.last_heartbeat = Some(Local::now().format("%d.%m.%Y %H:%M").to_string());
                st_disk.last_heartbeat_ok = Some(ok);
            }
            st_disk.aomei_status = inspect_aomei_status(&cfg);
            check_smart_disks(&cfg, &mut st_disk, &log_path);
            check_driver_updates(&cfg, &app_dir, &mut st_disk, &log_path);
            save_status(&status_path, &st_disk);
            append_log(&log_path, "Данные на главном экране обновлены вручную.");

            shared.lock().unwrap().is_refreshing_data = false;
        });
    }

    fn trigger_self_update(&self, download_url: String) {
        let shared = Arc::clone(&self.shared);
        let app_dir = self.app_dir.clone();
        let log_path = self.log_path.clone();

        {
            let mut st = shared.lock().unwrap();
            if st.is_updating {
                return;
            }
            st.is_updating = true;
            st.update_error.clear();
        }

        thread::spawn(move || {
            append_log(&log_path, "Скачиваю обновление Luce Core с GitHub...");
            match download_and_apply_update(&download_url, &app_dir) {
                Ok(_) => {
                    append_log(&log_path, "Обновление скачано, перезапускаю программу...");
                    std::process::exit(0);
                }
                Err(e) => {
                    append_log(&log_path, &format!("Ошибка автообновления: {}", e));
                    let mut st = shared.lock().unwrap();
                    st.is_updating = false;
                    st.update_error = e;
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

            let start_resp: PairStartResponse =
                match post_json_retry(&start_url, None, payload, 3) {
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
            open_url(&start_resp.bot_url);

            let status_url = format!(
                "{}/pair/status?code={}",
                server_url.trim().trim_end_matches('/'),
                start_resp.code
            );

            for _ in 0..90 {
                thread::sleep(Duration::from_secs(2));
                if let Ok(resp) = get_retry(&status_url, 2) {
                    if let Ok(status) = resp.into_json::<PairStatusResponse>() {
                        if status.linked {
                            if let (Some(chat_id), Some(token)) =
                                (status.chat_id, status.device_token)
                            {
                                let cfg_clone = {
                                    let mut st = shared.lock().unwrap();
                                    st.config.chat_id = chat_id;
                                    st.config.device_token = token;
                                    let _ = save_config(&config_path, &st.config);
                                    st.is_pairing = false;
                                    st.pairing_status = "Telegram успешно подключён".to_string();
                                    st.config.clone()
                                };
                                append_log(&log_path, "Telegram успешно привязан!");
                                let ok = send_heartbeat(&cfg_clone, &log_path);
                                let mut disk_st = load_status(&status_path);
                                disk_st.last_heartbeat =
                                    Some(Local::now().format("%d.%m.%Y %H:%M").to_string());
                                disk_st.last_heartbeat_ok = Some(ok);
                                save_status(&status_path, &disk_st);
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
                "🟢 <b>TEST</b>  ·  <b>{}</b>  ·  <code>{}</code>

Связь с Luce Core работает исправно.",
                cfg.device_name, now
            );
            send_notify(&cfg, &log_path, &msg);
            shared.lock().unwrap().is_sending_test = false;
        });
    }

    fn send_windows_test(&self) {
        send_windows_toast(
            &self.app_dir,
            "Luce Core — Тест уведомлений",
            "Всплывающие уведомления Windows работают исправно.",
        );
        append_log(&self.log_path, "Отправлено тестовое уведомление Windows.");
        self.shared.lock().unwrap().win_toast_sent_at = Some(Instant::now());
    }

    fn clear_logs_and_errors(&mut self) {
        let _ = fs::write(&self.log_path, "");
        self.logs.clear();
        self.status.errors_sent_count = 0;
        save_status(&self.status_path, &self.status);
        self.logs_notice = "Логи и счётчик ошибок очищены".to_string();
    }

    fn save_logs_to_desktop(&mut self) {
        let desktop_dir = std::env::var("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Desktop"))
            .unwrap_or_else(|_| get_app_dir());

        let filename = format!(
            "luce-core-logs-{}.txt",
            Local::now().format("%Y-%m-%d_%H-%M")
        );
        let dest = desktop_dir.join(&filename);
        let content = fs::read_to_string(&self.log_path).unwrap_or_default();

        match fs::write(&dest, content) {
            Ok(_) => {
                self.logs_notice = format!("Сохранено на Рабочий стол: {}", filename);
            }
            Err(e) => {
                self.logs_notice = format!("Ошибка сохранения: {}", e);
            }
        }
    }
}

fn render_disk_item(ui: &mut egui::Ui, disk: &DiskInfo) {
    let accent = if disk.healthy {
        egui::Color32::from_rgb(74, 222, 128)
    } else {
        egui::Color32::from_rgb(248, 113, 113)
    };
    let border_col = if disk.healthy {
        egui::Color32::from_rgb(32, 32, 32)
    } else {
        egui::Color32::from_rgb(150, 45, 45)
    };

    let mut meta_parts = Vec::new();
    if !disk.bus_type.is_empty() && !disk.media_type.is_empty() {
        meta_parts.push(format!("{} {}", disk.bus_type, disk.media_type));
    } else if !disk.media_type.is_empty() {
        meta_parts.push(disk.media_type.clone());
    } else if !disk.bus_type.is_empty() {
        meta_parts.push(disk.bus_type.clone());
    }
    if !disk.size_label.is_empty() {
        meta_parts.push(disk.size_label.clone());
    }
    if let Some(temp) = disk.temperature {
        meta_parts.push(format!("{}°C", temp));
    }

    let mut tooltip_lines = vec![format!("Накопитель: {}", disk.name)];
    if !meta_parts.is_empty() {
        tooltip_lines.push(format!("Параметры: {}", meta_parts.join(" · ")));
    }
    if let Some(hours) = disk.power_on_hours {
        tooltip_lines.push(format!("Время наработки: {} ч.", hours));
    }
    if let Some(wear) = disk.wear_percent {
        tooltip_lines.push(format!("Остаток ресурса SSD: {}%", 100u32.saturating_sub(wear)));
    }
    tooltip_lines.push(format!("Состояние: {}", disk.status_label));
    let tooltip_text = tooltip_lines.join("\n");

    let frame_resp = egui::Frame::none()
        .fill(egui::Color32::from_rgb(14, 14, 14))
        .stroke(egui::Stroke::new(1.0_f32, border_col))
        .rounding(egui::Rounding::same(5.0))
        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                ui.label(egui::RichText::new("●").size(8.5).color(accent));
                ui.label(
                    egui::RichText::new(&disk.name)
                        .size(12.5)
                        .strong()
                        .color(egui::Color32::from_rgb(242, 242, 242)),
                );

                if !meta_parts.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("·  {}", meta_parts.join(" · ")))
                            .size(11.5)
                            .color(egui::Color32::from_rgb(145, 145, 145)),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let badge_bg = if disk.healthy {
                        egui::Color32::from_rgb(18, 34, 24)
                    } else {
                        egui::Color32::from_rgb(48, 18, 18)
                    };
                    egui::Frame::none()
                        .fill(badge_bg)
                        .stroke(egui::Stroke::new(1.0_f32, accent.linear_multiply(0.45)))
                        .rounding(egui::Rounding::same(4.0))
                        .inner_margin(egui::Margin::symmetric(6.0, 1.5))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(&disk.status_label)
                                    .size(10.0)
                                    .strong()
                                    .color(accent),
                            );
                        });

                    if let Some(wear) = disk.wear_percent {
                        let remaining = 100u32.saturating_sub(wear);
                        ui.add_space(6.0);
                        let bar_w = 42.0_f32;
                        let bar_h = 5.0_f32;
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(bar_w, bar_h),
                            egui::Sense::hover(),
                        );
                        let painter = ui.painter();
                        painter.rect_filled(
                            rect,
                            egui::Rounding::same(2.5),
                            egui::Color32::from_rgb(36, 36, 36),
                        );
                        let fill_w = (bar_w * (remaining as f32 / 100.0)).max(2.0);
                        let fill_rect = egui::Rect::from_min_size(
                            rect.min,
                            egui::vec2(fill_w, bar_h),
                        );
                        let bar_col = if remaining >= 30 {
                            egui::Color32::from_rgb(74, 222, 128)
                        } else if remaining >= 15 {
                            egui::Color32::from_rgb(250, 204, 21)
                        } else {
                            egui::Color32::from_rgb(248, 113, 113)
                        };
                        painter.rect_filled(fill_rect, egui::Rounding::same(2.5), bar_col);

                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(format!("{}%", remaining))
                                .size(11.0)
                                .color(egui::Color32::from_rgb(165, 165, 165)),
                        );
                    }
                });
            });
        });

    frame_resp.response.on_hover_text(tooltip_text);
}

fn log_line_color(line: &str) -> egui::Color32 {
    let lower = line.to_lowercase();
    if lower.contains("тревога")
        || lower.contains("критическая ошибка")
        || lower.contains("ошибка")
        || lower.contains("не удалось")
        || lower.contains("нет связи")
        || lower.contains("сброшена")
    {
        egui::Color32::from_rgb(248, 113, 113)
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
        egui::Color32::from_rgb(74, 222, 128)
    } else {
        egui::Color32::from_rgb(195, 195, 195)
    }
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

fn setup_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    let bg = egui::Color32::from_rgb(10, 10, 10);
    let panel = egui::Color32::from_rgb(18, 18, 18);
    let widget_bg = egui::Color32::from_rgb(26, 26, 26);
    let widget_hover = egui::Color32::from_rgb(38, 38, 38);
    let border = egui::Color32::from_rgb(45, 45, 45);
    let text_white = egui::Color32::from_rgb(242, 242, 242);

    v.panel_fill = bg;
    v.window_fill = egui::Color32::from_rgb(16, 16, 16);
    v.window_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(55, 55, 55));
    v.extreme_bg_color = panel;
    v.faint_bg_color = panel;
    v.override_text_color = Some(text_white);

    v.widgets.noninteractive.bg_fill = panel;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, border);
    v.widgets.noninteractive.rounding = egui::Rounding::same(6.0);

    v.widgets.inactive.bg_fill = widget_bg;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border);
    v.widgets.inactive.rounding = egui::Rounding::same(6.0);

    v.widgets.hovered.bg_fill = widget_hover;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 120, 120));
    v.widgets.hovered.rounding = egui::Rounding::same(6.0);

    v.widgets.active.bg_fill = egui::Color32::from_rgb(55, 55, 55);
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, text_white);
    v.widgets.active.rounding = egui::Rounding::same(6.0);

    v.selection.bg_fill = egui::Color32::from_rgb(235, 235, 235);
    v.selection.stroke = egui::Stroke::new(1.0_f32, bg);

    ctx.set_visuals(v);
}

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(egui::Color32::from_rgb(18, 18, 18))
        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(38, 38, 38)))
        .rounding(egui::Rounding::same(8.0))
        .inner_margin(egui::Margin::same(13.0))
}

fn primary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(text)
            .color(egui::Color32::from_rgb(10, 10, 10))
            .strong(),
    )
    .fill(egui::Color32::from_rgb(240, 240, 240))
    .rounding(egui::Rounding::same(6.0))
}

fn secondary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(text)
            .color(egui::Color32::from_rgb(235, 235, 235))
            .strong(),
    )
    .fill(egui::Color32::from_rgb(28, 28, 28))
    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(72, 72, 72)))
    .rounding(egui::Rounding::same(6.0))
}

fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(text)
            .color(egui::Color32::WHITE)
            .strong(),
    )
    .fill(egui::Color32::from_rgb(175, 42, 42))
    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(210, 65, 65)))
    .rounding(egui::Rounding::same(6.0))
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

impl eframe::App for LuceApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(250));
        self.help_clicked_this_frame = false;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.active_help = None;
        }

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
            is_refreshing_data,
            available_update,
            update_dismissed,
            is_updating,
            update_error,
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
                st.is_refreshing_data,
                st.available_update.clone(),
                st.update_dismissed,
                st.is_updating,
                st.update_error.clone(),
            )
        };
        let is_linked = !cfg.device_token.trim().is_empty();

        if self.status.disks.len() != self.last_sized_disk_count
            || is_linked != self.last_sized_linked
        {
            self.last_sized_disk_count = self.status.disks.len();
            self.last_sized_linked = is_linked;
            self.auto_size_frames = 2;
        }

        // Верхняя панель
        let header_resp = egui::TopBottomPanel::top("top_header")
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(12, 12, 12))
                    .inner_margin(egui::Margin::symmetric(18.0, 12.0))
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(30, 30, 30))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("LUCE CORE")
                            .size(18.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        egui::RichText::new(format!("v{}", CURRENT_VERSION))
                            .size(12.0)
                            .color(egui::Color32::from_rgb(130, 130, 130)),
                    );
                });

                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (Tab::Overview, "Обзор"),
                        (Tab::Logs, "Журнал"),
                        (Tab::Settings, "Настройки"),
                    ] {
                        let selected = self.active_tab == tab;
                        let btn = if selected {
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .color(egui::Color32::from_rgb(10, 10, 10))
                                    .strong(),
                            )
                            .fill(egui::Color32::from_rgb(240, 240, 240))
                        } else {
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .color(egui::Color32::from_rgb(180, 180, 180)),
                            )
                            .fill(egui::Color32::from_rgb(24, 24, 24))
                        };

                        if ui.add_sized([98.0, 28.0], btn).clicked() {
                            if self.active_tab != tab {
                                self.active_tab = tab;
                                self.auto_size_frames = 2;
                            }
                            self.settings_notice.clear();
                            self.logs_notice.clear();
                            self.active_help = None;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let bug_btn = egui::Button::new(
                            egui::RichText::new("Bug Report")
                                .color(egui::Color32::from_rgb(210, 210, 210)),
                        )
                        .fill(egui::Color32::from_rgb(24, 24, 24));

                        if ui.add_sized([102.0, 28.0], bug_btn).clicked() {
                            self.show_bug_report = !self.show_bug_report;
                            self.active_help = None;
                        }
                    });
                });
            });
        let header_height = header_resp.response.rect.height();

        // Основная область
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(10, 10, 10))
                    .inner_margin(egui::Margin::same(16.0)),
            )
            .show(ctx, |ui| match self.active_tab {
                Tab::Overview => {
                    let scroll_out = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                // 1. Карточка СОСТОЯНИЕ
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("СОСТОЯНИЕ")
                                                .size(11.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(140, 140, 140)),
                                        );

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let refresh_label = if is_refreshing_data {
                                                    "Обновление..."
                                                } else {
                                                    "↻ Обновить"
                                                };
                                                let btn = egui::Button::new(
                                                    egui::RichText::new(refresh_label)
                                                        .size(11.0)
                                                        .color(egui::Color32::from_rgb(
                                                            215, 215, 215,
                                                        )),
                                                )
                                                .fill(egui::Color32::from_rgb(26, 26, 26))
                                                .stroke(egui::Stroke::new(
                                                    1.0_f32,
                                                    egui::Color32::from_rgb(52, 52, 52),
                                                ))
                                                .rounding(egui::Rounding::same(5.0));

                                                if ui
                                                    .add_enabled_ui(!is_refreshing_data, |ui| {
                                                        ui.add_sized([102.0, 22.0], btn)
                                                    })
                                                    .inner
                                                    .on_hover_text("Перепроверить связь с сервером, диски, драйверы и папку AOMEI")
                                                    .clicked()
                                                {
                                                    self.trigger_manual_refresh();
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(8.0);

                                    egui::Grid::new("status_grid")
                                        .num_columns(2)
                                        .spacing([24.0, 8.0])
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new("Компьютер:")
                                                    .color(egui::Color32::from_rgb(150, 150, 150)),
                                            );
                                            ui.label(egui::RichText::new(&cfg.device_name).strong());
                                            ui.end_row();

                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("Проверка связи:")
                                                        .color(egui::Color32::from_rgb(
                                                            150, 150, 150,
                                                        )),
                                                );
                                                self.render_help_badge(
                                                    ui,
                                                    "help_overview_hb",
                                                    "Что такое «Проверка связи»?",
                                                    "Программа периодически сообщает серверу, что компьютер включён и работает.

• В тихом режиме (для ноутбуков и домашних ПК) бот не беспокоит при выключении.
• В режиме 24/7 бот пришлёт уведомление, если компьютер пропал со связи.",
                                                );
                                            });
                                            let mode_note = if cfg.offline_alerts_enabled {
                                                "режим 24/7"
                                            } else {
                                                "тихий режим"
                                            };
                                            let (hb_text, hb_color) = match (
                                                &self.status.last_heartbeat,
                                                self.status.last_heartbeat_ok,
                                            ) {
                                                (Some(t), Some(true)) => (
                                                    format!("{} (ОК · {})", t, mode_note),
                                                    egui::Color32::from_rgb(242, 242, 242),
                                                ),
                                                (Some(t), Some(false)) => (
                                                    format!("{} (ошибка сети — нажми «Обновить»)", t),
                                                    egui::Color32::from_rgb(248, 113, 113),
                                                ),
                                                _ => (
                                                    format!("Ещё не отправлялась ({})", mode_note),
                                                    egui::Color32::from_rgb(242, 242, 242),
                                                ),
                                            };
                                            ui.label(egui::RichText::new(hb_text).color(hb_color));
                                            ui.end_row();

                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("Мониторинг ошибок:")
                                                        .color(egui::Color32::from_rgb(
                                                            150, 150, 150,
                                                        )),
                                                );
                                                self.render_help_badge(
                                                    ui,
                                                    "help_overview_errors",
                                                    "Какие ошибки приходят в Telegram?",
                                                    "Бот игнорирует мелкий системный шум и присылает только супер-критические сбои:

• Внезапная потеря питания / перезагрузка (Kernel-Power #41)
• Синий экран смерти — BSOD (BugCheck #1001)
• Ошибки диска SSD/HDD (Disk / NTFS / NVMe — #7, #11, #51, #55, #129, #153)
• Сбой видеодрайвера (Display / NVIDIA / AMD — #4101)
• Любые системные события уровня CRITICAL",
                                                );
                                            });
                                            ui.label(format!(
                                                "Только критические (каждые {} сек. · отправлено: {})",
                                                cfg.sentinel_check_seconds,
                                                self.status.errors_sent_count
                                            ));
                                            ui.end_row();

                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("Без перезагрузки:")
                                                        .color(egui::Color32::from_rgb(
                                                            150, 150, 150,
                                                        )),
                                                );
                                                self.render_help_badge(
                                                    ui,
                                                    "help_overview_uptime",
                                                    "Зачем следить за временем без перезагрузки?",
                                                    "В Windows кнопка «Завершение работы» уводит систему в быстрый сон, не очищая память и системный кэш.

Если компьютер долго не перезагружали через «Перезагрузка», могут накапливаться мелкие глюки и тормоза.",
                                                );
                                            });
                                            let up_str = format_uptime(get_uptime_duration());
                                            ui.label(up_str);
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("Драйверы:")
                                                    .color(egui::Color32::from_rgb(150, 150, 150)),
                                            );
                                            let drv_label = if self.status.driver_status.is_empty() {
                                                self.detected_drivers_summary.clone()
                                            } else {
                                                self.status.driver_status.clone()
                                            };
                                            ui.label(drv_label);
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("AOMEI Backupper:")
                                                    .color(egui::Color32::from_rgb(150, 150, 150)),
                                            );
                                            let aomei_label = if !cfg.aomei_enabled {
                                                "Отключено".to_string()
                                            } else if self.status.aomei_status.is_empty() {
                                                inspect_aomei_status(&cfg)
                                            } else {
                                                self.status.aomei_status.clone()
                                            };
                                            ui.label(aomei_label);
                                            ui.end_row();
                                        });
                                });

                                ui.add_space(10.0);

                                // 2. Компактный блок ЗДОРОВЬЕ ДИСКОВ
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("ЗДОРОВЬЕ ДИСКОВ")
                                                .size(11.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(140, 140, 140)),
                                        );
                                        self.render_help_badge(
                                            ui,
                                            "help_smart_disks",
                                            "Как проверяется здоровье дисков?",
                                            "Программа считывает встроенную диагностику S.M.A.R.T. всех подключённых накопителей.

Наведите курсор на строку диска, чтобы увидеть полную наработку и ресурс SSD. При угрозе поломки в Telegram придёт тревога.",
                                        );

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let count = self.status.disks.len();
                                                if count > 0 {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "Накопителей: {}",
                                                            count
                                                        ))
                                                        .size(11.0)
                                                        .color(egui::Color32::from_rgb(
                                                            130, 130, 130,
                                                        )),
                                                    );
                                                }
                                            },
                                        );
                                    });

                                    ui.add_space(6.0);

                                    if self.status.disks.is_empty() {
                                        let fallback = if self.status.disk_health_summary.is_empty()
                                        {
                                            "Сканирование накопителей..."
                                        } else {
                                            &self.status.disk_health_summary
                                        };
                                        ui.label(
                                            egui::RichText::new(fallback)
                                                .size(12.0)
                                                .color(egui::Color32::from_rgb(165, 165, 165)),
                                        );
                                    } else {
                                        for (idx, disk) in self.status.disks.iter().enumerate() {
                                            if idx > 0 {
                                                ui.add_space(4.0);
                                            }
                                            render_disk_item(ui, disk);
                                        }
                                    }
                                });

                                ui.add_space(10.0);

                                // 3. Карточка ОЧИСТКА WINDOWS
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("ОЧИСТКА WINDOWS")
                                                .size(11.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(140, 140, 140)),
                                        );
                                        self.render_help_badge(
                                            ui,
                                            "help_cache_cleanup",
                                            "Что удаляется при очистке?",
                                            "• Очистить кэш — удаляет временные файлы (%TEMP%), дампы сбоев (CrashDumps) и старый кэш эскизов Проводника старше 24 часов.
• Обновления Windows — удаляет скачанные пакеты из C:\\Windows\\SoftwareDistribution\\Download.
• Очистить корзину — полностью очищает Корзину Windows на всех дисках.",
                                        );
                                    });
                                    ui.add_space(8.0);

                                    let is_busy = active_cleanup.is_some();
                                    ui.horizontal(|ui| {
                                        let cache_label =
                                            if active_cleanup == Some(CleanupKind::Cache) {
                                                "Очистка кэша..."
                                            } else {
                                                "Очистить кэш"
                                            };
                                        if ui
                                            .add_enabled_ui(!is_busy, |ui| {
                                                ui.add_sized(
                                                    [145.0, 30.0],
                                                    primary_button(cache_label),
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            self.trigger_cleanup(CleanupKind::Cache);
                                        }

                                        ui.add_space(6.0);

                                        let wu_label =
                                            if active_cleanup == Some(CleanupKind::WindowsUpdate) {
                                                "Удаление..."
                                            } else {
                                                "Обновления Windows"
                                            };
                                        if ui
                                            .add_enabled_ui(!is_busy, |ui| {
                                                ui.add_sized(
                                                    [185.0, 30.0],
                                                    secondary_button(wu_label),
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            self.trigger_cleanup(CleanupKind::WindowsUpdate);
                                        }

                                        ui.add_space(6.0);

                                        let rb_label =
                                            if active_cleanup == Some(CleanupKind::RecycleBin) {
                                                "Очистка..."
                                            } else {
                                                "Очистить корзину"
                                            };
                                        if ui
                                            .add_enabled_ui(!is_busy, |ui| {
                                                ui.add_sized(
                                                    [165.0, 30.0],
                                                    secondary_button(rb_label),
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            self.trigger_cleanup(CleanupKind::RecycleBin);
                                        }
                                    });

                                    ui.add_space(6.0);
                                    if let Some((ref res_text, is_ok)) = cleanup_result {
                                        let col = if is_ok {
                                            egui::Color32::from_rgb(74, 222, 128)
                                        } else {
                                            egui::Color32::from_rgb(250, 204, 21)
                                        };
                                        ui.label(
                                            egui::RichText::new(res_text).size(12.0).color(col),
                                        );
                                    } else {
                                        ui.label(
                                            egui::RichText::new(
                                                "Временные файлы (%TEMP%), кэш обновлений Windows и Корзина",
                                            )
                                            .size(11.5)
                                            .color(egui::Color32::from_rgb(145, 145, 145)),
                                        );
                                    }
                                });

                                ui.add_space(10.0);

                                // 4. Карточка УПРАВЛЕНИЕ УВЕДОМЛЕНИЯМИ
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("УПРАВЛЕНИЕ УВЕДОМЛЕНИЯМИ")
                                                .size(11.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(140, 140, 140)),
                                        );

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let (status_color, status_text) = if is_linked {
                                                    (
                                                        egui::Color32::from_rgb(74, 222, 128),
                                                        "TELEGRAM ПОДКЛЮЧЁН",
                                                    )
                                                } else if is_pairing {
                                                    (
                                                        egui::Color32::from_rgb(250, 204, 21),
                                                        "ПОДКЛЮЧЕНИЕ...",
                                                    )
                                                } else {
                                                    (
                                                        egui::Color32::from_rgb(248, 113, 113),
                                                        "TELEGRAM ОТКЛЮЧЁН",
                                                    )
                                                };

                                                ui.label(
                                                    egui::RichText::new(status_text)
                                                        .size(11.0)
                                                        .strong()
                                                        .color(status_color),
                                                );
                                                ui.label(
                                                    egui::RichText::new("●")
                                                        .size(10.0)
                                                        .color(status_color),
                                                );
                                            },
                                        );
                                    });

                                    ui.add_space(10.0);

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
                                            .color(egui::Color32::from_rgb(185, 185, 185)),
                                        );
                                        ui.add_space(8.0);

                                        ui.horizontal(|ui| {
                                            let btn_text = if is_pairing {
                                                "Ожидание Telegram..."
                                            } else {
                                                "Подключить Telegram"
                                            };
                                            if ui
                                                .add_enabled_ui(!is_pairing, |ui| {
                                                    ui.add_sized(
                                                        [185.0, 30.0],
                                                        primary_button(btn_text),
                                                    )
                                                })
                                                .inner
                                                .clicked()
                                            {
                                                self.start_pairing();
                                            }

                                            ui.add_space(6.0);

                                            if ui
                                                .add_sized(
                                                    [200.0, 30.0],
                                                    secondary_button(win_test_label),
                                                )
                                                .clicked()
                                            {
                                                self.send_windows_test();
                                            }
                                        });

                                        if !pairing_status.is_empty() {
                                            ui.add_space(6.0);
                                            ui.label(
                                                egui::RichText::new(&pairing_status)
                                                    .size(12.0)
                                                    .color(egui::Color32::from_rgb(160, 160, 160)),
                                            );
                                        }
                                    } else {
                                        ui.horizontal(|ui| {
                                            let tg_test_label = if is_sending_test {
                                                "Отправка..."
                                            } else {
                                                "Тест уведомлений Telegram"
                                            };
                                            if ui
                                                .add_enabled_ui(!is_sending_test, |ui| {
                                                    ui.add_sized(
                                                        [205.0, 30.0],
                                                        primary_button(tg_test_label),
                                                    )
                                                })
                                                .inner
                                                .clicked()
                                            {
                                                self.send_telegram_test();
                                            }

                                            ui.add_space(6.0);

                                            if ui
                                                .add_sized(
                                                    [200.0, 30.0],
                                                    secondary_button(win_test_label),
                                                )
                                                .clicked()
                                            {
                                                self.send_windows_test();
                                            }

                                            ui.add_space(6.0);

                                            if ui
                                                .add_sized(
                                                    [165.0, 30.0],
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
                                                    let _ =
                                                        save_config(&self.config_path, &st.config);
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
                            })
                        });

                    if self.auto_size_frames > 0 {
                        let content_h = scroll_out.inner.response.rect.height();
                        let desired_h = header_height + 32.0 + content_h + 6.0;
                        let monitor_size = ctx.input(|i| i.viewport().monitor_size);
                        let max_h = monitor_size
                            .map(|s| (s.y - 80.0).max(500.0))
                            .unwrap_or(880.0);
                        let max_w = monitor_size
                            .map(|s| (s.x - 60.0).max(700.0))
                            .unwrap_or(1280.0);
                        let current_rect = ctx.input(|i| i.screen_rect());
                        let target_w = current_rect.width().max(760.0).min(max_w);
                        let target_h = desired_h.clamp(480.0, max_h);
                        if (current_rect.height() - target_h).abs() > 3.0
                            || (current_rect.width() - target_w).abs() > 3.0
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                                target_w, target_h,
                            )));
                        }
                        self.auto_size_frames -= 1;
                    }
                }

                Tab::Logs => {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("ЖУРНАЛ РАБОТЫ (luce-core.log)")
                                .size(11.0)
                                .strong()
                                .color(egui::Color32::from_rgb(140, 140, 140)),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_sized(
                                    [185.0, 26.0],
                                    egui::Button::new("Очистить логи и ошибки"),
                                )
                                .clicked()
                            {
                                self.clear_logs_and_errors();
                            }

                            ui.add_space(4.0);

                            if ui
                                .add_sized(
                                    [200.0, 26.0],
                                    primary_button("Сохранить в .txt на Рабочий стол"),
                                )
                                .clicked()
                            {
                                self.save_logs_to_desktop();
                            }
                        });
                    });

                    if !self.logs_notice.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(&self.logs_notice)
                                .size(12.0)
                                .color(egui::Color32::from_rgb(74, 222, 128)),
                        );
                    }

                    ui.add_space(8.0);

                    card_frame().show(ui, |ui| {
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
                                            .color(log_line_color(line)),
                                    );
                                }
                            });
                    });

                    if self.auto_size_frames > 0 {
                        self.auto_size_frames -= 1;
                    }
                }

                Tab::Settings => {
                    let scroll_out = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                // 1. Основные параметры
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("ОСНОВНЫЕ ПАРАМЕТРЫ")
                                            .size(11.0)
                                            .strong()
                                            .color(egui::Color32::from_rgb(140, 140, 140)),
                                    );
                                    ui.add_space(8.0);

                                    egui::Grid::new("settings_grid")
                                        .num_columns(2)
                                        .spacing([20.0, 8.0])
                                        .show(ui, |ui| {
                                            ui.label("Имя компьютера:");
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.edit_device_name,
                                                )
                                                .desired_width(310.0),
                                            );
                                            ui.end_row();

                                            ui.horizontal(|ui| {
                                                ui.label("Сервер (Worker URL):");
                                                self.render_help_badge(
                                                    ui,
                                                    "help_settings_server",
                                                    "Адрес сервера Cloudflare Worker",
                                                    "По умолчанию используется https://luce-core.a-galimov901.workers.dev.

Если провайдер ограничивает доступ к workers.dev, сюда можно указать привязанный свой домен.",
                                                );
                                            });
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.edit_server_url,
                                                )
                                                .desired_width(310.0),
                                            );
                                            ui.end_row();

                                            ui.horizontal(|ui| {
                                                ui.label("Проверка связи (мин):");
                                                self.render_help_badge(
                                                    ui,
                                                    "help_settings_hb",
                                                    "Интервал проверки связи",
                                                    "Как часто программа отправляет на сервер сигнал «Я работаю». По умолчанию раз в 60 минут.",
                                                );
                                            });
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

                                    ui.horizontal(|ui| {
                                        ui.checkbox(
                                            &mut self.edit_silent_mode,
                                            "Тихий режим (без уведомлений о пропаже связи)",
                                        );
                                        self.render_help_badge(
                                            ui,
                                            "help_silent_mode",
                                            "Режим уведомлений о связи",
                                            "• Включено — для домашнего ПК и ноутбуков (бот не беспокоит, когда компьютер выключен или спит).
• Выключено — для серверов и ПК 24/7 (бот пришлёт уведомление, если компьютер пропал со связи).",
                                        );
                                    });

                                    ui.add_space(6.0);

                                    let prev_autostart = self.autostart_enabled;
                                    ui.checkbox(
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
                                });

                                ui.add_space(10.0);

                                // 2. Проверка обновлений драйверов
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("ПРОВЕРКА ОБНОВЛЕНИЙ ДРАЙВЕРОВ")
                                                .size(11.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(140, 140, 140)),
                                        );
                                        self.render_help_badge(
                                            ui,
                                            "help_drivers",
                                            "Как работает проверка драйверов?",
                                            "Программа сама определяет установленные версии драйверов на этом ПК и сверяет их со свежими релизами.

Если включена задержка 3 дня — уведомление придёт только после того, как драйвер продержится 3 суток без срочных хотфиксов.",
                                        );
                                    });

                                    ui.add_space(6.0);
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Обнаружено на ПК: {}",
                                            self.detected_drivers_summary
                                        ))
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(155, 155, 155)),
                                    );
                                    ui.add_space(8.0);

                                    egui::Grid::new("drivers_checks_grid")
                                        .num_columns(2)
                                        .spacing([28.0, 6.0])
                                        .show(ui, |ui| {
                                            ui.checkbox(
                                                &mut self.edit_track_nv_gpu,
                                                "NVIDIA видеодрайвер",
                                            );
                                            ui.checkbox(
                                                &mut self.edit_track_intel_chip,
                                                "Intel чипсет драйвер",
                                            );
                                            ui.end_row();

                                            ui.checkbox(
                                                &mut self.edit_track_amd_gpu,
                                                "AMD видеодрайвер",
                                            );
                                            ui.checkbox(
                                                &mut self.edit_track_amd_chip,
                                                "AMD чипсет драйвер",
                                            );
                                            ui.end_row();
                                        });

                                    ui.add_space(8.0);
                                    ui.checkbox(
                                        &mut self.edit_driver_delay_3d,
                                        "Отложить на 3 дня после выхода (проверка на хотфиксы)",
                                    );

                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Куда присылать:")
                                                .color(egui::Color32::from_rgb(160, 160, 160)),
                                        );
                                        ui.checkbox(
                                            &mut self.edit_driver_win,
                                            "Уведомление Windows",
                                        );
                                        ui.checkbox(&mut self.edit_driver_tg, "Telegram бот");
                                    });
                                });

                                ui.add_space(10.0);

                                // 3. Накопившаяся усталость Windows
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("НАКОПИВШАЯСЯ УСТАЛОСТЬ WINDOWS")
                                                .size(11.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(140, 140, 140)),
                                        );
                                        self.render_help_badge(
                                            ui,
                                            "help_uptime",
                                            "Зачем напоминать о перезагрузке?",
                                            "В Windows кнопка «Завершение работы» уводит систему в быстрый сон, не очищая память и системный кэш.

Если компьютер долго не перезагружали через «Перезагрузка», могут накапливаться мелкие глюки и тормоза.",
                                        );
                                    });

                                    ui.add_space(8.0);
                                    ui.checkbox(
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
                                                    .color(egui::Color32::from_rgb(160, 160, 160)),
                                            );
                                            ui.checkbox(
                                                &mut self.edit_uptime_win,
                                                "Уведомление Windows",
                                            );
                                            ui.checkbox(&mut self.edit_uptime_tg, "Telegram бот");
                                        });
                                    }
                                });

                                ui.add_space(10.0);

                                // 4. Блок AOMEI Backupper
                                card_frame().show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("КОНТРОЛЬ БЭКАПОВ (AOMEI BACKUPPER)")
                                            .size(11.0)
                                            .strong()
                                            .color(egui::Color32::from_rgb(140, 140, 140)),
                                    );
                                    ui.add_space(8.0);

                                    ui.checkbox(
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
                                                        .desired_width(240.0),
                                                    );
                                                    if ui
                                                        .add_sized(
                                                            [120.0, 24.0],
                                                            egui::Button::new("Выбрать папку..."),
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

                                ui.add_space(10.0);

                                ui.horizontal(|ui| {
                                    if ui
                                        .add_sized(
                                            [170.0, 32.0],
                                            primary_button("Сохранить настройки"),
                                        )
                                        .clicked()
                                    {
                                        let clean_name = self.edit_device_name.trim().to_string();
                                        let clean_server = {
                                            let trimmed =
                                                self.edit_server_url.trim().trim_end_matches('/');
                                            if trimmed.is_empty() {
                                                "https://luce-core.a-galimov901.workers.dev"
                                                    .to_string()
                                            } else {
                                                trimmed.to_string()
                                            }
                                        };
                                        self.edit_server_url = clean_server.clone();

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
                                                st.config.device_name = clean_name;
                                                st.config.server_url = clean_server;
                                                st.config.heartbeat_interval_minutes = hb_val;
                                                st.config.sentinel_check_seconds = sent_val;
                                                st.config.offline_alerts_enabled =
                                                    !self.edit_silent_mode;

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
                                                        let instant_aomei =
                                                            inspect_aomei_status(&st.config);
                                                        self.status.aomei_status = instant_aomei;
                                                        save_status(
                                                            &self.status_path,
                                                            &self.status,
                                                        );

                                                        self.settings_notice =
                                                            "Настройки сохранены".to_string();
                                                        append_log(
                                                            &self.log_path,
                                                            "Настройки обновлены через интерфейс.",
                                                        );
                                                        Some(st.config.clone())
                                                    }
                                                    Err(e) => {
                                                        self.settings_notice =
                                                            format!("Ошибка сохранения: {}", e);
                                                        None
                                                    }
                                                }
                                            };

                                            if let Some(cfg_sync) = cfg_to_sync {
                                                let log_p = self.log_path.clone();
                                                let status_p = self.status_path.clone();
                                                let app_d = self.app_dir.clone();
                                                thread::spawn(move || {
                                                    let mut st_disk = load_status(&status_p);
                                                    if !cfg_sync.device_token.trim().is_empty() {
                                                        let ok =
                                                            send_heartbeat(&cfg_sync, &log_p);
                                                        st_disk.last_heartbeat = Some(
                                                            Local::now()
                                                                .format("%d.%m.%Y %H:%M")
                                                                .to_string(),
                                                        );
                                                        st_disk.last_heartbeat_ok = Some(ok);
                                                    }
                                                    check_driver_updates(
                                                        &cfg_sync,
                                                        &app_d,
                                                        &mut st_disk,
                                                        &log_p,
                                                    );
                                                    save_status(&status_p, &st_disk);
                                                });
                                            }
                                        }
                                    }

                                    if !self.settings_notice.is_empty() {
                                        ui.label(
                                            egui::RichText::new(&self.settings_notice)
                                                .size(12.0)
                                                .color(egui::Color32::from_rgb(74, 222, 128)),
                                        );
                                    }
                                });
                            })
                        });

                    if self.auto_size_frames > 0 {
                        let content_h = scroll_out.inner.response.rect.height();
                        let desired_h = header_height + 32.0 + content_h + 6.0;
                        let monitor_size = ctx.input(|i| i.viewport().monitor_size);
                        let max_h = monitor_size
                            .map(|s| (s.y - 80.0).max(500.0))
                            .unwrap_or(880.0);
                        let max_w = monitor_size
                            .map(|s| (s.x - 60.0).max(700.0))
                            .unwrap_or(1280.0);
                        let current_rect = ctx.input(|i| i.screen_rect());
                        let target_w = current_rect.width().max(760.0).min(max_w);
                        let target_h = desired_h.clamp(480.0, max_h);
                        if (current_rect.height() - target_h).abs() > 3.0
                            || (current_rect.width() - target_w).abs() > 3.0
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                                target_w, target_h,
                            )));
                        }
                        self.auto_size_frames -= 1;
                    }
                }
            });

        // Маленькое окно предупреждения об обновлении с GitHub
        if let Some(ref upd) = available_update {
            if !update_dismissed {
                egui::Window::new("Доступно обновление")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .fixed_size([380.0, 210.0])
                    .show(ctx, |ui| {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "Вышла новая версия Luce Core v{} (установлена v{})",
                                upd.latest_version, CURRENT_VERSION
                            ))
                            .strong()
                            .size(13.0)
                            .color(egui::Color32::WHITE),
                        );

                        if !upd.release_notes.is_empty() {
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .max_height(85.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(&upd.release_notes)
                                            .size(12.0)
                                            .color(egui::Color32::from_rgb(195, 195, 195)),
                                    );
                                });
                        } else {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(
                                    "Рекомендуется обновиться для получения новых функций и исправлений.",
                                )
                                .size(12.0)
                                .color(egui::Color32::from_rgb(185, 185, 185)),
                            );
                        }

                        if !update_error.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(&update_error)
                                    .size(11.5)
                                    .color(egui::Color32::from_rgb(248, 113, 113)),
                            );
                        }

                        ui.add_space(12.0);

                        ui.horizontal(|ui| {
                            let upd_btn_text = if is_updating {
                                "Скачивание..."
                            } else if upd.exe_download_url.is_some() {
                                "Обновить сейчас"
                            } else {
                                "Открыть на GitHub"
                            };

                            if ui
                                .add_enabled_ui(!is_updating, |ui| {
                                    ui.add_sized([165.0, 32.0], primary_button(upd_btn_text))
                                })
                                .inner
                                .clicked()
                            {
                                if let Some(ref dl_url) = upd.exe_download_url {
                                    self.trigger_self_update(dl_url.clone());
                                } else {
                                    open_url(&upd.html_url);
                                    self.shared.lock().unwrap().update_dismissed = true;
                                }
                            }

                            ui.add_space(8.0);

                            if ui
                                .add_enabled_ui(!is_updating, |ui| {
                                    ui.add_sized([100.0, 32.0], egui::Button::new("Позже"))
                                })
                                .inner
                                .clicked()
                            {
                                self.shared.lock().unwrap().update_dismissed = true;
                            }
                        });
                    });
            }
        }

        // Всплывающая карточка подсказки по клику на (!)
        if let Some(help) = &self.active_help {
            let mut close_help = false;
            let pos = help.pos;
            let title = help.title;
            let body = help.body;

            let area_resp = egui::Area::new(egui::Id::new("help_popover_area"))
                .fixed_pos(pos)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(24, 24, 24))
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            egui::Color32::from_rgb(95, 95, 95),
                        ))
                        .rounding(egui::Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            ui.set_max_width(350.0);
                            ui.label(
                                egui::RichText::new(title)
                                    .size(12.5)
                                    .strong()
                                    .color(egui::Color32::WHITE),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(body)
                                    .size(12.0)
                                    .color(egui::Color32::from_rgb(205, 205, 205)),
                            );
                            ui.add_space(10.0);
                            if ui
                                .add_sized([84.0, 24.0], primary_button("Понятно"))
                                .clicked()
                            {
                                close_help = true;
                            }
                        });
                });

            if !close_help
                && !self.help_clicked_this_frame
                && ctx.input(|i| i.pointer.any_pressed())
            {
                let clicked_inside = ctx
                    .input(|i| i.pointer.interact_pos())
                    .map(|p| area_resp.response.rect.contains(p))
                    .unwrap_or(false);
                if !clicked_inside {
                    close_help = true;
                }
            }

            if close_help {
                self.active_help = None;
            }
        }

        // Модальное окно Bug Report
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
                        .color(egui::Color32::from_rgb(200, 200, 200)),
                    );
                    ui.add_space(14.0);

                    if ui
                        .add_sized(
                            [ui.available_width(), 34.0],
                            primary_button("Telegram: @zetrale"),
                        )
                        .clicked()
                    {
                        open_url("https://t.me/zetrale");
                    }

                    ui.add_space(8.0);

                    let gh_btn = egui::Button::new(
                        egui::RichText::new("🐙  GitHub Issues: zetrale/luce-core")
                            .color(egui::Color32::from_rgb(240, 240, 240))
                            .strong(),
                    )
                    .fill(egui::Color32::from_rgb(36, 41, 47))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgb(80, 86, 94),
                    ))
                    .rounding(egui::Rounding::same(6.0));

                    if ui.add_sized([ui.available_width(), 34.0], gh_btn).clicked() {
                        open_url("https://github.com/zetrale/luce-core/issues");
                    }

                    ui.add_space(8.0);

                    let mail_btn = egui::Button::new(
                        egui::RichText::new("Почта: a.galimov901@gmail.com")
                            .color(egui::Color32::from_rgb(235, 235, 235))
                            .strong(),
                    )
                    .fill(egui::Color32::from_rgb(32, 32, 32))
                    .rounding(egui::Rounding::same(6.0));

                    if ui.add_sized([ui.available_width(), 34.0], mail_btn).clicked() {
                        open_url(
                            "mailto:a.galimov901@gmail.com?subject=Luce%20Core%20Bug%20Report",
                        );
                    }
                });
            self.show_bug_report = open;
        }
    }
}

pub fn run_ui() -> eframe::Result<()> {
    let window_icon = egui::IconData {
        rgba: generate_luce_icon_rgba(),
        width: 32,
        height: 32,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 680.0])
            .with_min_inner_size([680.0, 460.0])
            .with_title("Luce Core")
            .with_icon(window_icon),
        ..Default::default()
    };

    eframe::run_native(
        "Luce Core",
        options,
        Box::new(|cc| Ok(Box::new(LuceApp::new(cc)))),
    )
}
use crate::autostart;
use crate::config::{
    append_log, get_app_dir, load_or_create_config, load_status, read_recent_logs, save_config,
    Config, RuntimeStatus,
};
use crate::icon::generate_luce_icon_rgba;
use crate::network::{open_url, send_notify, PairStartResponse, PairStatusResponse};
use chrono::Local;
use eframe::egui;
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

struct UiShared {
    config: Config,
    is_pairing: bool,
    pairing_status: String,
    is_sending_test: bool,
}

struct LuceApp {
    config_path: PathBuf,
    status_path: PathBuf,
    log_path: PathBuf,
    shared: Arc<Mutex<UiShared>>,
    status: RuntimeStatus,
    logs: Vec<String>,
    last_refresh: Instant,
    active_tab: Tab,
    edit_device_name: String,
    edit_heartbeat_str: String,
    edit_sentinel_str: String,
    edit_aomei_enabled: bool,
    edit_aomei_dir: String,
    edit_aomei_days_str: String,
    edit_aomei_rotation: bool,
    edit_aomei_keep_str: String,
    autostart_enabled: bool,
    settings_notice: String,
    show_bug_report: bool,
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

        let edit_device_name = cfg.device_name.clone();
        let edit_heartbeat_str = cfg.heartbeat_interval_minutes.to_string();
        let edit_sentinel_str = cfg.sentinel_check_seconds.to_string();
        let edit_aomei_enabled = cfg.aomei_enabled;
        let edit_aomei_dir = cfg.aomei_backup_dir.clone();
        let edit_aomei_days_str = cfg.aomei_max_age_days.to_string();
        let edit_aomei_rotation = cfg.aomei_rotation_enabled;
        let edit_aomei_keep_str = cfg.aomei_keep_count.to_string();

        let shared = Arc::new(Mutex::new(UiShared {
            config: cfg,
            is_pairing: false,
            pairing_status: String::new(),
            is_sending_test: false,
        }));

        Self {
            config_path,
            status_path,
            log_path,
            shared,
            status,
            logs,
            last_refresh: Instant::now(),
            active_tab: Tab::Overview,
            edit_device_name,
            edit_heartbeat_str,
            edit_sentinel_str,
            edit_aomei_enabled,
            edit_aomei_dir,
            edit_aomei_days_str,
            edit_aomei_rotation,
            edit_aomei_keep_str,
            autostart_enabled: autostart::is_enabled(),
            settings_notice: String::new(),
            show_bug_report: false,
        }
    }

    fn start_pairing(&self) {
        let shared = Arc::clone(&self.shared);
        let config_path = self.config_path.clone();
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
            let start_url = format!("{}/pair/start", server_url.trim_end_matches('/'));
            let payload = ureq::json!({ "device": device_name });

            let start_resp: PairStartResponse = match ureq::post(&start_url).send_json(payload) {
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
                    append_log(&log_path, &format!("Нет связи с сервером: {}", e));
                    let mut st = shared.lock().unwrap();
                    st.is_pairing = false;
                    st.pairing_status = "Нет связи с сервером".to_string();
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
                server_url.trim_end_matches('/'),
                start_resp.code
            );

            for _ in 0..90 {
                thread::sleep(Duration::from_secs(2));
                if let Ok(resp) = ureq::get(&status_url).call() {
                    if let Ok(status) = resp.into_json::<PairStatusResponse>() {
                        if status.linked {
                            if let (Some(chat_id), Some(token)) =
                                (status.chat_id, status.device_token)
                            {
                                let mut st = shared.lock().unwrap();
                                st.config.chat_id = chat_id;
                                st.config.device_token = token;
                                let _ = save_config(&config_path, &st.config);
                                st.is_pairing = false;
                                st.pairing_status = "Telegram успешно подключён".to_string();
                                append_log(&log_path, "Telegram успешно привязан!");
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

    fn send_test(&self) {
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
                cfg.device_name, now
            );
            send_notify(&cfg, &log_path, &msg);
            shared.lock().unwrap().is_sending_test = false;
        });
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(font_data) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(font_data));
        if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            vec.insert(0, "segoe_ui".to_owned());
        }
    }
    if let Ok(mono_data) = std::fs::read("C:\\Windows\\Fonts\\consola.ttf") {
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
        .inner_margin(egui::Margin::same(14.0))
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

fn help_badge(ui: &mut egui::Ui, tooltip: &str) {
    let badge = egui::Button::new(
        egui::RichText::new("!")
            .size(11.0)
            .strong()
            .color(egui::Color32::from_rgb(200, 200, 200)),
    )
    .fill(egui::Color32::from_rgb(34, 34, 34))
    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(75, 75, 75)))
    .rounding(egui::Rounding::same(9.0));

    ui.add_sized([18.0, 18.0], badge).on_hover_text(tooltip);
}

fn number_input_with_arrows(ui: &mut egui::Ui, value_str: &mut String, min: u64, max: u64, step: u64) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        let resp = ui.add(
            egui::TextEdit::singleline(value_str)
                .desired_width(64.0)
                .horizontal_align(egui::Align::Center),
        );

        // Оставляем только цифры при вводе
        if resp.changed() {
            value_str.retain(|c| c.is_ascii_digit());
        }

        let current = value_str.parse::<u64>().unwrap_or(min).clamp(min, max);

        if ui
            .add_sized([24.0, 22.0], egui::Button::new("▼"))
            .clicked()
        {
            let next = current.saturating_sub(step).max(min);
            *value_str = next.to_string();
        }

        if ui
            .add_sized([24.0, 22.0], egui::Button::new("▲"))
            .clicked()
        {
            let next = (current + step).min(max);
            *value_str = next.to_string();
        }
    });
}

impl eframe::App for LuceApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_secs(1));

        if self.last_refresh.elapsed() >= Duration::from_secs(1) {
            self.status = load_status(&self.status_path);
            self.logs = read_recent_logs(&self.log_path, 200);
            self.last_refresh = Instant::now();
        }

        let (cfg, is_pairing, pairing_status, is_sending_test) = {
            let st = self.shared.lock().unwrap();
            (
                st.config.clone(),
                st.is_pairing,
                st.pairing_status.clone(),
                st.is_sending_test,
            )
        };
        let is_linked = !cfg.device_token.trim().is_empty();

        // Верхняя панель
        egui::TopBottomPanel::top("top_header")
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(12, 12, 12))
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0))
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
                        egui::RichText::new("v0.8.0")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(130, 130, 130)),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (status_color, status_text) = if is_linked {
                            (egui::Color32::from_rgb(74, 222, 128), "TELEGRAM ПОДКЛЮЧЁН")
                        } else if is_pairing {
                            (egui::Color32::from_rgb(250, 204, 21), "ПОДКЛЮЧЕНИЕ...")
                        } else {
                            (egui::Color32::from_rgb(248, 113, 113), "TELEGRAM ОТКЛЮЧЁН")
                        };

                        ui.label(
                            egui::RichText::new(status_text)
                                .size(11.0)
                                .strong()
                                .color(status_color),
                        );
                        ui.label(egui::RichText::new("●").size(10.0).color(status_color));
                    });
                });

                ui.add_space(10.0);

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
                            self.active_tab = tab;
                            self.settings_notice.clear();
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
                        }
                    });
                });
            });

        // Основная область
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(10, 10, 10))
                    .inner_margin(egui::Margin::same(18.0)),
            )
            .show(ctx, |ui| match self.active_tab {
                Tab::Overview => {
                    card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("СОСТОЯНИЕ")
                                .size(11.0)
                                .strong()
                                .color(egui::Color32::from_rgb(140, 140, 140)),
                        );
                        ui.add_space(10.0);

                        egui::Grid::new("status_grid")
                            .num_columns(2)
                            .spacing([24.0, 10.0])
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
                                            .color(egui::Color32::from_rgb(150, 150, 150)),
                                    );
                                    help_badge(
                                        ui,
                                        "Программа раз в час отправляет на сервер сигнал «Я работаю».\nЕсли компьютер выключится или пропадёт интернет — бот пришлёт уведомление.",
                                    );
                                });
                                let hb_text = match (
                                    &self.status.last_heartbeat,
                                    self.status.last_heartbeat_ok,
                                ) {
                                    (Some(t), Some(true)) => format!("{} (ОК)", t),
                                    (Some(t), Some(false)) => format!("{} (ошибка сети)", t),
                                    _ => "Ещё не отправлялась".to_string(),
                                };
                                ui.label(hb_text);
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("Мониторинг ошибок:")
                                        .color(egui::Color32::from_rgb(150, 150, 150)),
                                );
                                ui.label(format!(
                                    "Активен (проверка каждые {} сек.)",
                                    cfg.sentinel_check_seconds
                                ));
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("AOMEI Backupper:")
                                        .color(egui::Color32::from_rgb(150, 150, 150)),
                                );
                                let aomei_label = if !cfg.aomei_enabled {
                                    "Отключено".to_string()
                                } else if self.status.aomei_status.is_empty() {
                                    "Ожидание проверки...".to_string()
                                } else {
                                    self.status.aomei_status.clone()
                                };
                                ui.label(aomei_label);
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("Отправлено ошибок:")
                                        .color(egui::Color32::from_rgb(150, 150, 150)),
                                );
                                ui.label(format!("{}", self.status.errors_sent_count));
                                ui.end_row();
                            });
                    });

                    ui.add_space(12.0);

                    card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("УПРАВЛЕНИЕ")
                                .size(11.0)
                                .strong()
                                .color(egui::Color32::from_rgb(140, 140, 140)),
                        );
                        ui.add_space(10.0);

                        if !is_linked {
                            ui.label(
                                egui::RichText::new(
                                    "Нажми кнопку ниже — откроется бот в Telegram. Нажми там «Запустить» (Start), и всё настроится само.",
                                )
                                .color(egui::Color32::from_rgb(185, 185, 185)),
                            );
                            ui.add_space(10.0);

                            let btn_text = if is_pairing {
                                "Ожидание Telegram..."
                            } else {
                                "Подключить Telegram"
                            };
                            if ui
                                .add_enabled_ui(!is_pairing, |ui| {
                                    ui.add_sized([180.0, 32.0], primary_button(btn_text))
                                })
                                .inner
                                .clicked()
                            {
                                self.start_pairing();
                            }

                            if !pairing_status.is_empty() {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(&pairing_status)
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(160, 160, 160)),
                                );
                            }
                        } else {
                            let test_label = if is_sending_test {
                                "Отправка..."
                            } else {
                                "Тест уведомления"
                            };
                            if ui
                                .add_enabled_ui(!is_sending_test, |ui| {
                                    ui.add_sized([170.0, 32.0], primary_button(test_label))
                                })
                                .inner
                                .clicked()
                            {
                                self.send_test();
                            }
                        }
                    });
                }

                Tab::Logs => {
                    ui.label(
                        egui::RichText::new("ЖУРНАЛ РАБОТЫ (luce-core.log)")
                            .size(11.0)
                            .strong()
                            .color(egui::Color32::from_rgb(140, 140, 140)),
                    );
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
                                            .color(egui::Color32::from_rgb(210, 210, 210)),
                                    );
                                }
                            });
                    });
                }

                Tab::Settings => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            card_frame().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    egui::RichText::new("ОСНОВНЫЕ ПАРАМЕТРЫ")
                                        .size(11.0)
                                        .strong()
                                        .color(egui::Color32::from_rgb(140, 140, 140)),
                                );
                                ui.add_space(10.0);

                                egui::Grid::new("settings_grid")
                                    .num_columns(2)
                                    .spacing([20.0, 10.0])
                                    .show(ui, |ui| {
                                        ui.label("Имя компьютера:");
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.edit_device_name)
                                                .desired_width(240.0),
                                        );
                                        ui.end_row();

                                        ui.horizontal(|ui| {
                                            ui.label("Проверка связи (мин):");
                                            help_badge(
                                                ui,
                                                "Как часто программа сообщает серверу, что компьютер включён и работает.",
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

                                        ui.label("Поиск ошибок Windows (сек):");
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

                            ui.add_space(12.0);

                            // Блок AOMEI Backupper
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
                                                    .desired_width(210.0),
                                                );
                                                if ui
                                                    .add_sized(
                                                        [110.0, 24.0],
                                                        egui::Button::new("Выбрать папку..."),
                                                    )
                                                    .clicked()
                                                {
                                                    if let Some(folder) =
                                                        rfd::FileDialog::new().pick_folder()
                                                    {
                                                        self.edit_aomei_dir =
                                                            folder.to_string_lossy().to_string();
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

                                    ui.add_space(8.0);
                                    ui.checkbox(
                                        &mut self.edit_aomei_rotation,
                                        "Удалять старые копии автоматически (только для Full Backup!)",
                                    );
                                    if self.edit_aomei_rotation {
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            ui.label("Хранить последних копий:");
                                            number_input_with_arrows(
                                                ui,
                                                &mut self.edit_aomei_keep_str,
                                                1,
                                                10,
                                                1,
                                            );
                                        });
                                    }
                                }
                            });

                            ui.add_space(12.0);

                            ui.horizontal(|ui| {
                                if ui
                                    .add_sized([170.0, 32.0], primary_button("Сохранить настройки"))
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
                                    let keep_val = self
                                        .edit_aomei_keep_str
                                        .parse::<usize>()
                                        .unwrap_or(2)
                                        .clamp(1, 10);

                                    self.edit_heartbeat_str = hb_val.to_string();
                                    self.edit_sentinel_str = sent_val.to_string();
                                    self.edit_aomei_days_str = days_val.to_string();
                                    self.edit_aomei_keep_str = keep_val.to_string();

                                    if !clean_name.is_empty() {
                                        let mut st = self.shared.lock().unwrap();
                                        st.config.device_name = clean_name;
                                        st.config.heartbeat_interval_minutes = hb_val;
                                        st.config.sentinel_check_seconds = sent_val;
                                        st.config.aomei_enabled = self.edit_aomei_enabled;
                                        st.config.aomei_backup_dir =
                                            self.edit_aomei_dir.trim().to_string();
                                        st.config.aomei_max_age_days = days_val;
                                        st.config.aomei_rotation_enabled = self.edit_aomei_rotation;
                                        st.config.aomei_keep_count = keep_val;

                                        match save_config(&self.config_path, &st.config) {
                                            Ok(_) => {
                                                self.settings_notice =
                                                    "Настройки сохранены в config.json".to_string();
                                                append_log(
                                                    &self.log_path,
                                                    "Настройки обновлены через интерфейс.",
                                                );
                                            }
                                            Err(e) => {
                                                self.settings_notice =
                                                    format!("Ошибка сохранения: {}", e);
                                            }
                                        }
                                    }
                                }

                                if !self.settings_notice.is_empty() {
                                    ui.label(
                                        egui::RichText::new(&self.settings_notice)
                                            .size(12.0)
                                            .color(egui::Color32::from_rgb(180, 180, 180)),
                                    );
                                }
                            });

                            ui.add_space(14.0);

                            card_frame().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    egui::RichText::new("ПРИВЯЗКА TELEGRAM")
                                        .size(11.0)
                                        .strong()
                                        .color(egui::Color32::from_rgb(140, 140, 140)),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Если нужно подключить другой аккаунт Telegram, сбрось текущую привязку и подключи заново во вкладке «Обзор».",
                                    )
                                    .color(egui::Color32::from_rgb(165, 165, 165)),
                                );
                                ui.add_space(12.0);

                                if ui
                                    .add_enabled_ui(is_linked, |ui| {
                                        ui.add_sized([170.0, 32.0], danger_button("Отвязать Telegram"))
                                    })
                                    .inner
                                    .clicked()
                                {
                                    let mut st = self.shared.lock().unwrap();
                                    st.config.device_token.clear();
                                    st.config.chat_id.clear();
                                    let _ = save_config(&self.config_path, &st.config);
                                    append_log(
                                        &self.log_path,
                                        "Привязка Telegram сброшена пользователем.",
                                    );
                                    self.active_tab = Tab::Overview;
                                }
                            });
                        });
                }
            });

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
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(80, 86, 94)))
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
            .with_inner_size([640.0, 480.0])
            .with_min_inner_size([600.0, 440.0])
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

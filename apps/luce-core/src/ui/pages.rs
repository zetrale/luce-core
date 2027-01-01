use super::*;
pub(super) fn accent(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(90, 235, 190)
    } else {
        egui::Color32::from_rgb(0, 113, 87)
    }
}
pub(super) fn stamp(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map_or_else(
        || "—".into(),
        |d| {
            d.with_timezone(&Local)
                .format("%d.%m.%Y  %H:%M")
                .to_string()
        },
    )
}
pub(super) fn section(ui: &mut egui::Ui, p: Palette, title: &str, f: impl FnOnce(&mut egui::Ui)) {
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 9.;
        ui.colored_label(p.muted, egui::RichText::new(title).size(12.));
        f(ui);
    });
    ui.add_space(8.);
}
pub(super) fn choice(ui: &mut egui::Ui, p: Palette, label: &str, on: bool, f: impl FnOnce()) {
    let c = accent(ui);
    let b = secondary_button(label, p).min_size(egui::vec2(136., 32.));
    if ui
        .add(if on {
            b.stroke(egui::Stroke::new(1_f32, c))
                .fill(c.gamma_multiply(0.12))
        } else {
            b
        })
        .clicked()
    {
        f()
    }
}
pub(super) fn warning(ui: &mut egui::Ui, p: Palette, text: &str) {
    egui::Frame::none()
        .stroke(egui::Stroke::new(1_f32, p.red))
        .rounding(8.)
        .inner_margin(12.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.colored_label(p.red, text);
        });
}
pub(super) fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        let (r, res) = ui.allocate_exact_size(egui::vec2(32., 18.), egui::Sense::click());
        if ui
            .add(egui::Label::new(label).sense(egui::Sense::click()))
            .clicked()
            || res.clicked()
        {
            *on = !*on;
        }
        let bg = if *on {
            accent(ui)
        } else {
            ui.visuals().weak_text_color()
        };
        ui.painter().rect_filled(r, 9., bg);
        ui.painter().circle_filled(
            r.center() + egui::vec2(if *on { 7. } else { -7. }, 0.),
            6.,
            ui.visuals().panel_fill,
        );
    });
}
fn number(ui: &mut egui::Ui, label: &str, v: &mut String, min: u64, max: u64, step: u64) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(242., 24.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(label);
            },
        );
        number_input_with_arrows(ui, v, min, max, step);
    });
}
fn channels(ui: &mut egui::Ui, w: &mut bool, t: &mut bool) {
    ui.horizontal(|ui| {
        ui.label("Уведомления");
        visible_checkbox(ui, w, "Windows");
        visible_checkbox(ui, t, "Telegram");
    });
}
impl LuceApp {
    pub(super) fn feed(&self, ui: &mut egui::Ui, p: Palette) {
        let h = &self.status.history;
        let now = Local::now().timestamp();
        let (label, level) = h.state(now);
        let days = h.days(now);
        section(ui, p, "СТАБИЛЬНОСТЬ", |ui| {
            ui.colored_label(
                [p.green, p.amber, p.red][level as usize],
                format!("●  {label}"),
            );
            ui.columns(2, |cols| {
                for (i, (title, val)) in [
                    ("Без сбоев", format!("{days} дн.")),
                    (
                        "Последний сбой",
                        if h.last == 0 {
                            "Не было".into()
                        } else {
                            stamp(h.last)
                                .split_whitespace()
                                .next()
                                .unwrap_or_default()
                                .into()
                        },
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    cols[i].colored_label(p.muted, title);
                    cols[i].colored_label(
                        if i == 0 { accent(&cols[i]) } else { p.text },
                        egui::RichText::new(val).size(19.),
                    );
                }
            });
        });
        section(ui, p, "ПОСЛЕДНИЕ СОБЫТИЯ", |ui| {
            let mut day = String::new();
            for e in h.events.iter().take(15) {
                let time = stamp(e.at);
                let Some((date, hm)) = time.split_once("  ") else {
                    continue;
                };
                if day != date {
                    day = date.into();
                    ui.colored_label(p.muted, date);
                }
                ui.horizontal(|ui| {
                    ui.colored_label(p.muted, hm);
                    ui.colored_label(if e.code.is_some() { p.red } else { p.green }, "●");
                    ui.label(&e.text);
                });
            }
        });
    }
    fn save_form(&mut self) {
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
                st.config.weekly = self.weekly;
                st.config.weekday = self.weekday as u32;
                st.config.device_name = clean_name;
                st.config.heartbeat_interval_minutes = hb_val;
                st.config.sentinel_check_seconds = sent_val;
                st.config.offline_alerts_enabled = !self.edit_silent_mode;
                st.config.check_updates_enabled = self.edit_check_updates;

                st.config.uptime_alert_enabled = self.edit_uptime_enabled;
                st.config.uptime_max_days = uptime_days_val;
                st.config.uptime_notify_windows = self.edit_uptime_win;
                st.config.uptime_notify_telegram = self.edit_uptime_tg;

                st.config.track_nvidia_gpu = self.edit_track_nv_gpu;
                st.config.track_amd_gpu = self.edit_track_amd_gpu;
                st.config.track_intel_chipset = self.edit_track_intel_chip;
                st.config.track_amd_chipset = self.edit_track_amd_chip;
                st.config.driver_delay_3_days = self.edit_driver_delay_3d;
                st.config.driver_notify_windows = self.edit_driver_win;
                st.config.driver_notify_telegram = self.edit_driver_tg;

                st.config.aomei_enabled = self.edit_aomei_enabled;
                st.config.aomei_backup_dir = self.edit_aomei_dir.trim().to_string();
                st.config.aomei_max_age_days = days_val;

                match save_config(&self.config_path, &st.config) {
                    Ok(_) => {
                        self.settings_notice = "Настройки сохранены".to_string();
                        append_log(&self.log_path, "Настройки обновлены через интерфейс.");
                        Some(st.config.clone())
                    }
                    Err(e) => {
                        st.config = previous;
                        self.settings_notice = format!("Ошибка сохранения: {}", e);
                        None
                    }
                }
            };

            if cfg_to_sync.is_some() {
                if let Some(enabled) = self.pending_autostart.take() {
                    if let Err(e) = autostart::set_enabled(enabled) {
                        self.settings_notice = e;
                    }
                }
                request_refresh(&self.status_path);
            }
        } else {
            self.settings_notice = "Введите имя ПК".into();
        }
    }
    pub(super) fn settings(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        p: Palette,
        busy: bool,
        notice: Option<&str>,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            for (i, title) in ["Основные", "Мониторинг", "Драйверы", "Бэкапы и отчёты"]
                .iter()
                .enumerate()
            {
                let r = ui.add(
                    egui::Button::new(egui::RichText::new(*title).color(if i == self.section {
                        accent(ui)
                    } else {
                        p.text
                    }))
                    .frame(false)
                    .min_size(egui::vec2(106., 36.)),
                );
                if r.clicked() {
                    self.section = i;
                    self.settings_notice.clear();
                }
                if i == self.section {
                    ui.painter().line_segment(
                        [r.rect.left_bottom(), r.rect.right_bottom()],
                        egui::Stroke::new(2_f32, accent(ui)),
                    );
                }
            }
        });
        ui.add_space(12.);
        egui::TopBottomPanel::bottom("save")
            .frame(egui::Frame::none().inner_margin(6.))
            .show_inside(ui, |ui| {
                ui.vertical_centered(|ui| {
                    if ui
                        .add_sized([220., 36.], primary_button("Сохранить настройки", p))
                        .clicked()
                    {
                        self.save_form();
                    }
                    ui.label(&self.settings_notice);
                });
            });
        egui::ScrollArea::vertical()
            .id_salt(("settings", self.section))
            .show(ui, |ui| match self.section {
                0 => {
                    section(ui, p, "КОМПЬЮТЕР", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Имя компьютера");
                            ui.text_edit_singleline(&mut self.edit_device_name);
                        });
                        let startup = autostart::state();
                        let enabled = startup == autostart::State::On;
                        if let Some(message) = startup.warning() {
                            self.pending_autostart = None;
                            ui.add_enabled_ui(false, |ui| {
                                toggle(ui, &mut false, "Запускать вместе с Windows в трее");
                            });
                            warning(ui, p, message);
                            if ui.button("Автозагрузка Windows").clicked() {
                                open_url("ms-settings:startupapps");
                            }
                        } else {
                            let mut wanted = self.pending_autostart.unwrap_or(enabled);
                            toggle(ui, &mut wanted, "Запускать вместе с Windows в трее");
                            self.pending_autostart = (wanted != enabled).then_some(wanted);
                        }
                    });
                    section(ui, p, "ОБНОВЛЕНИЯ ПРИЛОЖЕНИЯ", |ui| {
                        self.update_controls(ui, p, busy, notice)
                    });
                    self.json_panel(ui, ctx, p);
                }
                1 => {
                    section(ui, p, "СВЯЗЬ И ОШИБКИ", |ui| {
                        number(ui, "Проверка связи, мин", &mut self.edit_heartbeat_str, 1, 1440, 5);
                        ui.horizontal(|ui| {
                            toggle(ui, &mut self.edit_silent_mode, "Тихий режим");
                            let (r, resp) =
                                ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
                            ui.painter().circle_stroke(
                                r.center(),
                                8.,
                                egui::Stroke::new(1_f32, p.muted),
                            );
                            ui.painter().text(
                                r.center(),
                                egui::Align2::CENTER_CENTER,
                                "!",
                                egui::FontId::proportional(13.),
                                p.text,
                            );
                            resp.on_hover_text("Если компьютер перестанет выходить на связь, бот не пришлёт предупреждение. Остальные уведомления продолжат работать как обычно");
                        });
                        number(ui, "Поиск критических ошибок, сек", &mut self.edit_sentinel_str, 15, 3600, 15);
                    });
                    section(ui, p, "ПЕРЕЗАГРУЗКА WINDOWS", |ui| {
                        toggle(ui, &mut self.edit_uptime_enabled, "Напоминать о перезагрузке");
                        if self.edit_uptime_enabled {
                            number(ui, "Дней без перезагрузки", &mut self.edit_uptime_days_str, 1, 60, 1);
                            channels(ui, &mut self.edit_uptime_win, &mut self.edit_uptime_tg);
                        }
                    });
                }
                2 => {
                    section(ui, p, "УСТАНОВЛЕНО НА ЭТОМ ПК", |ui| {
                        let installed = self.status.detected_drivers.trim();
                        if installed.is_empty() {
                            ui.colored_label(p.muted, "Ожидание проверки драйверов");
                            return;
                        }
                        egui::Grid::new("current_drivers")
                            .min_col_width(0.)
                            .spacing([12., 10.])
                            .show(ui, |ui| {
                                for entry in installed.split('·') {
                                    let (name, version) = installed_row(entry);
                                    if version.is_empty() {
                                        ui.colored_label(p.muted, name);
                                    } else {
                                        ui.label(name);
                                        ui.colored_label(
                                            accent(ui),
                                            egui::RichText::new(version).strong(),
                                        );
                                        let key = entry.trim();
                                        let date =
                                            crate::release_dates::known_date(key).or_else(|| {
                                                self.status
                                                    .driver_dates
                                                    .get(key)
                                                    .map(String::as_str)
                                            });
                                        ui.colored_label(
                                            p.muted,
                                            match date {
                                                Some(d) => format!("Выпуск · {d}"),
                                                None => "Дата выпуска не подтверждена".into(),
                                            },
                                        );
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                    section(ui, p, "ПРОВЕРЯТЬ ОБНОВЛЕНИЯ", |ui| {
                        toggle(ui, &mut self.edit_track_nv_gpu, "Видеокарта NVIDIA");
                        toggle(ui, &mut self.edit_track_amd_gpu, "Видеокарта AMD");
                        toggle(ui, &mut self.edit_track_intel_chip, "Чипсет Intel");
                        toggle(ui, &mut self.edit_track_amd_chip, "Чипсет AMD");
                        if self.edit_track_nv_gpu
                            || self.edit_track_amd_gpu
                            || self.edit_track_intel_chip
                            || self.edit_track_amd_chip
                        {
                            ui.separator();
                            toggle(ui, &mut self.edit_driver_delay_3d, "Подождать 3 дня после выхода на случай исправлений");
                            channels(ui, &mut self.edit_driver_win, &mut self.edit_driver_tg);
                        }
                    });
                }
                _ => {
                    section(ui, p, "РЕЗЕРВНЫЕ КОПИИ", |ui| {
                        toggle(ui, &mut self.edit_aomei_enabled, "Проверять копии AOMEI Backupper");
                        if self.edit_aomei_enabled {
                            ui.horizontal(|ui| {
                                ui.text_edit_singleline(&mut self.edit_aomei_dir);
                                if ui.button("Выбрать папку…").clicked() {
                                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                        self.edit_aomei_dir = d.display().to_string()
                                    }
                                }
                            });
                            number(ui, "Максимальный возраст, дн.", &mut self.edit_aomei_days_str, 1, 90, 1);
                        }
                    });
                    section(ui, p, "ОТЧЁТЫ В TELEGRAM", |ui| {
                        toggle(ui, &mut self.weekly, "Еженедельный отчёт о состоянии ПК");
                        if self.weekly {
                            let days = [
                                "Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота",
                                "Воскресенье",
                            ];
                            egui::ComboBox::from_id_salt("weekday")
                                .selected_text(days[self.weekday])
                                .show_index(ui, &mut self.weekday, 7, |i| days[i]);
                            ui.colored_label(p.muted, "Отправка при первой проверке в выбранный день. Требуется подключение Telegram.");
                        }
                    });
                }
            });
    }
}

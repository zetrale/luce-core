use super::*;
use crate::devices::Item;
#[derive(Clone, Copy)]
enum Action {
    Connect,
    Refresh,
    Revoke,
    One,
}
fn device_button(ui: &mut egui::Ui, p: Palette, action: Action, enabled: bool) -> bool {
    let (label, w, primary) = match action {
        Action::Connect => ("Разрешить через Telegram", 232., true),
        Action::Refresh => ("Обновить все", 164., true),
        Action::Revoke => ("Отозвать доступ", 178., false),
        Action::One => ("Обновить", 136., false),
    };
    let (rect, mut response) = ui.allocate_exact_size(
        egui::vec2(
            w,
            if matches!(action, Action::One) {
                32.
            } else {
                38.
            },
        ),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    if enabled {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let hover = enabled && response.hovered();
    let tone = if matches!(action, Action::Revoke) {
        p.red
    } else {
        accent(ui)
    };
    let ink = if !enabled {
        p.muted
    } else if primary {
        p.bg
    } else {
        tone
    };
    let fill = if !enabled {
        p.inner_bg
    } else if primary {
        tone.gamma_multiply(if hover { 0.83 } else { 1. })
    } else if hover {
        tone.gamma_multiply(0.15)
    } else {
        p.card_bg
    };
    let paint = ui.painter();
    paint.rect(
        rect,
        10.,
        fill,
        egui::Stroke::new(
            1_f32,
            if hover || primary && enabled {
                tone
            } else {
                p.border
            },
        ),
    );
    let c = egui::pos2(rect.left() + 21., rect.center().y);
    let stroke = egui::Stroke::new(1.6_f32, ink);
    match action {
        Action::Refresh | Action::One => {
            let arc = (0..=24)
                .map(|i| c + egui::Vec2::angled(0.3 + i as f32 * 0.21) * 6.)
                .collect();
            paint.add(egui::Shape::line(arc, stroke));
            paint.add(egui::Shape::line(
                vec![
                    c + egui::vec2(0., -5.),
                    c + egui::vec2(4., -4.8),
                    c + egui::vec2(4., -9.),
                ],
                stroke,
            ));
        }
        _ => {
            paint.circle_stroke(c, 7., stroke);
            paint.line_segment([c - egui::vec2(3., 0.), c + egui::vec2(3., 0.)], stroke);
            if matches!(action, Action::Connect) {
                paint.line_segment([c - egui::vec2(0., 3.), c + egui::vec2(0., 3.)], stroke);
            }
        }
    }
    paint.text(
        rect.center() + egui::vec2(10., 0.),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(14.),
        ink,
    );
    enabled && response.clicked()
}
fn details(ui: &mut egui::Ui, p: Palette, i: &Item) {
    ui.label(format!(
        "Сигнал · {}    Интервал · {} мин    {}",
        stamp(i.seen),
        i.minutes,
        if i.silent {
            "Тихий режим"
        } else {
            "Оповещения включены"
        }
    ));
    let Some(v) = &i.summary else {
        ui.colored_label(p.muted, "Данных пока нет");
        return;
    };
    let get = |k: &str| {
        v[k].as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Нет данных")
    };
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(p.muted, format!("Сводка · {}", stamp(i.updated / 1000)));
        if v["last"]
            .as_i64()
            .is_some_and(|t| t > 0 && i.updated / 1000 - t < 86400)
        {
            ui.colored_label(p.red, "Критический сбой");
        }
        if v["disks"]
            .as_array()
            .is_some_and(|ds| ds.iter().any(|d| d["ok"] == false))
        {
            ui.colored_label(p.red, "Проверьте диски");
        }
        if get("drivers").contains("Доступно") {
            ui.colored_label(p.amber, "Есть обновления");
        }
        if get("backup").contains("Просрочен") {
            ui.colored_label(p.amber, "Копия устарела");
        }
    });
    egui::CollapsingHeader::new("Подробнее")
        .id_salt(&i.id)
        .show(ui, |ui| {
            let uptime = v["uptime"].as_u64().map_or_else(
                || "Нет данных".into(),
                |t| format_uptime(Duration::from_secs(t)),
            );
            ui.label(format!(
                "Windows · сборка {}    Luce Core {}    Без перезагрузки · {uptime}",
                v["build"]
                    .as_u64()
                    .map_or_else(|| "—".into(), |n| n.to_string()),
                get("version")
            ));
            if let Some(n) = v["battery"].as_u64() {
                ui.label(format!("Заряд · {n}%"));
            }
            ui.label(format!(
                "Без сбоев · {} дн.    Драйверы · {}    Бэкапы · {}",
                v["days"],
                get("drivers"),
                get("backup")
            ));
            for key in ["disks", "volumes", "events"] {
                let rows = v[key].as_array().map_or(&[][..], |r| r.as_slice());
                if rows.is_empty() {
                    ui.colored_label(
                        p.muted,
                        match key {
                            "events" => "В сводке нет критических событий",
                            "disks" => "Нет данных о состоянии дисков",
                            _ => "Нет данных о томах",
                        },
                    );
                }
                for r in rows {
                    match key {
                        "events" => {
                            ui.colored_label(
                                p.red,
                                format!(
                                    "{}   Критическое событие Windows №{}",
                                    stamp(r["at"].as_i64().unwrap_or_default()),
                                    r["code"]
                                ),
                            );
                        }
                        "disks" => {
                            ui.label(format!(
                                "{} · {}",
                                r["name"].as_str().unwrap_or_default(),
                                if r["ok"] == true {
                                    "В норме"
                                } else {
                                    "Требует внимания"
                                }
                            ));
                        }
                        _ => {
                            ui.label(format!(
                                "{}   Свободно {} из {}",
                                r["drive"].as_str().unwrap_or_default(),
                                format_bytes(r["free"].as_u64().unwrap_or_default()),
                                format_bytes(r["total"].as_u64().unwrap_or_default())
                            ));
                        }
                    }
                }
            }
        });
}
impl LuceApp {
    pub(super) fn devices_page(&mut self, ui: &mut egui::Ui, p: Palette, c: &Config) {
        let guide = ui.make_persistent_id("join_pc");
        let mut expanded = ui.data(|data| data.get_temp::<bool>(guide).unwrap_or(false));
        ui.horizontal(|ui| {
            ui.heading("Мои устройства");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if expanded {
                    "Скрыть инструкцию"
                } else {
                    "Как добавить ПК?"
                };
                if ui
                    .add_sized([176., 34.], secondary_button(label, p))
                    .clicked()
                {
                    expanded = !expanded;
                    ui.data_mut(|data| data.insert_temp(guide, expanded));
                }
            });
        });
        ui.add_space(12.);
        if expanded {
            section(
                ui,
                p,
                "ПОДКЛЮЧЕНИЕ ЕЩЁ ОДНОГО ПК",
                |ui| {
                    ui.label("1. На другом ПК запустите Luce Core версии 1.3.0 или новее. Переносите только файл luce-core.exe, без config.json.");
                    ui.label("2. Откройте «Уведомления» → «Подключить Telegram». Запустите бота с тем же аккаунтом Telegram.");
                    ui.label("3. В «Моих устройствах» нажмите «Разрешить через Telegram» и подтвердите запрос в чате с ботом.");
                    ui.label("4. Когда обмен разрешён на обоих ПК, нажмите здесь «Обновить все». На один аккаунт можно подключить до трёх ПК.");
                    if ui.link("Открыть страницу загрузки Luce Core").clicked()
                    {
                        open_url(GITHUB_RELEASES_URL);
                    }
                },
            );
        }
        if c.device_token.is_empty() {
            if ui
                .link("Подключите Telegram в разделе «Уведомления»")
                .clicked()
            {
                self.active_tab = Tab::Notifications;
            }
            return;
        }
        self.remote.tick(c);
        let view = &mut self.remote;
        if view.busy {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            section(ui, p, "ОБМЕН СВОДКАМИ", |ui| {
                ui.label("До трёх ПК одного аккаунта Telegram. Разрешите обмен на каждом ПК. Передаются версии, время работы, состояние дисков, ошибки, драйверы, бэкапы и заряд. Только просмотр.");
                if !view.error.is_empty() {
                    ui.colored_label(p.red, &view.error);
                }
                if view.list.pending {
                    ui.colored_label(p.amber, "Подтвердите запрос в Telegram в течение 10 минут.");
                }
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.;
                    if !view.list.approved
                        && device_button(ui, p, Action::Connect, !view.busy && !view.list.pending)
                    {
                        let mut st = self.shared.lock().unwrap();
                        let mut next = st.config.clone();
                        next.share = true;
                        match save_config(&self.config_path, &next) {
                            Ok(()) => {
                                st.config = next;
                                view.request(&st.config, "enable", "")
                            }
                            Err(e) => view.error = e,
                        }
                    }
                    if view.list.approved && device_button(ui, p, Action::Refresh, !view.busy) {
                        view.request(c, "refresh", "");
                    }
                    if (c.share || !view.error.is_empty())
                        && device_button(ui, p, Action::Revoke, !view.busy)
                    {
                        let mut st = self.shared.lock().unwrap();
                        let mut next = st.config.clone();
                        next.share = false;
                        match save_config(&self.config_path, &next) {
                            Ok(()) => {
                                st.config = next;
                                *view = Default::default();
                                view.request(c, "disable", "")
                            }
                            Err(e) => view.error = e,
                        }
                    }
                });
            });
            let mut refresh_id = None;
            for i in &view.list.items {
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = egui::vec2(12., 8.);
                    ui.horizontal(|ui| {
                        ui.strong(&i.name);
                        if i.local {
                            ui.colored_label(accent(ui), "Этот ПК");
                        }
                        let status = view.states.get(&i.id).copied().unwrap_or(if i.online {
                            "На связи"
                        } else {
                            "Не в сети"
                        });
                        ui.colored_label(if i.online { p.green } else { p.amber }, status);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if device_button(ui, p, Action::One, !view.busy) {
                                refresh_id = Some(i.id.clone());
                            }
                        });
                    });
                    details(ui, p, i);
                });
                ui.add_space(8.);
            }
            if let Some(id) = refresh_id {
                view.request(c, "refresh", &id);
            }
        });
    }
}

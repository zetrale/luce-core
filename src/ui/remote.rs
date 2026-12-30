use super::*;
use crate::devices::Item;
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
        ui.heading("Мои устройства");
        ui.add_space(12.);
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
                ui.horizontal_wrapped(|ui| {
                    if !view.list.approved
                        && ui
                            .add_enabled(
                                !view.busy && !view.list.pending,
                                primary_button("Разрешить через Telegram", p),
                            )
                            .clicked()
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
                    if view.list.approved
                        && ui
                            .add_enabled(!view.busy, primary_button("Обновить все", p))
                            .clicked()
                    {
                        view.request(c, "refresh", "");
                    }
                    if (c.share || !view.error.is_empty())
                        && ui
                            .add_enabled(!view.busy, danger_button("Отозвать доступ"))
                            .clicked()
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
            for i in view.list.items.clone() {
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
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
                        if ui
                            .add_enabled(!view.busy, secondary_button("Обновить", p))
                            .clicked()
                        {
                            view.request(c, "refresh", &i.id);
                        }
                    });
                    details(ui, p, &i);
                });
                ui.add_space(8.);
            }
        });
    }
}

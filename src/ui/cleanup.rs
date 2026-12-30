use super::*;
fn confirm(text: &str) -> bool {
    rfd::MessageDialog::new()
        .set_title("Подтвердите очистку")
        .set_level(rfd::MessageLevel::Warning)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}
impl LuceApp {
    pub(super) fn cleanup_page(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        active: Option<CleanupKind>,
        result: Option<(String, bool)>,
    ) {
        let busy = active.is_some();
        let preview = self
            .shared
            .lock()
            .unwrap()
            .scan
            .as_ref()
            .map(|s| (s.sizes, s.skipped, s.reasons));
        let (sizes, _, reasons) = preview.unwrap_or_default();
        ui.horizontal(|ui| {
            ui.heading("Очистка");
            if ui
                .add_enabled(
                    !busy,
                    secondary_button(
                        if busy {
                            "Выполняется…"
                        } else {
                            "Оценить объём"
                        },
                        p,
                    )
                    .min_size(egui::vec2(145., 32.)),
                )
                .clicked()
            {
                self.selected.fill(false);
                self.trigger_cleanup(CleanupKind::Scan);
            }
        });
        ui.add_space(10.);
        egui::ScrollArea::vertical()
            .id_salt("cleanup")
            .show(ui, |ui| {
                section(ui, p, "ФАЙЛЫ И СРЕДСТВА WINDOWS", |ui| {
                    if let Some((msg, ok)) = result {
                        ui.colored_label(if ok { p.green } else { p.amber }, msg);
                    }
                    if let Some((_, n, _)) = preview {
                        if n > 0 {
                            ui.colored_label(p.amber, format!("Пропущено недоступных объектов · {n}"));
                        }
                    }
                    let hints = [
                        "Старше 7 дней", "Старше 24 часов", "Старше 7 дней", "Старше 7 дней", "Только закрытые браузеры", "Закройте NVIDIA App · старше 7 дней", "Завершённые установки · старше 7 дней",
                    ];
                    for i in 0..7 {
                        ui.separator();
                        ui.horizontal(|ui| {
                            if i < 5 {
                                ui.add_enabled_ui(!busy && sizes[i] > 0, |ui| {
                                    visible_checkbox(ui, &mut self.selected[i], CATEGORIES[i])
                                });
                            } else {
                                ui.label(CATEGORIES[i]);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if i >= 5
                                        && ui
                                            .add_enabled(
                                                !busy && sizes[i] > 0,
                                                secondary_button("Очистить…", p),
                                            )
                                            .clicked()
                                        && confirm(&format!(
                                            "{} · удалить до {} без корзины?",
                                            CATEGORIES[i],
                                            format_bytes(sizes[i])
                                        ))
                                    {
                                        let mut sel = [false; 7];
                                        sel[i] = true;
                                        self.selected.fill(false);
                                        self.trigger_cleanup(CleanupKind::Cache(sel));
                                    }
                                    if preview.is_some() && sizes[i] == 0 && reasons[i].is_some() {
                                        ui.colored_label(p.muted, reasons[i].unwrap_or_default());
                                        return;
                                    }
                                    ui.label(if preview.is_none() {
                                        "Оцените объём".into()
                                    } else if sizes[i] == 0 {
                                        "Нет доступных файлов".into()
                                    } else {
                                        format_bytes(sizes[i])
                                    });
                                    ui.colored_label(p.muted, hints[i]);
                                },
                            );
                        });
                        if i == 3 && self.selected[i] {
                            warning(ui, p, "Некоторые игры заново скомпилируют шейдеры. Первый запуск займёт больше времени.");
                        }
                        if i == 4 {
                            let bytes = self
                                .shared
                                .lock()
                                .unwrap()
                                .scan
                                .as_ref()
                                .map_or(0, |s| s.selected_bytes(self.selected));
                            ui.vertical_centered(|ui| {
                                let label =
                                    format!("Удалить выбранное · {}", format_bytes(bytes).replace('.', ","));
                                let remove = ui
                                    .add_enabled(
                                        !busy && bytes > 0,
                                        primary_button(&label, p)
                                            .rounding(10.)
                                            .min_size(egui::vec2(270., 40.)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if remove.hovered() {
                                    ui.painter().rect_stroke(
                                        remove.rect.expand(2.),
                                        11.,
                                        egui::Stroke::new(2_f32, accent(ui)),
                                    );
                                }
                                if remove.clicked()
                                    && confirm(&format!("Удалить до {} без корзины? Закройте игры и браузеры.", format_bytes(bytes)))
                                {
                                    self.trigger_cleanup(CleanupKind::Cache(self.selected));
                                    self.selected.fill(false);
                                }
                            });
                        }
                    }
                    for (name, label, kind, prompt) in [
                        ("Хранилище Windows", "Открыть", CleanupKind::WindowsUpdate, ""),
                        ("Корзина на всех дисках", "Очистить корзину…", CleanupKind::RecycleBin, "Безвозвратно удалить всё содержимое корзины на всех дисках независимо от размера и возраста?"),
                        ("Старые компоненты Windows", "Запустить DISM…", CleanupKind::Dism(false), "Очистить заменённые компоненты Windows с правами администратора?"),
                        (
                            "Глубокая очистка Windows",
                            "DISM /ResetBase…",
                            CleanupKind::Dism(true),
                            "Уже установленные пакеты обновлений нельзя будет удалить. Продолжить необратимую очистку?",
                        ),
                    ] {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(name);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            !busy,
                                            secondary_button(label, p)
                                                .min_size(egui::vec2(178., 26.)),
                                        )
                                        .clicked()
                                        && (prompt.is_empty() || confirm(prompt))
                                    {
                                        self.selected[3] = false;
                                        self.trigger_cleanup(kind);
                                    }
                                },
                            );
                        });
                    }
                    warning(ui, p, "После /ResetBase уже установленные пакеты обновлений нельзя будет удалить.");
                });
            });
    }
}

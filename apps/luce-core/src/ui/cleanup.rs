use super::*;

#[derive(Default, PartialEq, Clone, Copy)]
pub(super) struct Plan {
    pub files: Selection,
    pub bin: bool,
    pub windows: bool,
}

const WINDOWS: &str = "Старые компоненты Windows";
const CLOSE: [&str; 3] = ["Закройте Chrome и Edge, включая фоновые процессы. Кэш открытого браузера будет пропущен.", "Закройте NVIDIA App и дождитесь завершения загрузки или установки драйвера.", "Закройте AMD Adrenaline и дождитесь завершения установки. Удаляются только проверенные остатки распаковки."];
impl Plan {
    fn select_all(&mut self, sizes: &[u64; CATEGORIES.len()]) {
        for (i, bytes) in sizes.iter().enumerate() {
            if i != 3 {
                self.files[i] = i >= 4 || *bytes > 0;
            }
        }
        self.bin = true;
        self.windows = true;
    }

    fn enabled(self) -> bool {
        self.files.contains(&true) || self.bin || self.windows
    }

    fn estimate(self, scan: Option<&Scan>) -> (u64, bool) {
        let files = scan.map_or(0, |s| s.selected_bytes(self.files));
        let bin = if self.bin {
            scan.and_then(|s| s.bin_bytes)
        } else {
            Some(0)
        };
        (
            files.saturating_add(bin.unwrap_or_default()),
            bin.is_none() || self.windows,
        )
    }

    fn confirm(self) -> bool {
        let mut lines = Vec::new();
        if self.files.contains(&true) {
            lines.push("Выбранные файлы будут удалены без корзины.");
        }
        if self.files[4..].contains(&true) {
            lines.push("Кэш и установщики будут проверены повторно. Занятые файлы пропускаются.");
        }
        if self.bin {
            lines.push("Вся корзина на всех дисках будет очищена без возможности восстановления.");
        }
        if self.windows {
            lines.push("Очистка компонентов Windows потребует прав администратора и может занять несколько минут.");
        }
        rfd::MessageDialog::new()
            .set_title("Очистить выбранное?")
            .set_level(rfd::MessageLevel::Warning)
            .set_description(lines.join("\n\n"))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes
    }
}

fn row(
    ui: &mut egui::Ui,
    p: Palette,
    checked: &mut bool,
    enabled: bool,
    name: &str,
    hint: &str,
    size: Option<u64>,
) {
    ui.horizontal(|ui| {
        ui.add_enabled_ui(enabled, |ui| visible_checkbox(ui, checked, name));
        if name == WINDOWS {
            let (r, res) = ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
            ui.painter()
                .circle_stroke(r.center(), 8., egui::Stroke::new(1_f32, p.muted));
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "!",
                egui::FontId::proportional(13.),
                p.text,
            );
            res.on_hover_text("После обновлений Windows сохраняет предыдущие версии системных компонентов в папке WinSxS. Windows удалит устаревшие версии, которые уже заменены новыми. Личные файлы и приложения сохранятся. Очистка может занять несколько минут.");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(n) = size {
                ui.allocate_ui_with_layout(
                    egui::vec2(78., 20.),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.label(format_bytes(n).replace('.', ","));
                    },
                );
            }
            ui.colored_label(p.muted, hint);
        });
    });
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
        let (preview, bin) = {
            let st = self.shared.lock().unwrap();
            (
                st.scan.as_ref().map(|s| (s.sizes, s.skipped, s.reasons)),
                st.scan.as_ref().and_then(|s| s.bin_bytes),
            )
        };
        ui.horizontal(|ui| {
            ui.heading("Очистка");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if active == Some(CleanupKind::Scan) {
                    "Оценка…"
                } else if preview.is_some() {
                    "Обновить объём"
                } else {
                    "Оценить объём"
                };
                if ui
                    .add_enabled(
                        !busy,
                        secondary_button(label, p).min_size(egui::vec2(145., 32.)),
                    )
                    .clicked()
                {
                    self.plan.files[..4].fill(false);
                    self.trigger_cleanup(CleanupKind::Scan);
                }
            });
        });
        ui.add_space(12.);
        let footer = 84.;
        let height = (ui.available_height() - footer).max(120.);
        egui::ScrollArea::vertical()
            .id_salt("cleanup")
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                card_frame(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y=9.;
                    let (sizes, skipped, reasons) = preview.unwrap_or_default();
                    ui.horizontal(|ui|{
                        ui.label(egui::RichText::new("Выбрать").strong().size(16.));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                            let mut all=self.plan;
                            all.select_all(&sizes);
                            let selected=all==self.plan;
                            let label=if selected{"Снять все"}else{"Выбрать все"};
                            let button=secondary_button(label,p).min_size(egui::vec2(136.,32.));
                            if ui.add_enabled(!busy && preview.is_some(),button)
                                .on_hover_text(if selected{"Снять все отметки"}else{"Включая корзину и компоненты Windows. Шейдеры выбираются вручную."})
                                .clicked(){
                                self.plan=if selected{Plan::default()}else{all};
                            }
                            ui.colored_label(p.muted,"Шейдеры выбираются вручную");
                        });
                    });
                    ui.separator();
                    let hints = [
                        "Старше 7 дней", "Старше суток", "Старше 7 дней", "Старше 7 дней", "Chrome и Edge", "Старше 7 дней", "Завершённые установки",
                    ];
                    for (i, name) in CATEGORIES.iter().enumerate() {
                        if i != 0 {
                            ui.separator();
                        }
                        let hint = if preview.is_none() {
                            if active == Some(CleanupKind::Scan) {
                                "Поиск файлов…"
                            } else {
                                "Нужна оценка"
                            }
                        } else if sizes[i] == 0 {
                            reasons[i].unwrap_or("Нет подходящих файлов")
                        } else {
                            hints[i]
                        };
                        row(
                            ui,
                            p,
                            &mut self.plan.files[i],
                            !busy && (i >= 4 || sizes[i] > 0),
                            name,
                            hint,
                            preview.map(|_|sizes[i]),
                        );
                        if i >= 4 && self.plan.files[i] {
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(20.);
                                ui.colored_label(p.amber, CLOSE[i - 4]);
                            });
                        }
                        if i == 3 {
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(14.);
                                ui.colored_label(p.red, "После очистки некоторые игры заново скомпилируют шейдеры. Первый запуск займёт больше времени.");
                            });
                        }
                    }
                    ui.separator();
                    row(ui, p, &mut self.plan.bin, !busy, "Корзина на всех дисках", if bin.is_none() && preview.is_some(){"Объём неизвестен · удаление навсегда"}else{"Удаление навсегда"}, bin);
                    ui.separator();
                    row(
                        ui,
                        p,
                        &mut self.plan.windows,
                        !busy,
                        WINDOWS,
                        "Нужны права администратора · объём неизвестен",
                        None,
                    );
                    if skipped > 0 {
                        ui.colored_label(p.amber, format!("Не удалось проверить объектов · {skipped}"));
                    }
                });
                if let Some((msg, ok)) = result {
                    ui.colored_label(if ok { p.text } else { p.amber }, msg);
                }
            });
        ui.separator();
        ui.vertical_centered(|ui| {
            let (bytes, unknown) = self
                .plan
                .estimate(self.shared.lock().unwrap().scan.as_ref());
            let label = if matches!(active, Some(CleanupKind::Run(_))) {
                "Очистка…".into()
            } else if bytes > 0 {
                format!(
                    "Очистить выбранное · {}{}",
                    format_bytes(bytes).replace('.', ","),
                    if unknown { " +" } else { "" }
                )
            } else {
                "Очистить выбранное".to_owned()
            };
            let button = primary_button(&label, p)
                .rounding(10.)
                .min_size(egui::vec2(285., 42.));
            let response = ui
                .add_enabled(
                    !busy
                        && self.plan.enabled()
                        && (preview.is_some() || !self.plan.files.contains(&true)),
                    button,
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.hovered() {
                ui.painter().rect_stroke(
                    response.rect.expand(2.),
                    11.,
                    egui::Stroke::new(2_f32, accent(ui)),
                );
            }
            if unknown {
                ui.colored_label(
                    p.muted,
                    "Точный объём для части выбранных пунктов неизвестен.",
                );
            }
            if response.clicked() && self.plan.confirm() {
                let plan = std::mem::take(&mut self.plan);
                self.trigger_cleanup(CleanupKind::Run(plan));
            }
        });
    }
}

#[test]
fn bulk_selection_does_not_opt_into_shaders() {
    let mut plan = Plan::default();
    let sizes = [1, 0, 3, 4, 0, 6, 0];
    plan.select_all(&sizes);
    assert_eq!(plan.files, [true, false, true, false, true, true, true]);
    assert!(plan.bin && plan.windows);
    plan.files[3] = true;
    plan.select_all(&sizes);
    assert!(plan.files[3]);
}

#[test]
fn combined_selection() {
    let mut scan = Scan::default();
    scan.sizes = [1, 2, 3, 4, 5, 6, 7];
    scan.bin_bytes = Some(8);
    let mut plan = Plan::default();
    assert!(!plan.enabled());
    plan.bin = true;
    assert!(plan.enabled());
    assert_eq!(plan.estimate(None), (0, true));
    plan.files[5] = true;
    plan.files[6] = true;
    assert_eq!(plan.estimate(Some(&scan)), (21, false));
    plan.windows = true;
    assert_eq!(plan.estimate(Some(&scan)), (21, true));
    assert!(!plan.files[3]);
}

#[test]
fn empty_app_categories_can_be_selected() {
    let ctx = egui::Context::default();
    let mut app = LuceApp::new(
        &ctx,
        Config {
            check_updates_enabled: false,
            ..Default::default()
        },
    );
    app.active_tab = Tab::Cleanup;
    app.shared.lock().unwrap().scan = Some(Scan::default());
    let mut render = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1080., 750.),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        )
    };
    let _ = render(vec![]);
    for i in 4..7 {
        let frame = render(vec![]);
        let pos = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == CATEGORIES[i] => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("category");
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let _ = render(vec![egui::Event::PointerMoved(pos), click(true)]);
        let output = render(vec![click(false)]);
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==CLOSE[i-4])),
            "{}",
            CATEGORIES[i]
        );
    }
    assert_eq!(&app.plan.files[4..], &[true; 3]);
}

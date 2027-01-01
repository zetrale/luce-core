use super::*;
use egui::{vec2, Color32, RichText};

#[cfg(any(feature = "portable", test))]
pub(super) const RESTART_NOTE: &str = "Сохраните изменения в настройках. Core перезапустится. Открытый Explorer дождётся завершения файловых операций и восстановит вкладки.";

pub(super) enum Action {
    Install,
    Later,
}

fn accent(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(101, 242, 186)
    } else {
        Color32::from_rgb(0, 115, 80)
    }
}

pub(super) fn actions(ui: &mut egui::Ui, p: Palette, label: &str, enabled: bool) -> Option<Action> {
    ui.add_space(12.);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.;
        let bg = accent(ui);
        let fg = if ui.visuals().dark_mode {
            Color32::from_rgb(7, 32, 27)
        } else {
            Color32::WHITE
        };
        let button = egui::Button::new(RichText::new(label).size(14.).strong().color(fg))
            .fill(bg)
            .rounding(8.)
            .min_size(vec2(190., 38.));
        let install = ui.add_enabled(enabled, button).clicked();
        let later = ui
            .add_sized([100., 38.], secondary_button("Позже", p))
            .clicked();
        if install {
            Some(Action::Install)
        } else if later {
            Some(Action::Later)
        } else {
            None
        }
    })
    .inner
}

fn plain(line: &str) -> String {
    let mut text = line.replace("**", "").replace('`', "");
    while let Some(mid) = text.find("](") {
        let Some(start) = text[..mid].rfind('[') else {
            break;
        };
        let Some(end) = text[mid + 2..].find(')') else {
            break;
        };
        text.replace_range(mid..mid + 3 + end, "");
        text.remove(start);
    }
    text
}

fn notes(ui: &mut egui::Ui, p: Palette, body: &str) {
    let body = body.trim();
    if body.is_empty() {
        return;
    }
    ui.add_space(12.);
    egui::Frame::none()
        .fill(p.inner_bg)
        .rounding(10.)
        .inner_margin(14.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height((ui.ctx().screen_rect().height() - 330.).clamp(112., 260.))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.);
                    ui.spacing_mut().item_spacing.y = 7.;
                    if !body.starts_with('#') {
                        ui.label(
                            RichText::new("Что изменилось")
                                .strong()
                                .size(15.)
                                .color(p.text),
                        );
                    }
                    for (i, line) in body
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .enumerate()
                    {
                        if line.starts_with('#') {
                            if i > 0 {
                                ui.add_space(6.);
                            }
                            ui.label(
                                RichText::new(plain(line.trim_start_matches('#').trim()))
                                    .size(15.)
                                    .strong()
                                    .color(p.text),
                            );
                        } else if let Some(item) =
                            line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
                        {
                            ui.horizontal_top(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(8., 17.), egui::Sense::hover());
                                ui.painter().circle_filled(rect.center(), 2.6, accent(ui));
                                ui.vertical(|ui| {
                                    if let Some((title, detail)) =
                                        item.strip_prefix("**").and_then(|s| s.split_once("**"))
                                    {
                                        ui.spacing_mut().item_spacing.y = 2.;
                                        ui.label(
                                            RichText::new(plain(title.trim_end_matches('.')))
                                                .strong()
                                                .size(14.)
                                                .color(p.text),
                                        );
                                        if !detail.trim().is_empty() {
                                            ui.label(
                                                RichText::new(plain(detail.trim()))
                                                    .size(13.)
                                                    .color(p.sec_fg),
                                            );
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new(plain(item)).size(14.).color(p.text),
                                        );
                                    }
                                });
                            });
                        } else {
                            ui.label(RichText::new(plain(line)).size(13.).color(p.sec_fg));
                        }
                    }
                });
        });
    ui.add_space(10.);
}

fn header(ui: &mut egui::Ui, p: Palette, version: &str) {
    let color = accent(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 13.;
        let (rect, _) = ui.allocate_exact_size(vec2(46., 46.), egui::Sense::hover());
        let c = rect.center();
        let painter = ui.painter();
        painter.circle_filled(c, 23., color.gamma_multiply(0.12));
        let stroke = egui::Stroke::new(2_f32, color);
        for pt in [vec2(-7., -3.), vec2(7., -3.), vec2(0., 6.)] {
            painter.line_segment([c - vec2(0., 10.), c + pt], stroke);
        }
        painter.line_segment([c + vec2(-9., 10.), c + vec2(9., 10.)], stroke);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(format!("Luce Core {version}"))
                    .size(22.)
                    .strong()
                    .color(p.text),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Доступно обновление").size(13.).color(color));
                ui.label(
                    RichText::new(format!("·  Установлена {CURRENT_VERSION}"))
                        .size(13.)
                        .color(p.muted),
                );
            });
        });
    });
}

fn dialog(ctx: &egui::Context, p: Palette, upd: &UpdateInfo, footer: impl FnOnce(&mut egui::Ui)) {
    let width = (ctx.screen_rect().width() - 72.).clamp(320., 510.);
    egui::Window::new("Доступно обновление")
        .title_bar(false)
        .resizable(false)
        .frame(
            card_frame(p)
                .inner_margin(22.)
                .rounding(16.)
                .shadow(ctx.style().visuals.window_shadow),
        )
        .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
        .default_width(width)
        .show(ctx, |ui| {
            ui.set_width(width);
            header(ui, p, &upd.latest_version);
            notes(ui, p, &upd.release_notes);
            footer(ui);
        });
}

impl LuceApp {
    pub(super) fn update_dialog(&self, ctx: &egui::Context, p: Palette, upd: &UpdateInfo) {
        dialog(ctx, p, upd, |ui| {
            #[cfg(feature = "portable")]
            if let Some(package) = &upd.package {
                self.package_controls(ui, p, package);
                return;
            }
            if let Some(action) = actions(ui, p, "Скачать на GitHub", true) {
                if matches!(action, Action::Install) {
                    open_url(GITHUB_RELEASES_URL);
                }
                self.shared.lock().unwrap().update_dismissed = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_text_removes_markup() {
        assert_eq!(
            plain("**Core** и [Explorer](https://example.org) `1.4.1`"),
            "Core и Explorer 1.4.1"
        );
    }
    #[test]
    fn release_layout_fits_both_themes() {
        let ctx = egui::Context::default();
        for light in [false, true] {
            let p = Palette::from_light(light);
            ctx.set_visuals(if light {
                egui::Visuals::light()
            } else {
                egui::Visuals::dark()
            });
            let update = UpdateInfo {
                latest_version: "1.4.1".into(),
                release_notes: include_str!("../../../../releases/1.4.1.md").into(),
                #[cfg(feature = "portable")]
                package: None,
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(880., 600.),
                )),
                ..Default::default()
            };
            let mut size = None;
            for _ in 0..2 {
                let _ = ctx.run(input.clone(), |ctx| {
                    dialog(ctx, p, &update, |ui| {
                        ui.label(RESTART_NOTE);
                        assert!(actions(ui, p, "Скачать и обновить", true).is_none());
                        size = Some(ui.min_rect().size());
                    });
                });
            }
            let size = size.unwrap();
            assert!(size.x <= 511. && size.y < 540., "{size:?}");
        }
    }
}

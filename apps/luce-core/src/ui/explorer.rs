mod bindings;
#[cfg(feature = "portable")]
pub(super) mod bundle;
use super::{egui, primary_button, section, toggle, Palette};
use bindings::State;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const EXE: &str = "Luce Explorer.exe";

#[derive(Default)]
pub(super) struct Launcher {
    path: Option<PathBuf>,
    error: Option<String>,
    last_check: Option<Instant>,
    state: Option<State>,
    binding_error: Option<String>,
    #[cfg(feature = "portable")]
    recovery: Option<bundle::Recovery>,
    #[cfg(feature = "portable")]
    migration: Option<bundle::migration::Migration>,
}

fn candidates(core: &Path, desktop: Option<&Path>) -> impl Iterator<Item = PathBuf> {
    let module = core.join("Modules").join("Luce Explorer").join(EXE);
    let portable = desktop
        .map(|dir| ["Luce Explorer Compact", "Luce Explorer"].map(|name| dir.join(name).join(EXE)));
    std::iter::once(module).chain(portable.into_iter().flatten())
}

impl Launcher {
    pub(super) fn locate(&mut self, core: &Path) {
        self.error = None;
        self.last_check = None;
        self.binding_error = None;
        if cfg!(feature = "portable") {
            self.path = Some(core.join("Modules").join("Luce Explorer").join(EXE));
            return;
        }
        if !self.path.as_ref().is_some_and(|path| path.is_file()) {
            self.path = candidates(core, dirs::desktop_dir().as_deref())
                .find(|path| path.is_absolute() && path.is_file());
        }
    }

    fn open(&mut self) -> Result<(), String> {
        self.last_check = None;
        if !cfg!(feature = "portable") && !self.path.as_ref().is_some_and(|path| path.is_file()) {
            self.path = rfd::FileDialog::new()
                .set_title("Выберите Luce Explorer.exe")
                .add_filter("Приложение", &["exe"])
                .pick_file();
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if !path.is_absolute()
            || !path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(EXE))
        {
            self.path = None;
            return Err("Выберите файл Luce Explorer.exe.".into());
        }
        prepare(path)?;
        let result = Command::new(path)
            .current_dir(path.parent().unwrap())
            .spawn()
            .map(|_| ());
        #[cfg(feature = "portable")]
        if let Err(e) = &result {
            if bundle::recovery(path) == Some(bundle::Recovery::Rollback) {
                return Err(match bundle::Recovery::Rollback.apply(path) {
                    Ok(()) => format!("Не удалось открыть Explorer ({e}). Предыдущая версия восстановлена. Нажмите «Открыть» ещё раз."),
                    Err(undo) => format!("Не удалось открыть Explorer ({e}). Ошибка отката: {undo}"),
                });
            }
        }
        result.map_err(|e| format!("Не удалось открыть Luce Explorer. {e}"))
    }

    fn refresh(&mut self) {
        self.last_check = Some(Instant::now());
        #[cfg(feature = "portable")]
        {
            self.recovery = self.path.as_deref().and_then(bundle::recovery);
        }
        let next = self
            .path
            .as_deref()
            .and_then(|path| bindings::read(path).ok());
        if self.state != next {
            self.binding_error = None;
        }
        self.state = next;
        #[cfg(feature = "portable")]
        {
            self.migration = self
                .path
                .as_deref()
                .zip(next)
                .and_then(|(path, state)| bundle::migration::detect(path, state));
        }
    }

    fn replacement(&mut self, ui: &mut egui::Ui, p: Palette) {
        if self
            .last_check
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.refresh();
        }
        let active = matches!(self.state, Some(State::On | State::Partial));
        let mut requested = active;
        let enabled = matches!(self.state, Some(State::On | State::Off | State::Partial));
        ui.add_enabled_ui(enabled, |ui| {
            toggle(ui, &mut requested, "Заменить стандартный Проводник Windows");
        });
        let hint = match self.state {
            #[cfg(feature = "portable")]
            Some(State::Conflict) if self.migration.is_some() => "Папки и Win+E сейчас открывает отдельный Luce Explorer.",
            None if self.path.is_none() => "Сначала укажите путь к Luce Explorer через кнопку открытия.",
            None => "Не удалось проверить привязки Windows.",
            Some(State::Conflict) => "Обнаружена другая привязка папок или Win+E. Отключите её в приложении, которое её установило.",
            Some(State::Partial) => "Замена включена частично. Выключите её перед повторным включением.",
            _ => "Папки и Win+E для текущего пользователя. Перед переносом или удалением Luce Explorer выключите замену.",
        };
        ui.colored_label(
            if enabled && self.state != Some(State::Partial) {
                p.muted
            } else {
                p.amber
            },
            hint,
        );
        if enabled && requested != active {
            if let Some(path) = &self.path {
                let confirmed = !requested || rfd::MessageDialog::new()
                    .set_title("Заменить Проводник Windows?")
                    .set_description(format!("Папки и Win+E будут открываться в приложении\n{}\n\nАвтозапуск и перехват окон останутся без изменений.",path.display()))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show() == rfd::MessageDialogResult::Yes;
                if confirmed {
                    let result = (if requested { prepare(path) } else { Ok(()) }).and_then(|_| {
                        bindings::set(path, requested)
                            .map_err(|e| format!("Не удалось изменить привязки Windows. {e}"))
                    });
                    self.refresh();
                    self.binding_error = result.err();
                }
            }
        }
        #[cfg(feature = "portable")]
        if let (Some(migration), Some(path)) = (&self.migration, &self.path) {
            let clicked = ui
                .scope(|ui| {
                    let accent = super::accent(ui);
                    ui.spacing_mut().button_padding = egui::vec2(16., 8.);
                    let button = super::secondary_button(migration.label(), p)
                        .min_size(egui::vec2(0., 36.))
                        .wrap();
                    let button = if self.state == Some(State::Conflict) {
                        button
                            .stroke(egui::Stroke::new(1_f32, accent))
                            .fill(accent.gamma_multiply(0.12))
                    } else {
                        button
                    };
                    ui.add(button).clicked()
                })
                .inner;
            if clicked {
                let result = migration.confirm(path);
                self.refresh();
                self.binding_error = result.err();
            }
        }
        if let Some(message) = &self.binding_error {
            ui.colored_label(p.red, message);
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, p: Palette) {
        ui.heading("Luce Explorer");
        ui.add_space(12.);
        section(ui, p, "ФАЙЛОВЫЙ МЕНЕДЖЕР", |ui| {
            if let Some(path) = &self.path {
                #[cfg(feature = "portable")]
                if bundle::update_pending(path) {
                    ui.colored_label(p.amber, "Обновление ожидает завершения Luce Explorer. Выйдите из него через меню в трее. Core повторит попытку в течение 15 секунд.");
                } else if !path.is_file() {
                    ui.label("Встроенный проводник распакуется при первом открытии или включении замены.");
                }
                ui.colored_label(p.muted, path.display().to_string());
            } else {
                ui.label("При открытии выберите Luce Explorer.exe в папке проводника.");
            }
            if ui
                .add_sized([200., 36.], primary_button("Открыть Luce Explorer", p))
                .clicked()
            {
                self.error = self.open().err();
            }
            #[cfg(feature = "portable")]
            if let (Some(action), Some(path)) = (self.recovery, &self.path) {
                use bundle::Recovery;
                let (status, label) = match action {
                    Recovery::Rollback => ("Сохранена предыдущая версия.", "Откатить обновление"),
                    Recovery::Retry => (
                        "Обновление приостановлено после отката.",
                        "Установить встроенную версию",
                    ),
                };
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(p.muted, status);
                    if ui.link(label).clicked() && rfd::MessageDialog::new()
                        .set_title(label)
                        .set_description("Полностью закройте Luce Explorer перед заменой. Профиль и настройки сохранятся. Продолжить?")
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show() == rfd::MessageDialogResult::Yes {
                        self.error = action.apply(path).err().map(|e| e.to_string());
                        self.last_check = None;
                    }
                });
            }
            if let Some(error) = &self.error {
                ui.colored_label(p.red, error);
            }
            ui.separator();
            self.replacement(ui, p);
        });
    }
}

fn prepare(path: &Path) -> Result<(), String> {
    #[cfg(feature = "portable")]
    {
        bundle::install(path).map_err(|e| format!("Не удалось подготовить Luce Explorer. {e}"))?;
        bundle::offer_import(path).map_err(|e| e.to_string())?;
    }
    #[cfg(not(feature = "portable"))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_precedes_standalone_copies_on_redirected_desktop() {
        let core = Path::new("Core");
        let desk = Path::new("User/Desktop");
        let paths: Vec<_> = candidates(core, Some(desk)).collect();
        assert_eq!(paths[0], core.join("Modules/Luce Explorer").join(EXE));
        assert_eq!(paths[1], desk.join("Luce Explorer Compact").join(EXE));
        assert_eq!(paths[2], desk.join("Luce Explorer").join(EXE));
        assert_eq!(candidates(core, None).count(), 1);
    }
}

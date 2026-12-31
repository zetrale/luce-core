mod bindings;
#[cfg(feature = "portable")]
mod bundle;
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
        Command::new(path)
            .current_dir(path.parent().unwrap())
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Не удалось открыть Luce Explorer. {e}"))
    }

    fn refresh(&mut self) {
        self.last_check = Some(Instant::now());
        let next = self
            .path
            .as_deref()
            .and_then(|path| bindings::read(path).ok());
        if self.state != next {
            self.binding_error = None;
        }
        self.state = next;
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
        if let Some(message) = &self.binding_error {
            ui.colored_label(p.red, message);
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, p: Palette) {
        ui.heading("Luce Explorer");
        ui.add_space(12.);
        section(ui, p, "ФАЙЛОВЫЙ МЕНЕДЖЕР", |ui| {
            if let Some(path) = &self.path {
                if cfg!(feature = "portable") {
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
    bundle::install(path).map_err(|e| format!("Не удалось подготовить Luce Explorer. {e}"))?;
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

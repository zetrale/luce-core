#[path = "../../luce-explorer/crates/rf-win/src/luce_startup.rs"]
mod startup;

pub use startup::State;
use windows_registry::CURRENT_USER;

const VALUE_NAME: &str = "LuceCore";

pub fn state() -> State {
    startup::state(VALUE_NAME)
}

fn command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" --minimized", exe.display()))
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    let before = state();
    if let Some(message) = before.warning() {
        return Err(message.to_owned());
    }
    if enable == (before == State::On) {
        return Ok(());
    }
    let key = CURRENT_USER.create(startup::RUN).map_err(|e| e.to_string())?;
    if enable {
        key.set_string(VALUE_NAME, command()?)
    } else {
        key.remove_value(VALUE_NAME)
    }
    .map_err(|e| format!("Не удалось изменить автозапуск: {e}"))?;
    let after = state();
    if let Some(message) = after.warning() {
        return Err(message.to_owned());
    }
    if enable != (after == State::On) {
        return Err("Windows не применила настройку автозапуска.".into());
    }
    Ok(())
}

/// Only repair a moved executable if Windows still permits its Run entry.
pub fn sync_path_if_enabled() -> Option<String> {
    if state() != State::On {
        return None;
    }
    let expected = command().ok()?;
    let key = CURRENT_USER.open(startup::RUN).ok()?;
    let current = key.get_string(VALUE_NAME).ok()?;
    if current.eq_ignore_ascii_case(&expected) {
        return None;
    }
    CURRENT_USER.create(startup::RUN).ok()?.set_string(VALUE_NAME, &expected).ok()?;
    Some(format!("Автозапуск обновлён под новый путь: {expected}"))
}

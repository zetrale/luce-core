use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "LuceCore";

pub fn is_enabled() -> bool {
    let mut cmd = Command::new("reg.exe");
    cmd.args(["query", RUN_KEY, "/v", VALUE_NAME]);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(out) => out.status.success(),
        Err(_) => false,
    }
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    if enable {
        let exe_path = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe_str = exe_path.to_string_lossy();
        let reg_value = format!("\"{}\" --minimized", exe_str);

        let mut cmd = Command::new("reg.exe");
        cmd.args([
            "add",
            RUN_KEY,
            "/v",
            VALUE_NAME,
            "/t",
            "REG_SZ",
            "/d",
            &reg_value,
            "/f",
        ]);

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let out = cmd.output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err("Не удалось записать автозапуск в реестр Windows.".to_string())
        }
    } else {
        let mut cmd = Command::new("reg.exe");
        cmd.args(["delete", RUN_KEY, "/v", VALUE_NAME, "/f"]);

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let out = cmd.output().map_err(|e| e.to_string())?;
        if out.status.success() || !is_enabled() {
            Ok(())
        } else {
            Err("Не удалось удалить автозапуск из реестра Windows.".to_string())
        }
    }
}

/// Если автозапуск включён, сверяет путь в реестре с текущим расположением .exe и чинит при переносе
pub fn sync_path_if_enabled() -> Option<String> {
    if !is_enabled() {
        return None;
    }

    let Ok(exe_path) = std::env::current_exe() else {
        return None;
    };
    let exe_str = exe_path.to_string_lossy().to_string();
    let expected_value = format!("\"{}\" --minimized", exe_str);

    let mut cmd = Command::new("reg.exe");
    cmd.args(["query", RUN_KEY, "/v", VALUE_NAME]);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with(VALUE_NAME) {
                    let rest = trimmed[VALUE_NAME.len()..].trim_start();
                    if let Some(after_type) = rest.strip_prefix("REG_SZ") {
                        let current_val = after_type.trim();
                        if current_val.eq_ignore_ascii_case(&expected_value) {
                            return None;
                        }
                    }
                }
            }
        }
    }

    if set_enabled(true).is_ok() {
        Some(format!("Автозапуск обновлён под новый путь: {}", exe_str))
    } else {
        None
    }
}

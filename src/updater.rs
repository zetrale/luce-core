use serde::Deserialize;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub release_notes: String,
    pub html_url: String,
    pub exe_download_url: Option<String>,
}

#[derive(Deserialize, Debug)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize, Debug)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

fn parse_ver_parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

fn is_newer_version(remote: &str, current: &str) -> bool {
    let r = parse_ver_parts(remote);
    let c = parse_ver_parts(current);
    if r.is_empty() || c.is_empty() {
        return false;
    }
    let max_len = r.len().max(c.len());
    for i in 0..max_len {
        let rv = *r.get(i).unwrap_or(&0);
        let cv = *c.get(i).unwrap_or(&0);
        if rv > cv {
            return true;
        }
        if rv < cv {
            return false;
        }
    }
    false
}

pub fn check_github_update() -> Option<UpdateInfo> {
    let url = "https://api.github.com/repos/zetrale/luce-core/releases/latest";
    let resp = ureq::get(url)
        .set("User-Agent", "Luce-Core-Updater")
        .set("Accept", "application/vnd.github+json")
        .call()
        .ok()?;

    let release: GithubRelease = resp.into_json().ok()?;
    let clean_latest = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();

    if !is_newer_version(&clean_latest, CURRENT_VERSION) {
        return None;
    }

    let exe_download_url = release
        .assets
        .iter()
        .find(|a| a.name.to_lowercase().ends_with(".exe"))
        .map(|a| a.browser_download_url.clone());

    let notes = release.body.trim().to_string();

    Some(UpdateInfo {
        latest_version: clean_latest,
        release_notes: notes,
        html_url: release.html_url,
        exe_download_url,
    })
}

pub fn download_and_apply_update(download_url: &str, app_dir: &Path) -> Result<(), String> {
    let resp = ureq::get(download_url)
        .set("User-Agent", "Luce-Core-Updater")
        .call()
        .map_err(|e| format!("Ошибка загрузки: {}", e))?;

    let mut reader = resp.into_reader();
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Ошибка чтения файла: {}", e))?;

    if bytes.len() < 100_000 {
        return Err("Скачанный файл повреждён или слишком мал.".to_string());
    }

    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("luce-core.exe")
        .to_string();

    let new_exe_path = app_dir.join(format!("{}.new", exe_name));
    fs::write(&new_exe_path, &bytes).map_err(|e| format!("Не удалось сохранить файл: {}", e))?;

    // Создаём вспомогательный cmd-скрипт, который закроет старый процесс, подменит exe и запустит новый
    let bat_path = std::env::temp_dir().join("luce_core_self_update.cmd");
    let target_str = current_exe.to_string_lossy();
    let new_str = new_exe_path.to_string_lossy();

    let script = format!(
        "@echo off\r\n\
         timeout /t 1 /nobreak >nul\r\n\
         taskkill /F /IM \"{exe_name}\" >nul 2>&1\r\n\
         timeout /t 1 /nobreak >nul\r\n\
         move /Y \"{new_str}\" \"{target_str}\" >nul 2>&1\r\n\
         start \"\" \"{target_str}\"\r\n\
         del \"%~f0\"\r\n"
    );

    fs::write(&bat_path, script).map_err(|e| format!("Ошибка скрипта обновления: {}", e))?;

    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/C", &bat_path.to_string_lossy()]);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    cmd.spawn()
        .map_err(|e| format!("Не удалось запустить установщик обновления: {}", e))?;

    Ok(())
}

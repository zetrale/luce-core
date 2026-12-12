use crate::config::{append_log, Config, RuntimeStatus};
use crate::network::{format_network_error, get_retry, send_notify};
use crate::toast::send_windows_toast;
use chrono::{Local, Utc};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Default)]
pub struct DetectedDrivers {
    pub nvidia_gpu: Option<String>,
    pub amd_gpu: Option<String>,
    pub intel_chipset: Option<String>,
    pub amd_chipset: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
struct RemoteDriverEntry {
    version: String,
    release_ts: i64,
    #[serde(default)]
    is_hotfix: bool,
}

#[derive(Deserialize, Debug, Default)]
struct RemoteDriversResponse {
    nvidia_gpu: Option<RemoteDriverEntry>,
    amd_gpu: Option<RemoteDriverEntry>,
    intel_chipset: Option<RemoteDriverEntry>,
    amd_chipset: Option<RemoteDriverEntry>,
}

fn reg_query_output(args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("reg.exe");
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn extract_reg_value(text: &str, value_name: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with(value_name) {
            let rest = trimmed[value_name.len()..].trim_start();
            if let Some(after_type) = rest.strip_prefix("REG_SZ") {
                return Some(after_type.trim().to_string());
            }
        }
    }
    None
}

fn windows_ver_to_nvidia(win_ver: &str) -> Option<String> {
    let parts: Vec<&str> = win_ver.trim().split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let last_digit_p3 = parts[2].chars().last()?;
    let p4_num: u32 = parts[3].parse().ok()?;
    let combined = format!("{}{:04}", last_digit_p3, p4_num);
    if combined.len() == 5 {
        Some(format!("{}.{}", &combined[0..3], &combined[3..5]))
    } else {
        None
    }
}

fn detect_gpu_drivers() -> (Option<String>, Option<String>) {
    let mut nvidia = None;
    let mut amd = None;

    if let Some(amd_cn) = reg_query_output(&[
        "query",
        r"HKLM\SOFTWARE\AMD\CN",
        "/v",
        "RadeonSoftwareVersion",
    ]) {
        if let Some(v) = extract_reg_value(&amd_cn, "RadeonSoftwareVersion") {
            if !v.is_empty() {
                amd = Some(v);
            }
        }
    }

    let base = r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    for idx in 0..8 {
        let subkey = format!(r"{}\{:04}", base, idx);
        let Some(out) = reg_query_output(&["query", &subkey]) else {
            continue;
        };

        let provider = extract_reg_value(&out, "ProviderName")
            .unwrap_or_default()
            .to_lowercase();
        let matching_id = extract_reg_value(&out, "MatchingDeviceId")
            .unwrap_or_default()
            .to_lowercase();
        let driver_ver = extract_reg_value(&out, "DriverVersion").unwrap_or_default();

        if nvidia.is_none() && (provider.contains("nvidia") || matching_id.contains("ven_10de")) {
            if let Some(nv) = windows_ver_to_nvidia(&driver_ver) {
                nvidia = Some(nv);
            }
        }

        if amd.is_none()
            && (provider.contains("advanced micro devices")
                || provider.contains("amd")
                || matching_id.contains("ven_1002"))
        {
            if let Some(rel) = extract_reg_value(&out, "ReleaseVersion") {
                let short = rel.split('-').next().unwrap_or("").trim();
                if !short.is_empty() {
                    amd = Some(short.to_string());
                }
            } else if !driver_ver.is_empty() {
                amd = Some(driver_ver);
            }
        }
    }

    (nvidia, amd)
}

fn detect_chipset_drivers() -> (Option<String>, Option<String>) {
    let mut intel = None;
    let mut amd = None;

    let roots = [
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];

    for root in roots {
        let Some(out) = reg_query_output(&["query", root, "/s", "/v", "DisplayName"]) else {
            continue;
        };

        let mut current_key: Option<String> = None;
        for line in out.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("HKEY_") {
                current_key = Some(trimmed.to_string());
            } else if trimmed.starts_with("DisplayName") {
                let name = extract_reg_value(trimmed, "DisplayName")
                    .unwrap_or_default()
                    .to_lowercase();

                if amd.is_none() && name.contains("amd chipset software") {
                    if let Some(ref key) = current_key {
                        if let Some(v_out) =
                            reg_query_output(&["query", key, "/v", "DisplayVersion"])
                        {
                            if let Some(v) = extract_reg_value(&v_out, "DisplayVersion") {
                                if !v.is_empty() {
                                    amd = Some(v);
                                }
                            }
                        }
                    }
                }

                if intel.is_none()
                    && (name.contains("intel(r) chipset device software")
                        || name.contains("intel chipset device software"))
                {
                    if let Some(ref key) = current_key {
                        if let Some(v_out) =
                            reg_query_output(&["query", key, "/v", "DisplayVersion"])
                        {
                            if let Some(v) = extract_reg_value(&v_out, "DisplayVersion") {
                                if !v.is_empty() {
                                    intel = Some(v);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    (intel, amd)
}

pub fn detect_installed_drivers() -> DetectedDrivers {
    let (nvidia_gpu, amd_gpu) = detect_gpu_drivers();
    let (intel_chipset, amd_chipset) = detect_chipset_drivers();
    DetectedDrivers {
        nvidia_gpu,
        amd_gpu,
        intel_chipset,
        amd_chipset,
    }
}

pub fn format_detected_summary(det: &DetectedDrivers) -> String {
    let mut parts = Vec::new();
    if let Some(ref v) = det.nvidia_gpu {
        parts.push(format!("NVIDIA {}", v));
    }
    if let Some(ref v) = det.amd_gpu {
        parts.push(format!("AMD GPU {}", v));
    }
    if let Some(ref v) = det.intel_chipset {
        parts.push(format!("Intel Chipset {}", v));
    }
    if let Some(ref v) = det.amd_chipset {
        parts.push(format!("AMD Chipset {}", v));
    }
    if parts.is_empty() {
        "Драйверы из списка не найдены".to_string()
    } else {
        parts.join(" · ")
    }
}

fn parse_ver_parts(v: &str) -> Vec<u64> {
    v.trim()
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

fn is_newer_version(remote: &str, local: &str) -> bool {
    let r = parse_ver_parts(remote);
    let l = parse_ver_parts(local);
    if r.is_empty() || l.is_empty() {
        return false;
    }
    let max_len = r.len().max(l.len());
    for i in 0..max_len {
        let rv = *r.get(i).unwrap_or(&0);
        let lv = *l.get(i).unwrap_or(&0);
        if rv > lv {
            return true;
        }
        if rv < lv {
            return false;
        }
    }
    false
}

pub fn check_driver_updates(
    cfg: &Config,
    app_dir: &Path,
    status: &mut RuntimeStatus,
    log_path: &PathBuf,
) -> bool {
    let any_enabled = cfg.track_nvidia_gpu
        || cfg.track_amd_gpu
        || cfg.track_intel_chipset
        || cfg.track_amd_chipset;

    if !any_enabled {
        status.driver_status = "Отключено".to_string();
        return true;
    }

    let detected = detect_installed_drivers();
    let summary = format_detected_summary(&detected);

    let url = format!("{}/drivers", cfg.server_url.trim().trim_end_matches('/'));
    let remote: RemoteDriversResponse = match get_retry(&url, 3) {
        Ok(resp) => match resp.into_json() {
            Ok(data) => data,
            Err(e) => {
                append_log(log_path, &format!("Драйверы: ошибка разбора ответа: {}", e));
                status.driver_status = format!("{} (ошибка ответа сервера)", summary);
                return false;
            }
        },
        Err(e) => {
            append_log(log_path, &format!("Драйверы: нет связи с сервером: {}", format_network_error(&e)));
            status.driver_status = format!("{} (нет связи с сервером)", summary);
            return false;
        }
    };

    let now_ts = Utc::now().timestamp();
    let min_age_secs: i64 = if cfg.driver_delay_3_days { 3 * 86400 } else { 0 };
    let now_str = Local::now().format("%d.%m.%Y %H:%M");
    let mut updates_found = Vec::new();
    let mut waiting_hotfix = Vec::new();

    let candidates: Vec<(&str, &str, bool, &Option<String>, &Option<RemoteDriverEntry>)> = vec![
        (
            "nvidia_gpu",
            "NVIDIA видеодрайвер",
            cfg.track_nvidia_gpu,
            &detected.nvidia_gpu,
            &remote.nvidia_gpu,
        ),
        (
            "amd_gpu",
            "AMD видеодрайвер",
            cfg.track_amd_gpu,
            &detected.amd_gpu,
            &remote.amd_gpu,
        ),
        (
            "intel_chipset",
            "Intel чипсет драйвер",
            cfg.track_intel_chipset,
            &detected.intel_chipset,
            &remote.intel_chipset,
        ),
        (
            "amd_chipset",
            "AMD чипсет драйвер",
            cfg.track_amd_chipset,
            &detected.amd_chipset,
            &remote.amd_chipset,
        ),
    ];

    for (key, title, enabled, local_opt, remote_opt) in candidates {
        if !enabled {
            continue;
        }
        let (Some(local_ver), Some(rem)) = (local_opt, remote_opt) else {
            continue;
        };

        if !is_newer_version(&rem.version, local_ver) {
            continue;
        }

        let hotfix_tag = if rem.is_hotfix { " (Hotfix)" } else { "" };
        let age_secs = if rem.release_ts > 0 {
            now_ts.saturating_sub(rem.release_ts)
        } else {
            min_age_secs
        };

        if age_secs < min_age_secs {
            let days_left = ((min_age_secs - age_secs) as f64 / 86400.0).ceil() as u64;
            waiting_hotfix.push(format!(
                "{} {}{} (ждём ещё ~{} дн.)",
                title, rem.version, hotfix_tag, days_left
            ));
            continue;
        }

        updates_found.push(format!("{} {}{}", title, rem.version, hotfix_tag));

        let notify_id = format!("{}:{}", key, rem.version);
        if status.notified_drivers.contains(&notify_id) {
            continue;
        }

        let delay_note = if cfg.driver_delay_3_days {
            "Прошло 3 дня без хотфиксов — можно ставить."
        } else {
            "Доступна новая версия драйвера."
        };

        append_log(
            log_path,
            &format!(
                "Драйверы: доступен {} {}{} (установлен {}).",
                title, rem.version, hotfix_tag, local_ver
            ),
        );

        if cfg.driver_notify_windows {
            let toast_title = format!("Обновление: {}", title);
            let toast_body = format!(
                "Вышла версия {}{} (сейчас {}). {}",
                rem.version, hotfix_tag, local_ver, delay_note
            );
            send_windows_toast(app_dir, &toast_title, &toast_body);
        }

        if cfg.driver_notify_telegram && !cfg.device_token.trim().is_empty() {
            let tg_msg = format!(
                "🔵 <b>ДРАЙВЕРЫ</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nДоступен новый <b>{}</b>:\n— Новая версия: <b>{}{}</b>\n— Установлена: <code>{}</code>\n\n{}",
                cfg.device_name, now_str, title, rem.version, hotfix_tag, local_ver, delay_note
            );
            send_notify(cfg, log_path, &tg_msg);
        }

        status.notified_drivers.push(notify_id);
        if status.notified_drivers.len() > 30 {
            let overflow = status.notified_drivers.len() - 30;
            status.notified_drivers.drain(0..overflow);
        }
    }

    if !updates_found.is_empty() {
        status.driver_status = format!("Доступно: {}", updates_found.join(", "));
    } else if !waiting_hotfix.is_empty() {
        status.driver_status = format!("Проверка хотфиксов: {}", waiting_hotfix.join(", "));
    } else {
        status.driver_status = format!("Актуальны ({})", summary);
    }

    true
}

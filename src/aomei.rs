use crate::config::{append_log, Config};
use crate::network::send_notify;
use chrono::{DateTime, Local};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

pub struct AomeiState {
    last_notified_file: Option<String>,
    last_overdue_alert: Option<Instant>,
    initialized: bool,
}

impl AomeiState {
    pub fn new() -> Self {
        Self {
            last_notified_file: None,
            last_overdue_alert: None,
            initialized: false,
        }
    }
}

struct BackupFile {
    name: String,
    size_bytes: u64,
    modified: SystemTime,
}

fn format_size(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!("{:.2} ГБ", gb)
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!("{:.1} МБ", mb)
    }
}

fn scan_backup_files(dir_path: &PathBuf) -> Vec<BackupFile> {
    let mut files: Vec<BackupFile> = Vec::new();
    if let Ok(entries) = fs::read_dir(dir_path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext != "adi" && ext != "afi" {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("backup")
                        .to_string();
                    files.push(BackupFile {
                        name,
                        size_bytes: meta.len(),
                        modified,
                    });
                }
            }
        }
    }
    files.sort_by(|a, b| b.modified.cmp(&a.modified));
    files
}

/// Мгновенная проверка статуса без отправки уведомлений (для UI при сохранении настроек)
pub fn inspect_aomei_status(cfg: &Config) -> String {
    if !cfg.aomei_enabled {
        return "Отключено".to_string();
    }

    let dir_str = cfg.aomei_backup_dir.trim();
    if dir_str.is_empty() {
        return "Не указана папка бэкапов".to_string();
    }

    let dir_path = PathBuf::from(dir_str);
    if !dir_path.exists() || !dir_path.is_dir() {
        return "Папка не найдена".to_string();
    }

    let files = scan_backup_files(&dir_path);
    if files.is_empty() {
        return "Файлы .adi / .afi не найдены".to_string();
    }

    let newest = &files[0];
    let age = SystemTime::now()
        .duration_since(newest.modified)
        .unwrap_or(Duration::ZERO);
    let max_age = Duration::from_secs(cfg.aomei_max_age_days.max(1) * 24 * 3600);
    let dt: DateTime<Local> = newest.modified.into();
    let date_label = dt.format("%d.%m.%Y %H:%M").to_string();
    let size_label = format_size(newest.size_bytes);

    if age > max_age {
        format!("Просрочен ({} · {})", date_label, size_label)
    } else {
        format!("ОК ({} · {})", date_label, size_label)
    }
}

pub fn check_aomei_backups(cfg: &Config, state: &mut AomeiState, log_path: &PathBuf) -> String {
    if !cfg.aomei_enabled {
        return "Отключено".to_string();
    }

    let dir_str = cfg.aomei_backup_dir.trim();
    if dir_str.is_empty() {
        return "Не указана папка бэкапов".to_string();
    }

    let dir_path = PathBuf::from(dir_str);
    if !dir_path.exists() || !dir_path.is_dir() {
        return "Папка не найдена".to_string();
    }

    let files = scan_backup_files(&dir_path);
    let now_sys = SystemTime::now();
    let now_str = Local::now().format("%d.%m.%Y %H:%M");
    let max_age = Duration::from_secs(cfg.aomei_max_age_days.max(1) * 24 * 3600);
    let overdue_cooldown = Duration::from_secs(24 * 3600);

    if files.is_empty() {
        let should_alert = match state.last_overdue_alert {
            None => true,
            Some(t) => t.elapsed() >= overdue_cooldown,
        };
        if should_alert && !cfg.device_token.trim().is_empty() {
            let msg = format!(
                "🟠 <b>AOMEI BACKUP</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nВ папке <code>{}</code> нет файлов резервных копий (.adi / .afi).",
                cfg.device_name, now_str, dir_str
            );
            if send_notify(cfg, log_path, &msg) {
                state.last_overdue_alert = Some(Instant::now());
            }
        }
        return "Файлы .adi / .afi не найдены".to_string();
    }

    let newest = &files[0];
    let age = now_sys.duration_since(newest.modified).unwrap_or(Duration::ZERO);
    let dt: DateTime<Local> = newest.modified.into();
    let date_label = dt.format("%d.%m.%Y %H:%M").to_string();
    let size_label = format_size(newest.size_bytes);

    if !state.initialized {
        state.last_notified_file = Some(newest.name.clone());
        state.initialized = true;
    } else if age >= Duration::from_secs(120) && newest.size_bytes > 0 {
        let is_new = state.last_notified_file.as_deref() != Some(newest.name.as_str());

        if is_new {
            append_log(
                log_path,
                &format!("AOMEI: обнаружен новый бэкап {} ({}).", newest.name, size_label),
            );
            if !cfg.device_token.trim().is_empty() {
                let msg = format!(
                    "🟢 <b>AOMEI BACKUP</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nСоздана новая резервная копия:\n— Файл: <code>{}</code>\n— Размер: <b>{}</b>",
                    cfg.device_name, now_str, newest.name, size_label
                );
                send_notify(cfg, log_path, &msg);
            }
            state.last_notified_file = Some(newest.name.clone());
            state.last_overdue_alert = None;
        }
    }

    if age > max_age {
        let days = age.as_secs() / 86400;
        let should_alert = match state.last_overdue_alert {
            None => true,
            Some(t) => t.elapsed() >= overdue_cooldown,
        };
        if should_alert && !cfg.device_token.trim().is_empty() {
            let msg = format!(
                "🟠 <b>AOMEI BACKUP</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nРезервная копия устарела!\nПоследний бэкап был <b>{} дн. назад</b> ({}).\nПроверь расписание AOMEI Backupper.",
                cfg.device_name, now_str, days, date_label
            );
            if send_notify(cfg, log_path, &msg) {
                state.last_overdue_alert = Some(Instant::now());
            }
        }
        return format!("Просрочен ({} · {})", date_label, size_label);
    }

    format!("ОК ({} · {})", date_label, size_label)
}

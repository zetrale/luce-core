use crate::config::{append_log, Config};
use crate::network::send_notify;
use crate::sentinel::escape_html;
use chrono::{DateTime, Local};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub struct AomeiState {
    last_notified_file: Option<(String, SystemTime)>,
    directory: String,
    last_overdue_alert: Option<Instant>,
    initialized: bool,
}

impl AomeiState {
    pub fn new() -> Self {
        Self {
            last_notified_file: None,
            directory: String::new(),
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

fn scan_backup_files(dir_path: &Path) -> Vec<BackupFile> {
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
                if meta.len() == 0 || !meta.is_file() {
                    continue;
                }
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
    files.sort_by_key(|a| std::cmp::Reverse(a.modified));
    files
}

pub fn check_aomei_backups(cfg: &Config, state: &mut AomeiState, log_path: &Path) -> String {
    if !cfg.aomei_enabled {
        *state = AomeiState::new();
        return "Отключено".to_string();
    }

    let dir_str = cfg.aomei_backup_dir.trim();
    if dir_str.is_empty() {
        return "Не указана папка бэкапов".to_string();
    }

    let dir_path = PathBuf::from(dir_str);
    if state.directory != dir_str {
        *state = AomeiState::new();
        state.directory = dir_str.into();
    }
    let missing = fs::read_dir(&dir_path).is_err();
    let files = scan_backup_files(&dir_path);
    let now_sys = SystemTime::now();
    let now_str = Local::now().format("%d.%m.%Y %H:%M");
    let max_age = Duration::from_secs(cfg.aomei_max_age_days.max(1) * 24 * 3600);
    let overdue_cooldown = Duration::from_secs(24 * 3600);

    if files.is_empty() {
        state.initialized = true;
        let issue = if missing {
            "Папка недоступна"
        } else {
            "Непустые файлы .adi / .afi не найдены"
        };
        let should_alert = match state.last_overdue_alert {
            None => true,
            Some(t) => t.elapsed() >= overdue_cooldown,
        };
        if should_alert && !cfg.device_token.trim().is_empty() {
            let msg = format!(
                "🟠 <b>AOMEI BACKUP</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\n{issue} — <code>{}</code>",
                escape_html(&cfg.device_name), now_str, escape_html(dir_str)
            );
            if send_notify(cfg, log_path, &msg) {
                state.last_overdue_alert = Some(Instant::now());
            }
        }
        return issue.into();
    }

    let newest = &files[0];
    let age = now_sys
        .duration_since(newest.modified)
        .unwrap_or(Duration::ZERO);
    let dt: DateTime<Local> = newest.modified.into();
    let date_label = dt.format("%d.%m.%Y %H:%M").to_string();
    let size_label = format_size(newest.size_bytes);

    let fingerprint = (newest.name.clone(), newest.modified);
    if !state.initialized {
        state.last_notified_file = Some(fingerprint);
        state.initialized = true;
    } else if age >= Duration::from_secs(120) && newest.size_bytes > 0 {
        let is_new = state
            .last_notified_file
            .as_ref()
            .is_none_or(|(_, ts)| newest.modified > *ts)
            && age <= max_age;

        if is_new {
            append_log(
                log_path,
                &format!(
                    "AOMEI: обнаружен новый бэкап {} ({}).",
                    newest.name, size_label
                ),
            );
            if !cfg.device_token.trim().is_empty() {
                let msg = format!(
                    "🟢 <b>AOMEI BACKUP</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nСоздана новая резервная копия:\n— Файл: <code>{}</code>\n— Размер: <b>{}</b>",
                    escape_html(&cfg.device_name), now_str, escape_html(&newest.name), size_label
                );
                if !send_notify(cfg, log_path, &msg) {
                    return format!("Копия {date_label} · ошибка уведомления");
                }
            }
            state.last_notified_file = Some(fingerprint);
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
                escape_html(&cfg.device_name), now_str, days, date_label
            );
            if send_notify(cfg, log_path, &msg) {
                state.last_overdue_alert = Some(Instant::now());
            }
        }
        return format!("Просрочен ({} · {})", date_label, size_label);
    }

    state.last_overdue_alert = None;
    format!("ОК ({} · {})", date_label, size_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_empty_backups() {
        let root = std::env::temp_dir().join(format!("luce-adi-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let file = root.join("test.ADI");
        fs::write(&file, []).unwrap();
        assert!(scan_backup_files(&root).is_empty());
        fs::write(&file, b"copy").unwrap();
        assert_eq!(scan_backup_files(&root).len(), 1);
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

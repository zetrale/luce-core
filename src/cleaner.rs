use crate::config::append_log;
use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn format_bytes(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!("{:.2} ГБ", gb)
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        if mb >= 1.0 {
            format!("{:.1} МБ", mb)
        } else {
            let kb = bytes as f64 / 1024.0;
            format!("{:.0} КБ", kb)
        }
    }
}

fn clean_dir_recursive(
    dir: &Path,
    min_age: Duration,
    now: SystemTime,
    name_prefix_filter: Option<&[&str]>,
    remove_empty_dirs: bool,
    freed_bytes: &mut u64,
    deleted_files: &mut u32,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if meta.is_dir() {
            // Не применяем фильтр префиксов при заходе в подпапки Temp
            clean_dir_recursive(
                &path,
                min_age,
                now,
                None,
                true,
                freed_bytes,
                deleted_files,
            );
            if remove_empty_dirs {
                if let Ok(modified) = meta.modified() {
                    if now.duration_since(modified).unwrap_or(Duration::ZERO) >= min_age {
                        let _ = fs::remove_dir(&path);
                    }
                }
            }
        } else if meta.is_file() {
            if let Some(prefixes) = name_prefix_filter {
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if !prefixes.iter().any(|p| fname.starts_with(p)) {
                    continue;
                }
            }

            let Ok(modified) = meta.modified() else {
                continue;
            };
            let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
            if age < min_age {
                continue;
            }

            let size = meta.len();
            if fs::remove_file(&path).is_ok() {
                *freed_bytes += size;
                *deleted_files += 1;
            }
        }
    }
}

pub fn run_cache_cleanup(log_path: &PathBuf) -> String {
    let now = SystemTime::now();
    // Трогаем только файлы старше 24 часов (активные загрузки и установки не затрагиваются)
    let min_age = Duration::from_secs(24 * 3600);
    let mut freed_bytes = 0u64;
    let mut deleted_files = 0u32;

    // 1. Временные файлы пользователя (%TEMP%)
    let temp_dir = std::env::temp_dir();
    if temp_dir.exists() {
        clean_dir_recursive(
            &temp_dir,
            min_age,
            now,
            None,
            false,
            &mut freed_bytes,
            &mut deleted_files,
        );
    }

    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let local_path = PathBuf::from(local_app);

        // 2. Дампы сбоев Windows (CrashDumps)
        let crash_dumps = local_path.join("CrashDumps");
        if crash_dumps.exists() {
            clean_dir_recursive(
                &crash_dumps,
                min_age,
                now,
                None,
                false,
                &mut freed_bytes,
                &mut deleted_files,
            );
        }

        // 3. Старый кэш миниатюр Проводника
        let explorer_cache = local_path.join("Microsoft").join("Windows").join("Explorer");
        if explorer_cache.exists() {
            clean_dir_recursive(
                &explorer_cache,
                min_age,
                now,
                Some(&["thumbcache_", "iconcache_"]),
                false,
                &mut freed_bytes,
                &mut deleted_files,
            );
        }
    }

    let time_str = Local::now().format("%d.%m %H:%M");
    let summary = if deleted_files == 0 {
        format!("Кэш уже чист ({})", time_str)
    } else {
        format!(
            "Очищено {} (файлов: {} · {})",
            format_bytes(freed_bytes),
            deleted_files,
            time_str
        )
    };

    append_log(log_path, &format!("Очистка кэша Windows: {}", summary));
    summary
}

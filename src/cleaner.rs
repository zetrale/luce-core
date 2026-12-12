use crate::config::append_log;
use chrono::Local;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(windows)]
#[repr(C)]
struct ShQueryRbInfo {
    cb_size: u32,
    i64_size: i64,
    i64_num_items: i64,
}

#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn SHQueryRecycleBinW(
        psz_root_path: *const u16,
        p_sh_query_rb_info: *mut ShQueryRbInfo,
    ) -> i32;
    fn SHEmptyRecycleBinW(
        hwnd: *mut std::ffi::c_void,
        psz_root_path: *const u16,
        dw_flags: u32,
    ) -> i32;
}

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
            format!("{:.0} КБ", kb.max(1.0))
        }
    }
}

fn calc_dir_stats(dir: &Path) -> (u64, u32) {
    let mut bytes = 0u64;
    let mut files = 0u32;
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            let (b, f) = calc_dir_stats(&path);
            bytes += b;
            files += f;
        } else if meta.is_file() {
            bytes += meta.len();
            files += 1;
        }
    }
    (bytes, files)
}

fn clean_dir_recursive(
    dir: &Path,
    min_age: Option<Duration>,
    now: SystemTime,
    name_prefix_filter: Option<&[&str]>,
    remove_empty_dirs: bool,
    freed_bytes: &mut u64,
    deleted_files: &mut u32,
    had_permission_denied: &mut bool,
) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            if e.kind() == ErrorKind::PermissionDenied {
                *had_permission_denied = true;
            }
            return;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if meta.is_dir() {
            clean_dir_recursive(
                &path,
                min_age,
                now,
                None,
                true,
                freed_bytes,
                deleted_files,
                had_permission_denied,
            );
            if remove_empty_dirs {
                let can_remove = match min_age {
                    None => true,
                    Some(age_limit) => meta
                        .modified()
                        .map(|m| now.duration_since(m).unwrap_or(Duration::ZERO) >= age_limit)
                        .unwrap_or(false),
                };
                if can_remove {
                    if let Err(e) = fs::remove_dir(&path) {
                        if e.kind() == ErrorKind::PermissionDenied {
                            *had_permission_denied = true;
                        }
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

            if let Some(age_limit) = min_age {
                let Ok(modified) = meta.modified() else {
                    continue;
                };
                let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
                if age < age_limit {
                    continue;
                }
            }

            let size = meta.len();
            match fs::remove_file(&path) {
                Ok(_) => {
                    *freed_bytes += size;
                    *deleted_files += 1;
                }
                Err(e) => {
                    if e.kind() == ErrorKind::PermissionDenied {
                        *had_permission_denied = true;
                    }
                }
            }
        }
    }
}

pub fn run_cache_cleanup(log_path: &PathBuf) -> String {
    let now = SystemTime::now();
    // Трогаем только файлы старше 24 часов (активные загрузки и установки не затрагиваются)
    let min_age = Some(Duration::from_secs(24 * 3600));
    let mut freed_bytes = 0u64;
    let mut deleted_files = 0u32;
    let mut perm_denied = false;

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
            &mut perm_denied,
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
                &mut perm_denied,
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
                &mut perm_denied,
            );
        }
    }

    let time_str = Local::now().format("%d.%m %H:%M");
    let summary = if deleted_files == 0 {
        format!("Кэш уже чист ({})", time_str)
    } else {
        format!(
            "Кэш очищен: {} (файлов: {} · {})",
            format_bytes(freed_bytes),
            deleted_files,
            time_str
        )
    };

    append_log(log_path, &format!("Очистка кэша Windows: {}", summary));
    summary
}

pub fn run_windows_update_cleanup(log_path: &PathBuf) -> String {
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let dl_dir = PathBuf::from(sys_root)
        .join("SoftwareDistribution")
        .join("Download");

    let time_str = Local::now().format("%d.%m %H:%M");
    if !dl_dir.exists() {
        let msg = format!("Кэш обновлений уже чист ({})", time_str);
        append_log(log_path, &format!("Очистка обновлений Windows: {}", msg));
        return msg;
    }

    let (before_bytes, before_files) = calc_dir_stats(&dl_dir);
    if before_files == 0 && before_bytes == 0 {
        let msg = format!("Кэш обновлений уже чист ({})", time_str);
        append_log(log_path, &format!("Очистка обновлений Windows: {}", msg));
        return msg;
    }

    let now = SystemTime::now();
    let mut freed_bytes = 0u64;
    let mut deleted_files = 0u32;
    let mut perm_denied = false;

    clean_dir_recursive(
        &dl_dir,
        None,
        now,
        None,
        false,
        &mut freed_bytes,
        &mut deleted_files,
        &mut perm_denied,
    );

    let (rem_bytes, rem_files) = calc_dir_stats(&dl_dir);

    // Если папка защищена правами администратора — запрашиваем повышение через UAC
    if rem_bytes > 0 && perm_denied {
        let ps_elevated = r#"Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -Wait -ArgumentList '-NoProfile','-NonInteractive','-WindowStyle','Hidden','-Command','Stop-Service wuauserv -Force -ErrorAction SilentlyContinue; Remove-Item "$env:SystemRoot\SoftwareDistribution\Download\*" -Recurse -Force -ErrorAction SilentlyContinue; Start-Service wuauserv -ErrorAction SilentlyContinue'"#;

        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            ps_elevated,
        ]);

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let _ = cmd.status();

        let (after_bytes, after_files) = calc_dir_stats(&dl_dir);
        let total_freed = before_bytes.saturating_sub(after_bytes);
        let total_deleted = before_files.saturating_sub(after_files);

        let summary = if total_freed > 0 {
            format!(
                "Обновления очищены: {} (файлов: {} · {})",
                format_bytes(total_freed),
                total_deleted.max(1),
                time_str
            )
        } else {
            format!("Требуются права администратора ({})", time_str)
        };

        append_log(
            log_path,
            &format!("Очистка обновлений Windows: {}", summary),
        );
        return summary;
    }

    let actual_freed = before_bytes.saturating_sub(rem_bytes).max(freed_bytes);
    let actual_deleted = before_files.saturating_sub(rem_files).max(deleted_files);

    let summary = if actual_freed == 0 && actual_deleted == 0 {
        format!("Файлы обновлений заняты системой ({})", time_str)
    } else {
        format!(
            "Обновления очищены: {} (файлов: {} · {})",
            format_bytes(actual_freed),
            actual_deleted,
            time_str
        )
    };

    append_log(
        log_path,
        &format!("Очистка обновлений Windows: {}", summary),
    );
    summary
}

pub fn run_recycle_bin_cleanup(log_path: &PathBuf) -> String {
    let time_str = Local::now().format("%d.%m %H:%M");

    #[cfg(windows)]
    {
        let mut info = ShQueryRbInfo {
            cb_size: std::mem::size_of::<ShQueryRbInfo>() as u32,
            i64_size: 0,
            i64_num_items: 0,
        };

        let query_hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
        let items_before = if query_hr == 0 {
            info.i64_num_items.max(0) as u64
        } else {
            0
        };
        let bytes_before = if query_hr == 0 {
            info.i64_size.max(0) as u64
        } else {
            0
        };

        if query_hr == 0 && items_before == 0 && bytes_before == 0 {
            let msg = format!("Корзина уже пуста ({})", time_str);
            append_log(log_path, &format!("Очистка корзины: {}", msg));
            return msg;
        }

        // SHERB_NOCONFIRMATION (0x1) | SHERB_NOPROGRESSUI (0x2) | SHERB_NOSOUND (0x4)
        let flags = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
        let empty_hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), flags) };

        let mut after_info = ShQueryRbInfo {
            cb_size: std::mem::size_of::<ShQueryRbInfo>() as u32,
            i64_size: 0,
            i64_num_items: 0,
        };
        let _ = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut after_info) };
        let bytes_after = after_info.i64_size.max(0) as u64;
        let freed = bytes_before.saturating_sub(bytes_after);

        // 0 = S_OK, -2147418113 (0x8000FFFF) = E_UNEXPECTED (возвращается Windows, если корзина уже пуста)
        let summary = if empty_hr == 0 || empty_hr == -2147418113 {
            if freed > 0 || items_before > 0 {
                format!(
                    "Корзина очищена: {} (объектов: {} · {})",
                    format_bytes(freed.max(bytes_before)),
                    items_before.max(1),
                    time_str
                )
            } else {
                format!("Корзина уже пуста ({})", time_str)
            }
        } else {
            format!("Не удалось очистить корзину (код {:#x})", empty_hr)
        };

        append_log(log_path, &format!("Очистка корзины: {}", summary));
        summary
    }

    #[cfg(not(windows))]
    {
        format!("Доступно только в Windows ({})", time_str)
    }
}
use crate::config::append_log;
use chrono::Local;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, SystemTime};
use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO};

pub fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 Б".into();
    }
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

pub const CATEGORIES: [&str; 5] = [
    "Временные файлы (.tmp и .temp)",
    "Дампы сбоев приложений",
    "Эскизы и значки Проводника",
    "Шейдеры DirectX, NVIDIA и AMD",
    "Веб-кэш Chrome и Edge",
];
pub type Selection = [bool; CATEGORIES.len()];

struct Candidate {
    path: std::path::PathBuf,
    size: u64,
    modified: SystemTime,
    category: usize,
}

#[derive(Default)]
pub struct Scan {
    files: Vec<Candidate>,
    pub sizes: [u64; CATEGORIES.len()],
    pub skipped: usize,
}

fn ordinary(meta: &fs::Metadata) -> bool {
    // Пропускаем точки повторного анализа, системные и облачные файлы.
    meta.file_attributes() & (0x400 | 0x4 | 0x1000) == 0
}
fn safe_directory(dir: &Path) -> bool {
    dir.is_absolute()
        && dir.parent().is_some()
        && dir.ancestors().all(|p| {
            fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
        })
}
fn allowed(category: usize, name: &str) -> bool {
    match category {
        0 => name.ends_with(".tmp") || name.ends_with(".temp"),
        3 => true,
        1 => name.ends_with(".dmp"),
        2 => {
            name.ends_with(".db")
                && (name.starts_with("thumbcache_") || name.starts_with("iconcache_"))
        }
        4 => name.split_once('_').is_some_and(|(key, suffix)| {
            key.len() == 16
                && key.bytes().all(|c| c.is_ascii_hexdigit())
                && matches!(suffix, "0" | "1" | "s")
        }),
        _ => false,
    }
}
impl Scan {
    fn collect(&mut self, root: &Path, category: usize, now: SystemTime) {
        let mut pending = vec![root.to_owned()];
        while let Some(dir) = pending.pop() {
            if !safe_directory(&dir) {
                if dir.try_exists().unwrap_or(true) {
                    self.skipped += 1;
                }
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                self.skipped += 1;
                continue;
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    self.skipped += 1;
                    continue;
                };
                let Ok(meta) = entry.metadata() else {
                    self.skipped += 1;
                    continue;
                };
                if !ordinary(&meta) {
                    continue;
                }
                if meta.is_dir() && matches!(category, 0 | 3) {
                    pending.push(entry.path());
                    continue;
                }
                if !meta.is_file()
                    || meta.len() == 0
                    || !allowed(
                        category,
                        &entry.file_name().to_string_lossy().to_ascii_lowercase(),
                    )
                {
                    continue;
                }
                let Ok(modified) = meta.modified() else {
                    continue;
                };
                if now.duration_since(modified).unwrap_or_default() < Duration::from_secs(7 * 86400)
                {
                    continue;
                }
                self.sizes[category] = self.sizes[category].saturating_add(meta.len());
                self.files.push(Candidate {
                    path: entry.path(),
                    size: meta.len(),
                    modified,
                    category,
                });
            }
        }
    }
    pub fn selected_bytes(&self, selected: Selection) -> u64 {
        self.sizes
            .iter()
            .zip(selected)
            .filter(|(_, enabled)| *enabled)
            .fold(0u64, |sum, (bytes, _)| sum.saturating_add(*bytes))
    }
    fn remove_selected(self, selected: Selection) -> (u64, usize, usize) {
        let (mut bytes, mut removed, mut skipped) = (0u64, 0, 0);
        for file in self.files {
            if !selected[file.category] {
                continue;
            }
            if file.path.parent().is_some_and(safe_directory)
                && fs::symlink_metadata(&file.path).is_ok_and(|m| {
                    m.is_file()
                        && ordinary(&m)
                        && m.len() == file.size
                        && m.modified().ok() == Some(file.modified)
                })
                && fs::remove_file(&file.path).is_ok()
            {
                bytes = bytes.saturating_add(file.size);
                removed += 1;
            } else {
                skipped += 1;
            }
        }
        (bytes, removed, skipped)
    }
}

pub fn scan_cache() -> Result<Scan, String> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .ok_or("Не удалось найти профиль Windows")?;
    if !safe_directory(&local) {
        return Err("Не удалось проверить каталог профиля".into());
    }
    let mut scan = Scan::default();
    let now = SystemTime::now();
    let temp = local.join("Temp");
    if temp
        .canonicalize()
        .is_ok_and(|p| Some(p) == std::env::temp_dir().canonicalize().ok())
    {
        scan.collect(&temp, 0, now);
    }
    scan.collect(&local.join("CrashDumps"), 1, now);
    scan.collect(&local.join(r"Microsoft\Windows\Explorer"), 2, now);
    for dir in [
        "D3DSCache",
        r"NVIDIA\DXCache",
        r"NVIDIA\GLCache",
        r"AMD\DxCache",
        r"AMD\VkCache",
    ] {
        scan.collect(&local.join(dir), 3, now);
    }
    for browser in [r"Google\Chrome\User Data", r"Microsoft\Edge\User Data"] {
        let base = local.join(browser);
        if !safe_directory(&base) {
            continue;
        }
        let Ok(profiles) = fs::read_dir(base) else {
            continue;
        };
        for profile in profiles.flatten() {
            let name = profile.file_name();
            let name = name.to_string_lossy();
            if name == "Default"
                || name
                    .strip_prefix("Profile ")
                    .is_some_and(|n| n.parse::<u32>().is_ok())
            {
                scan.collect(&profile.path().join(r"Cache\Cache_Data"), 4, now);
            }
        }
    }
    Ok(scan)
}
pub fn run_cache_cleanup(log_path: &Path, scan: Scan, selection: Selection) -> String {
    let (bytes, removed, skipped) = scan.remove_selected(selection);
    let result = format!(
        "Удалено {} · файлов {removed} · пропущено {skipped} · {}",
        format_bytes(bytes),
        Local::now().format("%d.%m %H:%M")
    );
    append_log(log_path, &result);
    result
}

pub fn run_windows_update_cleanup(log_path: &Path) -> String {
    let result = if std::process::Command::new("explorer.exe")
        .arg("ms-settings:storagesense")
        .spawn()
        .is_ok()
    {
        "В разделе «Временные файлы» выберите очистку обновлений Windows."
    } else {
        "Не удалось открыть настройки хранилища Windows."
    };
    append_log(log_path, result);
    result.into()
}

pub fn run_recycle_bin_cleanup(log_path: &Path) -> String {
    let time_str = Local::now().format("%d.%m %H:%M");

    #[cfg(windows)]
    {
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            i64Size: 0,
            i64NumItems: 0,
        };

        let query_hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
        let items_before = if query_hr == 0 {
            info.i64NumItems.max(0) as u64
        } else {
            0
        };
        let bytes_before = if query_hr == 0 {
            info.i64Size.max(0) as u64
        } else {
            0
        };

        if query_hr == 0 && items_before == 0 && bytes_before == 0 {
            let msg = format!("Корзина уже пуста ({})", time_str);
            append_log(log_path, &format!("Очистка корзины: {}", msg));
            return msg;
        }

        // Сохраняем системное подтверждение удаления.
        let flags = 0;
        let empty_hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), flags) };

        let mut after_info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            i64Size: 0,
            i64NumItems: 0,
        };
        let after_hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut after_info) };
        let summary = if empty_hr != 0 {
            format!("Не удалось очистить корзину (код {empty_hr:#x})")
        } else if after_hr != 0 || query_hr != 0 || after_info.i64NumItems != 0 {
            "Не удалось подтвердить полную очистку корзины".to_string()
        } else {
            format!(
                "Корзина очищена: {} (объектов: {items_before} · {time_str})",
                format_bytes(bytes_before)
            )
        };

        append_log(log_path, &format!("Очистка корзины: {}", summary));
        summary
    }

    #[cfg(not(windows))]
    {
        format!("Доступно только в Windows ({})", time_str)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_filter_never_descends() {
        let root = std::env::temp_dir().join(format!("luce-filter-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let sub = root.join("nested");
        fs::create_dir(&sub).unwrap();
        let allowed = root.join("thumbcache_1.db");
        let other = root.join("other.db");
        let nested = sub.join("thumbcache_2.db");
        for p in [&allowed, &other, &nested] {
            fs::write(p, b"123").unwrap()
        }
        let mut scan = Scan::default();
        scan.collect(&root, 2, SystemTime::now());
        assert!(scan.files.is_empty());
        scan.collect(&root, 2, SystemTime::now() + Duration::from_secs(8 * 86400));
        assert!(allowed.exists());
        assert_eq!(scan.remove_selected([true; 5]), (3, 1, 0));
        assert!(!allowed.exists());
        assert!(other.exists() && nested.exists());
        fs::remove_file(other).unwrap();
        fs::remove_file(nested).unwrap();
        fs::remove_dir(sub).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[test]
fn only_simple_http_cache_entries() {
    assert!(allowed(4, "1234567890abcdef_0"));
    for file in [
        "Cookies",
        "Login Data",
        "index",
        "data_0",
        "1234567890abcdef_0.txt",
        "History",
    ] {
        assert!(!allowed(4, file))
    }
}
#[test]
fn changed_and_unselected_files_survive() {
    let root = std::env::temp_dir().join(format!("luce-snapshot-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("test.dmp");
    fs::write(&path, b"before").unwrap();
    let mut scan = Scan::default();
    let now = SystemTime::now() + Duration::from_secs(8 * 86400);
    scan.collect(&root, 1, now);
    assert_eq!(scan.remove_selected([false; 5]), (0, 0, 0));
    let mut scan = Scan::default();
    scan.collect(&root, 1, now);
    fs::write(&path, b"changed").unwrap();
    assert_eq!(scan.remove_selected([true; 5]), (0, 0, 1));
    assert_eq!(fs::read(&path).unwrap(), b"changed");
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}

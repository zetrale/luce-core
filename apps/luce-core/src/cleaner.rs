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

pub const CATEGORIES: [&str; 7] = [
    "Временные файлы (.tmp и .temp)",
    "Дампы сбоев приложений",
    "Эскизы и значки Проводника",
    "Шейдеры DirectX, NVIDIA и AMD",
    "Веб-кэш Chrome и Edge",
    "Загрузки NVIDIA App",
    "Загрузки AMD Adrenaline",
];
pub type Selection = [bool; CATEGORIES.len()];

struct Candidate {
    path: std::path::PathBuf,
    size: u64,
    modified: SystemTime,
    created: u64,
    category: usize,
}

#[derive(Default)]
pub struct Scan {
    files: Vec<Candidate>,
    pub sizes: [u64; CATEGORIES.len()],
    pub skipped: usize,
    pub bin_bytes: Option<u64>,
    pub reasons: [Option<&'static str>; 7],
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
        5 => ![".part", ".tmp", ".download", ".partial"]
            .iter()
            .any(|x| name.ends_with(x)),
        6 => name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "msi" | "cab" | "exe" | "7z" | "zip" | "dll" | "sys" | "cat" | "inf" | "bin"
            )
        }),
        1 => name.ends_with(".dmp"),
        2 => {
            name.ends_with(".db")
                && (name.starts_with("thumbcache_") || name.starts_with("iconcache_"))
        }
        4 => {
            matches!(
                name,
                "index" | "data_0" | "data_1" | "data_2" | "data_3" | "the-real-index"
            ) || name
                .strip_prefix("f_")
                .is_some_and(|k| k.len() == 6 && k.bytes().all(|b| b.is_ascii_hexdigit()))
                || name.split_once('_').is_some_and(|(key, suffix)| {
                    key.len() == 16
                        && key.bytes().all(|c| c.is_ascii_hexdigit())
                        && matches!(suffix, "0" | "1" | "s")
                })
        }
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
                if meta.is_dir() && matches!(category, 0 | 3 | 5 | 6) {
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
                if now.duration_since(modified).unwrap_or_default() < min_age(category) {
                    continue;
                }
                self.sizes[category] = self.sizes[category].saturating_add(meta.len());
                self.files.push(Candidate {
                    path: entry.path(),
                    created: meta.creation_time(),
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
    fn restrict_to_rescan(&mut self, fresh: Vec<Candidate>) {
        // A rescan can veto deletion, but must never expand a confirmed preview.
        let valid: std::collections::HashMap<_, _> =
            fresh.into_iter().map(|f| (f.path, f.category)).collect();
        self.files
            .retain(|f| f.category < 4 || valid.get(&f.path) == Some(&f.category));
    }
    fn remove_selected(self, selected: Selection) -> (u64, usize, usize) {
        let mut running = selected[4..].contains(&true).then(processes).flatten();
        let mut checked = std::time::Instant::now();
        let (mut bytes, mut removed, mut skipped) = (0u64, 0, 0);
        for file in self.files {
            if !selected[file.category] {
                continue;
            }
            if file.category >= 4 && checked.elapsed() >= Duration::from_millis(300) {
                running = processes();
                checked = std::time::Instant::now();
            }
            if !blocked(&running, file.category, &file.path) && remove_verified(&file) {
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
    scan_files(ScanMode::Preview, [true; 7])
}

#[test]
#[ignore = "Read-only check against the current Windows profile"]
fn profile_preview() {
    let scan = scan_cache().unwrap();
    let running = processes();
    for (i, name) in CATEGORIES.iter().enumerate() {
        let busy_bytes: u64 = scan
            .files
            .iter()
            .filter(|f| f.category == i && blocked(&running, i, &f.path))
            .map(|f| f.size)
            .sum();
        println!(
            "{name} · {} (занято приложениями · {})",
            format_bytes(scan.sizes[i]),
            format_bytes(busy_bytes)
        );
        assert!(busy_bytes <= scan.sizes[i]);
    }
}
enum ScanMode {
    Preview,
    BeforeDelete(Option<Vec<String>>),
}
impl ScanMode {
    fn blocked(&self, category: usize, root: &Path) -> bool {
        match self {
            Self::Preview => false,
            Self::BeforeDelete(running) => blocked(running, category, root),
        }
    }
}
fn scan_files(mode: ScanMode, selected: Selection) -> Result<Scan, String> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .ok_or("Не удалось найти профиль Windows")?;
    if !safe_directory(&local) {
        return Err("Не удалось проверить каталог профиля".into());
    }
    let mut scan = Scan::default();
    let now = SystemTime::now();
    if matches!(mode, ScanMode::Preview) {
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
    }
    for browser in [r"Google\Chrome\User Data", r"Microsoft\Edge\User Data"] {
        if !selected[4] {
            break;
        }
        let base = local.join(browser);
        if mode.blocked(4, &base) {
            scan.reasons[4] = Some("Закройте браузер и фоновые процессы");
            continue;
        }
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
                for dir in [r"Cache", r"Cache\Cache_Data", r"Cache\Cache_Data\index-dir"] {
                    scan.collect(&profile.path().join(dir), 4, now);
                }
            }
        }
    }
    let nv =
        Path::new(r"C:\ProgramData\NVIDIA Corporation\NVIDIA App\UpdateFramework\ota-artifacts");
    if selected[5] {
        if !mode.blocked(5, nv) {
            scan.collect(nv, 5, now);
        } else {
            scan.reasons[5] = Some("NVIDIA App или установка активна");
        }
    }
    if !selected[6] {
        return Ok(scan);
    }
    if mode.blocked(6, nv) {
        scan.reasons[6] = Some("AMD или установщик активны");
    } else {
        scan.reasons[6] = Some("Нет подтверждённых остатков");
        let log = Path::new(r"C:\Program Files\AMD\CIM\Log\Install.log");
        if let Ok(data) = fs::read(log) {
            let raw = String::from_utf8_lossy(&data)
                .replace('\0', "")
                .to_ascii_lowercase();
            let end = raw.rfind("install has completed").unwrap_or(0);
            let cutoff = fs::metadata(log)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            for root in [
                r"c:\amd\amdsoftwareinstaller",
                r"c:\amd\amdsoftwareinstaller_amdinstallmanager",
                r"c:\amd\amdsoftwareinstaller_dime_chipset",
                r"c:\amd\amd-software-installer",
            ] {
                if raw.rfind(&format!("{root}\\")).is_some_and(|i| i < end) {
                    let mut part = Scan::default();
                    part.collect(Path::new(root), 6, now);
                    scan.skipped += part.skipped;
                    for f in part.files {
                        if f.modified <= cutoff
                            && f.path.components().all(|c| {
                                !c.as_os_str()
                                    .to_string_lossy()
                                    .to_ascii_lowercase()
                                    .contains("backup")
                            })
                        {
                            scan.sizes[6] += f.size;
                            scan.files.push(f)
                        }
                    }
                }
            }
        }
    }
    if matches!(mode, ScanMode::BeforeDelete(_)) {
        return Ok(scan);
    }
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    if unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) } == 0 {
        scan.bin_bytes = Some(info.i64Size.max(0) as u64);
    }
    Ok(scan)
}
pub fn run_cache_cleanup(log_path: &Path, mut scan: Scan, selection: Selection) -> String {
    let mut notes = Vec::new();
    if selection[4..].contains(&true) {
        match scan_files(ScanMode::BeforeDelete(processes()), selection) {
            Ok(fresh) => {
                scan.restrict_to_rescan(fresh.files);
                for i in 4..7 {
                    if selection[i] {
                        if let Some(reason) =
                            fresh.reasons[i].filter(|_| fresh.sizes[i] == 0 || i == 4)
                        {
                            notes.push(format!("{} · {reason}", CATEGORIES[i]));
                        } else if fresh.sizes[i] == 0 {
                            notes.push(format!("{} · нет подходящих файлов", CATEGORIES[i]));
                        }
                    }
                }
            }
            Err(e) => {
                scan.files.retain(|f| f.category < 4);
                notes.push(e);
            }
        }
    }
    let (bytes, removed, skipped) = scan.remove_selected(selection);
    let result = format!(
        "Удалено {} · файлов {removed} · пропущено {skipped} · {}",
        format_bytes(bytes),
        Local::now().format("%d.%m %H:%M")
    );
    let result = std::iter::once(result)
        .chain(notes)
        .collect::<Vec<_>>()
        .join("\n");
    append_log(log_path, &result);
    result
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

        let flags = windows_sys::Win32::UI::Shell::SHERB_NOCONFIRMATION;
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
        assert_eq!(scan.remove_selected([true; 7]), (3, 1, 0));
        assert!(!allowed.exists());
        assert!(other.exists() && nested.exists());
        fs::remove_file(other).unwrap();
        fs::remove_file(nested).unwrap();
        fs::remove_dir(sub).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[test]
fn both_cache_formats() {
    for n in ["index", "data_0", "data_3", "f_01abcd"] {
        assert!(allowed(4, n))
    }
    assert!(allowed(4, "1234567890abcdef_0"));
    for file in [
        "Cookies",
        "Login Data",
        "data_4",
        "1234567890abcdef_0.txt",
        "History",
    ] {
        assert!(!allowed(4, file))
    }
}
#[test]
fn age_and_browser_guards() {
    assert_eq!(min_age(1).as_secs(), 86400);
    assert_eq!(min_age(4), Duration::ZERO);
    let active = Some(vec!["chrome.exe".to_string(), "setup.exe".to_string()]);
    let path = Path::new(r"C:\Google\Chrome\User Data");
    assert!(blocked(&active, 4, path));
    assert!(!blocked(&active, 4, Path::new(r"C:\Microsoft\Edge")));
    assert!(blocked(&active, 5, path) && blocked(&active, 6, path));
    for category in 4..=6 {
        assert!(!ScanMode::Preview.blocked(category, path));
        assert!(ScanMode::BeforeDelete(active.clone()).blocked(category, path));
        assert!(ScanMode::BeforeDelete(None).blocked(category, path));
    }
    assert!(!allowed(5, "update.part"));
    assert!(!allowed(6, "backup.adi"));
}
#[test]
fn rescan_never_adds_unconfirmed_files() {
    let root = std::env::temp_dir().join(format!("luce-preview-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let now = SystemTime::now() + Duration::from_secs(8 * 86400);
    let mut preview = Scan::default();
    fs::write(root.join("first.exe"), "old").unwrap();
    preview.collect(&root, 5, now);
    assert_eq!(preview.files.len(), 1);
    fs::write(root.join("later.exe"), "new").unwrap();
    fs::write(root.join("first.exe"), "changed").unwrap();
    let mut fresh = Scan::default();
    fresh.collect(&root, 5, now);
    assert_eq!(fresh.files.len(), 2);
    preview.restrict_to_rescan(fresh.files);
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].size, 3);
    assert_eq!(preview.files[0].path, root.join("first.exe"));
    fs::remove_file(root.join("later.exe")).unwrap();
    fs::remove_file(root.join("first.exe")).unwrap();
    fs::remove_dir(root).unwrap();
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
    assert_eq!(scan.remove_selected([false; 7]), (0, 0, 0));
    let mut scan = Scan::default();
    scan.collect(&root, 1, now);
    fs::write(&path, b"changed").unwrap();
    assert_eq!(scan.remove_selected([true; 7]), (0, 0, 1));
    assert_eq!(fs::read(&path).unwrap(), b"changed");
    let mut final_scan = Scan::default();
    final_scan.collect(&root, 1, now);
    assert_eq!(final_scan.remove_selected([true; 7]).1, 1);
    assert!(!path.exists());
    fs::remove_dir(root).unwrap();
}

fn min_age(category: usize) -> Duration {
    Duration::from_secs(match category {
        1 => 86400,
        4 => 0,
        _ => 7 * 86400,
    })
}
fn processes() -> Option<Vec<String>> {
    use windows_sys::Win32::{Foundation::*, System::Diagnostics::ToolHelp::*};
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of_val(&e) as _;
        let mut list = Vec::new();
        let mut ok = Process32FirstW(h, &mut e);
        while ok != 0 {
            let len = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            list.push(String::from_utf16_lossy(&e.szExeFile[..len]).to_ascii_lowercase());
            ok = Process32NextW(h, &mut e);
        }
        CloseHandle(h);
        (!list.is_empty()).then_some(list)
    }
}
fn blocked(list: &Option<Vec<String>>, cat: usize, path: &Path) -> bool {
    if cat < 4 {
        return false;
    }
    let Some(list) = list else { return true };
    list.iter().any(|n| match cat {
        4 => {
            n == if path.components().any(|c| c.as_os_str() == "Chrome") {
                "chrome.exe"
            } else {
                "msedge.exe"
            }
        }
        5 => {
            matches!(
                n.as_str(),
                "nvidia app.exe"
                    | "nvidia overlay.exe"
                    | "nvupdate.exe"
                    | "nvupdt.exe"
                    | "setup.exe"
                    | "nvidia updater.exe"
                    | "nvidia web helper.exe"
                    | "msiexec.exe"
            ) || n.contains("nvinstall")
        }
        _ => {
            n.contains("install")
                || n.contains("setup")
                || n == "msiexec.exe"
                || n == "dime.exe"
                || n == "radeonsoftware.exe"
        }
    })
}
fn remove_verified(f: &Candidate) -> bool {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::*;
    if !f.path.parent().is_some_and(safe_directory) {
        return false;
    }
    let Ok(h) = fs::OpenOptions::new()
        .access_mode(0x10000 | FILE_READ_ATTRIBUTES)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&f.path)
    else {
        return false;
    };
    if !h.metadata().is_ok_and(|m| {
        m.is_file()
            && ordinary(&m)
            && m.creation_time() == f.created
            && m.len() == f.size
            && m.modified().ok() == Some(f.modified)
    }) {
        return false;
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    unsafe {
        SetFileInformationByHandle(
            h.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as _,
        ) != 0
    }
}
const COMPONENT_CLEANUP: &str = "/Online /Cleanup-Image /StartComponentCleanup /NoRestart";
fn run_dism() -> Option<u32> {
    use windows_sys::Win32::{
        Foundation::*,
        System::{SystemInformation::GetSystemDirectoryW, Threading::*},
        UI::Shell::*,
    };
    let mut path = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return None;
    }
    let file: Vec<u16> = path[..len]
        .iter()
        .copied()
        .chain("\\Dism.exe\0".encode_utf16())
        .collect();
    let args: Vec<u16> = COMPONENT_CLEANUP.encode_utf16().chain([0]).collect();
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of_val(&info) as _;
    info.lpVerb = windows_sys::w!("runas");
    info.lpFile = file.as_ptr();
    info.lpParameters = args.as_ptr();
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    unsafe {
        if ShellExecuteExW(&mut info) == 0 || info.hProcess.is_null() {
            return None;
        }
        let mut code = 0;
        let ok = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code) != 0;
        CloseHandle(info.hProcess);
        ok.then_some(code)
    }
}
pub fn dism(log: &Path) -> String {
    let msg = match run_dism() {
        Some(0) => "Очистка компонентов Windows завершена",
        Some(3010) => "Очистка завершена. Требуется перезагрузка",
        _ => "Не удалось завершить DISM. Проверьте права и журнал DISM",
    }
    .to_owned();
    append_log(log, &msg);
    msg
}

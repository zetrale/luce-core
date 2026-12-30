use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Config {
    #[serde(default)]
    pub weekly: bool,
    #[serde(default)]
    pub weekday: u32,
    #[serde(default)]
    pub share: bool,
    pub device_name: String,
    pub server_url: String,
    pub device_token: String,
    pub chat_id: String,
    pub heartbeat_interval_minutes: u64,
    #[serde(default = "default_sentinel_interval")]
    pub sentinel_check_seconds: u64,
    #[serde(default)]
    pub offline_alerts_enabled: bool,
    #[serde(default = "default_true")]
    pub check_updates_enabled: bool,
    #[serde(default)]
    pub light_theme: bool,

    // AOMEI Backupper
    #[serde(default)]
    pub aomei_enabled: bool,
    #[serde(default)]
    pub aomei_backup_dir: String,
    #[serde(default = "default_aomei_max_age")]
    pub aomei_max_age_days: u64,

    // Проверка обновлений драйверов
    #[serde(default = "default_true")]
    pub track_nvidia_gpu: bool,
    #[serde(default = "default_true")]
    pub track_amd_gpu: bool,
    #[serde(default = "default_true")]
    pub track_intel_chipset: bool,
    #[serde(default = "default_true")]
    pub track_amd_chipset: bool,
    #[serde(default = "default_true")]
    pub driver_delay_3_days: bool,
    #[serde(default = "default_true")]
    pub driver_notify_windows: bool,
    #[serde(default = "default_true")]
    pub driver_notify_telegram: bool,

    // Накопившаяся усталость Windows
    #[serde(default = "default_true")]
    pub uptime_alert_enabled: bool,
    #[serde(default = "default_uptime_days")]
    pub uptime_max_days: u64,
    #[serde(default = "default_true")]
    pub uptime_notify_windows: bool,
    #[serde(default = "default_true")]
    pub uptime_notify_telegram: bool,
}

fn default_sentinel_interval() -> u64 {
    60
}

fn default_aomei_max_age() -> u64 {
    7
}

fn default_uptime_days() -> u64 {
    10
}

fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        let pc_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "My-PC".to_string());
        Self {
            weekly: false,
            weekday: 0,
            share: false,
            device_name: pc_name,
            server_url: "https://luce-core.a-galimov901.workers.dev".to_string(),
            device_token: "".to_string(),
            chat_id: "".to_string(),
            heartbeat_interval_minutes: 60,
            sentinel_check_seconds: 60,
            offline_alerts_enabled: false,
            check_updates_enabled: true,
            light_theme: false,
            aomei_enabled: false,
            aomei_backup_dir: String::new(),
            aomei_max_age_days: 7,
            track_nvidia_gpu: true,
            track_amd_gpu: true,
            track_intel_chipset: true,
            track_amd_chipset: true,
            driver_delay_3_days: true,
            driver_notify_windows: true,
            driver_notify_telegram: true,
            uptime_alert_enabled: true,
            uptime_max_days: 10,
            uptime_notify_windows: true,
            uptime_notify_telegram: true,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct DiskInfo {
    pub name: String,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub bus_type: String,
    #[serde(default)]
    pub size_label: String,
    #[serde(default = "default_true")]
    pub healthy: bool,
    #[serde(default)]
    pub status_label: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RuntimeStatus {
    #[serde(default)]
    pub history: crate::history::History,
    #[serde(default)]
    pub restart: bool,
    pub last_heartbeat: Option<String>,
    pub last_heartbeat_ok: Option<bool>,
    pub errors_sent_count: u32,
    #[serde(default)]
    pub aomei_status: String,
    #[serde(default)]
    pub driver_status: String,
    #[serde(default)]
    pub driver_updates: Vec<String>,
    #[serde(default)]
    pub driver_waiting: Vec<String>,
    #[serde(default)]
    pub notified_drivers: Vec<String>,
    #[serde(default)]
    pub last_uptime_alert_ts: i64,
    #[serde(default)]
    pub disks: Vec<DiskInfo>,
    #[serde(default)]
    pub volumes: Vec<Volume>,
    #[serde(default)]
    pub disks_checked: String,
    #[serde(default)]
    pub disk_health_summary: String,
    #[serde(default = "default_true")]
    pub disk_health_ok: bool,
    #[serde(default)]
    pub alerted_smart_disks: Vec<String>,
    #[serde(default)]
    pub last_cache_cleanup: Option<String>,
    #[serde(default)]
    pub shutdown_at_ts: i64,
    #[serde(default)]
    pub shutdown_warned: bool,
    #[serde(default)]
    pub refresh_requested: bool,
    #[serde(default)]
    pub refreshing: bool,
    #[serde(default)]
    pub detected_drivers: String,
    #[serde(default)]
    pub driver_dates: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub last_uptime_telegram_ts: i64,
}

impl Default for RuntimeStatus {
    fn default() -> Self {
        Self {
            last_heartbeat: None,
            history: Default::default(),
            restart: false,
            last_heartbeat_ok: None,
            errors_sent_count: 0,
            aomei_status: String::new(),
            driver_status: String::new(),
            driver_updates: Vec::new(),
            driver_waiting: Vec::new(),
            notified_drivers: Vec::new(),
            last_uptime_alert_ts: 0,
            disks: Vec::new(),
            volumes: Vec::new(),
            disks_checked: String::new(),
            disk_health_summary: String::new(),
            disk_health_ok: true,
            alerted_smart_disks: Vec::new(),
            last_cache_cleanup: None,
            shutdown_at_ts: 0,
            shutdown_warned: false,
            refresh_requested: false,
            refreshing: false,
            detected_drivers: String::new(),
            driver_dates: Default::default(),
            last_uptime_telegram_ts: 0,
        }
    }
}

pub fn get_app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Config {
    pub fn for_export(&self) -> Self {
        let mut copy = self.clone();
        copy.device_token.clear();
        copy.chat_id.clear();
        copy.share = false;
        copy
    }

    fn validate(&self) -> Result<(), String> {
        let url = url::Url::parse(self.server_url.trim()).map_err(|_| "Некорректный URL")?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("Укажите HTTPS-адрес сервера без параметров и пароля".into());
        }
        if self.device_name.trim().is_empty()
            || self.weekday > 6
            || !(1..=1440).contains(&self.heartbeat_interval_minutes)
            || !(15..=3600).contains(&self.sentinel_check_seconds)
            || !(1..=90).contains(&self.aomei_max_age_days)
            || !(1..=60).contains(&self.uptime_max_days)
        {
            return Err("Проверьте имя ПК и диапазоны интервалов".into());
        }
        Ok(())
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let data = serde_json::to_vec_pretty(value)?;
    let tmp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut file = fs::File::create_new(&tmp)?;
    let result = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn save_config(path: &Path, cfg: &Config) -> Result<(), String> {
    cfg.validate()?;
    write_json(path, cfg).map_err(|e| e.to_string())
}

pub fn load_or_create_config(path: &Path) -> Result<(Config, bool), String> {
    match fs::read(path) {
        Ok(bytes) => {
            let cfg: Config = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            cfg.validate()?;
            Ok((cfg, false))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let cfg = Config::default();
            save_config(path, &cfg)?;
            Ok((cfg, true))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn read_status(path: &Path) -> io::Result<RuntimeStatus> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(RuntimeStatus::default()),
        Err(e) => Err(e),
    }
}
pub fn load_status(path: &Path) -> RuntimeStatus {
    read_status(path).unwrap_or_default()
}

// Блокируется отдельный файл, поскольку сам JSON заменяется через rename.
pub fn edit_status(path: &Path, edit: impl FnOnce(&mut RuntimeStatus)) -> io::Result<()> {
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut st = read_status(path)?;
    edit(&mut st);
    write_json(path, &st)
}

pub fn request_refresh(path: &Path) {
    if let Err(e) = edit_status(path, |st| st.refresh_requested = true) {
        append_log(
            &path.with_file_name("luce-core.log"),
            &format!("Ошибка запроса обновления: {e}"),
        );
    }
}

pub fn append_log(log_path: &Path, message: &str) {
    use chrono::Local;
    use std::fs::OpenOptions;
    use std::io::Write;

    let now = Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("[{}] {}", now, message);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(file, "{}", line);
    }
}

pub fn read_recent_logs(log_path: &Path, max_lines: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(log_path) else {
        return Vec::new();
    };
    let start = file
        .metadata()
        .map(|m| m.len().saturating_sub(256 * 1024))
        .unwrap_or(0);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err()
        || file.take(256 * 1024).read_to_end(&mut bytes).is_err()
    {
        return Vec::new();
    }
    let content = String::from_utf8_lossy(&bytes);
    let content = if start > 0 {
        content.split_once('\n').map_or("", |(_, tail)| tail)
    } else {
        &content
    };
    let lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    if lines.len() <= max_lines {
        lines
    } else {
        lines[lines.len() - max_lines..].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_config_is_preserved() {
        let path = std::env::temp_dir().join(format!("luce-broken-{}.json", std::process::id()));
        fs::File::create_new(&path)
            .unwrap()
            .write_all(b"{bad")
            .unwrap();
        assert!(load_or_create_config(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{bad");
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn export_omits_credentials() {
        let cfg = Config {
            device_token: "test-secret".into(),
            chat_id: "test-chat".into(),
            ..Default::default()
        };
        let exported = serde_json::to_string(&cfg.for_export()).unwrap();
        assert!(!exported.contains("test-secret") && !exported.contains("test-chat"));
        assert_eq!(cfg.device_token, "test-secret");
    }
    #[test]
    fn validate_settings() {
        for addr in [
            "http://localhost",
            "https://a:b@example.com",
            "https://example.com/?q=123",
            "file:///c:/",
        ] {
            assert!(Config {
                server_url: addr.into(),
                ..Default::default()
            }
            .validate()
            .is_err());
        }
        assert!(Config {
            heartbeat_interval_minutes: u64::MAX,
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(Config::default().validate().is_ok());
    }
    #[test]
    fn parallel_updates_survive() {
        let path = std::env::temp_dir().join(format!("luce-status-{}.json", std::process::id()));
        assert!(!path.exists() && !path.with_extension("lock").exists());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..5 {
                        edit_status(&path, |s| s.errors_sent_count += 1).unwrap()
                    }
                });
            }
        });
        assert_eq!(read_status(&path).unwrap().errors_sent_count, 20);
        fs::remove_file(path.with_extension("lock")).unwrap();
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn old_status_still_loads() {
        let st: RuntimeStatus = serde_json::from_str(r#"{"errors_sent_count":7}"#).unwrap();
        assert!(!st.refresh_requested);
        assert_eq!(st.errors_sent_count, 7);
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Volume {
    pub drive: String,
    pub total: u64,
    pub free: u64,
}

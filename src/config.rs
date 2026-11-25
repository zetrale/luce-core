use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Config {
    pub device_name: String,
    pub server_url: String,
    pub device_token: String,
    pub chat_id: String,
    pub heartbeat_interval_minutes: u64,
    #[serde(default = "default_sentinel_interval")]
    pub sentinel_check_seconds: u64,
    #[serde(default = "default_aomei_enabled")]
    pub aomei_enabled: bool,
    #[serde(default)]
    pub aomei_backup_dir: String,
    #[serde(default = "default_aomei_max_age")]
    pub aomei_max_age_days: u64,
    #[serde(default)]
    pub aomei_rotation_enabled: bool,
    #[serde(default = "default_aomei_keep_count")]
    pub aomei_keep_count: usize,
}

fn default_sentinel_interval() -> u64 {
    60
}

fn default_aomei_enabled() -> bool {
    false
}

fn default_aomei_max_age() -> u64 {
    7
}

fn default_aomei_keep_count() -> usize {
    2
}

impl Default for Config {
    fn default() -> Self {
        let pc_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "My-PC".to_string());
        Self {
            device_name: pc_name,
            server_url: "https://luce-core.a-galimov901.workers.dev".to_string(),
            device_token: "".to_string(),
            chat_id: "".to_string(),
            heartbeat_interval_minutes: 60,
            sentinel_check_seconds: 60,
            aomei_enabled: false,
            aomei_backup_dir: String::new(),
            aomei_max_age_days: 7,
            aomei_rotation_enabled: false,
            aomei_keep_count: 2,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct RuntimeStatus {
    pub last_heartbeat: Option<String>,
    pub last_heartbeat_ok: Option<bool>,
    pub errors_sent_count: u32,
    pub aomei_status: String,
}

pub fn get_app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn save_config(config_path: &PathBuf, cfg: &Config) -> Result<(), String> {
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(config_path, json).map_err(|e| e.to_string())
}

pub fn load_or_create_config(config_path: &PathBuf) -> (Config, bool) {
    if config_path.exists() {
        if let Ok(content) = fs::read_to_string(config_path) {
            if let Ok(cfg) = serde_json::from_str::<Config>(&content) {
                return (cfg, false);
            }
        }
    }

    let default_cfg = Config::default();
    let _ = save_config(config_path, &default_cfg);
    (default_cfg, true)
}

pub fn load_status(status_path: &PathBuf) -> RuntimeStatus {
    if let Ok(content) = fs::read_to_string(status_path) {
        if let Ok(st) = serde_json::from_str::<RuntimeStatus>(&content) {
            return st;
        }
    }
    RuntimeStatus::default()
}

pub fn save_status(status_path: &PathBuf, status: &RuntimeStatus) {
    if let Ok(json) = serde_json::to_string_pretty(status) {
        let _ = fs::write(status_path, json);
    }
}

pub fn append_log(log_path: &PathBuf, message: &str) {
    use chrono::Local;
    use std::fs::OpenOptions;
    use std::io::Write;

    let now = Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("[{}] {}", now, message);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(file, "{}", line);
    }
}

pub fn read_recent_logs(log_path: &PathBuf, max_lines: usize) -> Vec<String> {
    let Ok(content) = fs::read_to_string(log_path) else {
        return Vec::new();
    };
    let lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    if lines.len() <= max_lines {
        lines
    } else {
        lines[lines.len() - max_lines..].to_vec()
    }
}

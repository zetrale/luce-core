use crate::config::Config;
use chrono::Local;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub type SharedState = Arc<Mutex<AppState>>;

pub struct AppState {
    pub config: Config,
    pub config_path: PathBuf,
    pub log_path: PathBuf,
    pub logs: Vec<String>,
    pub last_heartbeat: Option<String>,
    pub last_heartbeat_ok: Option<bool>,
    pub is_pairing: bool,
    pub pairing_status: String,
    pub is_sending_test: bool,
    pub errors_sent_count: u32,
    pub trigger_heartbeat_now: bool,
}

impl AppState {
    pub fn new(config: Config, config_path: PathBuf, log_path: PathBuf) -> Self {
        Self {
            config,
            config_path,
            log_path,
            logs: Vec::new(),
            last_heartbeat: None,
            last_heartbeat_ok: None,
            is_pairing: false,
            pairing_status: String::new(),
            is_sending_test: false,
            errors_sent_count: 0,
            trigger_heartbeat_now: false,
        }
    }

    pub fn is_linked(&self) -> bool {
        !self.config.device_token.trim().is_empty()
    }
}

pub fn push_log(shared: &SharedState, message: &str) {
    let now = Local::now().format("%H:%M:%S");
    let file_now = Local::now().format("%Y-%m-%d %H:%M:%S");
    let ui_line = format!("[{}] {}", now, message);
    let file_line = format!("[{}] {}", file_now, message);

    if let Ok(mut st) = shared.lock() {
        st.logs.push(ui_line);
        if st.logs.len() > 300 {
            let overflow = st.logs.len() - 300;
            st.logs.drain(0..overflow);
        }

        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&st.log_path)
        {
            let _ = writeln!(file, "{}", file_line);
        }
    }
}

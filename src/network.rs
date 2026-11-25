use crate::config::{append_log, Config};
use serde::Deserialize;
use std::path::PathBuf;
use std::process::Command;

#[derive(Deserialize, Debug)]
pub struct PairStartResponse {
    pub code: String,
    pub bot_url: String,
}

#[derive(Deserialize, Debug)]
pub struct PairStatusResponse {
    pub linked: bool,
    pub chat_id: Option<String>,
    pub device_token: Option<String>,
}

pub fn open_url(url: &str) {
    let _ = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

pub fn send_notify(cfg: &Config, log_path: &PathBuf, text: &str) -> bool {
    if cfg.device_token.trim().is_empty() {
        return false;
    }

    let url = format!("{}/notify", cfg.server_url.trim_end_matches('/'));
    let payload = ureq::json!({ "message": text });

    match ureq::post(&url)
        .set("X-Device-Token", &cfg.device_token)
        .send_json(payload)
    {
        Ok(resp) => {
            append_log(
                log_path,
                &format!("Уведомление отправлено в Telegram (статус {}).", resp.status()),
            );
            true
        }
        Err(e) => {
            append_log(log_path, &format!("Ошибка отправки уведомления: {}", e));
            false
        }
    }
}

pub fn send_heartbeat(cfg: &Config, log_path: &PathBuf) -> bool {
    if cfg.device_token.trim().is_empty() {
        return false;
    }

    let url = format!("{}/heartbeat", cfg.server_url.trim_end_matches('/'));

    match ureq::post(&url)
        .set("X-Device-Token", &cfg.device_token)
        .send_json(ureq::json!({}))
    {
        Ok(resp) => {
            append_log(
                log_path,
                &format!("Heartbeat отправлен (статус {}).", resp.status()),
            );
            true
        }
        Err(e) => {
            append_log(log_path, &format!("Ошибка отправки Heartbeat: {}", e));
            false
        }
    }
}

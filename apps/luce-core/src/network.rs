use crate::config::{append_log, Config};
use serde::Deserialize;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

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

pub fn build_http_agent(connect_secs: u64, io_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .https_only(true)
        .redirects(0)
        .timeout(Duration::from_secs(connect_secs + io_secs))
        .timeout_connect(Duration::from_secs(connect_secs))
        .timeout_read(Duration::from_secs(io_secs))
        .timeout_write(Duration::from_secs(io_secs))
        .user_agent(concat!("LuceCore/", env!("CARGO_PKG_VERSION")))
        .build()
}

static DEFAULT_HTTP: LazyLock<ureq::Agent> = LazyLock::new(|| build_http_agent(12, 15));

pub fn post_json_retry(
    url: &str,
    device_token: Option<&str>,
    payload: ureq::serde_json::Value,
    attempts: usize,
) -> Result<ureq::Response, Box<ureq::Error>> {
    let total_attempts = attempts.max(1);
    for attempt in 1..=total_attempts {
        let mut req = DEFAULT_HTTP.post(url);
        if let Some(token) = device_token {
            req = req.set("X-Device-Token", token);
        }

        match req.send_json(&payload) {
            Ok(resp) if (200..300).contains(&resp.status()) => return Ok(resp),
            Ok(resp) => return Err(Box::new(ureq::Error::Status(resp.status(), resp))),
            Err(ureq::Error::Status(code, resp)) => {
                return Err(Box::new(ureq::Error::Status(code, resp)));
            }
            Err(err) => {
                if attempt >= total_attempts {
                    return Err(Box::new(err));
                }
                thread::sleep(Duration::from_millis(1200 * attempt as u64));
            }
        }
    }
    unreachable!()
}

pub fn get_retry(url: &str, attempts: usize) -> Result<ureq::Response, Box<ureq::Error>> {
    let total_attempts = attempts.max(1);
    for attempt in 1..=total_attempts {
        match DEFAULT_HTTP.get(url).call() {
            Ok(resp) if (200..300).contains(&resp.status()) => return Ok(resp),
            Ok(resp) => return Err(Box::new(ureq::Error::Status(resp.status(), resp))),
            Err(ureq::Error::Status(code, resp)) => {
                return Err(Box::new(ureq::Error::Status(code, resp)));
            }
            Err(err) => {
                if attempt >= total_attempts {
                    return Err(Box::new(err));
                }
                thread::sleep(Duration::from_millis(1200 * attempt as u64));
            }
        }
    }
    unreachable!()
}

pub fn format_network_error(err: &ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, resp) => {
            if *code == 404 {
                format!(
                    "HTTP 404 ({}) — маршрут не найден. Проверь URL сервера или перепривяжи Telegram.",
                    resp.status_text()
                )
            } else if *code == 401 || *code == 403 {
                format!(
                    "HTTP {} ({}) — токен устройства отклонён. Нажми «Отвязать Telegram» и подключи заново.",
                    code,
                    resp.status_text()
                )
            } else {
                format!("HTTP {} ({})", code, resp.status_text())
            }
        }
        ureq::Error::Transport(t) => {
            let raw = t.to_string();
            if raw.contains("10060") || raw.to_lowercase().contains("tls connection init failed") {
                format!(
                    "{} — таймаут TLS-соединения. Проверьте доступность сети и сервера Luce Core.",
                    raw
                )
            } else {
                raw
            }
        }
    }
}

pub fn open_url(url: &str) {
    let _ = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

pub fn send_notify(cfg: &Config, log_path: &Path, text: &str) -> bool {
    if cfg.device_token.trim().is_empty() {
        return false;
    }

    let url = format!("{}/notify", cfg.server_url.trim().trim_end_matches('/'));
    let payload = ureq::json!({ "message": text });

    match post_json_retry(&url, Some(&cfg.device_token), payload, 3) {
        Ok(resp) => {
            crate::history::delivered(log_path, text);
            append_log(
                log_path,
                &format!(
                    "Уведомление отправлено в Telegram (статус {}).",
                    resp.status()
                ),
            );
            true
        }
        Err(e) => {
            append_log(
                log_path,
                &format!("Ошибка отправки уведомления: {}", format_network_error(&e)),
            );
            false
        }
    }
}

pub fn send_heartbeat(cfg: &Config, log_path: &Path) -> bool {
    if cfg.device_token.trim().is_empty() {
        return false;
    }

    let url = format!("{}/heartbeat", cfg.server_url.trim().trim_end_matches('/'));
    let payload = ureq::json!({
        "offline_alerts": cfg.offline_alerts_enabled,
        "heartbeat_interval_minutes": cfg.heartbeat_interval_minutes
    });

    match post_json_retry(&url, Some(&cfg.device_token), payload, 3) {
        Ok(resp) => {
            append_log(
                log_path,
                &format!("Проверка связи отправлена (статус {}).", resp.status()),
            );
            true
        }
        Err(e) => {
            append_log(
                log_path,
                &format!("Ошибка проверки связи: {}", format_network_error(&e)),
            );
            false
        }
    }
}

pub fn send_shutdown(cfg: &Config, log_path: &Path) {
    if cfg.device_token.trim().is_empty() {
        return;
    }

    let url = format!("{}/shutdown", cfg.server_url.trim().trim_end_matches('/'));
    let agent = build_http_agent(2, 2);

    let sent = agent
        .post(&url)
        .set("X-Device-Token", &cfg.device_token)
        .send_json(ureq::json!({}));

    append_log(
        log_path,
        if sent.is_ok_and(|r| (200..300).contains(&r.status())) {
            "Сервер предупреждён о завершении работы."
        } else {
            "Не удалось предупредить сервер о завершении работы."
        },
    );
}

pub fn send_unlink(server_url: &str, device_token: &str, log_path: &Path) {
    if device_token.trim().is_empty() {
        return;
    }

    let url = format!("{}/unlink", server_url.trim().trim_end_matches('/'));
    match post_json_retry(&url, Some(device_token), ureq::json!({}), 2) {
        Ok(_) => append_log(log_path, "Устройство удалено с сервера Cloudflare."),
        Err(e) => append_log(
            log_path,
            &format!(
                "Не удалось удалить устройство с сервера: {}",
                format_network_error(&e)
            ),
        ),
    }
}

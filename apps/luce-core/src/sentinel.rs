use crate::config::{append_log, Config};
use crate::network::send_notify;
use crate::telegram::{escape_html, notice};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

struct WinEvent {
    at: i64,
    log_name: String,
    provider: String,
    event_id: u32,
    level: u8,
    record_id: u64,
    message: String,
}

struct ErrorRule {
    title: &'static str,
    advice: &'static str,
}

pub struct SentinelState {
    seen_records: HashSet<(String, u64)>,
    cooldowns: HashMap<(String, u32), Instant>,
}

impl SentinelState {
    pub fn new() -> Self {
        Self {
            seen_records: HashSet::new(),
            cooldowns: HashMap::new(),
        }
    }
}

/// Белый список только по-настоящему опасных сбоев (железо, питание, BSOD, диск, видеодрайвер)
fn lookup_critical_rule(provider: &str, event_id: u32) -> Option<ErrorRule> {
    let p = provider.to_lowercase();

    match event_id {
        41 if p.contains("kernel-power") => Some(ErrorRule {
            title: "ПК неожиданно выключился",
            advice: "Если сбой повторится, проверь питание и температуру ПК.",
        }),
        4101 if p.contains("display") || p.contains("nvlddmkm") || p.contains("amdwddmg") => {
            Some(ErrorRule {
                title: "Видеодрайвер восстановлен",
                advice: "Драйвер перестал отвечать. Windows перезапустила его.",
            })
        }
        7 | 11 | 51 | 55 | 129 | 153
            if p.contains("disk")
                || p.contains("ntfs")
                || p.contains("storahci")
                || p.contains("stornvme") =>
        {
            Some(ErrorRule {
                title: "Ошибка диска",
                advice: "Скопируй важные файлы на другой диск и проверь накопитель.",
            })
        }
        1001 if p.contains("bugcheck") || p.contains("wer-systemerrorreporting") => {
            Some(ErrorRule {
                title: "Синий экран Windows",
                advice: "Если сбой повторится, проверь недавно установленные драйверы.",
            })
        }
        999 if p.contains("lucetest") || p.contains("eventcreate") => Some(ErrorRule {
            title: "Тест мониторинга Windows",
            advice: "Luce Core обнаружил тестовое событие. Всё работает.",
        }),
        _ => None,
    }
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let slice = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        &bytes[2..]
    } else {
        bytes
    };
    let u16s: Vec<u16> = slice
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    String::from_utf16_lossy(&u16s)
}

fn fetch_recent_events(log_name: &str, window_ms: u64) -> Vec<WinEvent> {
    let query = format!(
        "*[System[(Level=1 or Level=2 or (Level=3 and (EventID=4101 or EventID=51 or EventID=129 or EventID=153))) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        window_ms
    );

    let mut cmd = Command::new("wevtutil.exe");
    cmd.args([
        "qe",
        log_name,
        &format!("/q:{}", query),
        "/f:renderedxml",
        "/uni:true",
        "/c:128",
        "/rd:true",
    ]);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = match cmd.output() {
        Ok(out) => out,
        Err(_) => return Vec::new(),
    };

    if !output.status.success() || output.stdout.is_empty() {
        return Vec::new();
    }

    let raw = decode_utf16le(&output.stdout);
    let cleaned: String = raw
        .trim_start_matches('\u{feff}')
        .chars()
        .filter(|&c| c == '\n' || c == '\r' || c == '\t' || (c as u32) >= 0x20)
        .collect();

    if cleaned.trim().is_empty() {
        return Vec::new();
    }

    let wrapped = format!("<Events>{}</Events>", cleaned);
    let doc = match roxmltree::Document::parse(&wrapped) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };

    let mut events = Vec::new();

    for ev_node in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Event"))
    {
        let Some(sys) = ev_node.children().find(|n| n.has_tag_name("System")) else {
            continue;
        };

        let provider = sys
            .children()
            .find(|n| n.has_tag_name("Provider"))
            .and_then(|n| n.attribute("Name"))
            .unwrap_or("Unknown")
            .to_string();

        let event_id = sys
            .children()
            .find(|n| n.has_tag_name("EventID"))
            .and_then(|n| n.text())
            .and_then(|t| t.trim().parse::<u32>().ok())
            .unwrap_or(0);

        let level = sys
            .children()
            .find(|n| n.has_tag_name("Level"))
            .and_then(|n| n.text())
            .and_then(|t| t.trim().parse::<u8>().ok())
            .unwrap_or(2);

        let record_id = sys
            .children()
            .find(|n| n.has_tag_name("EventRecordID"))
            .and_then(|n| n.text())
            .and_then(|t| t.trim().parse::<u64>().ok())
            .unwrap_or(0);

        let message = ev_node
            .children()
            .find(|n| n.has_tag_name("RenderingInfo"))
            .and_then(|r| r.children().find(|n| n.has_tag_name("Message")))
            .and_then(|m| m.text())
            .unwrap_or("")
            .trim()
            .to_string();

        events.push(WinEvent {
            at: sys
                .children()
                .find(|n| n.has_tag_name("TimeCreated"))
                .and_then(|n| n.attribute("SystemTime"))
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map_or_else(|| chrono::Local::now().timestamp(), |t| t.timestamp()),
            log_name: log_name.to_string(),
            provider,
            event_id,
            level,
            record_id,
            message,
        });
    }

    events.reverse();
    events
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    let single_line = s.replace("\r\n", " ").replace('\n', " ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let cut: String = trimmed.chars().take(max_chars).collect();
        format!("{}...", cut.trim_end())
    }
}

fn format_alert(device_name: &str, ev: &WinEvent, rule: Option<ErrorRule>) -> String {
    let badge = if ev.level == 1 { "🔴" } else { "🟠" };
    let (title, advice) = match rule {
        Some(rule) => (rule.title, rule.advice.to_owned()),
        None => (
            "Критический сбой Windows",
            escape_html(&truncate_text(&ev.message, 180)),
        ),
    };
    let provider = ev
        .provider
        .strip_prefix("Microsoft-Windows-")
        .unwrap_or(&ev.provider);
    let mut body = format!("<code>{} · {}</code>", escape_html(provider), ev.event_id);
    if !advice.is_empty() {
        body = format!("{advice}\n\n{body}");
    }
    notice(device_name, badge, title, &body)
}

pub fn check_windows_events(cfg: &Config, state: &mut SentinelState, log_path: &Path) -> u32 {
    let window_ms = cfg.sentinel_check_seconds.max(60).saturating_mul(3000);
    let cooldown_duration = Duration::from_secs(30 * 60);
    let mut sent_now = 0u32;

    for log_name in ["System", "Application"] {
        let events = fetch_recent_events(log_name, window_ms);

        for ev in events {
            let record_key = (ev.log_name.clone(), ev.record_id);
            if state.seen_records.contains(&record_key) {
                continue;
            }
            state.seen_records.insert(record_key.clone());

            // Строгий белый список: пропускаем все мелкие системные ошибки,
            // шлём только Level=1 (CRITICAL) или события из нашего критического словаря
            let rule = lookup_critical_rule(&ev.provider, ev.event_id);
            if ev.level != 1 && rule.is_none() {
                continue;
            }

            if ev.event_id != 999 && (ev.level == 1 || rule.is_some()) {
                let title = rule
                    .as_ref()
                    .map_or("Критический сбой Windows", |r| r.title);
                let _ = crate::config::edit_status(&log_path.with_file_name("status.json"), |s| {
                    s.history.add(ev.at, title, Some(ev.event_id))
                });
            }
            if cfg.device_token.is_empty() {
                continue;
            }
            let cooldown_key = (ev.provider.clone(), ev.event_id);
            if let Some(last_sent) = state.cooldowns.get(&cooldown_key) {
                if last_sent.elapsed() < cooldown_duration {
                    append_log(
                        log_path,
                        &format!(
                            "Мониторинг: пропуск дубля #{} ({}) — антиспам.",
                            ev.event_id, ev.provider
                        ),
                    );
                    continue;
                }
            }

            append_log(
                log_path,
                &format!(
                    "Мониторинг: критическая ошибка #{} ({} / {})",
                    ev.event_id, ev.provider, ev.log_name
                ),
            );

            let alert_text = format_alert(&cfg.device_name, &ev, rule);
            if send_notify(cfg, log_path, &alert_text) {
                state.cooldowns.insert(cooldown_key, Instant::now());
                sent_now += 1;
            } else {
                state.seen_records.remove(&record_key);
            }
        }
    }

    if state.seen_records.len() > 5000 {
        state.seen_records.clear();
    }

    sent_now
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telegram_event_has_short_title_and_source() {
        let mut ev = WinEvent {
            at: 0,
            log_name: "System".into(),
            provider: "Microsoft-Windows-Kernel-Power".into(),
            event_id: 41,
            level: 1,
            record_id: 42,
            message: "Details <test>".into(),
        };
        let text = format_alert("PC", &ev, lookup_critical_rule(&ev.provider, ev.event_id));
        assert!(text.starts_with("🔴 <b>ПК неожиданно выключился</b>"));
        assert!(text.contains("<code>Kernel-Power · 41</code>\n\nPC · "));
        assert!(!text.contains("Details"));
        ev.provider = "A&B".into();
        let fallback = format_alert("PC", &ev, None);
        assert!(fallback.contains("Details &lt;test&gt;\n\n<code>A&amp;B · 41</code>"));
    }

    #[test]
    fn rules_filter_providers() {
        assert!(lookup_critical_rule("Display", 4101).is_some());
        assert!(lookup_critical_rule("unrelated", 4101).is_none());
        assert!(lookup_critical_rule("stornvme", 129).is_some());
    }
    #[test]
    fn preserves_unicode() {
        assert_eq!(decode_utf16le(&[255, 254, 16, 4]), "А");
        assert_eq!(truncate_text("ПК🎉!", 3), "ПК🎉...");
        assert_eq!(escape_html("A&B <1>"), "A&amp;B &lt;1&gt;");
    }
}

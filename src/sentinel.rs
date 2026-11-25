use crate::config::{append_log, Config};
use crate::network::send_notify;
use chrono::Local;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

struct WinEvent {
    log_name: String,
    provider: String,
    event_id: u32,
    level: u8,
    record_id: u64,
    message: String,
}

struct ErrorRule {
    summary: &'static str,
    solutions: &'static [&'static str],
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

fn is_noisy_event(provider: &str, event_id: u32) -> bool {
    let p = provider.to_lowercase();
    if p.contains("distributedcom") && (event_id == 10016 || event_id == 10010) {
        return true;
    }
    if p.contains("tpm") && event_id == 15 {
        return true;
    }
    false
}

fn lookup_rule(provider: &str, event_id: u32) -> Option<ErrorRule> {
    let p = provider.to_lowercase();

    match event_id {
        41 if p.contains("kernel-power") => Some(ErrorRule {
            summary: "Внезапная потеря питания или критическая перезагрузка ПК",
            solutions: &[
                "Проверь надёжность кабеля питания и блок питания",
                "Проверь, не перегревался ли процессор или видеокарта",
                "Если был синий экран (BSOD) — посмотри соседнее событие BugCheck",
            ],
        }),
        4101 if p.contains("display") || p.contains("nvlddmkm") || p.contains("amdwddmg") => {
            Some(ErrorRule {
                summary: "Сбой видеодрайвера (перестал отвечать и был восстановлен)",
                solutions: &[
                    "Переустанови или откати драйвер видеокарты на стабильную версию",
                    "Если есть разгон видеокарты — сбрось на заводские настройки",
                    "Проверь кабель питания видеокарты и температуру под нагрузкой",
                ],
            })
        }
        7 | 11 | 51 | 55 | 129 | 153
            if p.contains("disk")
                || p.contains("ntfs")
                || p.contains("storahci")
                || p.contains("stornvme") =>
        {
            Some(ErrorRule {
                summary: "Ошибка чтения/записи или отвала диска (SSD/HDD)",
                solutions: &[
                    "Сделай резервную копию важных данных прямо сейчас",
                    "Проверь состояние диска в CrystalDiskInfo",
                    "Проверь кабель SATA/M.2 и разъём питания накопителя",
                ],
            })
        }
        1001 if p.contains("bugcheck") || p.contains("wer-systemerrorreporting") => {
            Some(ErrorRule {
                summary: "Синий экран смерти (BSOD) — критический сбой Windows",
                solutions: &[
                    "Вспомни, какие драйверы или программы устанавливались недавно",
                    "Проверь оперативную память и файлы Windows (sfc /scannow)",
                ],
            })
        }
        7031 | 7034 if p.contains("service control manager") => Some(ErrorRule {
            summary: "Аварийная остановка системной службы Windows",
            solutions: &[
                "Посмотри название службы в деталях ниже",
                "Если ошибка единичная — ничего делать не нужно, Windows перезапустит её сама",
                "Если повторяется — переустанови программу, которой принадлежит служба",
            ],
        }),
        1000 if p.contains("application error") => Some(ErrorRule {
            summary: "Аварийное закрытие (вылет) приложения",
            solutions: &[
                "Посмотри имя программы в деталях ниже",
                "Если вылетает постоянно — обнови или переустанови это приложение",
            ],
        }),
        1002 if p.contains("application hang") => Some(ErrorRule {
            summary: "Зависание приложения (перестало отвечать Windows)",
            solutions: &[
                "Проверь, не загружен ли диск или процессор на 100%",
                "Если повторяется с одной программой — обнови её или драйверы",
            ],
        }),
        999 if p.contains("lucetest") || p.contains("eventcreate") => Some(ErrorRule {
            summary: "Тестовая ошибка для проверки Luce Core",
            solutions: &[
                "Ничего чинить не нужно — это учебная тревога",
                "Модуль поиска ошибок Windows работает исправно",
            ],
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
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    String::from_utf16_lossy(&u16s)
}

fn fetch_recent_events(log_name: &str, window_ms: u64) -> Vec<WinEvent> {
    let query = format!(
        "*[System[(Level=1 or Level=2) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        window_ms
    );

    let mut cmd = Command::new("wevtutil.exe");
    cmd.args([
        "qe",
        log_name,
        &format!("/q:{}", query),
        "/f:renderedxml",
        "/uni:true",
        "/c:15",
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

    for ev_node in doc.root_element().children().filter(|n| n.has_tag_name("Event")) {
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

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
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

fn format_alert(device_name: &str, ev: &WinEvent) -> String {
    let badge = if ev.level == 1 {
        "🔴 <b>CRITICAL</b>"
    } else {
        "🟠 <b>ERROR</b>"
    };
    let time_str = Local::now().format("%d.%m.%Y %H:%M");
    let dev = escape_html(device_name);
    let prov = escape_html(&ev.provider);

    if let Some(rule) = lookup_rule(&ev.provider, ev.event_id) {
        let mut msg = format!(
            "{}  ·  <b>{}</b>  ·  <code>{}</code>\n\n<b>Ошибка #{}</b>  (<code>{}</code>)\n{}\n\n<b>Что делать:</b>\n",
            badge, dev, time_str, ev.event_id, prov, escape_html(rule.summary)
        );
        for sol in rule.solutions {
            msg.push_str(&format!("— {}\n", escape_html(sol)));
        }
        if !ev.message.is_empty() {
            let clean_details = escape_html(&truncate_text(&ev.message, 220));
            msg.push_str(&format!("\n<blockquote>{}</blockquote>", clean_details));
        }
        msg
    } else {
        let details = if ev.message.is_empty() {
            "Описание от Windows отсутствует.".to_string()
        } else {
            escape_html(&truncate_text(&ev.message, 320))
        };
        format!(
            "{}  ·  <b>{}</b>  ·  <code>{}</code>\n\n<b>Ошибка #{}</b>  (<code>{}</code>)\nНеизвестная ошибка (нет в базе расшифровок).\n\n<blockquote>{}</blockquote>",
            badge, dev, time_str, ev.event_id, prov, details
        )
    }
}

pub fn check_windows_events(cfg: &Config, state: &mut SentinelState, log_path: &PathBuf) -> u32 {
    if cfg.device_token.trim().is_empty() {
        return 0;
    }

    let window_ms = (cfg.sentinel_check_seconds.max(60) * 3) * 1000;
    let cooldown_duration = Duration::from_secs(30 * 60);
    let mut sent_now = 0u32;

    for log_name in ["System", "Application"] {
        let events = fetch_recent_events(log_name, window_ms);

        for ev in events {
            let record_key = (ev.log_name.clone(), ev.record_id);
            if state.seen_records.contains(&record_key) {
                continue;
            }
            state.seen_records.insert(record_key);

            if is_noisy_event(&ev.provider, ev.event_id) {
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
                    "Мониторинг: найдена ошибка #{} ({} / {})",
                    ev.event_id, ev.provider, ev.log_name
                ),
            );

            let alert_text = format_alert(&cfg.device_name, &ev);
            if send_notify(cfg, log_path, &alert_text) {
                state.cooldowns.insert(cooldown_key, Instant::now());
                sent_now += 1;
            }
        }
    }

    if state.seen_records.len() > 5000 {
        state.seen_records.clear();
    }

    sent_now
}

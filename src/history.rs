use crate::config::*;
use chrono::{Datelike, Local};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub since: i64,
    pub last: i64,
    pub record: i64,
    pub events: Vec<Event>,
    pub telegram: Vec<Event>,
    pub week: String,
    pub attempt: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub at: i64,
    pub text: String,
    pub code: Option<u32>,
}
impl History {
    pub fn days(&self, now: i64) -> i64 {
        if self.since == 0 {
            0
        } else {
            now.saturating_sub(self.last.max(self.since)).max(0) / 86400
        }
    }
    pub fn state(&self, now: i64) -> (&'static str, u8) {
        if self.last > 0 && now.saturating_sub(self.last) < 86400 {
            ("Обнаружен критический сбой", 2)
        } else if self.days(now) < 7 {
            ("Ведётся наблюдение", 1)
        } else {
            ("Система стабильна", 0)
        }
    }
    pub fn add(&mut self, at: i64, text: &str, code: Option<u32>) {
        if self.since == 0 {
            self.since = at
        }
        if code.is_some() {
            if at < self.since
                || self
                    .events
                    .iter()
                    .any(|e| e.at == at && e.code == code && e.text == text)
            {
                return;
            }
            self.record = self.record.max(self.days(at));
            self.last = self.last.max(at);
        }
        self.events.push(Event {
            at,
            text: text.into(),
            code,
        });
        self.events.sort_by_key(|e| std::cmp::Reverse(e.at));
        self.events.truncate(100);
    }
}
pub fn event(path: &Path, text: &str) {
    let _ = edit_status(&path.with_file_name("status.json"), |s| {
        s.history.add(Local::now().timestamp(), text, None)
    });
}
pub fn delivered(path: &Path, html: &str) {
    let mut text = html.to_owned();
    for tag in ["<b>", "</b>", "<code>", "</code>", "<i>", "</i>"] {
        text = text.replace(tag, "")
    }
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let _ = edit_status(&path.with_file_name("status.json"), |s| {
        s.history.telegram.insert(
            0,
            Event {
                at: Local::now().timestamp(),
                text,
                code: None,
            },
        );
        s.history.telegram.truncate(3);
    });
}
fn report_due(cfg: &Config, h: &History, now: chrono::DateTime<Local>) -> bool {
    cfg.weekly
        && !cfg.device_token.is_empty()
        && cfg.weekday == now.weekday().num_days_from_monday()
        && h.week != now.format("%G-%V").to_string()
        && now.timestamp().saturating_sub(h.attempt) >= 3600
}
pub fn weekly(cfg: &Config, s: &RuntimeStatus, path: &Path) {
    let now = Local::now();
    let week = now.format("%G-%V").to_string();
    if !report_due(cfg, &s.history, now) {
        return;
    }
    let file = path.with_file_name("status.json");
    if edit_status(&file, |s| s.history.attempt = now.timestamp()).is_err() {
        return;
    }
    let st = load_status(&file);
    let h = &st.history;
    let body = format!(
        "{} · без сбоев {} дн.\nБез перезагрузки · {}\nДиски · {}\nДрайверы · {}\nБэкапы · {}",
        h.state(now.timestamp()).0,
        h.days(now.timestamp()),
        crate::uptime::format_uptime(crate::uptime::get_uptime_duration()),
        s.disk_health_summary,
        s.driver_status,
        s.aomei_status
    );
    let msg = crate::telegram::notice(
        &cfg.device_name,
        "📊",
        "Отчёт за неделю",
        &crate::telegram::escape_html(&body),
    );
    if crate::network::send_notify(cfg, path, &msg) {
        let _ = edit_status(&file, |s| {
            s.history.week = week;
            s.history
                .add(now.timestamp(), "Еженедельный отчёт отправлен", None)
        });
    }
}
#[test]
fn thresholds() {
    let mut h = History::default();
    h.add(1, "start", None);
    assert_eq!(h.state(1).1, 1);
    let t = 1 + 7 * 86400;
    assert_eq!(h.state(t).1, 0);
    h.add(t, "failure", Some(41));
    h.add(t, "failure", Some(41));
    assert_eq!(h.events.len(), 2);
    assert_eq!(h.record, 7);
    assert_eq!(h.state(t + 86399).1, 2);
    assert_eq!(h.state(t + 86400).1, 1);
}

#[test]
fn weekly_day_once_and_retry() {
    let t = Local::now();
    let mut c = Config {
        weekly: true,
        weekday: t.weekday().num_days_from_monday(),
        device_token: "fixture".into(),
        ..Default::default()
    };
    let mut h = History::default();
    assert!(report_due(&c, &h, t));
    h.attempt = t.timestamp() - 30;
    assert!(!report_due(&c, &h, t));
    h.attempt = 0;
    h.week = t.format("%G-%V").to_string();
    assert!(!report_due(&c, &h, t));
    h.week.clear();
    c.weekday = (c.weekday + 1) % 7;
    assert!(!report_due(&c, &h, t));
}
#[test]
fn telegram_history_is_bounded_and_persistent() {
    let dir = std::env::temp_dir().join(format!("luce-delivered-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    for i in 1..=4 {
        delivered(&dir.join("test.log"), &format!("<b>{i}</b> &amp; test"));
    }
    let msgs = load_status(&dir.join("status.json")).history.telegram;
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0].text, "4 & test");
    assert_eq!(msgs[2].text, "2 & test");
    for f in ["status.json", "status.lock"] {
        std::fs::remove_file(dir.join(f)).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}

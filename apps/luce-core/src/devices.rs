use crate::config::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{client::IntoClientRequest, stream::MaybeTlsStream, Message};
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct List {
    pub approved: bool,
    pub pending: bool,
    pub items: Vec<Item>,
}
#[derive(Clone, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub local: bool,
    pub online: bool,
    pub seen: i64,
    pub minutes: i64,
    pub silent: bool,
    pub updated: i64,
    pub summary: Option<Value>,
    pub sent: Option<bool>,
}
fn post(c: &Config, op: &str, body: Value) -> Result<List, String> {
    let url = format!("{}/devices/{op}", c.server_url.trim_end_matches('/'));
    static HTTP: std::sync::LazyLock<ureq::Agent> =
        std::sync::LazyLock::new(|| crate::network::build_http_agent(3, 4));
    let res = HTTP
        .post(&url)
        .set("X-Device-Token", &c.device_token)
        .send_json(body)
        .map_err(|e| match e {
            ureq::Error::Status(401 | 403, _) => "Доступ закрыт",
            _ => "Нет ответа от сервера. Проверьте подключение.",
        })?;
    res.into_json()
        .map_err(|_| "Не удалось прочитать ответ".into())
}
fn summary(s: &RuntimeStatus) -> Value {
    use windows_sys::Win32::System::{Power::*, SystemInformation::*};
    let mut v: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    v.dwOSVersionInfoSize = std::mem::size_of_val(&v) as _;
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    let build = unsafe { (RtlGetVersion(&mut v) == 0).then_some(v.dwBuildNumber) };
    let mut power: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let battery = unsafe {
        (GetSystemPowerStatus(&mut power) != 0
            && power.BatteryFlag & 128 == 0
            && power.BatteryLifePercent <= 100)
            .then_some(power.BatteryLifePercent)
    };
    let h = &s.history;
    json!({"version":env!("CARGO_PKG_VERSION"),"build":build,"uptime":crate::uptime::get_uptime_duration().as_secs(),"battery":battery,
 "days":h.days(chrono::Local::now().timestamp()),"last":h.last,
 "drivers":s.driver_status.replace(':'," ·"),"backup":s.aomei_status.replace(':',"."),
 "volumes":crate::smart::local_volumes(),"disks":s.disks.iter().map(|d|json!({"name":d.name,"ok":d.healthy})).collect::<Vec<_>>(),
 "events":h.events.iter().filter(|e|e.code.is_some()).take(3).map(|e|json!({"code":e.code,"at":e.at})).collect::<Vec<_>>()})
}
fn enabled(path: &Path) -> Option<Config> {
    let c: Config = serde_json::from_slice(&std::fs::read(path.join("config.json")).ok()?).ok()?;
    (c.share && !c.device_token.is_empty()).then_some(c)
}
fn session(dir: &Path, c: &Config) -> Option<()> {
    let url = format!(
        "wss://{}/devices/socket",
        c.server_url.strip_prefix("https://")?.trim_end_matches('/')
    );
    let mut req = url.into_client_request().ok()?;
    req.headers_mut()
        .insert("X-Device-Token", c.device_token.parse().ok()?);
    let tcp = (req.uri().host()?, req.uri().port_u16().unwrap_or(443))
        .to_socket_addrs()
        .ok()?
        .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(4)).ok())?;
    tcp.set_read_timeout(Some(Duration::from_secs(6))).ok()?;
    tcp.set_write_timeout(Some(Duration::from_secs(6))).ok()?;
    let (mut ws, _) = tungstenite::client_tls(req, tcp).ok()?;
    if let MaybeTlsStream::Rustls(t) = ws.get_ref() {
        t.get_ref()
            .set_read_timeout(Some(Duration::from_secs(2)))
            .ok()?;
    }
    let mut ping = Instant::now();
    let mut pong = ping;
    let mut sent = ping;
    let mut update = true;
    loop {
        let current = enabled(dir)?;
        if current.server_url != c.server_url || current.device_token != c.device_token {
            return None;
        }
        if update
            || sent.elapsed()
                >= Duration::from_secs(current.heartbeat_interval_minutes.clamp(1, 1440) * 60)
        {
            let data = summary(&load_status(&dir.join("status.json")));
            post(c, "snapshot", data).ok()?;
            sent = Instant::now();
            update = false;
        }
        if pong.elapsed().as_secs() > 100 {
            return None;
        }
        if ping.elapsed().as_secs() > 40 {
            ws.send(Message::Ping(Default::default())).ok()?;
            ping = Instant::now();
        }
        match ws.read() {
            Ok(Message::Text(v)) if v == "refresh" => update = true,
            Ok(Message::Pong(_)) => pong = Instant::now(),
            Ok(Message::Ping(_)) => {
                ws.flush().ok()?;
            }
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) => {}
            _ => return None,
        }
    }
}
pub fn spawn(dir: PathBuf) {
    thread::spawn(move || {
        let mut backoff = 2;
        loop {
            if let Some(c) = enabled(&dir) {
                let start = Instant::now();
                session(&dir, &c);
                if start.elapsed().as_secs() > 60 {
                    backoff = 2
                }
                thread::sleep(Duration::from_secs(backoff));
                backoff = (backoff * 2).min(120);
            } else {
                backoff = 2;
                thread::sleep(Duration::from_secs(2));
            }
        }
    });
}
#[derive(Default)]
pub struct View {
    pub list: List,
    pub busy: bool,
    pub error: String,
    pub states: std::collections::HashMap<String, &'static str>,
    rx: Option<mpsc::Receiver<Result<List, String>>>,
    op: String,
    last: Option<Instant>,
    waiting: std::collections::HashMap<String, i64>,
    started: Option<Instant>,
}
impl View {
    pub fn request(&mut self, c: &Config, op: &str, id: &str) {
        if self.rx.is_some() {
            return;
        }
        self.op = op.into();
        self.last = Some(Instant::now());
        if op != "list" {
            self.error.clear();
        }
        if op == "refresh" {
            self.started = self.last;
            for i in &self.list.items {
                if id.is_empty() || i.id == id {
                    self.waiting.insert(i.id.clone(), i.updated);
                    self.states.insert(i.id.clone(), "Получение данных…");
                }
            }
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.busy = true;
        let cfg = c.clone();
        let action = op.to_string();
        let body = json!({"id":id});
        thread::spawn(move || {
            let _ = tx.send(post(&cfg, &action, body));
        });
    }
    pub fn tick(&mut self, c: &Config) {
        let result = match self.rx.as_ref().map(|r| r.try_recv()) {
            Some(Ok(result)) => Some(result),
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                Some(Err("Запрос прерван. Повторите попытку.".into()))
            }
            _ => None,
        };
        if let Some(result) = result {
            self.rx = None;
            match result {
                Ok(mut data) => {
                    self.error.clear();
                    if !data.approved {
                        data.items.clear();
                        self.waiting.clear();
                        self.started = None;
                    }
                    self.waiting.retain(|id, prev| {
                        let Some(i) = data.items.iter().find(|i| &i.id == id) else {
                            return false;
                        };
                        let label = if i.updated > *prev {
                            "Получено"
                        } else if i.sent == Some(false) {
                            "Не в сети"
                        } else if self.op == "refresh" && i.sent.is_none() {
                            "Повторите через 10 с"
                        } else {
                            return true;
                        };
                        self.states.insert(id.clone(), label);
                        false
                    });
                    if !data.approved {
                        self.states.clear();
                    }
                    if self.waiting.is_empty() && self.started.is_none() {
                        self.states.retain(|id, _| {
                            self.list
                                .items
                                .iter()
                                .find(|old| &old.id == id)
                                .is_some_and(|old| {
                                    data.items.iter().any(|i| {
                                        i.id == old.id
                                            && i.updated == old.updated
                                            && i.online == old.online
                                    })
                                })
                        });
                    }
                    self.list = data;
                }
                Err(e) => {
                    if self.op == "refresh" {
                        for (id, _) in self.waiting.drain() {
                            self.states.remove(&id);
                        }
                        self.started = None;
                    }
                    self.error = if self.op == "disable" {
                        format!("{e} Передача с ПК остановлена. Повторите отзыв доступа или отзовите его в Telegram.")
                    } else {
                        e
                    };
                    if self.error == "Доступ закрыт" {
                        self.waiting.clear();
                        self.states.clear();
                        self.list = List::default();
                    }
                }
            }
        }
        if self.started.is_some_and(|t| t.elapsed().as_secs() >= 10) {
            for (id, _) in self.waiting.drain() {
                self.states.insert(id, "Нет ответа");
            }
            self.started = None;
        }
        self.busy = self.rx.is_some() || !self.waiting.is_empty();
        if c.share
            && self.rx.is_none()
            && self.last.is_none_or(|t| {
                t.elapsed()
                    >= Duration::from_secs(if !self.waiting.is_empty() {
                        1
                    } else if self.list.pending {
                        3
                    } else {
                        30
                    })
            })
        {
            self.request(c, "list", "");
        }
    }
}

#[test]
fn disconnected_worker_releases_refresh_and_revocation_clears_data() {
    let mut v = View::default();
    let (tx, rx) = mpsc::channel();
    v.rx = Some(rx);
    v.op = "refresh".into();
    v.waiting.insert("pc".into(), 12);
    v.busy = true;
    drop(tx);
    v.tick(&Config::default());
    assert!(!v.busy && !v.error.is_empty() && v.rx.is_none());
    let (tx, rx) = mpsc::channel();
    v.rx = Some(rx);
    let list = serde_json::from_value(json!({"approved":false, "items":[{
        "id":"pc","name":"Remote","local":false,"online":true,"seen":1,
        "minutes":1,"silent":false,"updated":12
    }]}))
    .unwrap();
    tx.send(Ok(list)).unwrap();
    v.tick(&Config::default());
    assert!(v.list.items.is_empty());
}

#[test]
fn expired_refresh_preserves_snapshot() {
    let mut v=View{list:serde_json::from_value(json!({"approved":true,"items":[{"id":"a","local":false,"name":"Remote","online":true,"seen":10,"minutes":60,"silent":false,"updated":123,"summary":{"uptime":42}}]})).unwrap(),..Default::default()};
    v.waiting.insert("a".into(), 123);
    v.started = Some(Instant::now() - Duration::from_secs(11));
    v.tick(&Config::default());
    assert_eq!(v.states["a"], "Нет ответа");
    assert_eq!(v.list.items[0].updated, 123);
    assert!(!v.busy);
}

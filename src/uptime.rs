use crate::config::{append_log, Config, RuntimeStatus};
use crate::network::send_notify;
use crate::toast::send_windows_toast;
use chrono::{Local, Utc};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

pub fn get_uptime_duration() -> Duration {
    let ms = unsafe { GetTickCount64() };
    Duration::from_millis(ms)
}

pub fn format_uptime(d: Duration) -> String {
    let total_mins = d.as_secs() / 60;
    let days = total_mins / (24 * 60);
    let hours = (total_mins % (24 * 60)) / 60;
    let mins = total_mins % 60;

    if days > 0 {
        format!("{} дн. {} ч.", days, hours)
    } else if hours > 0 {
        format!("{} ч. {} мин.", hours, mins)
    } else {
        format!("{} мин.", mins.max(1))
    }
}

pub fn check_uptime_alert(
    cfg: &Config,
    app_dir: &Path,
    status: &mut RuntimeStatus,
    log_path: &PathBuf,
) -> bool {
    if !cfg.uptime_alert_enabled {
        return false;
    }

    let up = get_uptime_duration();
    let up_days = up.as_secs() / 86400;
    let threshold_days = cfg.uptime_max_days.max(1);

    if up_days < threshold_days {
        return false;
    }

    let now_ts = Utc::now().timestamp();
    // Повторяем напоминание не чаще раза в 3 дня, если ПК так и не перезагружали
    if status.last_uptime_alert_ts > 0 && now_ts - status.last_uptime_alert_ts < 3 * 86400 {
        return false;
    }

    let uptime_str = format_uptime(up);
    append_log(
        log_path,
        &format!(
            "Накопившаяся усталость Windows: система работает без перезагрузки {}.",
            uptime_str
        ),
    );

    if cfg.uptime_notify_windows {
        send_windows_toast(
            app_dir,
            "Рекомендуется перезагрузка Windows",
            &format!(
                "Компьютер работает без перезагрузки уже {}. Перезагрузите ПК для очистки памяти.",
                uptime_str
            ),
        );
    }

    if cfg.uptime_notify_telegram && !cfg.device_token.trim().is_empty() {
        let now_str = Local::now().format("%d.%m.%Y %H:%M");
        let msg = format!(
            "🟡 <b>ПЕРЕЗАГРУЗКА</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nWindows работает без настоящей перезагрузки уже <b>{}</b>.\nОбычное «Завершение работы» не сбрасывает накопившийся кэш системы — рекомендуем нажать «Перезагрузка».",
            cfg.device_name, now_str, uptime_str
        );
        send_notify(cfg, log_path, &msg);
    }

    status.last_uptime_alert_ts = now_ts;
    true
}

use chrono::Local;

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The body may contain Telegram HTML. Escape dynamic values before inserting them.
pub fn notice(device: &str, badge: &str, title: &str, body: &str) -> String {
    let time = Local::now().format("%H:%M");
    let title = escape_html(title);
    let device = escape_html(device.trim());
    let footer = if device.is_empty() {
        time.to_string()
    } else {
        format!("{device} · {time}")
    };
    format!("{badge} <b>{title}</b>\n\n{body}\n\n{footer}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headline_first_and_short_footer() {
        let text = notice("PC <1>", "🟢", "A&B", "<code>42</code>");
        let (content, time) = text.rsplit_once(" · ").unwrap();
        assert_eq!(
            content,
            "🟢 <b>A&amp;B</b>\n\n<code>42</code>\n\nPC &lt;1&gt;"
        );
        assert!(chrono::NaiveTime::parse_from_str(time, "%H:%M").is_ok());
        assert!(!notice("", "🟢", "Тест", "OK").contains(" · "));
    }
}

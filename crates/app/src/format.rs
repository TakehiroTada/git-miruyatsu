//! Human-readable dates.

use chrono::{DateTime, Local, TimeZone as _};

fn local(timestamp: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(timestamp, 0).single()
}

/// `2026-12-22 14:30`
pub fn format_time(timestamp: i64) -> String {
    local(timestamp)
        .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// `3分前`, `5時間前`, `昨日`, `12日前`, then the date.
pub fn relative_time(timestamp: i64) -> String {
    relative_to(timestamp, Local::now().timestamp())
}

fn relative_to(timestamp: i64, now: i64) -> String {
    let seconds = now - timestamp;
    match seconds {
        s if s < 0 => format_time(timestamp),
        s if s < 60 => "たった今".into(),
        s if s < 3600 => format!("{}分前", s / 60),
        s if s < 86_400 => format!("{}時間前", s / 3600),
        s if s < 2 * 86_400 => "昨日".into(),
        s if s < 30 * 86_400 => format!("{}日前", s / 86_400),
        _ => local(timestamp)
            .map(|time| time.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative() {
        let now = 1_800_000_000;
        assert_eq!(relative_to(now - 5, now), "たった今");
        assert_eq!(relative_to(now - 120, now), "2分前");
        assert_eq!(relative_to(now - 3 * 3600, now), "3時間前");
        assert_eq!(relative_to(now - 30 * 3600, now), "昨日");
        assert_eq!(relative_to(now - 10 * 86_400, now), "10日前");
        assert_eq!(relative_to(now - 400 * 86_400, now).len(), 10);
    }
}

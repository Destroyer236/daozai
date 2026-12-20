//! 自定义时区：岛上显示的时钟和日期换成所选时区，提醒、日程和天气仍按本机时间计算。

use chrono::{Datelike, NaiveDateTime};

/// 显示用的时间，格式与 `Env` 的 `clock`、`today`、`date` 相同。
#[derive(Clone, Debug, PartialEq)]
pub struct ShownTime {
    pub clock: String,
    pub today: String,
    pub date: String,
}

impl ShownTime {
    pub fn new(now: NaiveDateTime) -> Self {
        Self {
            clock: now.format("%H:%M:%S").to_string(),
            today: now.format("%Y-%m-%d").to_string(),
            date: date_label(now.month(), now.day(), now.weekday().num_days_from_sunday() as usize),
        }
    }
}

/// 所选时区的当前时间。
pub fn now_in(zone: chrono_tz::Tz) -> NaiveDateTime {
    chrono::Utc::now().with_timezone(&zone).naive_local()
}

/// 顶栏日期，例如 `10月28日 周三`。`weekday` 从周日起算。
pub fn date_label(month: u32, day: u32, weekday: usize) -> String {
    let weekday = weekday.min(6);
    if crate::locale::is_english() {
        let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{}, {} {}", days[weekday], months[month.clamp(1, 12) as usize - 1], day)
    } else {
        let days = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
        format!("{}月{}日 {}", month, day, days[weekday])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_time_uses_the_selected_zone_and_its_own_date() {
        let utc = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap().and_hms_opt(23, 30, 5).unwrap().and_utc();
        let tokyo = ShownTime::new(utc.with_timezone(&chrono_tz::Asia::Tokyo).naive_local());
        let london = ShownTime::new(utc.with_timezone(&chrono_tz::Europe::London).naive_local());
        assert_eq!((tokyo.clock.as_str(), tokyo.today.as_str()), ("08:30:05", "2026-12-12"));
        assert_eq!((london.clock.as_str(), london.today.as_str()), ("23:30:05", "2026-12-11"));
        assert_ne!(tokyo.date, london.date, "跨过午夜时日期也跟着所选时区走");
    }
}

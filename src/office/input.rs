//! 快捷输入：从一句话里认出日期和时间，剩下的文字就是标题。
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub title: String,
    pub due: Option<NaiveDateTime>,
}

const NUM: &str = r"(?:\d{1,2}|[零一二两三四五六七八九十]{1,3})";

/// 开头的时间说法：日期、时段、钟点都可省略，但至少要有一项。
static WHEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:(?P<rel>今天|明天|后天|大后天|今早|今晚|明早|明晚)|(?P<next>下)?(?:个)?(?:周|星期|礼拜)(?P<wd>[一二三四五六日天])|(?:(?P<mo>\d{{1,2}})月)(?P<md>\d{{1,2}})[日号]?)?\s*(?P<part>凌晨|早上|上午|中午|下午|傍晚|晚上)?\s*(?:(?P<h>\d{{1,2}})[:：](?P<m>\d{{2}})|(?P<ch>{NUM})点(?P<cm>半|一刻|三刻|{NUM}分?)?)?"
    ))
    .unwrap()
});
static AFTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^(?:(?P<half>半)个?小时|(?P<n>\d{{1,3}}|{NUM})(?:(?P<min>分钟)|个?(?P<hour>小时|钟头)))(?:后|之后|以后)")).unwrap()
});
static LEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:提醒我|记得|，|,)\s*").unwrap());

fn number(text: &str) -> Option<u32> {
    if let Ok(value) = text.parse() { return Some(value); }
    let digit = |c: char| "零一二三四五六七八九".chars().position(|d| d == c).map(|v| v as u32).or((c == '两').then_some(2));
    let chars: Vec<char> = text.chars().collect();
    match chars.as_slice() {
        ['十'] => Some(10),
        ['十', one] => Some(10 + digit(*one)?),
        [ten, '十'] => Some(digit(*ten)? * 10),
        [ten, '十', one] => Some(digit(*ten)? * 10 + digit(*one)?),
        ['零', one] => digit(*one),
        [one] => digit(*one),
        _ => None,
    }
}

/// `text` 开头的时间；返回到期时间和其后的文字。`strict` 用于句中位置，避免把「买三点水」当成时间。
fn leading(text: &str, now: NaiveDateTime, strict: bool) -> Option<(NaiveDateTime, usize)> {
    if let Some(found) = AFTER.captures(text) {
        let minutes = if found.name("half").is_some() { 30 }
            else { i64::from(number(found.name("n")?.as_str())?) * if found.name("min").is_some() { 1 } else { 60 } };
        return Some((now.with_second(0)? + Duration::minutes(minutes), found.get(0)?.end()));
    }
    let found = WHEN.captures(text)?;
    let mut end = found.get(0)?.end();
    if end == 0 { return None; }
    let has_day = ["rel", "wd", "mo"].iter().any(|name| found.name(name).is_some());
    let rel = found.name("rel").map(|m| m.as_str());
    let part = found.name("part").map(|m| m.as_str()).or(match rel {
        Some("今早" | "明早") => Some("早上"),
        Some("今晚" | "明晚") => Some("晚上"),
        _ => None,
    });
    let clock = if let Some(hour) = found.name("h") {
        Some((hour.as_str().parse::<u32>().ok()?, found.name("m")?.as_str().parse::<u32>().ok()?))
    } else if let Some(hour) = found.name("ch") {
        Some((number(hour.as_str())?, match found.name("cm").map(|m| m.as_str()) {
            None => 0,
            Some("半") => 30,
            Some("一刻") => 15,
            Some("三刻") => 45,
            // 「三点五 开会」有分钟，「三点五楼见」「三点15人参会」的数字属于标题。
            Some(minute) if !minute.ends_with('分') && (text[end..].starts_with(['人', '组', '位', '号', '楼', '个', '对'])
                || minute.chars().count() == 1 && minute != "十" && text[end..].starts_with(char::is_alphanumeric)) => {
                end -= minute.len();
                0
            }
            Some(minute) => number(minute.trim_end_matches('分'))?,
        }))
    } else { None };
    if !has_day && clock.is_none() { return None; }
    // 句子中间只有「三点」而没有日期或时段时，不当作时间。
    if strict && !has_day && part.is_none() && found.name("ch").is_some() { return None; }

    let today = now.date();
    let mut day = today;
    match rel {
        Some("明天" | "明早" | "明晚") => day += Duration::days(1),
        Some("后天") => day += Duration::days(2),
        Some("大后天") => day += Duration::days(3),
        _ => {}
    }
    if let Some(weekday) = found.name("wd") {
        let target = "一二三四五六日".chars().position(|c| c == if weekday.as_str() == "天" { '日' } else { weekday.as_str().chars().next().unwrap() })? as i64;
        let current = i64::from(today.weekday().num_days_from_monday());
        let mut shift = target - current;
        if found.name("next").is_some() { shift += 7 } else if shift < 0 { shift += 7 }
        day += Duration::days(shift);
    }
    if let Some(month) = found.name("mo") {
        let (month, date) = (month.as_str().parse().ok()?, found.name("md")?.as_str().parse().ok()?);
        day = NaiveDate::from_ymd_opt(today.year(), month, date)?;
        if day < today { day = NaiveDate::from_ymd_opt(today.year() + 1, month, date)?; }
    }
    let time = match clock {
        Some((mut hour, minute)) => {
            match part {
                Some("凌晨") if hour == 12 => hour = 0,
                Some("晚上" | "傍晚") if hour == 12 => {
                    hour = 0;
                    day += Duration::days(1);
                }
                Some("下午" | "傍晚" | "晚上") if hour < 12 => hour += 12,
                Some("中午") if hour < 3 => hour += 12,
                // 只说「三点」时，办公场景默认指下午。
                None if found.name("ch").is_some() && (1..7).contains(&hour) => hour += 12,
                _ => {}
            }
            NaiveTime::from_hms_opt(hour, minute, 0)?
        }
        None => NaiveTime::from_hms_opt(match part {
            Some("中午") => 12, Some("下午") => 14, Some("傍晚") => 18, Some("晚上") => 20, _ => 9,
        }, 0, 0)?,
    };
    let mut due = day.and_time(time);
    if due <= now {
        if clock.is_none() && day == today { due = now.with_minute(0)?.with_second(0)? + Duration::hours(1); }
        else if !has_day { due += Duration::days(1); }
        else if found.name("wd").is_some() && found.name("next").is_none() { due += Duration::days(7); }
    }
    Some((due, end))
}

pub(crate) fn parse(raw: &str, now: NaiveDateTime) -> Draft {
    let mut text = raw.trim();
    while let Some(lead) = LEAD.find(text).filter(|lead| lead.end() < text.len()) { text = &text[lead.end()..]; }
    let starts = text.char_indices().map(|(at, _)| at).filter(|&at| {
        at == 0 || text[..at].ends_with(char::is_whitespace)
            || ["今天", "明天", "后天", "大后天", "今晚", "明早", "明晚", "下周", "周", "星期"].iter().any(|word| text[at..].starts_with(word))
    });
    for at in starts {
        let Some((due, len)) = leading(&text[at..], now, at > 0) else { continue; };
        let mut rest = text[at + len..].trim_start();
        while let Some(lead) = LEAD.find(rest) { rest = &rest[lead.end()..]; }
        let title = [text[..at].trim(), rest.trim()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
        return Draft { title, due: Some(due) };
    }
    Draft { title: text.to_owned(), due: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> (String, String) {
        // 2026-12-22 是周二。
        let now = NaiveDateTime::parse_from_str("2026-12-22 14:25:30", "%Y-%m-%d %H:%M:%S").unwrap();
        let draft = parse(text, now);
        (draft.title, draft.due.map_or(String::new(), |due| due.format("%m-%d %H:%M").to_string()))
    }

    #[test]
    fn spoken_times_become_due_dates() {
        for (text, title, due) in [
            ("明天下午三点 交周报", "交周报", "12-23 15:00"),
            ("明天下午三点交周报", "交周报", "12-23 15:00"),
            ("周五上午十点半 对齐预算", "对齐预算", "12-25 10:30"),
            ("下周一 9:05 晨会", "晨会", "12-28 09:05"),
            ("今晚八点健身", "健身", "12-22 20:00"),
            ("提醒我后天中午十二点订餐", "订餐", "12-24 12:00"),
            ("半小时后回电话", "回电话", "12-22 14:55"),
            ("20分钟后 喝水", "喝水", "12-22 14:45"),
            ("三点 开会", "开会", "12-22 15:00"),
            ("9:30 晨会", "晨会", "12-23 09:30"),
            ("1月3日 续签合同", "续签合同", "01-03 09:00"),
            ("交周报 明天下午三点", "交周报", "12-23 15:00"),
            ("记得明天三点一刻接人", "接人", "12-23 15:15"),
            ("明天三点一对一沟通", "一对一沟通", "12-23 15:00"),
            ("明天三点二组例会", "二组例会", "12-23 15:00"),
            ("明天三点五分要货清单", "要货清单", "12-23 15:05"),
            ("明天三点五 开会", "开会", "12-23 15:05"),
            ("明天三点五楼见", "五楼见", "12-23 15:00"),
            ("明天三点15人参会", "15人参会", "12-23 15:00"),
            ("周一下午两点30 领资料", "领资料", "12-28 14:30"),
            ("三点二十开会", "开会", "12-22 15:20"),
            ("三点二十 开会", "开会", "12-22 15:20"),
            ("周一 复盘", "复盘", "12-28 09:00"),
        ] {
            assert_eq!(at(text), (title.into(), due.into()), "{text}");
        }
    }

    #[test]
    fn midnight_respects_the_named_evening_and_calendar_boundaries() {
        for (text, due) in [
            ("凌晨12点 提交", "12-23 00:00"),
            ("明天凌晨十二点 提交", "12-23 00:00"),
            ("晚上12点 提交", "12-23 00:00"),
            ("今晚十二点半 提交", "12-23 00:30"),
            ("明晚12:15 提交", "12-24 00:15"),
            ("周二晚上12点 提交", "12-23 00:00"),
            ("12月31日晚上12点 提交", "01-01 00:00"),
            ("明天中午十二点 提交", "12-23 12:00"),
            ("明天12:00 提交", "12-23 12:00"),
        ] {
            assert_eq!(at(text), ("提交".into(), due.into()), "{text}");
        }
    }

    #[test]
    fn ordinary_text_is_not_mistaken_for_a_time() {
        for text in ["买三点水", "合同", "整理周报", "25点 开会", "13月40日 检查", "看第 3 点意见", "周边调研", "要货清单", "去年预算", "的士报销"] {
            assert_eq!(at(text), (text.into(), String::new()), "{text}");
        }
    }
}

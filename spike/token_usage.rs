//! 仅汇总 Token Monitor 本机统计，不向插件转交原始缓存。
use chrono::{DateTime, Offset, TimeZone};
use serde::Deserialize;
use serde_json::json;
use std::{io, path::PathBuf, sync::atomic::AtomicBool};

pub(super) const PLUGIN: &str = "keyywang1.token-monitor-usage";
const MAX_SAFE: u64 = (1 << 53) - 1;

pub(super) fn compatible(id: &str, grant: &super::SourceGrant) -> bool {
    match grant {
        super::SourceGrant::TokenUsage => id == PLUGIN,
        super::SourceGrant::File(path) if id == PLUGIN => !path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(std::ffi::OsStr::new("collector-anchor.json"))),
        _ => true,
    }
}

pub(super) fn read(cancelled: &AtomicBool) -> io::Result<String> {
    let home = std::env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?;
    let path = PathBuf::from(home)
        .join("Token Monitor")
        .join("collector-anchor.json");
    let bytes = super::source_read::read_local_bytes(&path, cancelled, 32 * 1024 * 1024)?;
    summarize(&bytes)
}

// 对应 Token Monitor 0.116 的本机全量扫描结果。忽略标题、路径、会话及未知工具。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Anchor {
    full_scan_at: String,
    calendar_key: String,
    date_key: String,
    #[serde(default)]
    wsl_coverage_incomplete: bool,
    wsl_bundle: Option<Periods>,
    today: Usage,
    all_time: Usage,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Periods {
    today: Usage,
    all_time: Usage,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Usage {
    total_tokens: u64,
    #[serde(default)]
    clients: Clients,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Clients {
    codex: u64,
    workbuddy: u64,
    dsh: u64,
    zcode: u64,
    claude: u64,
    gemini: u64,
    copilot: u64,
    opencode: u64,
}

fn summarize(bytes: &[u8]) -> io::Result<String> {
    let invalid = io::ErrorKind::InvalidData;
    let anchor: Anchor = serde_json::from_slice(bytes).map_err(|_| invalid)?;
    let instant = DateTime::parse_from_rfc3339(&anchor.full_scan_at).map_err(|_| invalid)?;
    let (zone, offset) = anchor.calendar_key.split_once('|').ok_or(invalid)?;
    let tz: chrono_tz::Tz = zone.parse().map_err(|_| invalid)?;
    let local = instant.with_timezone(&tz);
    let minutes = local.offset().fix().local_minus_utc() / 60;
    if anchor.wsl_coverage_incomplete
        || local.timestamp_millis() < 0
        || anchor.date_key != local.date_naive().to_string()
        || offset.parse::<i32>().ok() != Some(-minutes)
    {
        return Err(invalid.into());
    }
    // 切换夏令时的那一天不一定有 24 小时。
    let midnight = local
        .date_naive()
        .succ_opt()
        .ok_or(invalid)?
        .and_time(chrono::NaiveTime::MIN);
    let end = tz
        .from_local_datetime(&midnight)
        .earliest()
        .ok_or(invalid)?;
    let wsl = anchor.wsl_bundle.unwrap_or_default();
    let sum = |a: u64, b| a.checked_add(b).filter(|n| *n <= MAX_SAFE).ok_or(invalid);
    let today = sum(anchor.today.total_tokens, wsl.today.total_tokens)?;
    let total = sum(anchor.all_time.total_tokens, wsl.all_time.total_tokens)?;
    if today > total {
        return Err(invalid.into());
    }
    let (a, b) = (anchor.today.clients, wsl.today.clients);
    let mut tools = Vec::new();
    let mut known = 0;
    for (id, x, y) in [
        ("codex", a.codex, b.codex),
        ("workbuddy", a.workbuddy, b.workbuddy),
        ("dsh", a.dsh, b.dsh),
        ("zcode", a.zcode, b.zcode),
        ("claude", a.claude, b.claude),
        ("gemini", a.gemini, b.gemini),
        ("copilot", a.copilot, b.copilot),
        ("opencode", a.opencode, b.opencode),
    ] {
        let tokens = sum(x, y)?;
        known = sum(known, tokens)?;
        if tokens > 0 {
            tools.push(json!({"id":id,"tokens":tokens}));
        }
    }
    if known > today {
        return Err(invalid.into());
    }
    Ok(
        json!({"version":2,"day":anchor.date_key,"timeZone":zone,"offsetMinutes":minutes,
        "observedAt":local.timestamp_millis(),"endsAt":end.timestamp_millis(),
        "totalTokens":today,"allTimeTokens":total,"tools":tools})
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    #[test]
    fn first_use_token_access_stays_with_one_plugin_and_never_passes_the_raw_cache() {
        use super::super::SourceGrant;
        assert!(compatible(PLUGIN, &SourceGrant::TokenUsage));
        assert!(!compatible("another.id", &SourceGrant::TokenUsage));
        assert!(!compatible(
            PLUGIN,
            &SourceGrant::File("C:/local/COLLECTOR-anchor.json".into())
        ));
        assert!(compatible(
            PLUGIN,
            &SourceGrant::File("C:/local/daozai-token-usage.json".into())
        ));
    }
    fn sample() -> Value {
        json!({
            "fullScanAt":"2026-12-29T12:23:45.000Z","calendarKey":"Asia/Shanghai|-480","dateKey":"2026-12-29",
            "today":{"totalTokens":120,"clients":{"codex":100,"不应出现":20},"sessions":{"不应出现":{}}},
            "allTime":{"totalTokens":215,"projects":{"不应出现":{}}},
            "wslBundle":{"today":{"totalTokens":18,"clients":{"codex":6,"claude":12}},"allTime":{"totalTokens":90}},
            "t3Titles":{"1":"不应出现"}
        })
    }
    #[test]
    fn first_use_token_summary_has_only_whitelisted_usage_and_real_day_boundary() {
        let text = summarize(sample().to_string().as_bytes()).unwrap();
        assert!(!text.contains("不应出现"));
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["version"], 2);
        assert_eq!(value["day"], "2026-12-29");
        assert_eq!(
            value["observedAt"],
            chrono::DateTime::parse_from_rfc3339("2026-12-29T12:23:45Z")
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(value["offsetMinutes"], 480);
        assert_eq!(
            value["endsAt"],
            chrono::DateTime::parse_from_rfc3339("2026-12-30T00:00:00+08:00")
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(value["totalTokens"], 138);
        assert_eq!(value["allTimeTokens"], 305);
        assert_eq!(
            value["tools"],
            json!([{"id":"codex","tokens":106},{"id":"claude","tokens":12}])
        );
    }
    #[test]
    fn first_use_token_summary_guards_malformed_data_and_summer_time() {
        for (key, bad) in [
            ("dateKey", json!("2026-12-28")),
            ("calendarKey", json!("Asia/Shanghai|480")),
            ("fullScanAt", json!("no")),
            ("today", json!({"totalTokens":9007199254740992_u64})),
            ("wslCoverageIncomplete", json!(true)),
        ] {
            let mut data = sample();
            data[key] = bad;
            assert!(summarize(data.to_string().as_bytes()).is_err(), "{key}");
        }
        let mut data = sample();
        data["calendarKey"] = json!("America/New_York|300");
        data["dateKey"] = json!("2026-03-08");
        data["fullScanAt"] = json!("2026-03-08T05:10:00Z");
        data["wslBundle"] = Value::Null;
        let text = summarize(data.to_string().as_bytes()).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value["endsAt"],
            chrono::DateTime::parse_from_rfc3339("2026-03-09T04:00:00Z")
                .unwrap()
                .timestamp_millis()
        );
        assert_eq!(value["totalTokens"], 120);
    }
}

//! 有固定协议的只读查询。目的地、请求方法和参数均由岛仔确定，不能在脚本中拼接。
use super::*;
use chrono::Datelike;
use serde_json::json;

const GATEWAY: &str = "https://i.weread.qq.com/api/agent/gateway";
const IPPURE: &str = "https://my.ippure.com/v1/info";

impl Network {
    pub(in crate::sdk_spike::local) fn reading(&self, id: &str) -> bool {
        id == "weread.info"
            && self.account() == Some(accounts::Account::WeRead)
            && self
                .sources
                .as_deref()
                .is_some_and(|s| s.len() == 1 && s[0].url == GATEWAY && s[0].key == "reading")
            && self.min_refresh_seconds.is_some_and(|n| n >= 300)
    }
}

fn invalid() -> io::Error {
    io::Error::other(SourceFailure::InvalidResponse)
}
fn checked(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}
fn title(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect()
}

fn report(
    source: &Value,
    mode: &str,
    show_books: bool,
    now: chrono::DateTime<chrono::Utc>,
) -> io::Result<Value> {
    if source
        .get("errcode")
        .is_some_and(|value| checked(value) != Some(0))
    {
        return Err(invalid());
    }
    let today = (now + chrono::Duration::hours(8)).date_naive();
    let period = match mode {
        "weekly" => (today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64))
            .to_string(),
        "monthly" => today.format("%Y-%m").to_string(),
        "annually" => today.format("%Y").to_string(),
        "overall" => "all".into(),
        _ => return Err(invalid()),
    };
    let mut stats = json!({"period":period,"readTimes":{},
        "totalReadTime":checked(&source["totalReadTime"]).ok_or_else(invalid)?,
        "readDays":checked(&source["readDays"]).ok_or_else(invalid)?});
    for key in ["dayAverageReadTime", "compare"] {
        if let Some(number) = source[key].as_f64() {
            stats[key] = number.into();
        }
    }
    if let Some(rows) = source["readTimes"].as_object() {
        for (key, value) in rows.iter().take(512) {
            if key.parse::<u64>().is_ok() {
                if let Some(n) = checked(value) {
                    stats["readTimes"][key] = n.into();
                }
            }
        }
    } else if stats["totalReadTime"] != 0 {
        return Err(invalid());
    }
    if let Some(rows) = source["readStat"].as_array() {
        stats["readStat"]=Value::Array(rows.iter().take(6).map(|row|json!({
            "stat":title(&row["stat"]),"counts":checked(&row["counts"]).map(|n|n.to_string()).unwrap_or_else(||title(&row["counts"]))
        })).collect());
    }
    if show_books {
        if let Some(rows) = source["readLongest"].as_array() {
            stats["top"]=Value::Array(rows.iter().take(3).filter_map(|row|Some(json!({
                "title":title(row["book"].get("title").or_else(||row["albumInfo"].get("title")).unwrap_or(&row["title"])),"readTime":checked(&row["readTime"])?
            }))).collect());
        }
    }
    if let Some(rows) = source["preferCategory"].as_array() {
        stats["preferCategory"] = Value::Array(
            rows.iter()
                .take(4)
                .filter_map(|row| {
                    Some(json!({
                        "title":title(&row["categoryTitle"]),"val":row["val"].as_f64()?
                    }))
                })
                .collect(),
        );
    }
    for key in ["preferTimeWord", "preferCategoryWord"] {
        stats[key] = title(&source[key]).into();
    }
    Ok(json!({"ok":true,"fetchedAt":now.timestamp(),(mode):stats}))
}

pub(super) fn reading(
    settings: &Values,
    key: &str,
    cancel: &AtomicBool,
) -> io::Result<Option<String>> {
    validate_secret(key)?;
    if !key.starts_with("wrk-") {
        return Err(io::Error::other(SourceFailure::HttpStatus(401)));
    }
    let mode = settings
        .get("mode")
        .map(String::as_str)
        .unwrap_or("monthly");
    if !matches!(mode, "weekly" | "monthly" | "annually" | "overall") {
        return Err(invalid());
    }
    check_cancelled(cancel)?;
    let body = json!({"api_name":"/readdata/detail","mode":mode,"skill_version":"1.0.3"});
    let response = https_agent(Instant::now() + TIMEOUT, false)
        .post(GATEWAY)
        .timeout(TIMEOUT)
        .set_sensitive("Authorization", &format!("Bearer {key}"))
        .set("Accept-Encoding", "identity")
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(fetch_error)?;
    let raw = response_text(response, cancel)?;
    if contains_secret(&raw, key) {
        return Err(invalid());
    }
    let value = serde_json::from_str(&raw).map_err(|_| invalid())?;
    let books = settings.get("show-top").is_some_and(|s| s == "true");
    Ok(Some(
        report(&value, mode, books, chrono::Utc::now())?.to_string(),
    ))
}

fn public_route(source: &Value) -> io::Result<Value> {
    let score = checked(&source["fraudScore"])
        .filter(|n| *n <= 100)
        .ok_or_else(invalid)?;
    let ip = match source["ip"].as_str().and_then(|s| s.parse::<IpAddr>().ok()) {
        Some(IpAddr::V4(ip)) => {
            let bytes = ip.octets();
            format!("{}.{}.*.*", bytes[0], bytes[1])
        }
        Some(IpAddr::V6(ip)) => {
            let nums = ip.segments();
            format!("{:x}:{:x}:…", nums[0], nums[1])
        }
        None => return Err(invalid()),
    };
    Ok(
        json!({"routes":[{"id":"current","label":"当前网络","status":"ok","enabled":true,
        "ip":ip,"fraud_score":score,"location":title(&source["country"]),"asn":checked(&source["asn"]),
        "as_org":title(&source["asOrganization"]),"is_residential":source["isResidential"].as_bool(),
        "is_broadcast":source["isBroadcast"].as_bool(),"updated_at":chrono::Utc::now().to_rfc3339()}]}),
    )
}

pub(in crate::sdk_spike::local) fn ippure(legacy: bool, cancel: &AtomicBool) -> SourceInput {
    if legacy {
        return read_state(
            super::super::source_read::read_http(
                "http://127.0.0.1:18766/api/daozai/snapshot",
                None,
                cancel,
            )
            .and_then(|raw| {
                let data: Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
                if !data["routes"].is_array() {
                    return Err(invalid());
                }
                Ok(Some(raw))
            }),
        );
    }
    read_state((|| {
        check_cancelled(cancel)?;
        let response = https_agent(Instant::now() + TIMEOUT, false)
            .get(IPPURE)
            .timeout(TIMEOUT)
            .set("Accept-Encoding", "identity")
            .call()
            .map_err(fetch_error)?;
        let value =
            serde_json::from_str(&response_text(response, cancel)?).map_err(|_| invalid())?;
        Ok(Some(public_route(&value)?.to_string()))
    })())
}

#[cfg(test)]
#[test]
fn first_use_services_filter_identifiers_and_never_infer_zero_from_broken_data() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-27T16:15:00Z")
        .unwrap()
        .to_utc();
    let row = json!({"readDays":1,"readTimes":{"1000":200,"user":"hidden"},"totalReadTime":200,"nick":"private",
        "readLongest":[{"title":"书名","readTime":200,"id":"personal"}]});
    let value = report(&row, "weekly", false, now).unwrap();
    assert_eq!(value["weekly"]["period"], "2026-12-28");
    for s in ["书名", "private", "personal", "hidden"] {
        assert!(!value.to_string().contains(s));
    }
    assert_eq!(
        report(&row, "overall", true, now).unwrap()["overall"]["top"][0]["title"],
        "书名"
    );
    assert!(report(&json!({}), "annually", false, now).is_err());
    assert!(report(&row, "delete", true, now).is_err());
    assert!(public_route(&json!({"ip":"203.0.113.1"})).is_err());
    let route = public_route(&json!({"ip":"203.0.113.1","fraudScore":0,"city":"private"})).unwrap();
    assert_eq!(route["routes"][0]["ip"], "203.0.*.*");
    assert!(!route.to_string().contains("private"));
}

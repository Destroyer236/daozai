//! 只向用户明确勾选的局域网打印机发送固定的状态查询，插件不能指定协议、路径、端口或控制命令。
use super::*;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use tungstenite::{client::client_with_config, protocol::WebSocketConfig, Message};

fn address(raw: &str) -> Option<Ipv4Addr> {
    let ip = raw.parse::<Ipv4Addr>().ok()?;
    (ip.is_private() && !matches!(ip.octets()[3], 0 | 255)).then_some(ip)
}

pub(in crate::sdk_spike::local) fn list(values: &Values) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let records: Vec<Values> = values
        .get("printers")
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    for record in records.into_iter().take(20) {
        let name = record
            .get("model")
            .and_then(|s| {
                if s == "other" {
                    record.get("custom_model")
                } else {
                    Some(s)
                }
            })
            .map(|s| s.trim_matches(['\u{200b}', ' ']))
            .filter(|s| !s.is_empty())
            .unwrap_or("Creality");
        let ip = record
            .get("ip")
            .map(|s| s.trim_matches(['\u{200b}', ' ']))
            .unwrap_or_default();
        rows.push((name.to_owned(), ip.to_owned()));
    }
    rows
}

pub(in crate::sdk_spike::local) fn valid(values: &Values) -> bool {
    let rows = list(values);
    let mut seen = BTreeSet::new();
    !rows.is_empty()
        && rows
            .iter()
            .all(|(_, ip)| address(ip).is_some() && seen.insert(ip))
}

pub(super) fn approved(names: &[String]) -> bool {
    (1..=20).contains(&names.len()) && names.iter().all(|s| address(s).is_some())
}

pub(in crate::sdk_spike::local) fn scope(values: &Values, names: &[String]) -> bool {
    valid(values) && approved(names) && list(values).iter().map(|(_, ip)| ip).eq(names.iter())
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && (-100.0..=100_000_000.).contains(n))
}

fn report(name: &str, ip: &str, row: &Value, include_name: bool) -> Value {
    let now = chrono::Utc::now().timestamp();
    let (state, label) = match number(&row["state"]).map(|v| v as i64) {
        Some(0) => ("idle", "待机"),
        Some(1 | 8) => ("running", "打印中"),
        Some(2) => ("succeeded", "已完成"),
        Some(3) => ("error", "打印失败"),
        Some(4) => ("idle", "已取消"),
        Some(5 | 6) => ("paused", "已暂停"),
        Some(7) => ("idle", "处理中"),
        _ => ("offline", "等待设备响应"),
    };
    let active = matches!(state, "running" | "succeeded" | "error" | "paused");
    let file = if include_name && active {
        row["printFileName"]
            .as_str()
            .unwrap_or_default()
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect::<String>()
    } else {
        String::new()
    };
    let n = |field: &str| number(&row[field]);
    let progress = n("printProgress")
        .or_else(|| n("dProgress"))
        .map(|p| p.clamp(0., 100.).round());
    json!({"name":name,"ip":ip,"state":state,"label":label,"seenAt":(state!="offline").then_some(now),"updated":now,
        "reportedModel":match row["model"].as_str(){Some("F005")=>Some("Ender-3 V3 KE"),Some("F002")=>Some("Ender-3 V3 Plus"),_=>None},
        "file":file,"percent":active.then_some(progress),"remaining":active.then(||n("printLeftTime").filter(|v|*v>=0.)),
        "elapsed":active.then(||n("printJobTime")),"layer":active.then(||n("layer")),"layers":active.then(||n("TotalLayer")),
        "nozzle":n("nozzleTemp").or_else(||number(&row["temperature"]["nozzle"]["value"])),
        "nozzleTarget":n("targetNozzleTemp").or_else(||n("nozzleTemp2")).or_else(||number(&row["temperature"]["nozzle"]["target"])),
        "bed":n("bedTemp").or_else(||n("bedTemp0")).or_else(||number(&row["temperature"]["bed"]["value"])),
        "bedTarget":n("targetBedTemp0").or_else(||n("targetBedTemp")).or_else(||number(&row["temperature"]["bed"]["target"])),
        "error":number(&row["err"]["errcode"])})
}

fn query(ip: &str, cancel: &AtomicBool) -> Option<Value> {
    let ip = address(ip)?;
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    let timeout = Duration::from_millis(950);
    let stream = TcpStream::connect_timeout(&SocketAddr::new(ip.into(), 9999), timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(128 * 1024))
        .max_frame_size(Some(128 * 1024));
    let (mut socket, _) =
        client_with_config(format!("ws://{ip}:9999/"), stream, Some(config)).ok()?;
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    socket
        .send(Message::Text(
            r#"{"method":"get","params":{"reqStatus":1}}"#.into(),
        ))
        .ok()?;
    let deadline = Instant::now() + timeout;
    for _ in 0..6 {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            break;
        }
        let Message::Text(text) = socket.read().ok()? else {
            continue;
        };
        let raw: Value = serde_json::from_str(&text).ok()?;
        if raw["ModeCode"] == "heart_beat" {
            socket.send(Message::Text("ok".into())).ok()?;
            continue;
        }
        let row = raw.get("params").unwrap_or(&raw);
        if number(&row["state"]).is_some() {
            return Some(row.clone());
        }
    }
    None
}

pub(super) fn snapshot(values: &Values, choice: &Choice, cancel: &AtomicBool) -> Option<Value> {
    if !scope(values, &choice.names) {
        return None;
    }
    let mut rows = Vec::new();
    for chunk in list(values).chunks(4) {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        std::thread::scope(|scope| {
            let workers = chunk
                .iter()
                .map(|(name, ip)| {
                    scope.spawn(move || {
                        report(
                            name,
                            ip,
                            &query(ip, cancel).unwrap_or_default(),
                            choice.preview,
                        )
                    })
                })
                .collect::<Vec<_>>();
            rows.extend(workers.into_iter().filter_map(|job| job.join().ok()));
        });
    }
    Some(json!({"api":1,"printers":rows}))
}

#[test]
fn first_use_print_only_approved_addresses_and_no_paths() {
    for bad in [
        "127.0.0.1",
        "0.0.0.0",
        "169.254.169.254",
        "printer.local",
        "192.168.1.1:8080",
        "8.8.8.8",
        "192.168.1.255",
    ] {
        assert!(address(bad).is_none());
    }
    let mut values = Values::new();
    values.insert(
        "printers".into(),
        r#"[{"model":"K1","ip":"192.168.1.7"}]"#.into(),
    );
    assert!(scope(&values, &["192.168.1.7".into()]));
    assert!(!scope(&values, &["192.168.1.8".into()]));
    let input = json!({"state":1,"printProgress":42,"printFileName":"C:/private/demo.gcode","key":"hidden"});
    let row = report("K1", "192.168.1.7", &input, true);
    assert_eq!(row["percent"], 42.);
    assert_eq!(row["file"], "demo.gcode");
    assert!(!row.to_string().contains("private"));
    assert_eq!(report("K1", "192.168.1.7", &input, false)["file"], "");
}

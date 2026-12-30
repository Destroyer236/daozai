use super::*;

#[test]
fn first_use_wechat_starts_empty_and_never_forwards_other_titles_or_codes() {
    let mut session = Contact::default();
    session.set("朋友甲", true);
    assert!(!session.accept("朋友乙 · 不相关", true));
    assert_eq!(
        session.snapshot("toast", true)["phase"],
        "system",
        "未命中会话时不能显示已收到"
    );
    assert_eq!(session.snapshot("toast", true)["line"], Value::Null);
    assert!(!session.accept("朋友甲乙 · 名字有前缀", true));
    assert!(!session.accept("朋友甲", true));
    assert!(session.accept("朋友甲 · 明天见", false));
    assert!(session.line.is_none());
    assert!(session.accept("朋友甲 · 会议时间", true));
    assert_eq!(session.line.as_deref(), Some("会议时间"));
    assert!(session.accept("朋友甲 · 验证码 123456", true));
    assert!(session.line.is_none());
    assert!(session.accept("朋友甲 · 下次见", true));
    session.set("朋友乙", true);
    assert!(session.line.is_none() && session.recent.is_none());
    session.test();
    assert_eq!(session.snapshot("denied", true)["phase"], "ready");
    assert!(!session.matched());
    session.clear();
    assert!(session.accept("朋友乙 · 周末见", true));
    assert!(session.matched());
    assert_eq!(session.snapshot("system", true)["phase"], "toast");
    session.recent = Some(Instant::now() - Duration::from_secs(9));
    let mut inbox = wechat::Inbox::default();
    let mut contacts = BTreeMap::from([("pianai.wechat".to_string(), session)]);
    inbox.poll(&Default::default(), &mut contacts, false, false);
    let session = contacts.get_mut("pianai.wechat").unwrap();
    assert!(!session.matched());
    session.paused = true;
    assert!(!session.accept("朋友乙 · 消息", true));
}

#[test]
fn first_use_device_export_is_scoped_and_never_reports_stale_percentages() {
    let mut a = crate::bt::Device {
        id: "private-id-1".into(),
        name: "键盘".into(),
        battery: Some(55),
        kind: crate::bt::DeviceKind::Keyboard,
        ..Default::default()
    };
    let b = crate::bt::Device {
        id: "private-id-2".into(),
        name: "其他外设".into(),
        battery: Some(20),
        ..Default::default()
    };
    let scope = Choice {
        names: vec!["键盘".into()],
        ..Default::default()
    };
    let snapshot = wireless(&[a.clone(), b], &scope);
    assert_eq!(snapshot["devices"][0]["battery"], 55);
    assert!(!snapshot.to_string().contains("private-id"));
    assert!(!snapshot.to_string().contains("其他外设"));
    a.connected = false;
    let snapshot = wireless(&[a], &scope);
    assert!(snapshot["devices"].as_array().unwrap().is_empty());
    assert_eq!(snapshot["offline"][0]["name"], "键盘");
}

#[test]
fn first_use_declared_consent_cannot_cross_sources() -> Result<()> {
    let mut m: Value = serde_json::from_str(include_str!("examples/canvas-demo/plugin.json"))?;
    m["permissions"] = json!({"source.read":"notifications.wechat"});
    let manifest = Manifest::decode(&m.to_string())?;
    assert_eq!(manifest.provider(), Some(Provider::Wechat));
    assert!(!Choice::default().valid(Provider::Wechat));
    let choice = Choice {
        names: vec!["朋友甲".into()],
        preview: true,
        ..Default::default()
    };
    assert!(choice.valid(Provider::Wechat));
    assert!(!choice.valid(Provider::Processes));
    m["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("storage"));
    assert!(Manifest::decode(&m.to_string()).is_err());
    m["permissions"] = json!({"source.read":"system.arbitrary"});
    assert!(Manifest::decode(&m.to_string()).is_err());
    Ok(())
}

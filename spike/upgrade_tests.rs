use super::super::{management_test::click, upgrade::Need};
use super::*;
use eframe::egui;

#[test]
fn upgrade_center_uses_the_original_market_in_public_builds() {
    if option_env!("DAOZAI_TEST_BUILD") != Some("1") {
        assert!(crate::model::plugin_trial_digest().is_none());
        assert!(!crate::model::plugin_trial());
        assert!(market::Catalog::trial_path().is_none());
    }
}

struct Sample(PathBuf);
impl Sample {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "plugin-upgrade-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
    fn catalog(&self) -> PathBuf {
        self.0.join("catalog.json")
    }
    fn publish(&self, id: &str, version: &str) -> Result<()> {
        let mut m: Value = serde_json::from_str(include_str!("examples/payday/plugin.json"))?;
        m["id"] = Value::from(id);
        m["version"] = Value::from(version);
        fs::write(self.0.join("plugin.json"), m.to_string())?;
        fs::write(
            self.0.join("main.js"),
            include_str!("examples/payday/main.js"),
        )?;
        fs::write(
            self.0.join("cover.png"),
            include_bytes!("examples/payday/cover.png"),
        )?;
        let archive = self.0.join(format!("bundle-{id}-{version}.zip"));
        market::pack(&self.0.join("plugin.json"), &archive)?;
        market::submit(&archive, &self.catalog())
    }
}
impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn settle(host: &mut LocalPlugins) {
    let by = Instant::now() + Duration::from_secs(60);
    while host.market_busy() {
        host.poll_market();
        assert!(
            host.first_use.is_none() && host.market_file_update.is_none(),
            "批量更新被单独弹窗打断"
        );
        assert!(Instant::now() < by);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!host.upgrade.running());
}

#[test]
fn upgrade_center_checks_the_official_origin_once_after_a_host_upgrade() -> Result<()> {
    let sample = Sample::new()?;
    let id = "demo.payday";
    sample.publish(id, "2.0.0")?;
    let dir = sample.0.join("host");
    let catalog = Arc::new(market::Catalog::restore_official(
        sample.catalog(),
        market::official_index_url()?,
    )?);
    let mut host = LocalPlugins::open(dir.clone());
    assert!(!host.plugin_upgrade_prompt(true));
    host.install(&sample.0.join("plugin.json"))?;
    let mut r = host.records[id].clone();
    r.package.as_mut().unwrap().manifest.version = "1.0.0".into();
    host.put(id, r.clone())?;
    host.official_market.catalog = Some(catalog.clone());
    assert!(host.upgrade_offers().is_empty(), "手动安装的插件不接管");
    sample.publish("demo.local", "1.0.0")?;
    host.set_market_catalog(&sample.catalog())?;
    host.market_action(false, "demo.local")?;
    settle(&mut host);
    sample.publish("demo.local", "2.0.0")?;
    host.refresh_market_catalog()?;
    assert_eq!(host.upgrade_offers()[0].id, "demo.local");
    r.official_market = true;
    r.from_market = true;
    r.origin = sample.catalog();
    host.put(id, r)?;
    host.restore_upgrade_center();
    assert!(!host.plugin_upgrade_prompt(false));
    assert!(!host.plugin_upgrade_prompt(true), "仅有基础目录时，不能把本次升级检查记为完成");
    assert!(!dir.join("plugin-upgrades.json").exists());
    // 本次启动手动刷新成功后即可补发提醒。
    let mut catalog = catalog;
    Arc::make_mut(&mut catalog).upgrades_synced = true;
    host.official_market.catalog = Some(catalog.clone());
    assert!(host.plugin_upgrade_prompt(true));
    assert_eq!(host.upgrade_offers().len(), 1);
    assert_eq!(host.upgrade_offers()[0].id, id, "不混入本地开发目录");
    host.dismiss_upgrade_offer();
    assert!(!host.plugin_upgrade_prompt(true));
    drop(host);
    let mut host = LocalPlugins::open(dir.clone());
    host.official_market.catalog = Some(catalog.clone());
    assert!(!host.plugin_upgrade_prompt(true));
    assert_eq!(host.upgrade_offers().len(), 1, "稍后仍可手动升级");
    fs::write(
        dir.join("plugin-upgrades.json"),
        r#"{"seen":"0.0.1","pending":{}}"#,
    )?;
    host.restore_upgrade_center();
    host.official_market.error = Some("离线".into());
    assert!(!host.plugin_upgrade_prompt(true));
    host.restore_upgrade_center();
    host.official_market.error = None;
    assert!(host.plugin_upgrade_prompt(true));
    Ok(())
}

#[test]
fn upgrade_center_bad_package_does_not_block_others_and_changed_versions_are_not_installed(
) -> Result<()> {
    let s = Sample::new()?;
    let mut host = LocalPlugins::open(s.0.join("user"));
    let ids = ["demo.a", "demo.b", "demo.c"];
    for id in ids {
        s.publish(id, "1.0.0")?;
    }
    host.set_market_catalog(&s.catalog())?;
    for id in ids {
        host.market_action(false, id)?;
        settle(&mut host);
        s.publish(id, "2.0.0")?;
    }
    host.refresh_market_catalog()?;
    let offers = host.upgrade_offers();
    let bad = s.0.join("plugin-demo.a-2.0.0.zip");
    let original = fs::read(&bad)?;
    fs::write(&bad, b"invalid")?;
    host.start_upgrades(offers);
    host.dismiss_upgrade_offer();
    // 等待下载时更换目录中的一个包，用户没有确认替换后的版本。
    let catalog = Arc::make_mut(host.market_catalog.as_mut().unwrap());
    catalog
        .entries
        .iter_mut()
        .find(|e| e.id == "demo.b")
        .unwrap()
        .sha256 = "01".repeat(32);
    settle(&mut host);
    assert_eq!(host.upgrade.failed.len(), 2);
    assert_eq!(host.upgrade.installed, 1);
    assert!(!host.upgrade.open);
    for id in ids {
        let expected = if id == "demo.c" { "2.0.0" } else { "1.0.0" };
        assert_eq!(
            host.records[id].package.as_ref().unwrap().manifest.version,
            expected
        );
    }
    fs::write(bad, original)?;
    host.refresh_market_catalog()?;
    host.start_upgrades(host.upgrade_offers());
    settle(&mut host);
    assert_eq!(host.upgrade.installed, 2);
    assert!(host.upgrade.failed.is_empty());
    assert!(host.upgrade_offers().is_empty());
    Ok(())
}

#[cfg(feature = "sdk-material")]
#[test]
#[ignore = "用已审核的正式目录和体验目录复现老用户的升级过程"]
fn first_use_reviewed_upgrade_center_all_published_packages() -> Result<()> {
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let base = PathBuf::from(std::env::var_os("DAOZAI_REVIEWED_BASE").unwrap());
    let index = PathBuf::from(std::env::var_os("DAOZAI_REVIEWED_CATALOG").unwrap());
    let output = PathBuf::from(std::env::var_os("DAOZAI_PREVIEW_OUTPUT").unwrap());
    fs::create_dir_all(&output)?;
    assert_eq!(
        market::sha256(&fs::read(&base)?),
        "70f07ed164e59a883d98856b24ebda448df72a6853aa5412df93a7d76aa286bb"
    );
    assert_eq!(
        market::sha256(&fs::read(&index)?),
        include_str!("trial_catalog.sha256").trim()
    );
    let old = market::Catalog::open(&base)?;
    let s = Sample::new()?;
    let mut host = LocalPlugins::open(s.0.clone());
    host.set_market_catalog(&index)?;
    let path = host.market_catalog(false).unwrap().path.clone();
    for entry in &old.entries {
        let mut r = prepare_record(new_market_record(&path, false), old.load(entry)?, &path)?;
        r.enabled = entry.id != "fst.screen-time";
        if entry.id == "daozai.live-pay" {
            r.values.insert("salary".into(), "7689".into());
        }
        host.put(&entry.id, r)?;
    }
    let ctx = egui::Context::default();
    crate::theme::load_fonts(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.);
    let draw = |host: &mut LocalPlugins, ui: &mut egui::Ui| {
        host.manage(
            ui,
            true,
            true,
            true,
            #[cfg(feature = "sdk-material")]
            None,
        );
    };
    let capture = |host: &mut LocalPlugins, label: &str| -> Result<()> {
        let (w, h) = (570, 540);
        let mut raster = crate::preview_raster::Raster::new(w, h);
        let ctx = egui::Context::default();
        crate::theme::load_fonts(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.);
        for i in 0..6 {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w as f32, h as f32),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| draw(host, ui));
                },
            );
            raster.update_textures(&out.textures_delta);
            if i == 5 {
                raster.buf.fill([0.10, 0.10, 0.11, 1.0]);
                raster.draw(
                    &ctx.tessellate(out.shapes, out.pixels_per_point),
                    out.pixels_per_point,
                );
                let mut rgba = Vec::new();
                raster.to_rgba8(&mut rgba);
                image::save_buffer(
                    output.join(format!("{label}.png")),
                    &rgba,
                    w as u32,
                    h as u32,
                    image::ColorType::Rgba8,
                )?;
            }
            raster.free_textures(&out.textures_delta);
        }
        Ok(())
    };
    assert_eq!(host.upgrade_offers().len(), 45);
    click(&ctx, "插件升级中心", |ui| draw(&mut host, ui));
    capture(&mut host, "upgrade-offer")?;
    click(&ctx, "一键升级全部", |ui| draw(&mut host, ui));
    assert_eq!(host.upgrade.total, 45);
    capture(&mut host, "upgrade-progress")?;
    settle(&mut host);
    assert!(host.upgrade.failed.is_empty(), "{:?}", host.upgrade.failed);
    assert_eq!(host.upgrade.installed, 45);
    assert!(!host.records["fst.screen-time"].enabled);
    assert_eq!(host.records["daozai.live-pay"].values["salary"], "7689");
    let needs = host.upgrade_needs();
    assert!(needs.contains(&("pianai.wechat".into(), Need::Connect)));
    assert!(needs
        .iter()
        .all(|(_, kind)| matches!(kind, Need::Connect | Need::Permission)));
    assert!(!needs
        .iter()
        .any(|(id, _)| id == "fst.screen-time" || id == "senyu.lyrics-color"));
    assert!(host.records.values().all(|r| r.source_grant().is_none()));
    capture(&mut host, "upgrade-result")?;
    host.dismiss_upgrade_offer();
    drop(host);
    let mut host = LocalPlugins::open(s.0.clone());
    assert_eq!(host.upgrade_needs(), needs);
    assert!(host.upgrade_offers().is_empty());
    // 单独模拟微信授权，不调用 Windows 监听器。
    host.upgrade.returning = true;
    host.request_start("pianai.wechat");
    click(&ctx, "微信备注或会话名", |ui| draw(&mut host, ui));
    let _ = super::super::management_test::frame(
        &ctx,
        vec![egui::Event::Text("测试联系人".into())],
        |ui| draw(&mut host, ui),
    );
    click(&ctx, "允许并连接", |ui| draw(&mut host, ui));
    for _ in 0..4 {
        let _ = super::super::management_test::frame(&ctx, vec![], |ui| draw(&mut host, ui));
    }
    assert!(host.upgrade.open);
    assert_eq!(host.upgrade_needs().len() + 1, needs.len());
    Ok(())
}

use super::{
    market_state::{MarketStatus, MarketView},
    ui::market_button,
    LocalPlugins, WIRELESS_FEEDBACK_URL, WIRELESS_PLUGIN_ID,
};
use crate::{
    bt::{BatteryReading, BatterySource, Candidate, Device},
    extras::{settings_card, settings_hint, settings_label},
};
use eframe::egui;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

#[derive(Default, PartialEq)]
struct Versions {
    pack: Option<String>,
    component: Option<String>,
}

#[derive(Default)]
pub(super) struct Session {
    start: Option<Instant>,
    pending: Option<Receiver<Vec<Candidate>>>,
    rows: Vec<Candidate>,
    failed: bool,
    selected: Option<usize>,
    model: String,
    outcome: Option<&'static str>,
    saved: BTreeMap<String, String>,
    save_failed: bool,
    installing: bool,
    copied: bool,
    configuration: Versions,
    notice: String,
}

impl Candidate {
    fn reading<'a>(&self, devices: &'a [Device]) -> Option<&'a BatteryReading> {
        if !self.known || self.route == "None" {
            return None;
        }
        let mut members = devices.iter().filter(|d| {
            d.connected
                && d.id.strip_prefix(&self.id).is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
        });
        let device = members.next()?;
        if members.next().is_some() || device.stale_at(Instant::now()) {
            return None;
        }
        let reading = device.reading.as_ref()?;
        (reading.source == BatterySource::UsbReceiver && reading.percent <= 100).then_some(reading)
    }

    fn key(&self) -> String {
        format!("{}|{}|{}|{}", self.usb, self.route, self.hid.join(","), self.name)
    }

    fn report(&self, model: &str, result: &str, versions: &Versions) -> String {
        format!(
            "岛仔无线适配 v1\n~~~json\n{}\n~~~",
            serde_json::json!({
                "usb":self.usb, "hid":self.hid, "route":self.route,
                "model":model.trim(), "result":result, "version":env!("CARGO_PKG_VERSION"),
                "pack":versions.pack, "component":versions.component
            })
        )
    }
}

fn valid_model(model: &str) -> bool {
    !model.trim().is_empty()
        && model.chars().count() <= 64
        && model.chars().all(|c| c.is_alphanumeric() || " .-+()/（）_".contains(c))
}

const CONFIRMED: &str = "wireless-confirmed.json";

impl LocalPlugins {
    pub(super) fn smart_match_settings(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        devices: &[Device],
        enhancement: &crate::bt::halo_component::Component,
    ) {
        if !enabled {
            self.smart_match = Session::default();
            return;
        }
        settings_label(ui, crate::tr!("接收器适配", "Receiver matching"));
        settings_card(ui, |ui| {
            let active = self.smart_match.start.is_some();
            let status = enhancement.status();
            let configuration = Versions {
                pack: self
                    .wireless
                    .package()
                    .map(|pack| pack.version().to_owned())
                    .filter(|v| v.bytes().all(|b| b.is_ascii_digit() || b == b'.')),
                component: status
                    .verified_install
                    .flatten()
                    .filter(|_| status.enabled && status.installed)
                    .map(|[a, b, c]| format!("{a}.{b}.{c}")),
            };
            if active && !self.smart_match.installing && self.smart_match.configuration != configuration {
                self.start_match();
            }
            let busy = self.smart_match.pending.is_some() || self.smart_match.installing;
            ui.horizontal_wrapped(|ui| {
                let button = market_button(
                    ui,
                    if active {
                        crate::tr!("重新适配", "Scan again")
                    } else {
                        crate::tr!("一键智能适配", "Smart match")
                    },
                );
                if ui.add_enabled(!busy, button).clicked() {
                    self.start_match();
                    self.ensure_official_catalog();
                }
                if active && ui.small_button(crate::tr!("收起", "Close")).clicked() {
                    self.smart_match = Session::default();
                }
                if !active {
                    settings_hint(
                        ui,
                        crate::tr!(
                            "检测 2.4G 接收器，核对电量。设备信息留在本机。",
                            "Check 2.4 GHz receivers and battery levels locally."
                        ),
                    );
                }
            });
            if self.smart_match.start.is_none() {
                return;
            }
            self.match_catalog(ui);
            self.smart_match.configuration = configuration;
            self.smart_match.show(ui, devices, &self.dir);
        });
    }

    fn start_match(&mut self) {
        let start = Instant::now();
        self.smart_match = Session {
            start: Some(start),
            pending: Some(self.wireless.request_match()),
            saved: std::fs::read(self.dir.join(CONFIRMED))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default(),
            ..Default::default()
        };
    }

    fn match_catalog(&mut self, ui: &mut egui::Ui) {
        self.poll_market();
        if self.smart_match.installing {
            if self.market_job_id() == Some(WIRELESS_PLUGIN_ID) {
                ui.ctx().request_repaint_after(Duration::from_millis(150));
                settings_hint(ui, crate::tr!("正在校验兼容包…", "Verifying compatibility pack…"));
                return;
            }
            self.start_match();
            self.smart_match.notice = self.notice.clone();
        }
        if !self.smart_match.notice.is_empty() {
            settings_hint(ui, &self.smart_match.notice);
        }
        if self.market_view_syncing(MarketView::Online) {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
            settings_hint(ui, crate::tr!("正在检查兼容库…", "Checking the catalog…"));
        } else if self.market_view_error(MarketView::Online).is_some() {
            settings_hint(
                ui,
                crate::tr!("兼容库暂时无法同步，使用本地规则。", "Catalog unavailable. Using local rules."),
            );
        }
        if let Some(catalog) = self.market_catalog(true) {
            if let Some(entry) = catalog.entries.iter().find(|e| e.id == WIRELESS_PLUGIN_ID) {
                let action = match self.market_status(&catalog, entry) {
                    MarketStatus::Install => Some(crate::tr!("安装兼容包", "Install pack")),
                    MarketStatus::Update => Some(crate::tr!("更新兼容包", "Update pack")),
                    _ => None,
                };
                if let Some(action) = action {
                    if ui
                        .add_enabled(
                            !self.market_busy(),
                            egui::Button::new(format!("{action} v{}", entry.version)),
                        )
                        .clicked()
                    {
                        match self.market_action(true, WIRELESS_PLUGIN_ID) {
                            Ok(()) => self.smart_match.installing = true,
                            Err(e) => self.smart_match.notice = e.to_string(),
                        }
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        if self.wireless.package().is_none() {
            settings_hint(
                ui,
                crate::tr!(
                    "当前仅用内置规则。安装并启用兼容包后可使用电量增强。",
                    "Using built-in rules. Install and enable the pack for enhanced readings."
                ),
            );
        }
    }
}

impl Session {
    fn confirm(saved: &mut BTreeMap<String, String>, dir: &Path, key: String, model: Option<String>) -> bool {
        let mut next = saved.clone();
        if let Some(model) = model {
            next.insert(key, model);
        } else {
            next.remove(&key);
        }
        let failed = next != *saved
            && std::fs::create_dir_all(dir)
                .and_then(|_| crate::model::atomic_write(&dir.join(CONFIRMED), &serde_json::to_vec(&next)?))
                .is_err();
        if !failed {
            *saved = next;
        }
        !failed
    }

    fn show(&mut self, ui: &mut egui::Ui, devices: &[Device], dir: &Path) {
        let Some(start) = self.start else { return };
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(rows) => self.rows = rows,
                Err(TryRecvError::Empty) if start.elapsed() < crate::bt::MATCH_WINDOW => {
                    ui.ctx().request_repaint_after(Duration::from_millis(150));
                    ui.horizontal(|ui| {
                        ui.spinner();
                        settings_hint(ui, crate::tr!("正在识别 USB 接收器…", "Finding USB receivers…"));
                    });
                    return;
                }
                Err(_) => self.failed = true,
            }
            self.pending = None;
        }
        if self.failed {
            settings_hint(ui, crate::tr!("扫描未完成，请重新适配。", "Scan incomplete. Try again."));
            return;
        }
        if self.rows.is_empty() {
            settings_hint(
                ui,
                crate::tr!(
                    "未发现接收器。插入 2.4G 接收器并唤醒设备后重试。",
                    "Plug in a 2.4 GHz receiver, wake the device and try again."
                ),
            );
            return;
        }
        let count = self.rows.iter().take_while(|row| row.known).count();
        let ready = self.rows.iter().filter(|row| row.reading(devices).is_some()).count();
        ui.label(egui::RichText::new(crate::tr!("已识别 {} 个接收器 · {} 个有电量数据","{} receivers found · {} with battery levels";count,ready)).strong());
        for index in 0..count {
            self.row(ui, index, devices, start, dir);
        }
        if self.rows.len() > count {
            let n = self.rows.len() - count;
            ui.collapsing(crate::tr!("其他 USB 设备（{}）","Other USB devices ({})";n), |ui| {
                settings_hint(
                    ui,
                    crate::tr!(
                        "可能包含有线设备。仅查看接口信息，请核对接收器后再反馈。",
                        "May include wired devices. Check the receiver before reporting."
                    ),
                );
                for index in count..self.rows.len() {
                    self.row(ui, index, devices, start, dir);
                }
            });
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, index: usize, devices: &[Device], start: Instant, dir: &Path) {
        let item = &self.rows[index];
        let level = item.reading(devices);
        // 休眠或限频期间沿用设备自己的有效期，只有本次扫描后的新读数可核对。
        let previous = level.is_some_and(|r| r.observed < start);
        let waiting = item.route != "None" && level.is_none() && start.elapsed() < crate::bt::MATCH_WINDOW;
        let saved = self.saved.get(&item.key()).cloned();
        ui.separator();
        ui.push_id(index, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&item.name);
                ui.weak(&item.usb);
                if let Some(reading) = level {
                    let value = format!("{}{}%", if reading.approximate { "≈" } else { "" }, reading.percent);
                    if previous {
                        ui.weak(crate::tr!("上次读取 {value}", "Last reading: {value}";));
                        return;
                    }
                    let color = crate::settings_theme::color(
                        ui.ctx(),
                        egui::Color32::from_rgb(100, 220, 166),
                        egui::Color32::from_rgb(12, 120, 74),
                    );
                    ui.colored_label(color, value);
                } else if waiting {
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                    ui.spinner();
                    ui.weak(crate::tr!("读取中", "Reading"));
                } else {
                    ui.weak(if !item.known {
                        crate::tr!("未收录", "Unlisted")
                    } else {
                        crate::tr!("电量未知", "Battery unknown")
                    });
                }
            });
            ui.horizontal_wrapped(|ui| {
                if let Some(model) = &saved {
                    settings_hint(ui, &crate::tr!("曾核对 · {}","Previously verified · {}";model));
                }
                if previous {
                    if self.selected == Some(index) {
                        self.selected = None;
                        self.outcome = None;
                    }
                    settings_hint(ui, crate::tr!("请保持设备唤醒，读到新电量后即可核对。", "Keep the device awake to verify the next reading."));
                } else if !waiting {
                    let opened = self.selected == Some(index);
                    let label = if opened {
                        crate::tr!("取消", "Cancel")
                    } else if level.is_some() {
                        crate::tr!("核对电量", "Verify reading")
                    } else {
                        crate::tr!("反馈型号", "Report device")
                    };
                    if ui.small_button(label).clicked() {
                        self.selected = (!opened).then_some(index);
                        self.model = if item.known {
                            saved.clone().unwrap_or_else(|| item.name.clone())
                        } else {
                            String::new()
                        };
                        self.outcome = None;
                        self.save_failed = false;
                        self.copied = false;
                    }
                    if item.known && item.route == "None" {
                        settings_hint(ui, crate::tr!("当前仅能识别型号，无法读取电量。", "Device recognized. Battery readings are unavailable."));
                    } else if item.known && level.is_none() {
                        settings_hint(
                            ui,
                            crate::tr!(
                                "唤醒设备后可重新适配。",
                                "Wake the device and scan again."
                            ),
                        );
                    }
                }
            });
            if self.selected != Some(index) {
                return;
            }
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.model)
                        .char_limit(64)
                        .hint_text(crate::tr!("品牌和完整型号", "Brand and model"))
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                self.copied = false;
                self.outcome = None;
            }
            if !valid_model(&self.model) {
                settings_hint(
                    ui,
                    crate::tr!(
                        "仅填写品牌和型号，不要填写序列号或设备路径。",
                        "Enter only the brand and model, without serial numbers or paths."
                    ),
                );
                return;
            }
            if level.is_some() {
                if self.outcome == Some("missing") {
                    self.outcome = None;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(crate::tr!("电量正确，记在本机", "Correct · Save locally")).clicked()
                    {
                        self.save_failed =
                            !Self::confirm(&mut self.saved, dir, item.key(), Some(self.model.trim().into()));
                        self.copied = false;
                        self.outcome = Some("ok");
                    }
                    if ui.small_button(crate::tr!("电量不准", "Incorrect")).clicked() {
                        self.copied = false;
                        self.save_failed = !Self::confirm(&mut self.saved, dir, item.key(), None);
                        self.outcome = Some("wrong");
                    }
                });
            } else {
                let outcome = if item.known { "missing" } else { "unlisted" };
                if self.outcome != Some(outcome) { self.copied = false; }
                self.outcome = Some(outcome);
            }
            if self.save_failed {
                settings_hint(ui, crate::tr!("本机记录保存失败", "Could not save the local record"));
            }
            let Some(outcome) = self.outcome else { return };
            let report = item.report(&self.model, outcome, &self.configuration);
            ui.strong(crate::tr!("公开反馈预览", "Public report preview"));
            let verdict = match outcome {
                "ok" => crate::tr!("读数正确", "Correct reading"),
                "wrong" => crate::tr!("电量不准", "Incorrect reading"),
                "unlisted" => crate::tr!("未收录", "Unlisted"),
                _ => crate::tr!("未读到电量", "No reading"),
            };
            ui.label(format!("{} · {} · {verdict}", self.model.trim(), item.usb));
            ui.collapsing(crate::tr!("查看反馈原文", "View full report"), |ui| {
                settings_hint(ui, &report)
            });
            settings_hint(
                ui,
                crate::tr!(
                    "含 HID 接口、读取方式和岛仔版本。复制后粘贴到 GitHub #267，发送后公开。",
                    "Includes HID details, reader and app version. Paste into GitHub #267 to post publicly."
                ),
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(market_button(
                        ui,
                        if self.copied {
                            crate::tr!("已复制", "Copied")
                        } else {
                            crate::tr!("复制反馈", "Copy report")
                        },
                    ))
                    .clicked()
                {
                    ui.ctx().copy_text(report);
                    self.copied = true;
                }
                ui.hyperlink_to(crate::tr!("打开 GitHub #267", "Open GitHub #267"), WIRELESS_FEEDBACK_URL);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Candidate {
        Candidate {
            id: r"usb:USB\VID_3837&PID_3033\PRIVATE123".into(),
            usb: "3837:3033".into(),
            name: "MCHOSE K99 V3".into(),
            known: true,
            route: "Halo".into(),
            hid: vec!["02-FF31-0074".into()],
        }
    }

    #[test]
    fn smart_match_keeps_valid_receiver_readings_between_polls() {
        let start = Instant::now();
        for (route, suffix, age, lifetime) in [
            ("Halo", "#keyboard", 60, 900),
            ("Halo", "#headset", 300, 390),
            ("Halo", "#mouse", 30, 180),
            ("InphicIn10", "", 30, 180),
        ] {
            let candidate = Candidate { route: route.into(), ..sample() };
            let mut reading = BatteryReading::new(
                72, BatterySource::UsbReceiver, start - Duration::from_secs(age), None,
            );
            reading.fresh_for = Duration::from_secs(lifetime);
            let visible = |sample| {
                candidate.reading(&[Device {
                    id: format!("{}{suffix}", candidate.id),
                    reading: Some(sample),
                    ..Default::default()
                }]).is_some()
            };
            assert!(visible(reading.clone()), "{route}{suffix}");
            assert!(!visible(BatteryReading { fresh: false, ..reading.clone() }));
            assert!(!visible(BatteryReading { source: BatterySource::Plugin, ..reading.clone() }));
            reading.observed = start - Duration::from_secs(lifetime + 1);
            assert!(!visible(reading));
        }
    }

    #[test]
    fn smart_match_cancels_missing_report_when_a_recent_reading_arrives_after_timeout() {
        let start = Instant::now() - Duration::from_secs(13);
        let device = Device {
            id: sample().id,
            reading: Some(BatteryReading::new(72, BatterySource::UsbReceiver, start - Duration::from_secs(60), None)),
            ..Default::default()
        };
        let mut session = Session {
            rows: vec![sample()],
            selected: Some(0),
            model: "迈从 K99 V3".into(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let frame = |session: &mut Session, devices: &[Device]| ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                session.row(ui, 0, devices, start, Path::new("."));
            });
        });
        let _ = frame(&mut session, &[]);
        assert_eq!(session.outcome, Some("missing"));
        let _ = frame(&mut session, &[device]);
        assert_eq!(session.outcome, None);
        assert_eq!(session.selected, None);
    }

    #[test]
    fn smart_match_rejects_ambiguous_or_invalid_levels() {
        let now = Instant::now();
        let candidate = sample();
        let mut device = Device {
            id: format!("{}#member", candidate.id),
            reading: Some(BatteryReading::new(0, BatterySource::UsbReceiver, now, None)),
            ..Default::default()
        };
        let level = |device: &Device| candidate.reading(std::slice::from_ref(device)).map(|r| r.percent);
        assert_eq!(level(&device), Some(0));
        assert!(candidate.reading(&[device.clone(), device.clone()]).is_none());
        device.connected = false;
        assert!(level(&device).is_none());
        device.connected = true;
        device.reading.as_mut().unwrap().percent = 101;
        assert!(level(&device).is_none());
        device.reading.as_mut().unwrap().percent = 88;
        device.id = format!("{}2", candidate.id);
        assert!(level(&device).is_none());
    }

    #[test]
    fn smart_match_confirmation_can_be_withdrawn_without_recording_serials() {
        let dir = std::env::temp_dir().join(format!("daozai-match-{}", std::process::id()));
        let mut saved = BTreeMap::new();
        let key = sample().key();
        assert!(Session::confirm(&mut saved, &dir, key.clone(), Some("K99 V3".into())));
        let file = dir.join(CONFIRMED);
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(raw.contains("K99 V3") && !raw.contains("PRIVATE"));
        assert!(Session::confirm(&mut saved, &dir, key, None));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn smart_match_public_report_uses_only_reviewed_fields() {
        let mut item = sample();
        item.name = "private-USB-product".into();
        let text = item.report("迈从 K99 V3", "ok", &Versions::default());
        assert!(text.contains("3837:3033") && text.contains("02-FF31-0074"));
        assert!(!text.contains("PRIVATE") && !text.contains("private-USB-product"));
        assert!(!valid_model("   "));
        assert!(!valid_model("隐私\n@user"));
        assert!(!valid_model(r"USB\VID_3837&PID_3033\PRIVATE"));
        assert!(valid_model("迈从 A7 V3 Ultra+"));
    }
}

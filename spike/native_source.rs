//! 由岛仔提供的只读来源。脚本只收到授权范围内的快照。
use super::*;
use crate::bt::{Device, DeviceKind};
use eframe::egui;
use serde_json::json;

#[path = "native_printers.rs"]
pub(super) mod printers;
#[path = "native_process.rs"]
mod process;
#[path = "native_tasks.rs"]
mod tasks;
#[path = "native_wechat.rs"]
mod wechat;
use wechat::Contact;
#[cfg(test)]
#[path = "native_source_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Provider {
    Wireless,
    Processes,
    ScreenTime,
    Topbar,
    Creality,
    IpPure,
    Qoder,
    DeepSeek,
    Antigravity,
    Wechat,
}

impl Provider {
    pub(super) fn parse(name: &str) -> Option<Self> {
        match name {
            "system.wireless" => Some(Self::Wireless),
            "system.processes" => Some(Self::Processes),
            "system.screen-time" => Some(Self::ScreenTime),
            "notifications.wechat" => Some(Self::Wechat),
            "desktop.topbar" => Some(Self::Topbar),
            "printers.creality" => Some(Self::Creality),
            "network.ippure" => Some(Self::IpPure),
            "tasks.qoder" => Some(Self::Qoder),
            "tasks.deepseek" => Some(Self::DeepSeek),
            "tasks.antigravity" => Some(Self::Antigravity),
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Wireless => crate::tr!(
                "所选设备的名称、电量和充电状态",
                "Selected device names, battery levels and charging status"
            ),
            Self::Processes => crate::tr!(
                "应用名称、CPU 和内存占用",
                "App names, CPU and memory usage"
            ),
            Self::ScreenTime => {
                crate::tr!("按应用记录前台使用时长", "Track time spent in each app")
            }
            Self::IpPure => crate::tr!(
                "通过 IPPure 检测网络出口或连接已有监测服务",
                "Check the network via IPPure or connect an existing monitor"
            ),
            Self::Creality => crate::tr!(
                "读取所选局域网创想三维打印机的状态",
                "Read selected Creality printer status"
            ),
            Self::Qoder => crate::tr!("Qoder 本机任务和用量", "Qoder task status and usage"),
            Self::DeepSeek => crate::tr!(
                "DeepSeek Harness 本机任务和用量",
                "DeepSeek Harness task status and usage"
            ),
            Self::Antigravity => crate::tr!(
                "Antigravity 本机任务和用量",
                "Antigravity task status and usage"
            ),
            Self::Topbar => crate::tr!(
                "显示顶部菜单栏并调整桌面可用区域",
                "Show a menu bar and reserve desktop space"
            ),
            Self::Wechat => crate::tr!(
                "指定微信会话的新通知",
                "New notifications from the selected WeChat conversation"
            ),
        }
    }

    pub(super) fn validate(self, m: &Manifest) -> Result<()> {
        if m.owner != "status"
            || m.runtime != "js"
            || !m.has_capability("status.page")
            || m.permissions.len() != 1
            || m.network.is_some()
            || [
                "apps.launch",
                "browser.open",
                "selection.read",
                "file.drop",
                "quota.read",
                "codex.tasks",
            ]
            .iter()
            .any(|name| m.has_capability(name))
            || self == Self::Creality
                && (m.id != "liu030308.creality-print"
                    || !m
                        .setup
                        .as_ref()
                        .is_some_and(|s| s.required.iter().any(|k| k == "printers")))
            || self == Self::IpPure
                && (m.id != "riela.ippure" || m.refresh_seconds < 60 || m.has_capability("action"))
            || self == Self::Topbar && (m.id != "jerry.topbar" || !m.has_capability("action"))
            || self == Self::Wechat && m.has_capability("storage")
        {
            return Err(fail("系统来源只适用于独立的本机状态页，不可混用联网、应用启动或其他数据授权。消息预览不可存储"));
        }
        Ok(())
    }
}

impl Manifest {
    pub(super) fn provider(&self) -> Option<Provider> {
        Provider::parse(self.permissions.get(SOURCE_PERMISSION)?.as_str()?)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Choice {
    pub(super) names: Vec<String>,
    pub(super) preview: bool,
}

impl Choice {
    pub(super) fn valid(&self, provider: Provider) -> bool {
        if self.names.iter().enumerate().any(|(i, n)| {
            n.is_empty()
                || n.trim() != n
                || n.chars().count() > 80
                || n.chars().any(char::is_control)
                || self.names[..i].contains(n)
        }) {
            return false;
        }
        match provider {
            Provider::Wechat => self.names.len() == 1 && wechat::valid_contact(&self.names[0]),
            Provider::IpPure => {
                !self.preview
                    && self.names.len() == 1
                    && matches!(self.names[0].as_str(), "current" | "monitor")
            }
            Provider::Creality => printers::approved(&self.names),
            Provider::Wireless => !self.preview && (1..=12).contains(&self.names.len()),
            _ => !self.preview && self.names.is_empty(),
        }
    }
}

fn wireless(devices: &[Device], scope: &Choice) -> Value {
    let now = Instant::now();
    let mut visible = vec![];
    let mut offline = vec![];
    for name in &scope.names {
        let mut matches = devices.iter().filter(|d| d.name.trim() == name);
        let Some(device) = matches.next() else {
            offline.push(json!({"name":name, "reason":"disconnected"}));
            continue;
        };
        let kind = match device.icon_kind() {
            DeviceKind::Keyboard => "keyboard",
            DeviceKind::Mouse => "mouse",
            _ => "other",
        };
        let problem = if matches.next().is_some() {
            Some("duplicate")
        } else if !device.connected {
            Some("disconnected")
        } else if device.stale_at(now) {
            Some("stale")
        } else if device.battery.is_none_or(|v| v > 100) {
            Some("unsupported")
        } else {
            None
        };
        if let Some(reason) = problem {
            offline.push(json!({"name":name, "kind":kind, "reason":reason}));
        } else {
            visible.push(json!({
                "kind":kind, "name":name, "battery":device.battery,
                "charging":device.reading.as_ref().and_then(|r| r.charging),
                "approximate":device.reading.as_ref().is_some_and(|r| r.approximate),
                "source":"daozai", "pid":"岛仔无线设备"
            }));
        }
    }
    json!({"devices":visible, "offline":offline, "sampled":chrono::Utc::now().timestamp()})
}

#[derive(Default)]
pub(super) struct State {
    devices: Vec<Device>,
    pub(super) device_names: Vec<String>,
    contacts: BTreeMap<String, Contact>,
    messages: wechat::Inbox,
    pub(super) picker: wechat::Picker,
    pub(super) reveal_allowed: bool,
    activity: BTreeMap<String, process::Activity>,
    processes: BTreeMap<String, process::Samples>,
    pub(super) settings: Option<String>,
    pub(super) connect: Option<String>,
    pub(super) topbar: component::Topbar,
    pub(super) downloads: companion::Downloads,
    agents: BTreeMap<String, tasks::Scanner>,
}

impl State {
    pub(super) fn wechat_controls(&mut self, ui: &mut egui::Ui, id: &str, authorized: bool) {
        if authorized {
            if let Some(contact) = self.contacts.get(id) {
                crate::extras::settings_hint(ui, contact.guide(self.messages.status()));
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (privacy, label) in [
                (true, crate::tr!("Windows 通知权限", "Notification access")),
                (false, crate::tr!("系统通知设置", "App notifications")),
            ] {
                if ui.small_button(label).clicked() && !wechat::Inbox::open_settings(privacy) {
                    self.picker.message = crate::tr!(
                        "无法打开系统设置，请在 Windows 设置中搜索「通知」。",
                        "Search for Notifications in Windows Settings."
                    )
                    .into();
                }
            }
        });
    }

    pub(super) fn forget(&mut self, id: &str) {
        if self.connect.as_deref() == Some(id) {
            self.connect = None;
        }
        if self.settings.as_deref() == Some(id) {
            self.settings = None;
        }
        if id == "jerry.topbar" {
            self.topbar.reset();
        }
        self.contacts.remove(id);
        self.processes.remove(id);
        self.agents.remove(id);
        self.activity.remove(id);
        if self.contacts.is_empty() {
            self.messages = Default::default();
        }
    }

    pub(super) fn read(
        &mut self,
        id: &str,
        provider: Provider,
        choice: &Choice,
        values: &Values,
    ) -> Snapshot {
        match provider {
            Provider::Qoder | Provider::DeepSeek | Provider::Antigravity => {
                Snapshot::Tasks(self.agents.entry(id.into()).or_default().clone(), provider)
            }
            Provider::IpPure => Snapshot::Network(choice.names[0] == "monitor"),
            Provider::Creality => Snapshot::Printers(values.clone(), choice.clone()),
            Provider::Topbar => Snapshot::Data(self.topbar.snapshot(values)),
            Provider::Processes => {
                Snapshot::Processes(self.processes.entry(id.into()).or_default().clone())
            }
            Provider::Wireless => Snapshot::Data(wireless(&self.devices, choice)),
            Provider::ScreenTime => Snapshot::Data(
                self.activity
                    .get(id)
                    .map(process::Activity::snapshot)
                    .unwrap_or_else(|| process::Activity::default().snapshot()),
            ),
            Provider::Wechat => {
                let contact = self.contacts.entry(id.into()).or_default();
                contact.configure(choice, values);
                Snapshot::Data(contact.snapshot(self.messages.status(), self.reveal_allowed))
            }
        }
    }
}

pub(super) enum Snapshot {
    Data(Value),
    Processes(process::Samples),
    Tasks(tasks::Scanner, Provider),
    Printers(Values, Choice),
    Network(bool),
}

impl Snapshot {
    pub(super) fn input(self, cancelled: &AtomicBool) -> SourceInput {
        let data = match self {
            Self::Network(legacy) => return source_https::services::ippure(legacy, cancelled),
            Self::Data(data) => Some(data),
            Self::Tasks(scanner, p) => scanner.snapshot(p, cancelled),
            Self::Printers(values, choice) => printers::snapshot(&values, &choice, cancelled),
            Self::Processes(samples) => process::sample(&samples),
        };
        match data {
            Some(data) => {
                let text = data.to_string();
                if text.len() <= 128 * 1024 {
                    SourceInput::Ready { text }
                } else {
                    SourceInput::Offline
                }
            }
            None => SourceInput::Offline,
        }
    }
}

impl LocalPlugins {
    pub(crate) fn topbar_layout(&mut self, size: u32, minimal: bool) {
        self.native.topbar.size = size;
        self.native.topbar.minimal = minimal;
    }

    pub(crate) fn poll_native_sources(
        &mut self,
        ctx: &egui::Context,
        devices: &[Device],
        visible: bool,
        preview: bool,
        notifications: bool,
    ) -> Option<String> {
        let state = &mut self.native;
        // 选择器只显示名称。硬件标识、接收器路径和未选择的设备不传给脚本。
        if state.devices != devices {
            state.devices = devices.to_vec();
            state.device_names = devices
                .iter()
                .filter(|d| d.connected)
                .map(|d| d.name.trim().to_owned())
                .filter(|n| !n.is_empty() && n.chars().count() <= 80)
                .collect();
            state.device_names.sort();
            state.device_names.dedup();
            for (id, record) in &self.records {
                if matches!(
                    record.source_grant(),
                    Some(SourceGrant::Native {
                        provider: Provider::Wireless,
                        ..
                    })
                ) {
                    self.next.remove(id);
                }
            }
        }
        let live = |id: &String| {
            self.records.get(id).is_some_and(|r| {
                r.enabled
                    && !r.market_revoked
                    && !r.status_page_disabled
                    && matches!(r.source_grant(), Some(SourceGrant::Native { .. }))
            })
        };
        state.contacts.retain(|id, _| live(id));
        state.activity.retain(|id, _| live(id));
        state.processes.retain(|id, _| live(id));
        state.agents.retain(|id, _| live(id));
        if !self.records.get("jerry.topbar").is_some_and(|r| {
            r.enabled
                && !r.status_page_disabled
                && !r.market_revoked
                && matches!(
                    r.source_grant(),
                    Some(SourceGrant::Native {
                        provider: Provider::Topbar,
                        ..
                    })
                )
        }) {
            state.topbar.stop();
        }
        for (id, record) in &self.records {
            if !record.enabled || record.market_revoked || record.status_page_disabled {
                continue;
            }
            let Some(SourceGrant::Native { provider, choice }) = record.source_grant() else {
                continue;
            };
            match provider {
                Provider::Topbar => {
                    if state.topbar.tick(ctx, &self.dir, &record.values, visible) {
                        self.next.remove(id);
                    }
                }
                Provider::ScreenTime => {
                    state
                        .activity
                        .entry(id.clone())
                        .or_insert_with(|| process::Activity::open(&self.dir, id))
                        .tick(visible);
                }
                Provider::Wechat => {
                    state
                        .contacts
                        .entry(id.clone())
                        .or_default()
                        .configure(choice, &record.values);
                }
                _ => {}
            }
        }
        state.reveal_allowed = preview && visible && notifications;
        let changed = state.messages.poll(
            ctx,
            &mut state.contacts,
            notifications && visible,
            state.reveal_allowed,
        );
        for id in changed {
            if let Some(job) = self.jobs.get(&id) {
                job.cancelled.store(true, Ordering::Release);
            }
            self.pinned.set_output(&id, None);
            self.status.remove(&id);
            self.next.remove(&id);
        }
        if !state.contacts.is_empty() || !state.activity.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        state.settings.take()
    }

    pub(super) fn remove_activity(&self, id: &str) -> Result<()> {
        match fs::remove_file(self.dir.join(format!("{id}.activity"))) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(fail(crate::tr!(
                "已停用统计，今日记录文件暂时无法删除",
                "Tracking stopped. Today's local file could not be removed."
            ))),
        }
    }

    pub(super) fn matched_wechat(&self, id: &str) -> bool {
        self.native.contacts.get(id).is_some_and(Contact::matched)
    }

    pub(super) fn native_action(&mut self, id: &str, action: &str) -> Option<bool> {
        if matches!(
            self.source_grant(id),
            Some(SourceGrant::Native {
                provider: Provider::Topbar,
                ..
            })
        ) {
            if !self.native.topbar.action(&self.dir, action) {
                return Some(false);
            }
            self.next.remove(id);
            return Some(true);
        }
        let Some(SourceGrant::Native {
            provider: Provider::Wechat,
            ..
        }) = self.source_grant(id)
        else {
            return None;
        };
        let contact = self.native.contacts.get_mut(id)?;
        match action {
            "setup" | "privacy" => {
                self.native.connect = Some(id.to_owned());
                self.native.settings = Some(id.to_owned());
            }
            "pause" | "resume" => {
                contact.paused = action == "pause";
                contact.clear();
            }
            "test" => contact.test(),
            _ if action.starts_with("dismiss-") => {
                if !contact.dismiss(&action[8..]) {
                    return Some(false);
                }
            }
            _ => return None,
        }
        self.next.remove(id);
        self.pinned.set_output(id, None);
        Some(true)
    }
}

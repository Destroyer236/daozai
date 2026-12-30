//! 只匹配用户选择的微信通知标题。启动前的通知、其他会话和验证码不提供给插件。
use super::*;
use crate::system::{self, Incoming};
use windows::UI::Notifications::{
    Management::{UserNotificationListener, UserNotificationListenerAccessStatus},
    NotificationKinds,
};

#[derive(Default)]
pub(in crate::sdk_spike::local) struct Picker {
    job: Option<std::thread::JoinHandle<ResultNames>>,
    pub(super) names: Vec<String>,
    pub(super) message: String,
}
type ResultNames = std::result::Result<Vec<String>, String>;

impl Picker {
    pub(in crate::sdk_spike::local) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        destination: &mut String,
    ) {
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            match self.job.take().unwrap().join() {
                Ok(Ok(names)) => {
                    self.names = names;
                    self.message = if self.names.is_empty() {
                        crate::tr!(
                            "没有可选的微信通知。也可以直接输入会话备注。",
                            "No WeChat notifications. Enter the conversation name instead."
                        )
                        .into()
                    } else {
                        String::new()
                    };
                }
                Ok(Err(e)) => self.message = e,
                Err(_) => {
                    self.message =
                        crate::tr!("暂时无法获取会话", "Conversations unavailable").into()
                }
            }
        }
        if self.job.is_some() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if ui
            .small_button(crate::tr!(
                "从当前微信通知中选择",
                "Choose from current WeChat notifications"
            ))
            .on_hover_text(crate::tr!(
                "向 Windows 请求通知权限，只列出微信通知标题。",
                "Asks Windows for notification access. Only WeChat titles are listed."
            ))
            .clicked()
        {
            self.names.clear();
            self.message.clear();
            self.job = UserNotificationListener::Current()
                .and_then(|l| l.RequestAccessAsync())
                .ok()
                .map(|request| {
                    std::thread::spawn(move || {
                        let run = || -> windows::core::Result<Vec<String>> {
                            use windows::Win32::System::WinRT::*;
                            unsafe {
                                RoInitialize(RO_INIT_MULTITHREADED)?;
                            }
                            struct Apartment;
                            impl Drop for Apartment {
                                fn drop(&mut self) {
                                    unsafe {
                                        RoUninitialize();
                                    }
                                }
                            }
                            let _apartment = Apartment;
                            if request.get()? != UserNotificationListenerAccessStatus::Allowed {
                                return Err(windows::core::Error::from(
                                    windows::Win32::Foundation::E_ACCESSDENIED,
                                ));
                            }
                            let list = UserNotificationListener::Current()?
                                .GetNotificationsAsync(NotificationKinds::Toast)?
                                .get()?;
                            let mut names = BTreeSet::new();
                            for i in 0..list.Size()?.min(256) {
                                let Ok(item) = list.GetAt(i) else {
                                    continue;
                                };
                                if !system::is_wechat_notification(&item) {
                                    continue;
                                }
                                let part = item
                                    .Notification()
                                    .and_then(|n| n.Visual())
                                    .and_then(|v| v.GetBinding(&"ToastGeneric".into()))
                                    .and_then(|binding| binding.GetTextElements())
                                    .and_then(|texts| {
                                        if texts.Size()? >= 2 {
                                            texts.GetAt(0)?.Text()
                                        } else {
                                            Ok(Default::default())
                                        }
                                    });
                                if let Ok(text) = part {
                                    let name = text.to_string().trim().to_owned();
                                    if valid_contact(&name) {
                                        names.insert(name);
                                    }
                                }
                            }
                            Ok(names.into_iter().take(40).collect())
                        };
                        run().map_err(|_| "无法读取 Windows 通知，请检查系统通知权限".into())
                    })
                });
            if self.job.is_none() {
                self.message = "系统暂不提供通知访问，请检查 Windows 通知权限".into();
            }
            ui.ctx().request_repaint();
        }
        if !self.message.is_empty() {
            ui.small(&self.message);
        }
        if !self.names.is_empty() {
            egui::ScrollArea::vertical()
                .max_height(100.)
                .show(ui, |ui| {
                    for name in &self.names {
                        if ui.selectable_label(name == destination, name).clicked() {
                            destination.clone_from(name);
                        }
                    }
                });
        }
    }
}

pub(super) fn valid_contact(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.contains(" · ")
        && name.chars().count() <= 80
        && !name.chars().any(char::is_control)
        && !matches!(name, "微信" | "WeChat" | "Weixin" | "文件传输助手通知")
}

fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "验证码",
        "校验码",
        "动态码",
        "口令",
        "登录码",
        "取件码",
        "verification code",
        "one-time",
        "passcode",
        "otp",
    ]
    .iter()
    .any(|s| lower.contains(s))
        || text
            .split(|c: char| !c.is_numeric())
            .any(|n| n.chars().count() >= 4)
}

// 诊断只给岛仔的连接页，不进插件快照，也不记其他会话名和通知正文。
#[derive(Default, Clone, Copy, PartialEq)]
enum Signal {
    #[default]
    Waiting,
    Incomplete,
    Other,
    Matched,
}

#[derive(Default)]
pub(super) struct Contact {
    signal: Signal,
    name: String,
    preview: bool,
    pub(super) paused: bool,
    pub(super) recent: Option<Instant>,
    pub(super) line: Option<String>,
    serial: u128,
    testing: bool,
    keep: bool,
}

impl Contact {
    pub(super) fn guide(&self, phase: &str) -> &'static str {
        if self.paused {
            return crate::tr!(
                "提醒已暂停。请在「偏爱」里点恢复。",
                "Reminders are paused. Resume in the plugin."
            );
        }
        match phase{
            "denied"=>crate::tr!("Windows 未允许通知访问。打开通知权限，允许后点重新连接。","Allow access to notifications in Windows, then reconnect."),
            "disabled"=>crate::tr!("请先打开岛仔的「消息提醒」。锁屏或受保护时也会暂停。","Enable notifications in Daozai. Alerts also pause when locked or protected."),
            "unavailable"=>crate::tr!("无法读取系统通知。检查 Windows 权限后点重新连接。","System notifications are unavailable. Check Windows permissions and reconnect."),
            "warm"=>crate::tr!("正在等待 Windows 通知权限。","Waiting for notification access in Windows."),
            _=>match self.signal{
                Signal::Waiting=>crate::tr!("监听已开启，还未收到新微信通知。请让对方发一条消息，确认它出现在 Windows 通知中心。","Listening. No new WeChat alert yet. Ask for a message and check Windows Notification Center."),
                Signal::Incomplete=>crate::tr!("收到微信通知，但没有可匹配的完整会话名。请检查微信的通知详情设置。","A WeChat alert came in without a usable title. Check notification details in WeChat."),
                Signal::Other=>crate::tr!("收到的微信通知与所选会话名不一致。可从当前通知重新选择。","The WeChat title does not match. Choose a title from current notifications."),
                Signal::Matched=>crate::tr!("本次连接已匹配真实新通知。看不到正文时请检查下方预览选项。","A real notification matched. Check the preview options below for message text.")
            }
        }
    }

    pub(super) fn set(&mut self, name: &str, preview: bool) {
        if self.name != name || self.preview != preview {
            *self = Self {
                name: name.to_owned(),
                preview,
                ..Default::default()
            };
        }
    }

    pub(super) fn configure(&mut self, choice: &Choice, values: &Values) {
        self.set(&choice.names[0], choice.preview);
        self.keep = values.get("compact").is_some_and(|v| v == "keep");
    }

    pub(super) fn matched(&self) -> bool {
        self.recent.is_some() && !self.testing && !self.paused
    }

    fn expired(&self, now: Instant) -> bool {
        let seconds = if self.keep && !self.testing { 20 } else { 8 };
        self.recent
            .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_secs(seconds))
    }

    pub(super) fn clear(&mut self) {
        self.recent = None;
        self.line = None;
        self.testing = false;
    }

    pub(super) fn accept(&mut self, text: &str, allow_preview: bool) -> bool {
        if self.paused || !valid_contact(&self.name) {
            return false;
        }
        let parts = text
            .split_once(" · ")
            .filter(|(title, message)| valid_contact(title.trim()) && !message.trim().is_empty());
        let Some((title, message)) = parts else {
            if self.signal != Signal::Matched {
                self.signal = Signal::Incomplete;
            }
            return false;
        };
        if title.trim() != self.name {
            if self.signal != Signal::Matched {
                self.signal = Signal::Other;
            }
            return false;
        }
        self.signal = Signal::Matched;
        self.clear();
        self.serial = self.serial.wrapping_add(1);
        self.recent = Some(Instant::now());
        if self.preview && allow_preview && !sensitive(message) {
            self.line = Some(
                message
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect(),
            );
        }
        true
    }

    pub(super) fn test(&mut self) {
        self.clear();
        self.serial = self.serial.wrapping_add(1);
        self.recent = Some(Instant::now());
        self.testing = true;
    }

    pub(super) fn dismiss(&mut self, serial: &str) -> bool {
        if serial != format!("{:032x}", self.serial) {
            return false;
        }
        self.clear();
        true
    }

    pub(super) fn snapshot(&self, status: &str, allow_preview: bool) -> Value {
        let phase = if self.paused {
            "paused"
        } else if self.testing {
            "ready"
        } else if self.matched() && matches!(status, "system" | "toast") {
            "toast"
        } else if status == "toast" {
            "system"
        } else {
            status
        };
        let allowed = self.preview && allow_preview;
        let mut data = json!({
            "v":1, "phase":phase, "bound":true, "active":!self.paused, "host":true,
            "preview":self.preview, "hostPreview":allow_preview, "recent":self.recent.is_some(),
            "serial":format!("{:032x}",self.serial), "test":self.testing
        });
        if self.testing {
            data["line"] = json!("测试提醒");
        } else if allowed && phase == "toast" {
            data["line"] = json!(self.line);
        }
        data
    }
}

#[derive(Default)]
pub(super) struct Inbox {
    listener: Option<system::Notifications>,
    watched: BTreeMap<String, (String, bool)>,
    phase: &'static str,
    allow_preview: bool,
    retry: Option<Instant>,
}

impl Inbox {
    // 地址固定，只响应岛仔设置中的按钮。脚本不能传入协议或参数。
    pub(super) fn open_settings(privacy: bool) -> bool {
        use windows::{
            core::{w, PCWSTR},
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        };
        let uri = if privacy {
            w!("ms-settings:privacy-notifications")
        } else {
            w!("ms-settings:notifications")
        };
        let opened = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                uri,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        opened.0 as usize > 32
    }

    pub(super) fn status(&self) -> &'static str {
        if self.phase.is_empty() {
            "warm"
        } else {
            self.phase
        }
    }

    // 选择或预览权限变化后不接收上一批权限下排队的提醒。
    fn sync_contacts(&mut self, contacts: &mut BTreeMap<String, Contact>, preview: bool) -> bool {
        if self
            .watched
            .iter()
            .map(|(id, (name, show))| (id, name, *show))
            .eq(contacts
                .iter()
                .filter(|(_, c)| !c.paused)
                .map(|(id, c)| (id, &c.name, c.preview && preview)))
        {
            return false;
        }
        self.listener = None;
        self.watched.clear();
        for (id, c) in contacts.iter_mut() {
            c.signal = Signal::Waiting;
            if !c.testing {
                c.clear();
            }
            if !c.paused {
                self.watched
                    .insert(id.clone(), (c.name.clone(), c.preview && preview));
            }
        }
        true
    }

    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        contacts: &mut BTreeMap<String, Contact>,
        available: bool,
        preview: bool,
    ) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        let before = self.phase;
        let now = Instant::now();
        if contacts.is_empty() || !available || contacts.values().all(|c| c.paused) {
            *self = Self {
                phase: "disabled",
                ..Default::default()
            };
        } else if self.sync_contacts(contacts, preview) {
            changed.extend(contacts.keys().cloned());
        }
        if !self.watched.is_empty()
            && self.listener.is_none()
            && self.phase != "denied"
            && self.retry.is_none_or(|t| now >= t)
        {
            let allowed = self
                .watched
                .values()
                .filter(|(_, show)| *show)
                .map(|(name, _)| name.clone())
                .collect();
            match system::connect_plugin_wechat(ctx.clone(), allowed) {
                Ok(listener) => {
                    self.listener = Some(listener);
                    self.phase = "warm";
                }
                Err(_) => {
                    self.phase = "unavailable";
                    self.retry = Some(now + Duration::from_secs(60));
                }
            }
        }
        while let Some(listener) = self.listener.as_ref() {
            match listener.try_recv() {
                Ok(Incoming::Message(_, id, text, ..))
                    if crate::messenger::Messenger::from_notification_id(&id)
                        == Some(crate::messenger::Messenger::Wechat) =>
                {
                    self.phase = "system";
                    for (plugin, contact) in contacts.iter_mut() {
                        if contact.accept(&text, preview) {
                            changed.insert(plugin.clone());
                        }
                    }
                }
                Ok(Incoming::Revoked) => {
                    self.listener = None;
                    self.phase = "denied";
                }
                Ok(Incoming::Listening) => self.phase = "system",
                Ok(Incoming::Status(_)) => self.phase = "unavailable",
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.listener = None;
                    self.phase = "unavailable";
                    self.retry = Some(now + Duration::from_secs(30));
                }
            }
        }
        for (id, contact) in contacts {
            if before != self.phase || preview != self.allow_preview {
                changed.insert(id.clone());
            }
            if !available
                || !contact.testing
                    && (matches!(self.phase, "denied" | "unavailable")
                        || !preview && self.allow_preview)
                || contact.expired(now)
            {
                if contact.recent.is_some() {
                    changed.insert(id.clone());
                }
                contact.clear();
            }
        }
        self.allow_preview = preview;
        changed
    }
}

#[cfg(test)]
#[test]
fn first_use_wechat_expiry_and_test_never_confirm_a_real_connection() {
    let mut contact = Contact::default();
    contact.set("甲", true);
    assert!(contact.accept("甲 · 普通消息", true));
    let now = contact.recent.unwrap();
    assert!(!contact.expired(now + Duration::from_secs(7)));
    assert!(contact.expired(now + Duration::from_secs(8)));
    contact.keep = true;
    assert!(!contact.expired(now + Duration::from_secs(19)));
    assert!(contact.expired(now + Duration::from_secs(20)));
    contact.test();
    assert!(!contact.matched());
    assert!(contact.expired(Instant::now() + Duration::from_secs(8)));
    assert_eq!(contact.snapshot("denied", true)["line"], "测试提醒");
    contact.clear();
    assert_eq!(contact.snapshot("denied", true)["phase"], "denied");
}

#[test]
fn first_use_wechat_explains_the_missing_step_only_to_the_host() {
    let mut chat = Contact::default();
    chat.set("朋友甲", false);
    let baseline = chat.snapshot("system", true);
    assert!(chat.guide("system").contains("未收到"));
    assert!(!chat.accept("有新消息", true));
    assert_eq!(baseline, chat.snapshot("system", true));
    assert!(chat.guide("system").contains("没有可匹配"));
    assert!(!chat.accept("朋友乙 · 一条私密消息", true));
    assert_eq!(baseline, chat.snapshot("system", true));
    assert!(chat.guide("system").contains("不一致"));
    assert!(!chat.guide("system").contains("朋友"));
    chat.test();
    chat.clear();
    assert!(chat.guide("system").contains("不一致"));
    assert!(chat.accept("朋友甲 · 正文", true));
    chat.clear();
    assert!(chat.guide("system").contains("已匹配"));
    assert!(chat.guide("denied").contains("Windows"));
    assert!(chat.guide("disabled").contains("消息提醒"));
    chat.set("朋友乙", true);
    assert!(chat.guide("system").contains("未收到"));
}

#[test]
fn first_use_wechat_preview_rechecks_both_grants_and_drops_pending_messages() {
    let mut inbox = Inbox::default();
    let mut chat = Contact::default();
    chat.set("朋友甲", true);
    let mut contacts = BTreeMap::from([(String::from("plugin"), chat)]);
    assert!(inbox.sync_contacts(&mut contacts, false));
    assert!(!inbox.watched["plugin"].1);
    assert!(inbox.sync_contacts(&mut contacts, true));
    assert!(inbox.watched["plugin"].1);
    assert!(contacts
        .get_mut("plugin")
        .unwrap()
        .accept("朋友甲 · 明天见", true));
    assert!(!inbox.sync_contacts(&mut contacts, true));
    assert!(contacts["plugin"].line.is_some());
    assert!(inbox.sync_contacts(&mut contacts, false));
    assert!(contacts["plugin"].line.is_none());
    contacts.get_mut("plugin").unwrap().set("朋友乙", false);
    assert!(inbox.sync_contacts(&mut contacts, true));
    assert!(!inbox.watched["plugin"].1);
    contacts.get_mut("plugin").unwrap().paused = true;
    assert!(inbox.sync_contacts(&mut contacts, true));
    assert!(inbox.watched.is_empty());
}

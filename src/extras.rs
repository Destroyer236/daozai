//! 设置、通知队列与岛仔表情。
use crate::settings_theme::color as settings_color;
use crate::app::{App, Cmd, Env, NotificationSound, Phase, HUD_TRACK_W, HUD_TRACK_X, HUD_W};
use crate::paint::{Card, H};
use crate::theme::{self, size, W};
use crate::settings_search_focus::{self, Target};
use eframe::egui::{self, Color32, Rect};
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AlertSource {
    Internal,
    MailCode(String,u32),
    Messenger(crate::app::Messenger),
    External(String),
    #[cfg(windows)]
    Plugin { source: String, id: String },
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum HealthReminder {Water,Sit}
impl HealthReminder {
    pub(crate) const ALL:[Self;2]=[Self::Water,Self::Sit];
    pub(crate) fn title(self)->&'static str {match self {Self::Water=>"喝水时间到了",Self::Sit=>crate::app::SIT_TITLE}}
    pub(crate) fn label(self)->&'static str {
        match self {
            Self::Water=>crate::tr!("待喝水", "Drink Water"),
            Self::Sit=>crate::tr!("待活动", "Stand Up"),
        }
    }
    pub(crate) fn id(self)->&'static str {match self {Self::Water=>"health-water",Self::Sit=>"health-sit"}}
    pub(crate) fn icon(self,c:&Card,x:f32,y:f32,scale:f32) {
        let c=&c.scaled(x,y,scale);
        match self {
            Self::Water=>{
                c.poly(&[(x-7.0,y-1.0),(x+5.0,y-1.0),(x+3.5,y+8.0),(x-5.5,y+8.0)],theme::BLUE);
                c.path(&[(x-9.0,y-10.0),(x-6.5,y+9.0),(x+4.5,y+9.0),(x+7.0,y-10.0)],1.6,theme::CYAN);
                c.seg((x-9.0,y-10.0),(x+7.0,y-10.0),1.6,theme::CYAN);
                c.path(&[(x+6.5,y-6.0),(x+10.5,y-6.0),(x+11.5,y-3.0),(x+10.0,y+2.0),(x+5.5,y+3.0)],1.6,theme::CYAN);
                c.seg((x-5.0,y-6.5),(x-4.2,y-2.5),1.0,Color32::from_white_alpha(170));
            },
            Self::Sit=>crate::paint::chair(c,x,y,0.6,theme::SOFT_GREEN),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Alert {
    pub title: String,
    pub source: AlertSource,
    pub body: String,
    pub page: usize,
    pub at: f64,
    pub duration: f64,
    pub bluetooth: Option<(crate::bt::DeviceKind, bool)>,
    pub meeting: Option<(crate::mail::Meeting, String)>,
    pub unread: Option<crate::app::Unread>,
}
impl Alert {
    pub(crate) fn can_chime(&self) -> bool {
        match self.source {
            AlertSource::Internal => matches!(self.title.as_str(),
                "喝水时间到了" | crate::app::SIT_TITLE | "专注计时" | "待办到时间了" | "会议提醒" | "新邮件"),
            AlertSource::MailCode(..) => true,
            #[cfg(windows)]
            AlertSource::Plugin { .. } => true,
            _ => false,
        }
    }
    pub(crate) fn health(&self)->Option<HealthReminder> {
        if self.source!=AlertSource::Internal{return None;}
        HealthReminder::ALL.into_iter().find(|kind|self.title==kind.title())
    }
    pub(crate) fn messenger(&self)->Option<crate::app::Messenger>{
        match &self.source {
            AlertSource::Messenger(client)=>Some(*client),
            AlertSource::External(id)=>crate::app::Messenger::from_notification_id(id).filter(|client|client.adapter().capture==crate::messenger::Capture::SystemToast),
            _=>None,
        }
    }
    pub(crate) fn is_hud(&self)->bool {self.source==AlertSource::Internal && matches!(self.title.as_str(),"系统音量"|"大写锁定"|"键盘输入语言"|"网络连接"|"电源已连接"|"已切换电池供电"|"蓝牙设备")}

    pub(crate) fn display_title(&self)->&str {
        match self.source {
            AlertSource::Internal | AlertSource::MailCode(..)=>App::notification_title(&self.title),
            AlertSource::Messenger(client)=>messenger_display_name(client),
            _=>&self.title,
        }
    }

    pub(crate) fn display_body(&self)->Cow<'_, str> {
        match self.source {
            AlertSource::Internal=>App::notification_body(&self.title,&self.body),
            AlertSource::Messenger(client) if self.body.starts_with("有新消息 · 请到")=>{
                let name=messenger_display_name(client);
                Cow::Owned(crate::tr!("有新消息 · 请到{name}查看", "New message · Open {name} to view";))
            }
            _=>Cow::Borrowed(&self.body),
        }
    }
}

fn messenger_display_name(client:crate::app::Messenger)->&'static str {
    use crate::app::Messenger::*;
    match client {
        Wechat=>crate::tr!("微信", "WeChat"),
        Qq=>"QQ",
        WeCom=>crate::tr!("企业微信", "WeCom"),
        Feishu=>crate::tr!("飞书", "Feishu"),
        DingTalk=>crate::tr!("钉钉", "DingTalk"),
    }
}

fn network_hud_text(text:&str)->&str {
    match text {
        "网络"=>crate::tr!("网络", "Network"),
        "以太网"=>crate::tr!("以太网", "Ethernet"),
        "网络已连接"=>crate::tr!("网络已连接", "Connected"),
        "网络已断开"=>crate::tr!("网络已断开", "Disconnected"),
        _=>text,
    }
}

fn bluetooth_hud_status(status:&str)->&str {
    match status {
        "已连接"=>crate::tr!("已连接", "Connected"),
        "已断开"=>crate::tr!("已断开", "Disconnected"),
        "开始充电"=>crate::tr!("开始充电", "Charging"),
        "已充满，可以拔掉了"=>crate::tr!("已充满，可以拔掉了", "Fully Charged · Unplug Anytime"),
        "电量即将耗尽，请尽快充电"=>crate::tr!("电量即将耗尽，请尽快充电", "Battery Critical · Charge Now"),
        "电量偏低"=>crate::tr!("电量偏低", "Low Battery"),
        _=>status,
    }
}

fn reminder_module(title:&str)->Option<usize> {
    use crate::app::*;
    match title {
        "岛仔已暂停音乐功能"=>Some(MUSIC_PAGE),
        "专注计时"=>Some(FOCUS_PAGE),
        "喝水时间到了"|SIT_TITLE|"今日饮水目标达成"=>Some(WATER_PAGE),
        "待办到时间了"=>Some(TODO_PAGE),
        "新邮件"=>Some(MAIL_PAGE),
        "会议提醒"=>Some(CALENDAR_PAGE),
        _=>None,
    }
}

fn mail_invitation(title:&str,body:&str)->bool {
    title=="会议提醒" && body.ends_with(" · 邮件邀请")
}

fn bluetooth_notice_content(body:&str)->(&str,&str,Option<u8>){
    let parse_level=|value:&str|value.strip_suffix('%').and_then(|s|
        s.strip_prefix('≈').or_else(||s.strip_prefix("约 ")).unwrap_or(s).parse::<u8>().ok()).filter(|v|*v<=100);
    if let Some(name)=body.strip_suffix(" · 已断开") {return (name,"已断开",None);}
    if body=="已断开连接" {return ("蓝牙设备","已断开",None);}
    if let Some((name,level))=body.rsplit_once(" · 电量 ") {
        if let Some(level)=parse_level(level){
            return (name,"已连接",Some(level));
        }
    }
    // 电量事件：「名称 · 开始充电 · 64%」。
    if let Some((rest,level))=body.rsplit_once(" · ") {
        if let (Some(level),Some((name,status)))=(parse_level(level),rest.rsplit_once(" · ")) {
            return (name,status,Some(level));
        }
    }
    (body,"已连接",None)
}

/// 每种设备一个图标；入耳、骨传导、耳夹等各有外形，AirPods 系列按带杆样式单独画。
pub(crate) fn device_icon_source(kind: crate::bt::DeviceKind) -> egui::ImageSource<'static> {
    use crate::bt::DeviceKind::*;
    match kind {
        Headphones=>egui::include_image!("../assets/device-icons/headphones-round-bold.svg"),
        Earbuds=>egui::include_image!("../assets/device-icons/earbuds.svg"),
        EarbudsStem=>egui::include_image!("../assets/device-icons/earbuds-stem.svg"),
        EarbudsStemTips=>egui::include_image!("../assets/device-icons/earbuds-stem-tips.svg"),
        OpenEar=>egui::include_image!("../assets/device-icons/open-ear.svg"),
        Bone=>egui::include_image!("../assets/device-icons/bone.svg"),
        HearingAid=>egui::include_image!("../assets/device-icons/hearing-aid.svg"),
        Speaker=>egui::include_image!("../assets/device-icons/speaker-bold.svg"),
        Mic=>egui::include_image!("../assets/device-icons/mic.svg"),
        Keyboard=>egui::include_image!("../assets/device-icons/keyboard-bold.svg"),
        Mouse=>egui::include_image!("../assets/device-icons/mouse-bold.svg"),
        Trackpad=>egui::include_image!("../assets/device-icons/trackpad.svg"),
        Pen=>egui::include_image!("../assets/device-icons/pen.svg"),
        Presenter=>egui::include_image!("../assets/device-icons/presenter.svg"),
        Remote=>egui::include_image!("../assets/device-icons/remote.svg"),
        Gamepad=>egui::include_image!("../assets/device-icons/gamepad-bold.svg"),
        JoyCon=>egui::include_image!("../assets/device-icons/joycon.svg"),
        Phone=>egui::include_image!("../assets/device-icons/smartphone-bold.svg"),
        Tablet=>egui::include_image!("../assets/device-icons/tablet.svg"),
        Watch=>egui::include_image!("../assets/device-icons/watch.svg"),
        Band=>egui::include_image!("../assets/device-icons/band.svg"),
        Health=>egui::include_image!("../assets/device-icons/health.svg"),
        Receiver24G=>egui::include_image!("../assets/device-icons/usb-receiver.svg"),
        Other=>egui::include_image!("../assets/device-icons/bluetooth-linear.svg"),
    }
}
#[allow(dead_code)]
pub(crate) const ALL_DEVICE_KINDS:[crate::bt::DeviceKind;24]={
    use crate::bt::DeviceKind::*;
    [Headphones,Earbuds,EarbudsStem,EarbudsStemTips,OpenEar,Bone,HearingAid,Speaker,Mic,Keyboard,Mouse,Trackpad,Pen,Presenter,Remote,Gamepad,JoyCon,Phone,Tablet,Watch,Band,Health,Receiver24G,Other]
};
pub(crate) fn device_icon(c: &Card, kind: crate::bt::DeviceKind, x: f32, y: f32, size: f32) {
    device_icon_tinted(c,kind,x,y,size,Color32::WHITE);
}
pub(crate) fn device_icon_tinted(c: &Card, kind: crate::bt::DeviceKind, x: f32, y: f32, size: f32, tint: Color32) {
    monochrome_icon(c,device_icon_source(kind),x,y,size,tint);
}
fn monochrome_icon(c:&Card,icon:egui::ImageSource<'static>,x:f32,y:f32,size:f32,tint:Color32) {
    let rect=c.rect(x,y,size,size);
    let egui::ImageSource::Bytes{uri,bytes}=icon else{return};
    let pixels=(rect.width()*c.ui.ctx().pixels_per_point()).ceil() as u32;
    let icon=egui::Image::from_bytes(format!("{uri}/{pixels}.svg"),bytes);
    if let Ok(egui::load::TexturePoll::Ready { texture })=icon.fit_to_exact_size(rect.size()).load_for_size(c.ui.ctx(),rect.size()) {
        crate::skin_paint::mark_monochrome(texture.id);
        c.painter.image(texture.id,rect,Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.0,1.0)),tint);
    }
}

pub(crate) use crate::pet::PetState;

pub(crate) fn notice_badge(c:&Card,x:f32,y:f32,a:&Alert){
    if a.source==AlertSource::Internal && a.title=="蓝牙设备"{
        c.circle(x,y,11.0,if a.body.contains("已断开"){Color32::from_gray(95)}else{theme::BLUE});
        device_icon(c,a.bluetooth.map_or(crate::bt::DeviceKind::Other,|v|v.0),x-7.5,y-7.5,15.0);
    }else{notice_icon(&c.scaled(x,y,0.85),x,y,a);}
}
pub(crate) fn messenger_icon(c:&Card,x:f32,y:f32,source:crate::app::Messenger){(source.adapter().paint_icon)(c,x,y);}
fn notice_icon(c:&Card,x:f32,y:f32,a:&Alert) {
    if a.source!=AlertSource::Internal{crate::paint::bell(c,x,y,theme::WHITE,0.0);return;}
    match a.title.as_str() {
        "系统音量"=>{
            c.poly(&[(x-9.0,y-3.0),(x-5.0,y-3.0),(x,y-7.0),(x,y+7.0),(x-5.0,y+3.0),(x-9.0,y+3.0)],theme::WHITE);
            c.arc(x,y,5.0,-0.8,0.8,1.5,theme::WHITE);c.arc(x,y,8.0,-0.7,0.7,1.3,theme::WHITE);
        },
        "大写锁定"=>{
            let ink=if a.body=="已开启"{theme::GREEN}else{theme::GRAY};
            const SVG:&[u8]=concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" d=""#,include_str!("../assets/settings-icons/caps-lock.path"),r#""/></svg>"#).as_bytes();
            let icon=egui::ImageSource::Bytes{uri:"bytes://caps-lock.svg".into(),bytes:SVG.into()};
            monochrome_icon(c,icon,x-12.0,y-12.0,24.0,ink);
        },
        "键盘输入语言"=>{
            c.stroke(x-10.0,y-8.5,20.0,17.0,4.0,1.2,theme::GRAY);
            let label=match a.body.as_str(){"中文"=>crate::tr!("中", "ZH"),"英语"=>"EN",_=>"Aa"};
            c.centered_text(x,y,label,if label=="EN"{9.0}else{11.0},W::Semibold,theme::WHITE,H::Center);
        },
        "网络连接"=>{
            let connected=a.body.contains("已连接");
            let ink=if connected{theme::GREEN}else{theme::GRAY};
            if a.body.starts_with("Wi-Fi") {
                for r in [4.0,8.0,12.0]{c.arc(x,y+6.0,r,-2.35,-0.79,1.7,ink);}
                c.circle(x,y+6.0,1.6,ink);
            }else if a.body.starts_with("以太网") {
                c.stroke(x-8.0,y-8.0,16.0,14.0,2.5,1.6,ink);
                for dx in [-4.0,-1.3,1.3,4.0]{c.seg((x+dx,y-5.0),(x+dx,y-1.0),1.2,ink);}
                c.path(&[(x-4.0,y+6.0),(x-4.0,y+9.0),(x+4.0,y+9.0),(x+4.0,y+6.0)],1.6,ink);
            }else{
                c.ring(x,y,8.0,1.4,ink);c.seg((x-8.0,y),(x+8.0,y),1.0,ink);
                c.stroke(x-3.5,y-8.0,7.0,16.0,3.5,1.0,ink);
            }
            if !connected{c.seg((x-8.0,y-8.0),(x+9.0,y+9.0),2.0,theme::WHITE);}
        },
        "电源已连接"|"已切换电池供电"|"电量偏低"=>{
            let low=a.title=="电量偏低";let ink=if low{theme::RED_TOP}else if a.title=="电源已连接"{theme::GREEN}else{theme::WHITE};
            c.stroke(x-11.0,y-6.0,20.0,12.0,3.0,1.5,ink);c.fill(x+10.0,y-2.5,2.0,5.0,0.8,ink);
            if low{c.fill(x-8.0,y-3.5,3.5,7.0,1.0,ink);}
            else if a.title=="电源已连接"{
                c.poly(&[(x,y-4.5),(x-4.0,y+0.8),(x+0.5,y+0.8)],ink);
                c.poly(&[(x+0.5,y-0.8),(x+4.0,y-0.8),(x-1.0,y+4.5)],ink);
            }else{c.fill(x-8.0,y-3.5,12.0,7.0,1.0,ink);}
        },
        "喝水时间到了"=>HealthReminder::Water.icon(c,x,y,1.0),
        crate::app::SIT_TITLE=>HealthReminder::Sit.icon(c,x,y,1.0),
        "待办到时间了"=>crate::paint::checklist(c,x,y,23.0,Color32::from_rgb(190,180,255),Color32::from_rgb(43,35,66)),
        "会议提醒"=>{
            let label=a.meeting.as_ref().map(|(_,source)|source.as_str()).unwrap_or("");
            let source=if label=="本机日程"{crate::calendar_ui::Source::Local}else if label.starts_with("邮件"){crate::calendar_ui::Source::Mail("")}
                else{crate::calendar_ui::Source::Calendar(crate::calendar::Provider::ALL.into_iter().find(|provider|provider.chinese_label()==label))};
            crate::calendar_ui::source_icon(c,source,x-14.0,y-14.0,28.0);
        },
        "专注计时"=>crate::paint::stopwatch(&c.scaled(x,y,0.65),x,y,8.0,0.0,theme::RED_TOP),
        _=>crate::paint::bell(&c.scaled(x,y,1.7),x,y,theme::GRAY,0.0),
    }
}

impl App {
    pub fn notification_title(title:&str)->&str {
        match title {
            "系统音量"=>crate::tr!("系统音量", "Volume"),
            "大写锁定"=>crate::tr!("大写锁定", "Caps Lock"),
            "键盘输入语言"=>crate::tr!("键盘输入语言", "Input Language"),
            "网络连接"=>crate::tr!("网络连接", "Network"),
            "电源已连接"=>crate::tr!("电源已连接", "Power Connected"),
            "已切换电池供电"=>crate::tr!("已切换电池供电", "On Battery"),
            "蓝牙设备"=>crate::tr!("蓝牙设备", "Bluetooth Device"),
            "电量偏低"=>crate::tr!("电量偏低", "Low Battery"),
            "岛仔已暂停音乐功能"=>crate::tr!("岛仔已暂停音乐功能", "Daozai Paused Music Controls"),
            "专注计时"=>crate::tr!("专注计时", "Focus Timer"),
            "喝水时间到了"=>crate::tr!("喝水时间到了", "Time to Hydrate"),
            crate::app::SIT_TITLE=>crate::tr!("该起来活动了", "Time to Stand Up"),
            "今日饮水目标达成"=>crate::tr!("今日饮水目标达成", "Hydration Goal Reached"),
            "待办到时间了"=>crate::tr!("待办到时间了", "Task Due"),
            "新邮件"=>crate::tr!("新邮件", "New Email"),
            "会议提醒"=>crate::tr!("会议提醒", "Meeting Reminder"),
            "材质加载失败"=>crate::tr!("材质加载失败", "Couldn't Load Material"),
            _=>title,
        }
    }

    pub fn notification_body<'a>(title:&str,body:&'a str)->Cow<'a,str> {
        if !crate::locale::is_english() {return Cow::Borrowed(body);}
        let text=match (title,body) {
            ("大写锁定","已开启")=>"On",
            ("大写锁定","已关闭")=>"Off",
            ("键盘输入语言","中文")=>"Chinese",
            ("键盘输入语言","英语")=>"English",
            ("键盘输入语言","日语")=>"Japanese",
            ("键盘输入语言","韩语")=>"Korean",
            ("键盘输入语言","已切换")=>"Switched",
            ("系统音量","已静音" | "静音")=>"Muted",
            ("系统音量",_) if body.starts_with("音量 ")=>&body["音量 ".len()..],
            ("网络连接",_)=>{
                if let Some((kind,status))=body.split_once(" · ") {
                    return Cow::Owned(format!("{} · {}",network_hud_text(kind),network_hud_text(status)));
                }
                network_hud_text(body)
            }
            ("蓝牙设备",_)=>{
                if body=="已断开连接" {return Cow::Borrowed("Disconnected");}
                let (name,status,battery)=bluetooth_notice_content(body);
                let display_status=bluetooth_hud_status(status);
                if let Some(level)=battery {
                    return Cow::Owned(if status=="已连接" {
                        format!("{name} · Battery {level}%")
                    } else {
                        format!("{name} · {display_status} · {level}%")
                    });
                }
                if status=="已断开" {return Cow::Owned(format!("{name} · {display_status}"));}
                body
            }
            ("会议提醒",_)=>{
                if let Some((summary,source))=body.rsplit_once(" · ") {
                    let source=match source {
                        "本机日程"=>"Local Calendar",
                        "邮件邀请"=>"Email Invitation",
                        "日历"=>"Calendar",
                        source=>crate::calendar::Provider::ALL.into_iter()
                            .find(|provider|provider.chinese_label()==source)
                            .map(|provider|provider.label()).unwrap_or(source),
                    };
                    return Cow::Owned(format!("{summary} · {source}"));
                }
                body
            }
            _=>body,
        };
        Cow::Borrowed(text)
    }

    pub(crate) fn health_badges(&self)->Vec<HealthReminder> {
        if !self.settings.notifications || self.fullscreen_hidden || !self.module_on(crate::app::WATER_PAGE){return Vec::new();}
        HealthReminder::ALL.into_iter().filter(|kind|self.health_pending[*kind as usize]
            && (match kind {HealthReminder::Water=>self.water.remind,HealthReminder::Sit=>self.settings.sit_remind})
            && (self.open || !self.notice.as_ref().is_some_and(|a|a.health()==Some(*kind)))).collect()
    }
    pub(crate) fn confirm_health_reminder(&mut self,kind:HealthReminder) {
        self.health_pending[kind as usize]=false;
        crate::model::save_health_pending(self.health_pending);
        match kind {HealthReminder::Water=>self.last_reminder=self.t,HealthReminder::Sit=>self.sit_start=self.t}
        self.alerts.retain(|a|a.health()!=Some(kind));
        if self.notice.as_ref().is_some_and(|a|a.health()==Some(kind)){self.notice=None;}
        if self.hud_notice.as_ref().is_some_and(|a|a.health()==Some(kind)){self.hud_notice=None;}
    }
    #[cfg(windows)]
    pub(crate) fn mcp_settings(&mut self, ui: &mut egui::Ui) {
        #[derive(Clone, Copy, PartialEq)]
        enum Client {
            WorkBuddy,
            Qoder,
            Codex,
            Generic,
        }

        settings_label(ui, crate::tr!("MCP 接入", "MCP setup"));
        settings_card(ui, |ui| {
            let id = ui.make_persistent_id("mcp-client");
            let mut client = ui.data(|data| data.get_temp::<Client>(id)).unwrap_or(Client::Codex);
            settings_control_row_right(ui, crate::tr!("客户端", "Client"), |ui| {
                let clients = [
                    (Client::WorkBuddy, "WorkBuddy"),
                    (Client::Qoder, "Qoder"),
                    (Client::Codex, "Codex"),
                    (Client::Generic, crate::tr!("通用 JSON", "Generic JSON")),
                ];
                if settings_segmented(ui, &mut client, &clients, 73.0) {
                    ui.data_mut(|data| data.insert_temp(id, client));
                }
            });
            ui.add_space(4.0);
            let config = crate::mcp::client_config(client == Client::Codex);
            let mut preview = config.trim_end();
            let rows = preview.lines().count();
            ui.add(egui::TextEdit::multiline(&mut preview)
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY)
                .desired_rows(rows));
            ui.separator();
            ui.label(egui::RichText::new(crate::tr!("接入后可以这样问 AI", "Try asking the AI")).strong());
            ui.label(crate::tr!(
                "写入待办 · “把会议纪要里的行动项加到岛仔待办”",
                "Add tasks · “Add the action items from these meeting notes to Daozai”"
            ));
            ui.label(crate::tr!(
                "到点提醒 · “明天下午 3 点提醒我交周报”",
                "Scheduled reminders · “Remind me to send the weekly report tomorrow at 3 PM”"
            ));
            ui.label(crate::tr!(
                "查询日程 · “查一下岛仔里今天有哪些日程”",
                "Calendar · “What’s on my Daozai calendar today?”"
            ));
            ui.label(crate::tr!(
                "专注计时 · “开始 25 分钟专注”或“暂停计时”",
                "Focus timer · “Start a 25-minute focus session” or “Pause the timer”"
            ));
            let enabled = self.settings.mcp.enabled();
            ui.horizontal_wrapped(|ui| {
                let copy = if enabled {
                    crate::tr!("复制配置", "Copy configuration")
                } else {
                    crate::tr!("启用并复制配置", "Enable and copy configuration")
                };
                if ui.button(copy).clicked() {
                    if !enabled {
                        self.settings.mcp = crate::mcp::Permissions::ALL;
                    }
                    ui.ctx().copy_text(config);
                    self.say(crate::tr!("已复制 MCP 配置", "MCP configuration copied"));
                }
                if enabled && ui.button(crate::tr!("停用服务", "Disable service")).clicked() {
                    self.settings.mcp = Default::default();
                }
            });
            settings_hint(ui, match client {
                Client::WorkBuddy => crate::tr!(
                    "在 WorkBuddy 的「插件 → MCP 服务器 → 配置 MCP」中添加 daozai，使用时保持岛仔运行。",
                    "Add daozai under WorkBuddy’s Plugins → MCP Servers → Configure MCP. Keep Daozai running."
                ),
                Client::Qoder => crate::tr!(
                    "在 Qoder IDE 的「设置 → MCP → 我的服务」中添加 daozai，使用时保持岛仔运行。",
                    "Add daozai under Qoder IDE’s Settings → MCP → My Servers. Keep Daozai running."
                ),
                Client::Codex => crate::tr!(
                    "把配置加到 Codex 的 config.toml，使用时保持岛仔运行。",
                    "Add this to Codex’s config.toml. Keep Daozai running while you use it."
                ),
                Client::Generic => crate::tr!(
                    "把配置加到本机客户端的 MCP 设置，使用时保持岛仔运行。",
                    "Add this to your local client’s MCP settings. Keep Daozai running while you use it."
                ),
            });
            if self.settings.mcp.enabled() {
                ui.separator();
                egui::CollapsingHeader::new(crate::tr!("工具权限", "Tool permissions")).show(ui, |ui| {
                    ui.checkbox(&mut self.settings.mcp.todo_write, crate::tr!("添加待办和提醒", "Add tasks and reminders"));
                    ui.checkbox(&mut self.settings.mcp.calendar_read, crate::tr!("查询日程", "Read calendar events"));
                    ui.checkbox(&mut self.settings.mcp.focus_control, crate::tr!("控制专注计时", "Control the focus timer"));
                });
            }
        });
    }

    pub(crate) fn phase_secs(&self, phase: Phase) -> f32 {
        (match phase {
            Phase::Focus => self.settings.focus_minutes,
            Phase::Rest => self.settings.rest_minutes,
        }) as f32
            * 60.0
    }
    /// 已连续久坐的分钟数。
    pub(crate) fn sat_minutes(&self) -> u32 {
        ((self.t - self.sit_start).max(0.0) / 60.0) as u32
    }
    /// 下一次久坐提醒的时刻：从上次确认或起身起算满 sit_minutes。
    pub(crate) fn sit_due(&self) -> f64 {
        self.sit_start + self.settings.sit_minutes as f64 * 60.0
    }
    /// 「起身了」：久坐计时归零。
    pub(crate) fn stood_up(&mut self) {
        self.confirm_health_reminder(HealthReminder::Sit);
        self.pet.react(PetState::Happy);
        self.say(crate::tr!("久坐计时已重新开始", "Sitting timer reset"));
    }
    /// 现在是否在午休免打扰时段内（支持跨午夜；起止相同视为未设置）。
    pub(crate) fn lunch_now(&self, env: &Env) -> bool {
        let (a, b) = (self.settings.lunch_start, self.settings.lunch_end);
        let m = env.hour() as u32 * 60 + env.minute();
        self.settings.lunch_rest && a != b && if a < b { m >= a && m < b } else { m >= a || m < b }
    }
    /// 喝水和久坐提醒此刻能否弹出：在提醒时段内，且不在午休。
    pub(crate) fn remind_window(&self, env: &Env) -> bool {
        self.water_hours(env.hour() as u32) && !self.lunch_now(env)
    }
    pub(crate) fn water_hours(&self, hour: u32) -> bool {
        let (a, b) = (self.settings.water_start, self.settings.water_end);
        if a == b {
            true
        } else if a < b {
            hour >= a && hour < b
        } else {
            hour >= a || hour < b
        }
    }
    pub(crate) fn pet_state(&self) -> PetState {
        if let Some((state, _)) = self.pet.reaction {
            state
        } else if self.pet.waking_until > self.t {
            PetState::Waking
        } else if self.pomo.running && self.pomo.phase == Phase::Focus {
            PetState::Focused
        } else if self.pet.worried {
            PetState::Worried
        } else if self.media.playing && self.media.is_music() {
            if self.notice.is_some() || self.hud_notice.is_some() {PetState::Awake}else{PetState::Music}
        } else if self.pet.hovered {
            PetState::Curious
        } else if self.idle_for() >= 180.0 {
            PetState::Sleeping
        } else if self.idle_for() >= self.opts.pet_idle {
            PetState::Dozing
        } else {
            PetState::Awake
        }
    }
    pub fn alert(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        page: usize,
        system: bool,
    ) {
        let title = title.into();
        if title == "键盘输入语言" && !self.settings.input_language_hud {
            return;
        }
        let transient = matches!(
            title.as_str(),
            "系统音量" | "大写锁定" | "键盘输入语言" | "网络连接" | "电源已连接" | "已切换电池供电" | "蓝牙设备"
        );
        let a = Alert {
            source: AlertSource::Internal,
            title,
            body: body.into(),
            page,
            at: self.t,
            duration: if transient { 2.5 } else { 8.0 },
            bluetooth: None,
            meeting: None,
            unread: None,
        };
        self.enqueue_alert(a, system);
    }
    pub(crate) fn meeting_alert(&mut self, meeting: crate::mail::Meeting, source: String, page: usize) {
        self.enqueue_alert(Alert {
            source: AlertSource::Internal,
            title: "会议提醒".into(), body: format!("{} · {} · {}", meeting.title, meeting.at, source),
            page, at: self.t, duration: 12.0, bluetooth: None, meeting: Some((meeting, source)), unread: None,
        }, true);
    }
    pub(crate) fn new_mail_alert(&mut self, body: String) {
        self.alert("新邮件",body,crate::app::MAIL_PAGE,false);
        if !self.office_protecting() {self.mail.bell_at=Some(self.t);}
    }
    pub(crate) fn mail_code_alert(&mut self, account: String, uid: u32, body: String) {
        self.enqueue_alert(Alert {
            source: AlertSource::MailCode(account,uid), title: "新邮件".into(), body,
            page: crate::app::MAIL_PAGE, at: self.t, duration: 8.0, bluetooth: None, meeting: None, unread: None,
        }, false);
    }
    pub(crate) fn bluetooth_alert(&mut self, device: &crate::bt::Device, connected: bool) {
        if !self.settings.bluetooth_notifications { return; }
        if connected && device.kind.is_audio() {
            self.alerts.retain(|a|a.title!="系统音量");
            if self.notice.as_ref().is_some_and(|a|a.title=="系统音量") {self.notice=None;}
        }
        let a = Alert {
            source: AlertSource::Internal,
            title: "蓝牙设备".into(),
            body: if connected { device.summary() } else { format!("{} · 已断开", device.name) },
            page: 5, at: self.t, duration: 2.5,
            bluetooth: Some((device.kind, connected)),
            meeting: None,
            unread: None,
        };
        self.enqueue_alert(a, false);
    }
    pub(crate) fn enqueue_alert(&mut self, a: Alert, system: bool) {
        if self.office_hold_alert(&a) {return;}
        if a.source==AlertSource::Internal &&
            (reminder_module(&a.title).is_some_and(|page|!self.module_on(page))
                || mail_invitation(&a.title,&a.body)&&!self.module_on(crate::app::MAIL_PAGE)) {return;}
        if let Some(kind)=a.health() {
            if !self.settings.notifications || self.health_pending[kind as usize]{return;}
            self.health_pending[kind as usize]=true;
            crate::model::save_health_pending(self.health_pending);
        }
        // 通知仅保存在本次运行的内存中。
        if matches!(a.source, AlertSource::Internal | AlertSource::MailCode(..)) {
            self.history.push_front(Alert { source: AlertSource::Internal, ..a.clone() });
        }
        self.history.truncate(50);
        if self.fullscreen_hidden && a.health().is_some(){return;}
        if self.settings.notifications {
            const MAX_PENDING_ALERTS: usize = 8;
            #[cfg(windows)]
            if let AlertSource::Plugin { source, .. } = &a.source {
                let pending = self.alerts.iter_mut().find(|alert| {
                    matches!(&alert.source, AlertSource::Plugin { source: current, .. } if current == source)
                });
                if let Some(pending) = pending {
                    *pending = a;
                } else if self.alerts.len() < MAX_PENDING_ALERTS {
                    self.alerts.push_back(a);
                }
                return;
            }
            if system && a.source==AlertSource::Internal && self.settings.system_notify {
                let sound = if !self.settings.sound { NotificationSound::Silent }
                    else if a.health().is_some() { NotificationSound::Health }
                    else { NotificationSound::System };
                self.pending.push(Cmd::Notify(a.title.clone(), a.body.clone(), sound));
            }
            let same_event=|old:&Alert| match (&a.meeting,&old.meeting) {
                (Some((next,_)),Some((previous,_)))=>crate::calendar::dedupe_key(next)==crate::calendar::dedupe_key(previous),
                _=>old.source==a.source && old.title==a.title && old.unread==a.unread && (a.is_hud() || old.body==a.body),
            };
            // 后到的来源没有入会链接时，沿用同一场会议已识别的链接。
            let known_join=self.alerts.iter().chain(&self.notice).filter(|old|same_event(old))
                .find_map(|old|old.meeting.as_ref()?.0.join.clone());
            if a.source!=AlertSource::Internal || a.title != "蓝牙设备" { self.alerts.retain(|old| !same_event(old)); }
            let same_notice=(a.source!=AlertSource::Internal || a.title != "蓝牙设备") && self.notice.as_ref().is_some_and(same_event);
            let mut a=a;
            if let (Some((meeting,_)),Some(link))=(&mut a.meeting,known_join) {meeting.join.get_or_insert(link);}
            if same_notice {
                self.notice = Some(a);
                return;
            }
            let index = self.alerts.len();
            #[cfg(windows)]
            let index = {
                if self.notice.as_ref().is_some_and(|alert| matches!(alert.source, AlertSource::Plugin { .. })) {
                    self.notice = None;
                }
                self.alerts.iter().position(|alert| matches!(alert.source, AlertSource::Plugin { .. })).unwrap_or(index)
            };
            self.alerts.insert(index, a);
            while self.alerts.len() > MAX_PENDING_ALERTS {
                #[cfg(windows)]
                if let Some(index) = self.alerts.iter().position(|alert| matches!(alert.source, AlertSource::Plugin { .. })) {
                    self.alerts.remove(index);
                    continue;
                }
                self.alerts.pop_front();
            }
        }
    }
    /// 清除模块尚在显示、排队或等待交给系统的提醒。跳转页码可能与其他提醒共用。
    pub(crate) fn clear_module_reminders(&mut self,page:usize) {
        let belongs=|title:&str,body:&str|reminder_module(title)==Some(page)
            || page==crate::app::MAIL_PAGE&&mail_invitation(title,body);
        let matches=|a:&Alert|matches!(a.source,AlertSource::Internal|AlertSource::MailCode(..))&&belongs(&a.title,&a.body);
        self.alerts.retain(|a|!matches(a));
        if self.notice.as_ref().is_some_and(matches){self.notice=None;}
        if self.hud_notice.as_ref().is_some_and(matches){self.hud_notice=None;}
        self.pending.retain(|cmd|!matches!(cmd,Cmd::Notify(title,body,_) if belongs(title,body)));
    }
    /// 该来源的所有账号都已查看。
    pub fn viewed_messenger(&mut self,source:crate::app::Messenger){
        self.pending_messengers.retain(|u|u.source!=source);
        self.clear_messenger_notices(source);
    }
    /// 只清已查看的账号；无法确认账号的 QQ 提醒由用户明确关闭。
    pub fn viewed_client(&mut self,source:crate::app::Messenger,pid:u32){
        self.pending_messengers.retain(|u|!u.viewed_by(source,pid));
        if pid!=0{self.clear_account_notices(source,pid);}
        if !source.adapter().keep_unidentified{self.clear_account_notices(source,0);}
        if !self.pending_messengers.iter().any(|u|u.source==source){self.clear_messenger_notices(source);}
    }
    pub fn confirm_messenger_open(&mut self,unread:crate::app::Unread,foreground:Option<(crate::app::Messenger,u32)>)->bool{
        if unread.pid==0 || foreground!=Some((unread.source,unread.pid)){return false;}
        self.viewed_client(unread.source,unread.pid);
        true
    }
    pub fn discard_unread(&mut self,unread:crate::app::Unread){
        if !self.pending_messengers.contains(&unread){return;}
        self.pending_messengers.retain(|current|*current!=unread);
        self.clear_account_notices(unread.source,unread.pid);
        if !self.pending_messengers.iter().any(|current|current.source==unread.source){self.clear_messenger_notices(unread.source);}
    }
    fn clear_account_notices(&mut self,source:crate::app::Messenger,pid:u32){
        let matches=|notice:&Alert|notice.unread.is_some_and(|u|u.source==source && u.pid==pid);
        self.alerts.retain(|notice|!matches(notice));
        if self.notice.as_ref().is_some_and(matches){self.notice=None;self.notification_bell_until=0.0;}
    }
    fn clear_messenger_notices(&mut self,source:crate::app::Messenger){
        self.alerts.retain(|a|a.messenger()!=Some(source));
        if self.notice.as_ref().is_some_and(|a|a.messenger()==Some(source)){self.notice=None;self.notification_bell_until=0.0;}
    }
    pub fn mark_messenger(&mut self,source:crate::app::Messenger,pid:u32,window:isize){
        if let Some(index)=self.pending_messengers.iter().position(|u|u.source==source && u.pid==pid){
            if window!=0 && self.pending_messengers[index].window!=window {
                self.pending_messengers[index].window=window;
                if source.adapter().capture==crate::messenger::Capture::Taskbar{
                    let unread=self.pending_messengers[index];
                    for alert in self.alerts.iter_mut().chain(self.notice.iter_mut()){
                        if alert.unread.is_some_and(|old|old.source==source && old.pid==pid){alert.unread=Some(unread);}
                    }
                }else{self.clear_account_notices(source,pid);}
            }
            return;
        }
        self.pending_messengers.push(crate::app::Unread{source,pid,window});
    }
    /// 横幅「查看」：跳到该来源最近一条未读的窗口。
    pub(crate) fn latest_unread(&self,source:crate::app::Messenger)->crate::app::Unread{
        self.pending_messengers.iter().rev().find(|u|u.source==source).copied().unwrap_or(crate::app::Unread::of(source))
    }
    pub fn receive_wechat_reminder(&mut self){self.receive_wechat_reminder_from(0,0);}
    /// 微信窗口闪动：`pid` 是该账号的进程，`window` 是闪动的窗口。
    pub fn receive_wechat_reminder_from(&mut self,pid:u32,window:isize){
        self.receive_messenger_reminder(crate::app::Unread{source:crate::app::Messenger::Wechat,pid,window});
    }
    pub fn receive_messenger_reminder(&mut self,unread:crate::app::Unread){
        let client=unread.source;
        if client.adapter().capture!=crate::messenger::Capture::Taskbar || !client.enabled(&self.settings){return;}
        let pending=self.pending_messengers.iter().any(|old|old.source==client && old.pid==unread.pid);
        self.mark_messenger(client,unread.pid,unread.window);
        if pending{return;}
        self.notification_bell_at=self.t;self.notification_bell_until=self.t+4.5;
        self.enqueue_alert(Alert{source:AlertSource::Messenger(client),title:client.name().into(),body:format!("有新消息 · 请到{}查看",client.name()),page:usize::MAX,at:self.t,duration:4.5,bluetooth:None,meeting:None,unread:Some(unread)},false);
    }
    pub fn set_messenger_status(&mut self,client:crate::app::Messenger,status:String){self.messenger_statuses.insert(client,status);}
    pub fn messenger_status(&self,client:crate::app::Messenger)->&str{self.messenger_statuses.get(&client).map(String::as_str).unwrap_or("")}
    pub fn receive_notification(&mut self, app:String, id:String, body:String){
        self.receive_notification_from(app,id,body,None);
    }
    pub fn receive_notification_from(&mut self,app:String,id:String,body:String,unread:Option<crate::app::Unread>){
        if !self.settings.read_notifications || id.is_empty() || !crate::messenger::NotificationFilter::for_settings(&self.settings).allows(&id){return;}
        if crate::messenger::suppresses_toast(&app,&id,crate::messenger::toast_suppression(&self.settings)){return;}
        let client=crate::app::Messenger::from_notification_id(&id).filter(|client|client.adapter().capture==crate::messenger::Capture::SystemToast);
        let id=client.map(|client|client.adapter().notification_id.to_string()).unwrap_or(id);
        // 岛仔自己发出的系统提醒会被通知中心回传；已在历史里的同一内容不再入队，避免重复显示。
        if crate::messenger::Messenger::from_notification_id(&id).is_none() &&
            self.history.iter().any(|a|format!("{} · {}",a.title,a.body)==body
                || crate::locale::is_english() && format!("{} · {}",a.display_title(),a.display_body())==body){return;}
        if !self.notification_apps.observe(&id,client.map_or(app.as_str(),|client|client.name())) || !self.settings.notifications{return;}
        let unread=client.map(|client|unread.filter(|u|u.source==client && u.pid!=0).unwrap_or(crate::app::Unread::of(client)));
        if let Some(unread)=unread{self.mark_messenger(unread.source,unread.pid,unread.window);}
        let duration=f64::from(self.settings.notification_duration_ds)/10.0;
        self.notification_bell_at=self.t;
        self.notification_bell_until=self.t+duration;
        let title=app.chars().filter(|c|!c.is_control()).take(80).collect();
        let body=if self.settings.notification_preview {
            let mut text=body.chars().filter(|c|!c.is_control()).take(300).collect::<String>();
            if let Some(code)=crate::otp::extract("",&text,&[]) {text=crate::mail_privacy::mask(&text,&code.text);}
            text
        }else{crate::tr!("收到新通知 · 内容已隐藏", "New notification · Preview hidden").into()};
        self.enqueue_alert(Alert{source:AlertSource::External(id),title,body,page:usize::MAX,at:self.t,duration,bluetooth:None,meeting:None,unread},false);
    }
    pub fn reveal_messenger_notice(&mut self,unread:crate::app::Unread){
        if !unread.source.adapter().dismiss_unread || !self.pending_messengers.contains(&unread){return;}
        let body=if unread.pid==0{crate::tr!("消息账号暂无法确认", "Couldn't identify the account")}else{crate::tr!("暂时无法打开对应窗口", "Couldn't open the window")};
        let source=if unread.source.adapter().capture==crate::messenger::Capture::Taskbar{AlertSource::Messenger(unread.source)}else{AlertSource::External(unread.source.adapter().notification_id.into())};
        self.notice=Some(Alert{source,title:unread.source.name().into(),body:body.into(),page:usize::MAX,at:self.t,duration:4.5,bluetooth:None,meeting:None,unread:Some(unread)});
        // 打不开窗口时的说明，不是新消息。
        self.message_light.skip(self.t);
        self.notification_bell_at=self.t;self.notification_bell_until=self.t+4.5;
    }
    /// 仅在队列中的下一条提醒第一次展示时返回 true。
    pub(crate) fn tick_alerts(&mut self) -> bool {
        self.pending_messengers.retain(|u|u.source.enabled(&self.settings) && (u.source.adapter().capture!=crate::messenger::Capture::SystemToast
            || self.notification_apps.items.iter().any(|(key,_,on)|key==u.source.adapter().notification_id && *on)));
        let allowed=|a:&Alert|match &a.source {
            AlertSource::Internal=>!self.fullscreen_hidden || a.health().is_none(),
            AlertSource::MailCode(..)=>!self.fullscreen_hidden,
            AlertSource::Messenger(client)=>client.enabled(&self.settings),
            AlertSource::External(id)=>self.settings.read_notifications && crate::messenger::NotificationFilter::for_settings(&self.settings).allows(id) && self.settings.notifications && !crate::messenger::suppresses_toast(&a.title,id,crate::messenger::toast_suppression(&self.settings)) && self.notification_apps.items.iter().any(|(key,_,on)|key==id && *on),
            #[cfg(windows)]
            AlertSource::Plugin { .. } => self.settings.notifications,
        };
        self.alerts.retain(&allowed);
        if self.notice.as_ref().is_some_and(|a|!allowed(a)){self.notice=None;}
        if self.hud_notice.as_ref().is_some_and(|a|!allowed(a)){self.hud_notice=None;}
        if self.fullscreen_hidden {
            self.pending.retain(|cmd|!matches!(cmd,Cmd::Notify(title,..)if HealthReminder::ALL.into_iter().any(|kind|title==kind.title())));
        }
        if !self.settings.notification_preview {
            for a in self.alerts.iter_mut().chain(self.notice.iter_mut()).chain(self.hud_notice.iter_mut()) {
                if matches!(&a.source,AlertSource::External(_)){a.body=crate::tr!("收到新通知 · 内容已隐藏", "New notification · Preview hidden").into();}
            }
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|a| self.t - a.at > a.duration)
        {
            self.notice = None;
        }
        if self.notice.is_none() {
            if let Some(mut a) = self.alerts.pop_front() {
                a.at = self.t;
                self.notice = Some(a);
                return true;
            }
        }
        false
    }
    fn notice_button_clicked(&mut self,c:&Card,x:f32,y:f32,w:f32,text:&str,id:&str)->bool {
        let clicked=notice_button(c,x,y,w,text,id);
        if clicked {self.touch_consume_notice_click();}
        clicked
    }
    pub(crate) fn draw_notice(&mut self, c:&Card,panel:Rect,a:&Alert,_cmds:&mut Vec<Cmd>,_env:&crate::app::Env){
        let nc=c.clipped(0.0,0.0,panel.width(),panel.height());
        #[cfg(windows)]
        if let AlertSource::Plugin { source, id } = &a.source {
            self.draw_plugin_notice_banner(&nc, a, source, id, _cmds, _env);
            return;
        }
        if let AlertSource::MailCode(account,uid)=&a.source {
            if let Some(item)=self.mail.alert_code_item(account,*uid,self.t,self.settings.mail_code_hide_seconds) {
                let code=item.code.as_deref().unwrap_or_default().to_owned();
                let width=nc.text_w(&code,27.0,W::Bold);
                let size=27.0*(126.0/width).min(1.0);
                crate::paint::bell(&nc,22.0,30.0,theme::GRAY,0.0);
                nc.centered_text(135.0,16.0,&nc.fit(&item.from,11.0,W::Regular,126.0),11.0,W::Regular,theme::GRAY,H::Center);
                nc.centered_text(135.0,39.0,&code,size,W::Bold,theme::GREEN,H::Center);
                let copy_id=format!("mail-code-copy:{account}:{uid}");
                if self.notice_button_clicked(&nc,204.0,20.0,52.0,crate::tr!("复制", "Copy"),&copy_id) {
                    self.notice=None;
                    _cmds.push(Cmd::CopyCode(code));
                }
            }
            return;
        }
        if let Some(source)=a.messenger(){
            messenger_icon(&nc,22.0,22.0,source);
            nc.circle(31.0,14.0,2.6,Color32::from_rgb(255,72,72));
            nc.centered_text(44.0,14.0,a.display_title(),11.0,W::Semibold,theme::WHITE,H::Left);
            nc.centered_text(44.0,30.0,&nc.fit(&a.display_body(),10.5,W::Regular,154.0),10.5,W::Regular,theme::GRAY,H::Left);
            if self.notice_button_clicked(&nc,206.0,12.0,52.0,crate::tr!("查看", "View"),"messenger-view"){_cmds.push(Cmd::ViewMessenger(a.unread.unwrap_or_else(||self.latest_unread(source))));}
            if self.notice_button_clicked(&nc,265.0,12.0,52.0,crate::tr!("关闭", "Dismiss"),"messenger-dismiss"){
                if source.adapter().dismiss_unread{if let Some(unread)=a.unread{self.discard_unread(unread);}}
                self.notice=None;self.notification_bell_until=0.0;
            }
            return;
        }
        if a.source!=AlertSource::Internal {
            crate::paint::bell(&nc,310.0,22.0,theme::GRAY,crate::paint::bell_swing(self.t-a.at));
            nc.circle(314.0,17.5,2.0,Color32::from_rgb(255,72,72));
            nc.centered_text(16.0,14.0,&nc.fit(&a.title,11.0,W::Semibold,198.0),11.0,W::Semibold,theme::WHITE,H::Left);
            nc.centered_text(16.0,30.0,&nc.fit(&a.body,10.5,W::Regular,198.0),10.5,W::Regular,theme::GRAY,H::Left);
            if self.notice_button_clicked(&nc,226.0,12.0,60.0,crate::tr!("关闭", "Dismiss"),"external-dismiss"){
                self.notice=None;
                self.notification_bell_until=0.0;
            }
            return;
        }
        if let Some((meeting,_))=&a.meeting {
            let secondary=Color32::from_gray(174);
            notice_icon(&nc.scaled(34.0,46.0,36.0/28.0),34.0,46.0,a);
            let now=chrono::Local::now();
            let start=chrono::DateTime::from_timestamp(meeting.start,0).unwrap().with_timezone(&chrono::Local);
            let left=meeting.start-now.timestamp();
            let countdown=if left>0 {crate::tr!("{} 分钟后", "In {} min";(left+59)/60)}else{crate::tr!("正在开始", "Starting").into()};
            let countdown_width=nc.text_w(&countdown,10.5,W::Semibold)+16.0;
            let countdown_x=344.0-countdown_width;
            nc.centered_text(64.0,33.0,&start.format("%H:%M").to_string(),30.0,W::Semibold,theme::WHITE,H::Left);
            nc.fill(countdown_x,23.0,countdown_width,20.0,10.0,Color32::from_gray(28));
            nc.centered_text(countdown_x+countdown_width/2.0,33.0,&countdown,10.5,W::Semibold,theme::WHITE,H::Center);
            let overflow=(nc.text_w(&meeting.title,size::TITLE,W::Semibold)-280.0).max(0.0);
            let offset=(((self.t-a.at-1.2).max(0.0) as f32)*24.0).min(overflow);
            nc.clipped(64.0,52.0,280.0,24.0).centered_text(64.0-offset,64.0,&meeting.title,size::TITLE,W::Semibold,theme::WHITE,H::Left);
            nc.seg((16.0,84.0),(344.0,84.0),0.6,Color32::from_gray(36));
            let date=format!("{}{}",if start.date_naive()==now.date_naive(){crate::tr!("今天 · ", "Today · ")}else{""},start.format(crate::tr!("%-m月%-d日", "%b %-d")));
            nc.centered_text(16.0,110.0,&date,11.0,W::Regular,secondary,H::Left);
            // 有入会链接时，「加入」占主按钮，关闭和查看让到左侧。
            let join=meeting.join.as_deref().and_then(|link|Some((link,crate::meeting_link::service(link)?)));
            let join_label=join.map(|(_,service)|service.join_label());
            let join_w=join_label.as_ref().map_or(0.0,|label|nc.text_w(label,10.5,W::Semibold)+24.0);
            let (small_w,view_x)=if join.is_some(){(48.0,344.0-join_w-56.0)}else{(72.0,272.0)};
            let dismiss_x=if join.is_some(){view_x-56.0}else{188.0};
            if let (Some((link,_)),Some(label))=(join,&join_label) {
                let (button,bc)=crate::paint::capsule(&nc,344.0-join_w,98.0,join_w,24.0,"meeting-join",crate::calendar_ui::JOIN_BLUE,crate::calendar_ui::JOIN_BLUE_HOVER);
                bc.centered_text(344.0-join_w/2.0,110.0,label,10.5,W::Semibold,theme::WHITE,H::Center);
                if button.clicked() {
                    self.touch_consume_notice_click();
                    self.notice=None;
                    self.pending.push(Cmd::OpenUrl(link.to_owned()));
                    return;
                }
            }
            let (dismiss,dc)=crate::paint::capsule(&nc,dismiss_x,98.0,small_w,24.0,"meeting-dismiss",Color32::from_gray(32),Color32::from_gray(48));
            dc.centered_text(dismiss_x+small_w/2.0,110.0,crate::tr!("关闭", "Dismiss"),10.5,W::Semibold,theme::WHITE,H::Center);
            if dismiss.on_hover_text(crate::tr!("关闭本次提醒，日程仍保留", "Dismiss this alert and keep the event")).clicked(){
                self.touch_consume_notice_click();
                self.notice=None;
                return;
            }
            let (button,bc)=crate::paint::capsule(&nc,view_x,98.0,small_w,24.0,"meeting-action",Color32::from_gray(42),Color32::from_gray(56));
            bc.centered_text(view_x+small_w/2.0,110.0,crate::tr!("查看", "View"),10.5,W::Semibold,theme::WHITE,H::Center);
            if button.clicked() {
                self.touch_consume_notice_click();
                self.notice=None;
                self.open_calendar(Some(meeting.clone()));
            }
            return;
        }
        if a.is_hud(){
            if a.title=="蓝牙设备" {
                let (name,status,battery)=bluetooth_notice_content(&a.body);
                let badge=if status=="已连接"{Color32::from_rgb(10,132,255)}else if let Some(level)=battery.filter(|_|status!="已断开"){crate::bluetooth_ui::level_color(level)}else{Color32::from_gray(95)};
                nc.circle(26.0,24.0,14.0,badge);
                let kind=a.bluetooth.map(|(kind,_)|kind).unwrap_or(crate::bt::DeviceKind::Other);
                device_icon(&nc,kind,17.0,15.0,18.0);
                let right=HUD_W-14.0;
                let name_end=if let Some(level)=battery {
                    let approximate=a.body.rsplit(" · ").next().is_some_and(|part|part.contains('≈')||part.contains("约 "));
                    let pct=format!("{}{level}%",if approximate{"≈"}else{""});
                    let pct_width=nc.text_w(&pct,10.5,W::Semibold);
                    let x=right-pct_width-22.0;
                    nc.stroke(x,20.0,15.0,8.0,2.0,1.0,Color32::from_gray(175));
                    nc.fill(x+15.5,22.5,2.0,3.0,0.8,Color32::from_gray(175));
                    let fill=11.0*level as f32/100.0;
                    if fill>0.0 {nc.fill(x+2.0,22.0,fill,4.0,1.0,crate::bluetooth_ui::level_color(level));}
                    nc.centered_text(right,24.0,&pct,10.5,W::Semibold,theme::WHITE,H::Right);
                    x-8.0
                } else {right};
                let name=if a.body=="已断开连接"{a.display_title()}else{name};
                nc.centered_text(49.0,16.0,&nc.fit(name,11.0,W::Semibold,(name_end-49.0).max(20.0)),11.0,W::Semibold,theme::WHITE,H::Left);
                nc.centered_text(49.0,32.0,&nc.fit(bluetooth_hud_status(status),10.5,W::Regular,right-49.0),10.5,W::Regular,theme::GRAY,H::Left);
                return;
            }
            match a.title.as_str(){
                "系统音量"=>{
                    nc.poly(&[(17.0,16.0),(21.0,16.0),(26.0,12.0),(26.0,26.0),(21.0,22.0),(17.0,22.0)],theme::WHITE);
                    if self.volume_ui.is_some_and(|(_,muted)|muted){nc.seg((29.0,16.0),(34.0,22.0),1.4,theme::WHITE);nc.seg((34.0,16.0),(29.0,22.0),1.4,theme::WHITE);}
                    else{nc.arc(26.0,19.0,5.0,-0.8,0.8,1.5,theme::WHITE);nc.arc(26.0,19.0,8.0,-0.7,0.7,1.3,theme::WHITE);}
                },
                _=>notice_icon(&nc,24.0,19.0,a),
            }
            if a.title=="系统音量" {
                self.draw_volume_hud(&nc);
            } else {
                let body_display=a.display_body();
                let (title,body)=if a.title=="键盘输入语言"{(crate::tr!("输入语言", "Input Language"),body_display.as_ref())}
                    else if a.title=="已切换电池供电"{(crate::tr!("电池供电", "On Battery"),body_display.as_ref())}
                    else if a.title=="网络连接"{
                        let (kind,status)=a.body.split_once(" · ").unwrap_or(("网络",a.body.as_str()));
                        (network_hud_text(kind),network_hud_text(status))
                    }
                    else{(a.display_title(),body_display.as_ref())};
                nc.centered_text(48.0,19.0,&nc.fit(title,11.0,W::Semibold,90.0),11.0,W::Semibold,theme::WHITE,H::Left);
                nc.centered_text(HUD_W-16.0,19.0,&nc.fit(body,10.5,W::Regular,92.0),10.5,W::Regular,if a.title=="大写锁定"&&a.body=="已开启"||a.title=="网络连接"&&a.body.contains("已连接"){theme::GREEN}else{theme::GRAY},H::Right);
            }
        } else {
            let is_sit=a.health()==Some(HealthReminder::Sit);let is_water=a.health()==Some(HealthReminder::Water);let is_focus=a.page==1;let is_power=a.title=="电量偏低";
            notice_icon(&nc,22.0,22.0,a);
            // 到期提醒只保存了标题。同名待办无法区分时，通过列表逐条定位。
            let image=if a.page==crate::app::TODO_PAGE && a.title=="待办到时间了" {
                let mut same=self.todos.items.iter().filter(|task|task.text==a.body);
                same.next().filter(|task|same.next().is_none() && (task.reminded || task.reminded_on.is_some()))
                    .and_then(|task|task.source_image.clone())
            }else{None};
            let max=if is_water||is_sit||image.is_some(){125.0}else{195.0};
            nc.centered_text(43.0,14.0,&nc.fit(a.display_title(),11.0,W::Semibold,max),11.0,W::Semibold,theme::WHITE,H::Left);
            nc.centered_text(43.0,30.0,&nc.fit(&a.display_body(),10.5,W::Regular,max),10.5,W::Regular,theme::GRAY,H::Left);
            if is_sit {
                if self.notice_button_clicked(&nc,181.0,12.0,62.0,crate::tr!("知道了", "Got it"),"sit-confirm-read"){self.confirm_health_reminder(HealthReminder::Sit);}
                if self.notice_button_clicked(&nc,250.0,12.0,68.0,crate::tr!("起身了", "Stood Up"),"sit-confirm"){self.notice=None;self.stood_up();}
            }else if is_water {
                if self.notice_button_clicked(&nc,181.0,12.0,62.0,crate::tr!("知道了", "Got it"),"water-confirm-read"){self.confirm_health_reminder(HealthReminder::Water);}
                if self.notice_button_clicked(&nc,250.0,12.0,68.0,crate::tr!("喝一口", "Log Drink"),"water-confirm"){self.notice=None;self.drink_water();}
            }else{
                if let Some(path)=image {
                    if self.notice_button_clicked(&nc,176.0,12.0,75.0,crate::tr!("定位原图", "Find image"),"todo-image"){
                        _cmds.push(Cmd::Reveal(path));
                        self.notice=None;
                        return;
                    }
                }
                let label=if is_focus{crate::tr!("开始", "Start")}else if is_power{crate::tr!("知道了", "Got it")}else{crate::tr!("查看", "View")};
                if self.notice_button_clicked(&nc,257.0,12.0,60.0,label,"notice-action"){
                    self.notice=None;if is_power{return;}if is_focus{
                        self.pomo.completion_pending=false;
                        self.pomo.running=true;
                    }else if a.title==crate::office::RECAP_TITLE {self.office_open(crate::office::View::Recap);
                    }else if a.title==crate::office::WRAP_TITLE {self.office_open(crate::office::View::Wrap);
                    }else if a.title==crate::office::ENDING_TITLE {self.show_page(crate::app::CALENDAR_PAGE);
                    }else if a.page<6{
                        self.show_page(a.page);
                        if a.page==4 {
                            let order=self.todo_order(&self.today);
                            if let Some(index)=order.iter().position(|&i|self.todos.items[i].text==a.body && !self.todos.items[i].done_for(&self.today)){
                                self.todo_first=index;
                            }
                        }
                    }else{self.settings_tab=6;self.open_settings();}
                }
            }
            if let Some(kind)=a.health() {
                if nc.hit(0.0,0.0,175.0,44.0,"health-notice-confirm").clicked(){
                    self.touch_consume_notice_click();
                    self.confirm_health_reminder(kind);
                }
            }
        }
    }
    /// v0.5.4：可交互音量条。样式参考 oyenza-studio（MIT）的 HUD 音量条：
    /// 圆角胶囊、填充缓动、拖动时加粗并出现手柄；拖动/滚轮改音量，点喇叭静音。
    pub(crate) fn draw_volume_hud(&mut self, nc: &Card) {
        let (v, muted) = self.volume_ui.unwrap_or((0, false));
        let v = v.min(100);
        // 喇叭：点击静音 / 恢复
        let icon = nc.hit(12.0, 9.0, 28.0, 22.0, "volume-mute");
        if icon.clicked() && nc.live {
            self.volume_ui = Some((v, !muted));
            self.volume_quiet_until = self.t + 0.9;
            self.pending.push(Cmd::ToggleMute);
        }
        // 滑条：拖动 / 点击定位；滚轮微调
        let track = nc.hit_drag(HUD_TRACK_X, 8.0, HUD_TRACK_W, 24.0, "volume-track");
        let mut want: Option<u32> = None;
        if nc.live && (track.dragged_by(egui::PointerButton::Primary) || track.clicked()) {
            if let Some(p) = track.interact_pointer_pos() {
                let x = nc.to_local(p).x;
                want = Some((((x - HUD_TRACK_X) / HUD_TRACK_W) * 100.0).clamp(0.0, 100.0).round() as u32);
            }
        } else if nc.live && track.hovered() {
            let dy = nc.ui.ctx().input(|i| i.raw_scroll_delta.y);
            if dy.abs() > 0.5 {
                want = Some(((v as f32 + (dy / 120.0) * 4.0).clamp(0.0, 100.0)).round() as u32);
            }
        }
        if let Some(nv) = want {
            if self.volume_ui.map(|(o, _)| o) != Some(nv) || muted {
                self.volume_ui = Some((nv, false));
                self.volume_quiet_until = self.t + 0.9;
                self.pending.push(Cmd::SetVolume(nv));
            }
        }
        let (v, muted) = self.volume_ui.unwrap_or((v, muted));
        let pressed = track.dragged() || track.is_pointer_button_down_on() || icon.is_pointer_button_down_on();
        let target = if muted { 0.0 } else { v as f32 / 100.0 };
        self.volume_a = if pressed || self.t < self.volume_quiet_until {
            crate::anim::approach(self.volume_a, target, if pressed { 34.0 } else { 13.0 }, self.dt)
        } else { target };
        let h = if pressed { 7.0 } else { 5.0 };
        let y = 19.0 - h / 2.0;
        nc.fill(HUD_TRACK_X, y, HUD_TRACK_W, h, h / 2.0, Color32::from_white_alpha(if pressed { 46 } else { 34 }));
        if self.volume_a > 0.0 {
            let w = (HUD_TRACK_W * self.volume_a).max(h);
            let col = if muted { Color32::from_gray(150) } else { theme::WHITE };
            nc.fill(HUD_TRACK_X, y, w, h, h / 2.0, col);
            nc.fill(HUD_TRACK_X, y + 0.8, (w - 1.2).max(0.0), h * 0.4, h * 0.2, Color32::from_white_alpha(64));
            if pressed {
                nc.circle(HUD_TRACK_X + w - h / 2.0, y + h / 2.0, h * 0.95, col);
            }
        }
        let label = if muted { crate::tr!("静音", "Muted").to_string() } else { format!("{v}%") };
        nc.centered_text(HUD_W - 26.0, 19.0, &label, 10.5, if pressed { W::Semibold } else { W::Regular }, if muted { theme::GRAY } else { theme::WHITE }, H::Center);
    }

    pub(crate) fn drink_water(&mut self) {        let hour = self.current_hour;
        let amount = self.settings.serving_ml;
        let was = self.water.percent();
        let before = self.water.drunk_ml;
        self.water.drink(amount, hour);
        let amount = self.water.drunk_ml.saturating_sub(before);
        self.last_drink = Some((amount, hour));
        self.confirm_health_reminder(HealthReminder::Water);
        self.pet.react(PetState::Satisfied);
        self.say(crate::tr!("已记录 {amount} ml", "Logged {amount} mL";));
        if was < 100.0 && self.water.percent() >= 100.0 {
            self.alert("今日饮水目标达成", crate::tr!("做得不错，继续保持", "Good work!"), 2, true);
        }
    }


}

/// 将本地提醒时间规范化，拒绝不存在的日期与超出范围的时分。
pub(crate) fn parse_due(value: &str, today: &str) -> Option<String> {
    let value = value.trim();
    let full = if value.len() == 5 {
        format!("{today} {value}")
    } else {
        value.to_string()
    };
    if !full.is_ascii() || full.len() != 16 {
        return None;
    }
    let b = full.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b':' {
        return None;
    }
    let year = full[0..4].parse::<u32>().ok()?;
    let month = full[5..7].parse::<usize>().ok()?;
    let day = full[8..10].parse::<u32>().ok()?;
    let hour = full[11..13].parse::<u32>().ok()?;
    let minute = full[14..16].parse::<u32>().ok()?;
    if !(2000..=9999).contains(&year) || !(1..=12).contains(&month) || hour > 23 || minute > 59 {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day == 0 || day > days[month - 1] {
        return None;
    }
    Some(full)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_setting_label_keeps_identical_frames_comparable(){
        let ctx=egui::Context::default();
        let frame=ctx.run(Default::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                settings_control_row(ui,"",SETTINGS_LABEL_W,|ui|ui.label("Ctrl"));
            });
        });
        assert!(frame.shapes==frame.shapes.clone(),"空白标签不应生成含 NaN 坐标的绘图指令");
    }

    #[test]
    fn island_size_drag_commits_only_on_release(){
        let ctx=egui::Context::default();let mut value=100;
        let pos=egui::pos2(30.0,30.0);let end=egui::pos2(200.0,30.0);
        let button=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()};
        let frames=[vec![],vec![egui::Event::PointerMoved(pos)],vec![button(pos,true)],vec![egui::Event::PointerMoved(end)],vec![button(end,false)]];
        for (i,events) in frames.into_iter().enumerate(){
            let _=ctx.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(320.0,80.0))),..Default::default()},|ctx|{
                egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(20)).show(ctx,|ui|{ui.spacing_mut().slider_width=180.0;island_size_slider(ui,&mut value);});
            });
            if i<4{assert_eq!(value,100);}else{assert_eq!(value,300);}
        }
    }
    #[test]
    fn number_stepper_clicks_follow_steps_and_limits() {
        for (initial,step,x,expected) in [(5u32,1,127.0,6),(5,1,13.0,4),(0,1,13.0,0),(10,1,127.0,10),(9,3,127.0,10),(1,3,13.0,0)] {
            let ctx=egui::Context::default();
            let mut value=initial;
            let pos=egui::pos2(x+20.0,34.0);
            let events=[vec![],vec![egui::Event::PointerMoved(pos)],vec![egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed:true,modifiers:Default::default()}],vec![egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed:false,modifiers:Default::default()}]];
            for events in events {
                let raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(200.0,80.0))),events,..Default::default()};
                let _=ctx.run(raw,|ctx|{
                    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(20)).show(ctx,|ui|{
                        ui.horizontal(|ui|{number_stepper(ui,&mut value,0,10,"",step,76.0);});
                    });
                });
            }
            assert_eq!(value,expected,"初值 {initial}，步长 {step}，点击位置 {x}");
        }
    }

    #[test]
    fn number_stepper_fits_with_settings_button_padding() {
        let ctx=egui::Context::default();
        let raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(340.0,240.0))),..Default::default()};
        let _=ctx.run(raw,|ctx|{
            egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx,|ui|{
                ui.spacing_mut().button_padding=egui::vec2(10.0,6.0);
                for mut value in [0u32,25,180] {
                    let row=ui.horizontal(|ui|{number_stepper(ui,&mut value,0,180," 分钟",1,76.0);});
                    assert!(row.response.rect.width()<=140.1,"数值控件超出预留宽度：{}",row.response.rect.width());
                }
                for mut value in [25u32,5,15] {setting_number(ui,"计时时长",&mut value,1,180," 分钟",1.0);}
                assert!(ui.min_rect().right()<=340.1,"连续数值行不应撑宽卡片");
            });
        });
    }

    #[test]
    fn settings_groups_keep_every_page_reachable() {
        // 每个设置分页必须且只能属于一个分组；验证器页追加在本分支最后（19）。
        let expected = [(0usize, "通用"), (1, "音乐"), (2, "专注与健康"), (3, "专注与健康"), (4, "待办与置物"),
            (5, "待办与置物"), (6, "消息提醒"), (7, "邮箱"), (8, "日程"), (9, "关于"), (10, "页面管理"),
            (11, "AI 额度"), (12, "天气"), (13, "外观"), (14, "位置"), (15, "系统性能"),
            (16, "无线设备"), (crate::extras::SETTINGS_TAB_TIME_ISLAND, "时光岛"), (crate::extras::SETTINGS_TAB_TWOFA, "验证器")];
        for (tab, expected) in expected {
            let groups = settings_groups();
            let matches: Vec<_> = groups.iter().filter(|(_,start,end,_)| (*start..=*end).contains(&tab)).collect();
            assert_eq!(matches.len(), 1, "页面 {tab} 必须且只能属于一个分组");
            assert_eq!(matches[0].0, expected);
        }
        assert_eq!(settings_tab_title(SETTINGS_TAB_TIME_ISLAND), "时光岛");
        assert_eq!(settings_tab_module(SETTINGS_TAB_TIME_ISLAND), Some(crate::app::TIME_ISLAND_PAGE));
        let egui::ImageSource::Bytes{bytes,..}=settings_page_icon(crate::app::TIME_ISLAND_PAGE) else {panic!()};
        let image=egui_extras::image::load_svg_bytes(&bytes).unwrap();
        assert!(image.pixels.iter().any(|p|p.a()>0));
    }

    #[test]
    fn settings_search_terms_match_their_own_subpages() {
        use crate::locale::{set, Language};
        for (language, terms) in [
            (Language::Chinese, [(1, "歌词"), (3, "喝水"), (5, "剪贴板")]),
            (Language::English, [(1, "lyrics"), (3, "hydration"), (5, "clipboard")]),
        ] {
            set(language);
            for (expected, query) in terms {
                let matches: Vec<_> = (0..=SETTINGS_TAB_WIRELESS).filter(|&tab| {
                    settings_search_items(tab).iter().any(|&(_, title, aliases)| {
                        settings_search_control_rank(settings_text(title), settings_text(aliases), query).is_some()
                    })
                }).collect();
                assert_eq!(matches, [expected], "{query}");
            }
        }
    }

    #[test]
    fn bluetooth_notice_uses_real_connection_and_battery_data(){
        assert_eq!(bluetooth_notice_content("OpenMove by Shokz · 电量 80%"),("OpenMove by Shokz","已连接",Some(80)));
        assert_eq!(bluetooth_notice_content("耳机"),("耳机","已连接",None));
        assert_eq!(bluetooth_notice_content("已断开连接"),("蓝牙设备","已断开",None));
        assert_eq!(bluetooth_notice_content("青龙键盘 · 已断开"),("青龙键盘","已断开",None));
        assert_eq!(bluetooth_notice_content("耳机 · 电量 101%"),("耳机 · 电量 101%","已连接",None));
        assert_eq!(bluetooth_notice_content("Test controller · 电量 约 83%"),("Test controller","已连接",Some(83)));
        assert_eq!(bluetooth_notice_content("Test controller · 电量偏低 · ≈17%"),("Test controller","电量偏低",Some(17)));
    }

    #[test]
    fn device_icons_render_as_visible_svg() {
        for kind in ALL_DEVICE_KINDS {
            let egui::ImageSource::Bytes{bytes,..}=device_icon_source(kind) else {panic!("{kind:?}")};
            let image=egui_extras::image::load_svg_bytes(&bytes).unwrap();
            assert!(image.pixels.iter().any(|p|p.a()>0),"{kind:?}");
        }
    }

    /// 图标要在圆环里视觉居中：按 96px 渲染后，不透明部分的外框中心偏离不超过 0.25 个图标单位。
    #[test]
    fn device_icons_are_visually_centered() {
        let mut off=vec![];
        for kind in ALL_DEVICE_KINDS {
            let egui::ImageSource::Bytes{uri,bytes}=device_icon_source(kind) else {panic!()};
            let image=egui_extras::image::load_svg_bytes_with_size(&bytes,Some(egui::load::SizeHint::Size(96,96))).unwrap();
            let [w,h]=image.size;let (mut x0,mut y0,mut x1,mut y1)=(w,h,0,0);
            for y in 0..h {for x in 0..w {if image.pixels[y*w+x].a()>40 {x0=x0.min(x);y0=y0.min(y);x1=x1.max(x);y1=y1.max(y);}}}
            let dx=(w as f32/2.0-(x0+x1+1) as f32/2.0)*24.0/w as f32;let dy=(h as f32/2.0-(y0+y1+1) as f32/2.0)*24.0/h as f32;
            println!("ICON-OFFSET {uri} {dx:.2} {dy:.2}");
            if dx.abs()>0.25||dy.abs()>0.25 {off.push(format!("{kind:?} 偏移 ({dx:.2},{dy:.2})"));}
        }
        assert!(off.is_empty(),"图标没有居中：{off:?}");
    }

    #[test]
    fn due_time_checks_calendar_and_format() {
        assert_eq!(
            parse_due("09:30", "2026-10-29").as_deref(),
            Some("2026-10-29 09:30")
        );
        assert!(parse_due("2026-02-29 12:00", "").is_none());
        assert!(parse_due("2028-02-29 12:00", "").is_some());
        for value in [
            "24:00",
            "12:60",
            "明天中午",
            "2026-13-01 10:00",
            "2026-00-01 10:00",
        ] {
            assert!(parse_due(value, "2026-10-29").is_none());
        }
    }
}

pub(crate) struct TaskDraft {index:Option<usize>,source_image:Option<std::path::PathBuf>,original:String,text:String,due:String,error:String,focused:bool,reminder_only:bool,pub(crate) repeat:u8,pub(crate) picker:crate::task_picker::ReminderPicker}
impl App {
    #[cfg(windows)]
    pub(crate) fn review_shelf_task(&mut self,text:String,due:Option<String>,source_image:Option<std::path::PathBuf>){
        let picker=crate::task_picker::ReminderPicker::new(due.as_deref());
        if self.page!=crate::app::OFFICE_PAGE {self.show_page(4);}
        self.task_dialog=Some(TaskDraft{index:None,source_image,original:String::new(),text,due:due.unwrap_or_default(),error:String::new(),focused:false,reminder_only:false,repeat:0,picker});
    }
    pub(crate) fn open_task_dialog(&mut self,index:usize){
        if let Some(task)=self.todos.items.get(index){
            let draft=TaskDraft{index:Some(index),source_image:None,original:task.text.clone(),text:task.text.clone(),due:task.due.clone().unwrap_or_default(),error:String::new(),focused:false,reminder_only:false,repeat:task.repeat,picker:crate::task_picker::ReminderPicker::new(task.due.as_deref())};
            if self.page!=crate::app::OFFICE_PAGE {self.show_page(4);}self.task_dialog=Some(draft);
        }
    }
    pub(crate) fn open_task_reminder(&mut self,index:usize){
        self.open_task_dialog(index);
        if let Some(d)=self.task_dialog.as_mut(){d.reminder_only=true;d.picker.show();}
    }
    pub(crate) fn draw_task_editor(&mut self,c:&Card){
        if self.task_dialog.as_ref().is_some_and(|draft|draft.picker.open){self.draw_task_reminder(c);return;}
        let reminder_only=self.task_dialog.as_ref().is_some_and(|d|d.reminder_only);
        let new_task=self.task_dialog.as_ref().is_some_and(|d|d.index.is_none());
        c.text(15.0,25.0,if new_task{crate::tr!("确认新待办", "Review Task")}else if reminder_only{crate::tr!("设置提醒", "Set Reminder")}else{crate::tr!("编辑待办", "Edit Task")},size::TITLE,W::Bold,theme::WHITE,H::Left);
        c.text(43.0,48.0,if reminder_only{crate::tr!("待办", "Task")}else{crate::tr!("内容", "Task")},10.5,W::Regular,theme::GRAY,H::Left);
        c.fill(91.0,33.0,275.0,20.0,6.0,theme::CARD);
        if let Some(d)=self.task_dialog.as_ref().filter(|d|d.reminder_only){
            c.text(97.0,47.0,&c.fit(&d.text,11.5,W::Regular,260.0),11.5,W::Regular,theme::WHITE,H::Left);
        }
        c.text(43.0,72.0,crate::tr!("提醒", "Alert"),10.5,W::Regular,theme::GRAY,H::Left);
        let time=self.task_dialog.as_ref().map(|d|if d.due.is_empty(){crate::tr!("点击选择时间", "Choose a time").into()}
            else if d.repeat!=0{format!("{} {}",crate::model::repeat_label(d.repeat),d.due.get(11..16).unwrap_or(&d.due))}else{d.due.clone()}).unwrap_or_default();
        if setting_button(c,91.0,58.0,275.0,&time,false,"task-select-reminder"){if let Some(d)=self.task_dialog.as_mut(){d.picker.show();}}
        // 每周重复：七个星期按钮，全不选即一次性待办。
        c.text(43.0,95.0,crate::tr!("重复", "Repeat"),10.5,W::Regular,theme::GRAY,H::Left);
        self.task_repeat_chips(c,91.0,81.0,25.0,19.0,28.0);
        let repeat=self.task_dialog.as_ref().map(|d|d.repeat).unwrap_or(0);
        let quick=if repeat==crate::model::REPEAT_ALL{crate::tr!("不重复", "No Repeat")}else{crate::tr!("每天", "Daily")};
        if setting_button(c,289.0,81.0,77.0,quick,false,"task-repeat-all"){
            if let Some(d)=self.task_dialog.as_mut(){d.repeat=if d.repeat==crate::model::REPEAT_ALL{0}else{crate::model::REPEAT_ALL};}
        }
        if let Some(d)=&self.task_dialog {
            let summary=if d.repeat!=0{crate::model::repeat_label(d.repeat)}else{crate::tr!("只做一次", "Once").into()};
            let hint=if !d.error.is_empty(){&d.error}else if d.source_image.is_some(){crate::tr!("保存后可右键待办定位原图", "Right-click task for image")}else{summary.as_str()};
            c.text(43.0,117.0,&c.fit(hint,10.5,W::Regular,if reminder_only{140.0}else{154.0}),10.5,if d.error.is_empty(){W::Regular}else{W::Semibold},if d.error.is_empty(){theme::GRAY}else{theme::RED},H::Left);
        }
        if reminder_only {
            let has_reminder=self.task_dialog.as_ref().is_some_and(|d|!d.due.is_empty());
            let skip=if has_reminder{crate::tr!("取消提醒", "Clear Alert")}else if repeat!=0{crate::tr!("只设重复", "Repeat Only")}else{crate::tr!("暂不提醒", "Skip")};
            if setting_button(c,188.0,104.0,88.0,skip,false,"task-reminder-skip"){
                if let Some(d)=self.task_dialog.as_mut(){d.due.clear();}
                self.save_task_editor();
            }
        }else if setting_button(c,202.0,104.0,74.0,crate::tr!("取消", "Cancel"),false,"task-cancel"){self.task_dialog=None;}
        if setting_button(c,286.0,104.0,80.0,if reminder_only{crate::tr!("选择时间", "Pick Time")}else{crate::tr!("保存", "Save")},true,"task-save"){
            if reminder_only{if let Some(d)=self.task_dialog.as_mut(){d.picker.show();}}else{self.save_task_editor();}
        }
    }
    pub(crate) fn task_editor_inputs(&mut self,ui:&mut egui::Ui,origin:egui::Pos2,cmds:&mut Vec<Cmd>){
        let Some(d)=self.task_dialog.as_mut() else{return};
        if d.reminder_only || d.picker.open{return;}
        let name=ui.put(Rect::from_min_size(origin+egui::vec2(97.0,35.0),egui::vec2(260.0,17.0)),egui::TextEdit::singleline(&mut d.text).vertical_align(egui::Align::Center).id(egui::Id::new("task-name-edit")).frame(false).font(theme::font(11.5,W::Regular)));
        let first_focus=!d.focused;
        if first_focus{name.request_focus();d.focused=true;cmds.push(Cmd::Focus);}
        // 新建内容与下一步共用这一帧，避免同一次回车又提交了空提醒。
        if !first_focus && ui.input(|i|i.key_pressed(egui::Key::Enter)){self.save_task_editor();}
    }
    /// 七个星期按钮（一…日），点一下切换；全不选即一次性待办。
    fn task_repeat_chips(&mut self,c:&Card,x:f32,y:f32,w:f32,h:f32,step:f32){
        let repeat=self.task_dialog.as_ref().map(|d|d.repeat).unwrap_or(0);
        for (day,name) in crate::model::weekday_names().iter().enumerate() {
            let on=repeat&(1<<day)!=0;
            let cx=x+day as f32*step;
            let (r,b)=crate::paint::capsule(c,cx,y,w,h,&format!("task-repeat-{day}"),if on{Color32::from_rgb(39,94,150)}else{theme::BTN},theme::BTN_HOVER);
            b.centered_text(cx+w/2.0,y+h/2.0,name,if h<18.0{9.5}else{10.5},W::Semibold,if on{theme::WHITE}else{theme::GRAY},H::Center);
            if r.on_hover_text(crate::tr!("每周{name}", "Every {name}";)).clicked(){
                if let Some(d)=self.task_dialog.as_mut(){d.repeat^=1<<day;d.error.clear();}
            }
        }
    }
    fn draw_task_reminder(&mut self,c:&Card){
        use crate::task_picker::PickerAction;
        let Some(d)=self.task_dialog.as_mut().filter(|d|d.picker.open) else{return};
        let has_reminder=!d.due.is_empty();
        let title=crate::tr!("待办", "Task");
        let title_end=if crate::locale::is_english(){15.0+c.text_w(title,size::TITLE,W::Bold)+5.0}else{44.0};
        c.text(15.0,25.0,title,size::TITLE,W::Bold,theme::WHITE,H::Left);
        c.text(title_end,25.0,crate::tr!("清单", "List"),size::TITLE,W::Bold,theme::GREEN,H::Left);
        let (done,total)=self.todos.progress(&self.today);
        c.text(42.0,61.0,&format!("{done}/{total}"),29.0,W::Bold,theme::WHITE,H::Left);
        // 左侧：每周重复。选了星期几后，提醒只按时间、在这些日子到点提醒。
        d.picker.repeat_note=Some(if d.repeat!=0{crate::tr!("{} · 到点提醒", "{} · Alert at start";crate::model::repeat_label(d.repeat))}else{String::new()});
        let action=d.picker.draw(c,&d.text,has_reminder);
        let focus=std::mem::take(&mut d.picker.focus);
        let (chip_width,chip_step)=if crate::locale::is_english(){(24.0,26.5)}else{(17.0,19.5)};
        self.task_repeat_chips(c,41.0,84.0,chip_width,16.0,chip_step);
        let Some(d)=self.task_dialog.as_mut() else{return};
        if focus{self.pending.push(Cmd::Focus);}
        match action{
            Some(PickerAction::Save)=>{d.due=d.picker.due();d.picker.open=false;if d.reminder_only{self.save_task_editor();}},
            Some(PickerAction::Skip)=>{d.due.clear();d.picker.open=false;if d.reminder_only{self.save_task_editor();}},
            Some(PickerAction::Cancel)=>{d.picker.open=false;if d.reminder_only{self.task_dialog=None;}},
            None=>{},
        }
    }
    fn save_task_editor(&mut self){
        let Some(mut d)=self.task_dialog.take() else{return};
        let due=if d.due.trim().is_empty(){Some(None)}else{parse_due(&d.due,&self.today).map(Some)};
        if d.text.trim().is_empty(){d.error=crate::tr!("请填写任务内容", "Enter a task.").into();}
        else if due.is_none(){d.error=crate::tr!("时间格式应为 18:30 或完整日期时间", "Use 18:30 or a full date and time.").into();}
        else if let Some(index)=d.index{
            let Some(item)=self.todos.items.get_mut(index).filter(|t|t.text==d.original) else{
                d.error=crate::tr!("任务已变化，请取消后重新打开", "This task changed. Close and reopen it.").into();
                self.task_dialog=Some(d);
                return;
            };
            if item.repeat!=d.repeat{item.done_on=None;}
            item.text=d.text.trim().into();item.due=due.unwrap();item.reminded=false;item.reminded_on=None;item.repeat=d.repeat;
            self.todos.save();self.say(crate::tr!("待办已保存", "Task saved"));return;
        }else{
            self.todos.items.insert(0,crate::model::TodoItem{
                due:due.unwrap(),repeat:d.repeat,source_image:d.source_image.clone(),..crate::model::TodoItem::new(d.text.trim())
            });
            if self.todos.try_save().is_ok(){
                self.todo_first=0;
                self.todo_pop.vel+=6.0;
                self.say(crate::tr!("已添加待办", "Task added"));
                return;
            }
            self.todos.items.remove(0);
            d.error=crate::tr!("保存失败，请重试", "Could not save. Try again.").into();
        }
        self.task_dialog=Some(d);
    }
}

fn notice_button(c:&Card,x:f32,y:f32,w:f32,text:&str,id:&str)->bool {
    let Some(c)=c.edge_control(x,y,w,20.0) else {return false};
    let (r,b)=crate::paint::capsule(&c,x,y,w,20.0,id,Color32::from_gray(35),theme::BTN_HOVER);
    b.centered_text(x+w/2.0,y+10.0,text,10.5,W::Semibold,theme::WHITE,H::Center);
    r.clicked()
}
fn setting_button(c:&Card,x:f32,y:f32,w:f32,text:&str,on:bool,id:&str)->bool {
    let (r,b)=crate::paint::capsule(c,x,y,w,19.0,id,if on{Color32::from_rgb(39,94,150)}else{theme::BTN},theme::BTN_HOVER);
    b.text(x+w/2.0,y+13.3,text,10.5,W::Semibold,theme::WHITE,H::Center);
    r.clicked()
}
fn hhmm(m:u32)->String{format!("{:02}:{:02}",m/60%24,m%60)}
/// 岛内小开关（与健康页右上开关同款）。
fn island_switch(c:&Card,x:f32,y:f32,on:bool,id:&str)->bool{
    let r=c.hit(x-2.0,y-2.0,38.0,24.0,id);
    let (hv,_)=c.hover_t(&r);
    let track=if on{theme::SIT_GREEN}else{Color32::from_rgb(58,58,62)};
    c.fill(x,y,34.0,20.0,10.0,crate::paint::mix(track,theme::WHITE,hv*0.08));
    c.circle(if on{x+24.0}else{x+10.0},y+10.0,8.0,theme::WHITE);
    r.clicked()
}
impl App {
    fn health_time_summary(&self)->String{
        let s=&self.settings;
        let hours=format!("{:02}:00–{:02}:00",s.water_start,s.water_end);
        if s.lunch_rest{crate::tr!("{hours} · 午休 {}–{}", "{hours} · Lunch break {}–{}";hhmm(s.lunch_start),hhmm(s.lunch_end))}else{hours}
    }
    /// 「提醒时段」二级页：提醒时段起止、午休开关、午休起止（15 分钟一档），喝水和久坐共用。
    fn health_time_page(&mut self,c:&Card){
        let row_y=|i:usize|38.0+i as f32*22.0;
        for i in 1..4{c.fill(44.0,row_y(i)-2.0,326.0,1.0,0.5,Color32::from_rgb(28,28,31));}
        let y=row_y(0);
        c.text(44.0,y+13.0,crate::tr!("提醒时段", "Alert Hours"),10.5,W::Regular,theme::GRAY,H::Left);
        c.text(250.0,y+13.0,crate::tr!("至", "to"),10.5,W::Regular,theme::GRAY,H::Center);
        for i in 0..2{
            let hour=if i==0{&mut self.settings.water_start}else{&mut self.settings.water_end};
            let value=egui::DragValue::new(hour).range(0..=if i==0{23}else{24})
                .custom_formatter(|v,_|format!("{:02}:00",v as u32))
                .custom_parser(|t|{let t=t.trim();t.strip_suffix(":00").or_else(||t.strip_suffix("：00")).unwrap_or(t).parse::<u32>().ok().map(|v|v as f64)});
            let (d,field)=stepper(c,if i==0{238.0}else{370.0},y,value,&format!("hour-{i}"));
            if field.gained_focus(){self.pending.push(Cmd::Focus);}self.settings_editing|=field.has_focus();
            if d!=0{let hour=if i==0{&mut self.settings.water_start}else{&mut self.settings.water_end};*hour=(*hour as i32+d).rem_euclid(24) as u32;}
        }
        let y=row_y(1);
        c.text(44.0,y+13.0,crate::tr!("午休不提醒", "Pause at Lunch"),10.5,W::Regular,theme::GRAY,H::Left);
        if island_switch(c,336.0,y-0.5,self.settings.lunch_rest,"lunch-rest"){self.settings.lunch_rest=!self.settings.lunch_rest;}
        let y=row_y(2);
        let on=self.settings.lunch_rest;
        let lc=c.faded(if on{1.0}else{0.35});let lc=if on{lc}else{lc.ghost()};
        lc.text(44.0,y+13.0,crate::tr!("午休时间", "Lunch Break"),10.5,W::Regular,theme::GRAY,H::Left);
        lc.text(250.0,y+13.0,crate::tr!("至", "to"),10.5,W::Regular,theme::GRAY,H::Center);
        for i in 0..2{
            let minute=if i==0{&mut self.settings.lunch_start}else{&mut self.settings.lunch_end};
            let value=egui::DragValue::new(minute).range(0..=1439).speed(1.0).custom_formatter(|v,_|hhmm(v as u32))
                .custom_parser(|t|{let (h,m)=t.trim().split_once([':','：'])?;Some((h.parse::<u32>().ok()?.min(23)*60+m.parse::<u32>().ok()?.min(59)) as f64)});
            let (d,field)=stepper(&lc,if i==0{238.0}else{370.0},y,value,&format!("lunch-{i}"));
            if field.gained_focus(){self.pending.push(Cmd::Focus);}self.settings_editing|=field.has_focus();
            if d!=0{let minute=if i==0{&mut self.settings.lunch_start}else{&mut self.settings.lunch_end};*minute=(*minute as i32+d*15).rem_euclid(1440) as u32;}
        }
        c.text(44.0,row_y(3)+13.0,crate::tr!("喝水和久坐提醒都只在提醒时段内、午休以外弹出", "Hydration and stand-up alerts pause during lunch."),10.5,W::Regular,theme::GRAY,H::Left);
    }
}
fn island_number_field(c:&Card,rect:Rect,value:egui::DragValue<'_>,id:impl std::hash::Hash)->egui::Response {
    let mut ui=egui::Ui::new(c.ui.ctx().clone(),egui::Id::new(id),egui::UiBuilder::new().layer_id(c.ui.layer_id()).max_rect(rect).style(c.ui.style().clone()));
    ui.set_clip_rect(c.painter.clip_rect());ui.set_opacity(c.painter.opacity());if !c.live{ui.disable();}
    ui.spacing_mut().interact_size=rect.size();ui.spacing_mut().button_padding=egui::vec2(2.0,1.0);
    ui.style_mut().drag_value_text_style=egui::TextStyle::Body;
    ui.style_mut().text_styles.insert(egui::TextStyle::Body,c.font(11.0,W::Bold));
    ui.style_mut().explanation_tooltips=false;
    ui.visuals_mut().widgets.inactive.weak_bg_fill=Color32::TRANSPARENT;
    crate::quota_ui::bar_tooltip(ui.put(rect,value.update_while_editing(false)),crate::tr!("点击输入数值", "Click to enter a value").into())
}
/// 加减器：[−] 可输入数值 [+]，右缘对齐到 right。
fn stepper(c:&Card,right:f32,y:f32,value:egui::DragValue<'_>,id:&str)->(i32,egui::Response) {
    let (w,vw)=(25.0,58.0);
    let x=right-w*2.0-vw;
    let field=island_number_field(c,c.rect(x+w,y,vw,19.0),value,("health-number",id));
    let delta=if setting_button(c,x,y,w,"−",false,&format!("{id}-minus")){-1}
        else if setting_button(c,right-w,y,w,"+",false,&format!("{id}-plus")){1}else{0};
    (delta,field)
}
impl App {
    // 绘制前同步外部改动，只保存本次界面操作产生的变化。静置时复用上一次的设置。
    fn sync_settings_snapshot(&mut self) -> bool {
        if self.settings_snapshot.as_deref() == Some(&self.settings) {return false;}
        self.settings_snapshot = Some(Box::new(self.settings.clone()));
        true
    }

    pub(crate) fn page_settings(&mut self,c:&Card) {
        let help=match self.settings_category{0=>crate::tr!("外观与系统", "Appearance and system"),1=>crate::tr!("调整喝水、久坐与提醒时段", "Hydration, stand-up alerts, and alert hours"),2=>crate::tr!("点击分钟数可直接输入，也可用加减微调", "Click a duration to type, or use + and −."),_=>crate::tr!("通知", "Notifications")};
        if self.settings_category!=1{c.text(44.0,44.0,help,10.5,W::Regular,theme::GRAY,H::Left);}
        self.sync_settings_snapshot();
        self.settings_editing=false;
        match self.settings_category {
            0=>{
                let choices=[(crate::tr!("吉祥物", "Mascot"),self.settings.pet),(crate::tr!("极简刘海", "Minimal Mode"),self.settings.minimal),(crate::tr!("系统提示", "System Alerts"),self.settings.system_hud),(crate::tr!("全屏隐藏", "Hide in Full Screen"),self.settings.hide_fullscreen)];
                for (i,(name,on)) in choices.iter().enumerate(){let x=42.0+(i%2) as f32*169.0;let y=57.0+(i/2) as f32*27.0;let text=format!("{}  {}",name,if *on{crate::tr!("开", "On")}else{crate::tr!("关", "Off")});if setting_button(c,x,y,158.0,&text,*on,&format!("general-{i}")){match i{0=>self.set_pet(!self.settings.pet),1=>self.set_minimal(!self.settings.minimal),2=>self.settings.system_hud=!self.settings.system_hud,_=>self.settings.hide_fullscreen=!self.settings.hide_fullscreen}}}
                c.text(42.0,116.0,crate::tr!("岛仔收起时常驻；极简模式保留细线", "Minimal mode shows a thin line when collapsed."),10.5,W::Regular,theme::GRAY,H::Left);
            }
            1 if self.health_time=>self.health_time_page(c),
            1=>{
                // 与健康页同一套切换（标题旁的水滴 / 椅子）；四行一列，标签靠左、加减器靠右对齐。
                // 喝水三行、久坐一行加两句说明；最后一行「提醒时段」两边共用，位置不变。
                let sv=self.sit_view_t.pos.clamp(0.0,1.0);
                let row_y=|i:usize|38.0+i as f32*22.0;
                for i in 1..4{c.fill(44.0,row_y(i)-2.0,326.0,1.0,0.5,Color32::from_rgb(28,28,31));}
                if sv<0.99{
                    let wc=c.faded(1.0-sv);let wc=if self.sit_mode{wc.ghost()}else{wc};
                    for (i,label) in [crate::tr!("每日目标", "Daily Goal"),crate::tr!("每次记录", "Serving Size"),crate::tr!("提醒间隔", "Interval")].iter().enumerate(){
                        wc.text(44.0,row_y(i)+13.0,label,10.5,W::Regular,theme::GRAY,H::Left);
                        let goal=self.water.goal_ml;let mut liters=goal as f32/1000.0;
                        let value=match i {
                            0=>egui::DragValue::new(&mut liters).range(0.5..=6.0).speed(0.25).suffix(" L").min_decimals(1).max_decimals(2),
                            1=>egui::DragValue::new(&mut self.settings.serving_ml).range(50..=1000).speed(50.0).suffix(" ml"),
                            _=>egui::DragValue::new(&mut self.settings.water_minutes).range(5..=180).speed(5.0).suffix(crate::tr!(" 分钟", " min")),
                        };
                        let (d,field)=stepper(&wc,370.0,row_y(i),value,&format!("water-{i}"));
                        if field.gained_focus(){self.pending.push(Cmd::Focus);}self.settings_editing|=field.has_focus();
                        match i {
                            0=>{self.water.goal_ml=((liters*1000.0).round() as i32+d*250).clamp(500,6000) as u32;if self.water.goal_ml!=goal{self.water.save();}}
                            1=>self.settings.serving_ml=(self.settings.serving_ml as i32+d*50).clamp(50,1000) as u32,
                            _=>self.settings.water_minutes=(self.settings.water_minutes as i32+d*5).clamp(5,180) as u32,
                        }
                    }
                }
                if sv>0.01{
                    let sc=c.faded(sv);let sc=if self.sit_mode{sc}else{sc.ghost()};
                    sc.text(44.0,row_y(0)+13.0,crate::tr!("坐满多久提醒", "Sitting Limit"),10.5,W::Regular,theme::GRAY,H::Left);
                    let value=egui::DragValue::new(&mut self.settings.sit_minutes).range(15..=180).speed(5.0).suffix(crate::tr!(" 分钟", " min"));
                    let (d,field)=stepper(&sc,370.0,row_y(0),value,"sit");
                    if field.gained_focus(){self.pending.push(Cmd::Focus);}self.settings_editing|=field.has_focus();
                    if d!=0{self.settings.sit_minutes=(self.settings.sit_minutes as i32+d*5).clamp(15,180) as u32;}
                    sc.text(44.0,row_y(1)+13.0,crate::tr!("专注计时进行中不打扰，专注结束后再提醒", "Alerts resume after the focus timer ends."),10.5,W::Regular,theme::GRAY,H::Left);
                    sc.text(44.0,row_y(2)+13.0,crate::tr!("提醒后常驻，点击确认或起身后重新计时", "Dismiss the alert or stand up to reset the timer."),10.5,W::Regular,theme::GRAY,H::Left);
                }
                // 最后一行两边共用：提醒时段 + 午休的摘要，点进二级页修改。
                let y=row_y(3);
                let r=c.hit(40.0,y-2.0,334.0,22.0,"health-time").on_hover_text(crate::tr!("设置提醒时段和午休免打扰", "Set alert hours and a quiet lunch break"));
                let (hv,_)=c.hover_t(&r);
                if hv>0.0{c.fill(40.0,y-2.0,334.0,22.0,8.0,Color32::from_white_alpha((hv*14.0) as u8));}
                c.text(44.0,y+13.0,crate::tr!("提醒时段", "Alert Hours"),10.5,W::Regular,theme::GRAY,H::Left);
                c.text(356.0,y+13.0,&self.health_time_summary(),10.5,W::Semibold,theme::WHITE,H::Right);
                c.text(366.0,y+13.5,"›",14.0,W::Bold,theme::GRAY,H::Center);
                if r.clicked(){self.health_time=true;}
            }
            2=>{
                for (i,name) in [crate::tr!("专注", "Focus"),crate::tr!("休息", "Break")].iter().enumerate(){
                    let y=53.0+i as f32*23.0;
                    c.text(48.0,y+13.0,name,10.5,W::Regular,theme::GRAY,H::Left);
                    let value=if i==0{&mut self.settings.focus_minutes}else{&mut self.settings.rest_minutes};
                    let max=if i==0{180}else{60};let rect=c.rect(168.0,y,76.0,19.0);
                    let field=island_number_field(c,rect,egui::DragValue::new(value).range(1..=max).suffix(crate::tr!(" 分钟", " min")),("focus-duration",i));
                    if field.gained_focus(){self.pending.push(Cmd::Focus);}
                    self.settings_editing|=field.has_focus();
                    if setting_button(c,131.0,y,27.0,"−",false,&format!("focus-minus-{i}")){*value=value.saturating_sub(1).max(1);}
                    if setting_button(c,255.0,y,27.0,"+",false,&format!("focus-plus-{i}")){*value=(*value+1).min(max);}
                }
                c.text(315.0,93.0,crate::tr!("下次生效", "Next session"),10.5,W::Regular,theme::GRAY,H::Center);
            }
            _=>{
                if setting_button(c,43.0,56.0,152.0,if self.settings.notifications{crate::tr!("提醒 · 开", "Alerts · On")}else{crate::tr!("提醒 · 关", "Alerts · Off")},self.settings.notifications,"set-notice"){self.settings.notifications=!self.settings.notifications;}
                if setting_button(c,212.0,56.0,153.0,if self.settings.system_notify && self.settings.sound{crate::tr!("声音 · 开", "Sound · On")}else{crate::tr!("声音 · 关", "Sound · Off")},self.settings.system_notify && self.settings.sound,"set-sound"){
                    self.settings.sound=!(self.settings.system_notify && self.settings.sound);
                    if self.settings.sound {self.settings.system_notify=true;}
                }
                if setting_button(c,43.0,84.0,152.0,if self.settings.read_notifications{crate::tr!("断开系统通知", "Disconnect Windows")}else{crate::tr!("连接系统通知", "Connect Windows")},self.settings.read_notifications,"set-listener"){self.pending.push(if self.settings.read_notifications{Cmd::DisconnectNotifications}else{Cmd::RequestNotifications});}
                let status=c.fit(&self.listener_status,10.5,W::Regular,170.0);c.text(210.0,97.0,&status,10.5,W::Regular,theme::GRAY,H::Left);
            }
        }
        if self.sync_settings_snapshot(){self.settings.save();}
    }
}

fn switch(ui:&mut egui::Ui,value:&mut bool)->bool {
    let (rect,response)=ui.allocate_exact_size(egui::vec2(34.0,20.0),egui::Sense::click());
    if response.clicked(){*value=!*value;}
    let fill=if *value{Color32::from_rgb(48,184,92)}else{settings_color(&ui.ctx().clone(),Color32::from_rgb(82,82,87),Color32::from_rgb(203,207,214))};
    ui.painter().rect_filled(rect,10.0,fill);
    let x=if *value{rect.right()-10.0}else{rect.left()+10.0};
    ui.painter().circle_filled(egui::pos2(x,rect.center().y+0.5),7.5,Color32::from_black_alpha(35));
    ui.painter().circle_filled(egui::pos2(x,rect.center().y),7.0,Color32::WHITE);
    response.clicked()
}
/// 设置页版式：标签列宽、开关尺寸、控件与卡片右边缘之间的固定留白。
pub(crate) const SETTINGS_LABEL_W: f32 = 80.0;
pub(crate) const SETTINGS_SWITCH_W: f32 = 34.0;
const SETTINGS_ROW_GAP: f32 = 16.0;

fn setting_row_text(ui:&mut egui::Ui,title:&str,description:&str,width:f32){
    let ctx=&ui.ctx().clone();
    ui.vertical(|ui|{
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y=2.0;
        ui.add(egui::Label::new(egui::RichText::new(title).size(13.0).color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41)))).wrap());
        if !description.is_empty(){ui.add(egui::Label::new(egui::RichText::new(description).size(11.5).color(settings_color(ctx,Color32::from_gray(185),Color32::from_gray(82)))).wrap());}
    });
}

/// 开关行：左侧标题 + 说明（宽度固定、自动换行），右侧开关，长说明也不会把开关挤出卡片。
pub(crate) fn setting_row(ui:&mut egui::Ui,title:&str,description:&str,value:&mut bool){
    ui.add_space(2.0);
    ui.horizontal(|ui|{
        let text_w=(ui.available_width()-SETTINGS_SWITCH_W-SETTINGS_ROW_GAP).max(120.0);
        setting_row_text(ui,title,description,text_w);
        // add_space 之后还会再插入一次 item_spacing.x，这里一并扣掉，开关才不会每行往外挤一点。
        ui.add_space((ui.available_width()-SETTINGS_SWITCH_W-ui.spacing().item_spacing.x).max(0.0));
        switch(ui,value);
    });
    ui.add_space(2.0);
}

/// 模块关闭时禁用常驻开关，圆点仍反映保存的偏好。
fn resident_setting_row(ui:&mut egui::Ui,title:&str,description:&str,module_on:bool,value:&mut bool){
    ui.add_enabled_ui(module_on,|ui|{
        setting_row(ui,title,if module_on {description}else{crate::tr!("功能页已关闭", "This feature is off")},value);
    });
}

pub(crate) const PAGE_VISIBILITY_ACTION_WIDTH: f32 = 92.0;

pub(crate) fn page_visibility_action(ui:&mut egui::Ui,on:bool,hidden:bool,can_disable:bool)->bool{
    let label=if hidden {crate::tr!("显示入口", "Show")} else if on {crate::tr!("关闭并隐藏", "Off & Hide")} else {crate::tr!("隐藏入口", "Hide")};
    let response=ui.add_enabled_ui(can_disable,|ui|{
        ui.add_sized([PAGE_VISIBILITY_ACTION_WIDTH,26.0],egui::Button::new(egui::RichText::new(label).size(12.0)).frame(false))
    }).inner.on_disabled_hover_text(crate::tr!("至少保留一个页面", "Keep at least one page"));
    if response.clicked() {ui.ctx().request_repaint();}
    response.clicked()
}

/// 设置页统一的分段选择器（灰色底框 + 选中块）。返回值为是否发生了切换。
pub(crate) fn settings_segmented<T:PartialEq+Copy>(ui:&mut egui::Ui,value:&mut T,options:&[(T,&str)],item_w:f32)->bool{
    let ctx=&ui.ctx().clone();
    let mut changed=false;
    egui::Frame::new().fill(settings_color(ctx,Color32::from_rgb(28,28,30),Color32::from_rgb(230,233,238)))
        .corner_radius(8.0).inner_margin(3).show(ui,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.spacing_mut().item_spacing.x=2.0;
                for (option,label) in options {
                    let selected=*value==*option;
                    let text_color=if selected{settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))}else{settings_color(ctx,Color32::from_gray(200),Color32::from_gray(70))};
                    let text=ui.painter().layout_no_wrap((*label).to_owned(),egui::FontId::proportional(12.0),text_color);
                    let button=egui::Button::new("")
                        .fill(if selected{settings_color(ctx,Color32::from_rgb(72,72,76),Color32::WHITE)}else{Color32::TRANSPARENT})
                        .stroke(egui::Stroke::NONE).corner_radius(6.0);
                    let width=item_w.max(text.size().x+20.0);
                    // 选中项浮起一点：浅色模式白底加淡阴影，深色模式更亮的底色加阴影。
                    let response=if selected {
                        egui::Frame::new().corner_radius(6.0).shadow(egui::Shadow{offset:[0,1],blur:4,spread:0,color:Color32::from_black_alpha(if ui.visuals().dark_mode{90}else{38})})
                            .show(ui,|ui|ui.add_sized([width,26.0],button)).inner
                    } else {ui.add_sized([width,26.0],button)};
                    response.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::Button,ui.is_enabled(),selected,*label));
                    // 混排时数字与汉字的字形高度不同，用可见字形中心对齐控件。
                    let center=response.rect.center();
                    let origin=egui::pos2(center.x-text.size().x/2.0,center.y-text.mesh_bounds.center().y);
                    ui.painter().galley(origin,text,text_color);
                    if response.clicked() && !selected {*value=*option;changed=true;}
                }
            });
        });
    changed
}

/// 选项行：标签列之后紧跟控件，同一卡片里所有控件左缘对齐成一条竖线。
pub(crate) fn settings_control_row_right(ui:&mut egui::Ui,title:&str,controls:impl FnOnce(&mut egui::Ui))->egui::Response{
    settings_control_row(ui,title,SETTINGS_LABEL_W,|ui|ui.horizontal(|ui|controls(ui)).response)
}

/// 设置项下方的说明文字。
fn island_size_slider(ui:&mut egui::Ui,value:&mut u32)->egui::Response {
    let id=ui.make_persistent_id("island-size-draft");
    let mut draft=ui.data(|d|d.get_temp::<u32>(id)).unwrap_or(*value);
    let response=ui.add(egui::Slider::new(&mut draft,crate::model::ISLAND_SIZE_MIN..=crate::model::ISLAND_SIZE_MAX)
        .step_by(crate::model::ISLAND_SIZE_STEP as f64).suffix("%"));
    if ui.input(|i|i.pointer.primary_down()) {
        if response.changed(){ui.data_mut(|d|d.insert_temp(id,draft));}
    }else{
        *value=crate::model::island_size_value(draft);
        ui.data_mut(|d|d.remove::<u32>(id));
    }
    response
}

pub(crate) fn settings_hint(ui:&mut egui::Ui,text:&str){
    let ctx=&ui.ctx().clone();
    ui.add(egui::Label::new(egui::RichText::new(text).size(11.5).color(settings_color(ctx,Color32::from_gray(170),Color32::from_gray(92)))).wrap());
}
pub(crate) fn settings_card(ui:&mut egui::Ui,add:impl FnOnce(&mut egui::Ui)) {
    let ctx=&ui.ctx().clone();
    let frame = egui::Frame::new().fill(settings_color(ctx,Color32::from_rgb(35,35,38),Color32::from_rgb(255,255,255)))
        .corner_radius(10.0).inner_margin(egui::Margin::symmetric(16,12));
    let mut card = frame.begin(ui);
    let content = &mut card.content_ui;
    let slot = settings_search_focus::is_active(ctx).then(|| content.painter().add(egui::Shape::Noop));
    content.set_min_width(content.available_width());
    content.spacing_mut().item_spacing.y = 8.0;
    add(content);
    if let Some(slot) = slot { settings_search_focus::card(content, frame, slot); }
    card.end(ui);
}

/// 卡片底部的「高级」折叠区：只放内容多的页面里不常改的项，默认收起。整条都可以点，右侧箭头表示展开状态。
pub(crate) fn settings_advanced(ui:&mut egui::Ui,id:&str,add:impl FnOnce(&mut egui::Ui)){
    let ctx=&ui.ctx().clone();
    let state=egui::Id::new(("settings-advanced",id));
    let mut open=ctx.data(|d|d.get_temp::<bool>(state)).unwrap_or(false);
    ui.add_space(2.0);
    let (rect,response)=ui.allocate_exact_size(egui::vec2(ui.available_width(),34.0),egui::Sense::click());
    if response.hovered(){ui.painter().rect_filled(rect.expand2(egui::vec2(6.0,0.0)),7.0,settings_color(ctx,Color32::from_rgb(44,44,48),Color32::from_rgb(242,244,247)));}
    let fg=settings_color(ctx,Color32::from_gray(205),Color32::from_gray(60));
    ui.painter().text(egui::pos2(rect.left(),rect.center().y),egui::Align2::LEFT_CENTER,crate::tr!("高级", "Advanced"),egui::FontId::proportional(13.0),fg);
    // 右侧箭头：收起朝右，展开朝下。
    let c=egui::pos2(rect.right()-10.0,rect.center().y);
    let pts=if open{vec![c+egui::vec2(-4.5,-2.0),c+egui::vec2(0.0,2.5),c+egui::vec2(4.5,-2.0)]}else{vec![c+egui::vec2(-2.0,-4.5),c+egui::vec2(2.5,0.0),c+egui::vec2(-2.0,4.5)]};
    ui.painter().add(egui::Shape::line(pts,egui::Stroke::new(1.6,fg)));
    if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){open=!open;ctx.data_mut(|d|d.insert_temp(state,open));}
    if open {
        ui.spacing_mut().item_spacing.y=8.0;
        add(ui);
    }
}
/// 状态小标签：「已开启」绿色，「已关闭」灰色；固定高度的胶囊，不随行高拉伸。
fn settings_state_chip(ui:&mut egui::Ui,on:bool){
    let ctx=&ui.ctx().clone();
    let (text,fg,bg)=if on{(crate::tr!("已开启", "On"),settings_color(ctx,Color32::from_rgb(127,214,155),Color32::from_rgb(29,122,60)),settings_color(ctx,Color32::from_rgb(28,51,36),Color32::from_rgb(227,244,232)))}
        else{(crate::tr!("已关闭", "Off"),settings_color(ctx,Color32::from_gray(160),Color32::from_gray(105)),settings_color(ctx,Color32::from_rgb(44,44,48),Color32::from_rgb(232,235,240)))};
    let galley=ui.painter().layout_no_wrap(text.into(),egui::FontId::proportional(11.5),fg);
    let (rect,_)=ui.allocate_exact_size(egui::vec2(galley.size().x+16.0,20.0),egui::Sense::hover());
    ui.painter().rect_filled(rect,10.0,bg);
    ui.painter().galley(rect.center()-galley.size()/2.0,galley,fg);
}
/// 设置页统一的控件样式（按钮、输入框、选中色）；设置页正文和弹窗共用。
pub(crate) fn settings_apply_style(ui:&mut egui::Ui){
    let ctx=&ui.ctx().clone();
    // 分割线：浅色模式用很淡的灰，深色模式略亮于卡片，不再是系统默认的粗灰线。
    ui.visuals_mut().widgets.noninteractive.bg_stroke=egui::Stroke::new(1.0,settings_color(ctx,Color32::from_rgb(52,52,57),Color32::from_rgb(233,235,240)));
    ui.spacing_mut().item_spacing.y=ui.spacing().item_spacing.y.max(5.0);
    ui.spacing_mut().item_spacing=egui::vec2(8.0,5.0);
    ui.spacing_mut().button_padding=egui::vec2(10.0,6.0);
    ui.style_mut().text_styles.insert(egui::TextStyle::Small,egui::FontId::proportional(12.0));
    ui.visuals_mut().override_text_color=Some(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41)));
    ui.visuals_mut().extreme_bg_color=settings_color(ctx,Color32::from_rgb(25,25,28),Color32::from_rgb(244,246,249));
    ui.visuals_mut().widgets.inactive.bg_fill=settings_color(ctx,Color32::from_rgb(50,50,54),Color32::from_rgb(228,231,236));
    ui.visuals_mut().widgets.hovered.bg_fill=settings_color(ctx,Color32::from_rgb(65,65,71),Color32::from_rgb(216,222,231));
    // 统一按钮：高度 28、圆角 7、内边距 12×5，无描边；默认按钮也套用这套样式。
    ui.spacing_mut().button_padding=egui::vec2(12.0,5.0);
    ui.spacing_mut().interact_size.y=28.0;
    {
        let fill=settings_color(ctx,Color32::from_rgb(50,50,54),Color32::from_rgb(228,231,236));
        let hover=settings_color(ctx,Color32::from_rgb(65,65,71),Color32::from_rgb(216,222,231));
        let widgets=&mut ui.visuals_mut().widgets;
        for (w,f) in [(&mut widgets.inactive,fill),(&mut widgets.hovered,hover),(&mut widgets.active,hover)] {
            w.corner_radius=egui::CornerRadius::same(7);
            w.weak_bg_fill=f;
            w.bg_stroke=egui::Stroke::NONE;
        }
    }
    ui.visuals_mut().selection.bg_fill=settings_color(ctx,Color32::from_rgb(45,105,165),Color32::from_rgb(209,226,248));
}
/// 设置页弹窗的外框：卡片底色、大圆角、细描边和阴影。
pub(crate) fn settings_modal_frame(ctx:&egui::Context)->egui::Frame{
    egui::Frame::new().fill(settings_color(ctx,Color32::from_rgb(36,36,40),Color32::WHITE)).corner_radius(14.0).inner_margin(egui::Margin::same(20))
        .stroke(egui::Stroke::new(1.0,settings_color(ctx,Color32::from_rgb(58,58,64),Color32::from_rgb(222,225,231))))
        .shadow(egui::Shadow{offset:[0,8],blur:28,spread:0,color:Color32::from_black_alpha(90)})
}
/// 弹窗标题栏：标题在左、关闭在右，下面一条分隔线。返回是否点了关闭。
pub(crate) fn settings_modal_title(ui:&mut egui::Ui,title:&str)->bool{
    let ctx=&ui.ctx().clone();
    let mut close=false;
    ui.horizontal(|ui|{
        ui.label(egui::RichText::new(title).size(16.0).strong().color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
            close=ui.add(egui::Button::new(egui::RichText::new("×").size(18.0)).frame(false)).on_hover_text(crate::tr!("关闭", "Close")).clicked();
        });
    });
    ui.add_space(4.0);settings_separator(ui);ui.add_space(6.0);
    close
}
/// 设置页分割线（样式由 settings_apply_style 统一设定）。
fn settings_separator(ui:&mut egui::Ui){ui.separator();}
/// 可点选的标签：开启时绿色底，关闭时描边灰字。
fn settings_toggle_chip(ui:&mut egui::Ui,text:&str,on:bool)->egui::Response{
    let ctx=&ui.ctx().clone();
    let label=text.to_string();
    let fg=if on{settings_color(ctx,Color32::from_rgb(127,214,155),Color32::from_rgb(29,122,60))}else{settings_color(ctx,Color32::from_gray(185),Color32::from_gray(80))};
    let fill=if on{settings_color(ctx,Color32::from_rgb(28,51,36),Color32::from_rgb(227,244,232))}else{Color32::TRANSPARENT};
    let stroke=if on{egui::Stroke::NONE}else{egui::Stroke::new(1.0,settings_color(ctx,Color32::from_rgb(60,60,66),Color32::from_rgb(214,218,225)))};
    ui.add(egui::Button::new(egui::RichText::new(label).size(12.0).color(fg)).fill(fill).stroke(stroke).corner_radius(13.0).min_size(egui::vec2(0.0,26.0)))
}
/// 功能页面对应的图标，与侧栏同一套。
/// 纹理缓存只按地址区分、不分尺寸：侧栏 23px 先加载后，36px 的卡片图标会被放大发糊，所以这里用独立地址。
fn settings_page_icon(page:usize)->egui::ImageSource<'static>{
    use crate::app::*;
    let (name,bytes):(&str,&'static [u8])=match page {
        MUSIC_PAGE=>("music",include_bytes!("../assets/settings-icons/system/music.svg")),
        FOCUS_PAGE=>("focus",include_bytes!("../assets/settings-icons/system/focus.svg")),
        WATER_PAGE=>("health",include_bytes!("../assets/settings-icons/system/health.svg")),
        SHELF_PAGE=>("shelf",include_bytes!("../assets/settings-icons/system/shelf.svg")),
        TODO_PAGE=>("tasks",include_bytes!("../assets/settings-icons/system/tasks.svg")),
        MAIL_PAGE=>("mail",include_bytes!("../assets/settings-icons/system/mail.svg")),
        QUOTA_PAGE=>("quota",include_bytes!("../assets/settings-icons/system/quota.svg")),
        CALENDAR_PAGE=>("calendar",include_bytes!("../assets/settings-icons/system/calendar.svg")),
        PERFORMANCE_PAGE=>("performance",include_bytes!("../assets/settings-icons/system/performance.svg")),
        BLUETOOTH_PAGE=>("wireless",include_bytes!("../assets/device-icons/bluetooth-linear.svg")),
        TIME_ISLAND_PAGE=>("time-island",include_bytes!("../assets/settings-icons/system/time-island.svg")),
        _=>("weather",include_bytes!("../assets/settings-icons/system/weather.svg")),
    };
    egui::ImageSource::Bytes{uri:format!("bytes://settings-header-{name}.svg").into(),bytes:bytes.into()}
}

fn paint_wireless_settings_icon(ui:&egui::Ui,rect:egui::Rect,icon:egui::ImageSource<'static>){
    ui.painter().rect_filled(rect,rect.width()*0.25,Color32::from_rgb(57,118,211));
    egui::Image::new(icon).paint_at(ui,rect.shrink(rect.width()*0.15));
}

/// 设置分页对应的功能模块（页面序号）；通用、外观、位置、消息提醒、关于、页面管理不属于任何模块。
pub(crate) fn settings_tab_module(tab:usize)->Option<usize>{
    use crate::app::*;
match tab {1=>Some(MUSIC_PAGE),2=>Some(FOCUS_PAGE),3=>Some(WATER_PAGE),4=>Some(TODO_PAGE),5=>Some(SHELF_PAGE),7=>Some(MAIL_PAGE),8=>Some(CALENDAR_PAGE),11=>Some(QUOTA_PAGE),12=>Some(WEATHER_PAGE),15=>Some(PERFORMANCE_PAGE),SETTINGS_TAB_WIRELESS=>Some(BLUETOOTH_PAGE),SETTINGS_TAB_TIME_ISLAND=>Some(TIME_ISLAND_PAGE),SETTINGS_TAB_TWOFA=>Some(TWOFA_PAGE),_=>None}
}

pub(crate) fn settings_label(ui:&mut egui::Ui,text:&str){
    let ctx=&ui.ctx().clone();
    ui.add_space(9.0);
    ui.label(egui::RichText::new(text).size(11.5).color(settings_color(ctx,Color32::from_gray(185),Color32::from_gray(70))));
    ui.add_space(2.0);
}
const SUPPORT_RECENT: &str = "support-recent";
const SUPPORT_WALL: &str = "support-wall";
const BUNDLED_SUPPORTERS: usize = 277;

fn about_sponsor(ui:&mut egui::Ui){
    let accent=settings_color(ui.ctx(),Color32::from_rgb(204,188,255),Color32::from_rgb(99,67,168));
    let tint=settings_color(ui.ctx(),Color32::from_rgb(56,47,77),Color32::from_rgb(240,235,255));
    settings_card(ui,|ui|{
        ui.horizontal(|ui|{
            ui.add(egui::Image::new(egui::include_image!("../assets/support/ai-membership.svg")).fit_to_exact_size(egui::vec2(40.0,40.0)));
            ui.add_space(2.0);
            let width=ui.available_width()-100.0-ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(egui::vec2(width,40.0),egui::Layout::top_down(egui::Align::Min).with_main_align(egui::Align::Center),|ui|{
                ui.spacing_mut().item_spacing.y=2.0;
                ui.label(egui::RichText::new(crate::tr!("AI会员订阅自助充值小站", "AI Subscription Top-ups")).size(16.0).strong());
                let hint=settings_color(ui.ctx(),Color32::from_gray(185),Color32::from_gray(85));
                ui.label(egui::RichText::new(crate::tr!("低价代充，友情赞助", "Low-cost top-ups · Sponsored")).size(12.0).color(hint));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let label=egui::RichText::new(crate::tr!("进入店铺 ↗", "Visit shop ↗")).size(13.0).color(accent);
                let button=egui::Button::new(label).fill(tint).corner_radius(8.0);
                let url="https://www.16688.com.cn/shop/S431810";
                if ui.add_sized([100.0,32.0],button).on_hover_text(url).clicked(){
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            });
        });
    });
}

fn support_author(ui:&mut egui::Ui, supporters: &mut crate::supporters::State){
    supporters.refresh(ui.ctx());
    let wall_id = egui::Id::new("support-author-wall");
    let wall=ui.ctx().data(|data|data.get_temp::<bool>(wall_id).unwrap_or(false));
    let id=egui::Id::new("support-author-open");
    let open=ui.ctx().data(|data|data.get_temp::<bool>(id).unwrap_or(false));
    if !wall && !open {
        about_sponsor(ui);
    }
    settings_label(ui,crate::tr!("支持作者", "Support the Developer"));
    settings_card(ui,|ui|{
    let snapshot = supporters.snapshot();
    if wall {
        release_support_image(ui.ctx(), SUPPORT_RECENT);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::tr!("感谢墙", "Supporters")).size(17.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.link(crate::tr!("← 返回", "← Back")).clicked() {
                    ui.ctx().data_mut(|data| data.insert_temp(wall_id, false));
                }
            });
        });
        ui.label(egui::RichText::new(crate::tr!("小唐的几款软件共用这面墙，按累计支持排序", "Ranked by total contributions across all apps")).size(11.0).weak());
        ui.add_space(4.0);
        let (version, bytes) = match snapshot {
            Some(data) => (data.version.as_str(), data.wall.as_ref()),
            None => ("bundled", include_bytes!("../assets/support/wall.webp").as_slice()),
        };
        add_support_image(ui, SUPPORT_WALL, version, bytes, egui::vec2(ui.available_width(), f32::INFINITY),
            crate::tr!("小唐的感谢墙", "Xiaotang supporters"));
        return;
    }
    release_support_image(ui.ctx(), SUPPORT_WALL);
    if !open {
        release_support_codes(ui.ctx());
        ui.spacing_mut().item_spacing.y=6.0;
    }
    let dark=ui.visuals().dark_mode;
    ui.scope(|ui|{
    if !open {
    egui::Frame::new().fill(if dark{Color32::from_rgb(42,37,53)}else{Color32::from_rgb(239,233,250)})
        .corner_radius(10.0).inner_margin(egui::Margin::symmetric(12,8)).show(ui,|ui|{
            let image_width=120.0;
            let text_width=(ui.available_width()-image_width-ui.spacing().item_spacing.x).max(0.0);
            ui.horizontal(|ui|{
                ui.allocate_ui_with_layout(egui::vec2(text_width,64.0),egui::Layout::top_down(egui::Align::Min).with_main_align(egui::Align::Center),|ui|{
                    ui.set_max_width(text_width);
                    ui.label(egui::RichText::new(crate::tr!("请小唐喝杯咖啡", "Buy Xiaotang a coffee")).size(19.0).strong());
                    ui.add(egui::Label::new(crate::tr!("岛仔陪你认真生活，你的支持，陪小唐把它慢慢做好。", "Your support helps Xiaotang keep improving Daozai.")).wrap());
                });
                ui.add(egui::Image::new(egui::include_image!("../assets/support/daozai-coffee.svg")).fit_to_exact_size(egui::vec2(image_width,62.5)));
            });
        });
    } else {
        ui.set_min_height(200.0);
        let ctx=ui.ctx().clone();
        // 只解码一次并裁出二维码区域，按实际显示像素缩小：原图解码后两张合计约 17MB，缩小后不到 1MB。
        let pixels=((180.0*ctx.pixels_per_point()).ceil() as u32).clamp(180,600);
        ui.columns(2,|columns|{
            for (i,(name,bytes,crop,color)) in [
                (crate::tr!("微信支付", "WeChat Pay"),include_bytes!("../assets/support/support-wechat-original.jpg").as_slice(),[330.0,370.0,600.0],Color32::from_rgb(5,160,80)),
                (crate::tr!("支付宝", "Alipay"),include_bytes!("../assets/support/support-alipay-original.jpg").as_slice(),[200.0,660.0,860.0],Color32::from_rgb(22,120,255)),
            ].into_iter().enumerate(){
                let texture_id=egui::Id::new(("support-author-qr",i));
                let texture=ctx.data_mut(|data|data.get_temp::<egui::TextureHandle>(texture_id)).filter(|texture|texture.size()==[pixels as usize;2]).unwrap_or_else(||{
                    let image=support_code_image(bytes,crop,pixels);
                    let texture=ctx.load_texture(name,image,egui::TextureOptions::LINEAR);
                    ctx.data_mut(|data|data.insert_temp(texture_id,texture.clone()));texture
                });
                let uv=egui::Rect::from_min_max(egui::pos2(0.0,0.0),egui::pos2(1.0,1.0));
                columns[i].vertical_centered(|ui|{
                    ui.label(egui::RichText::new(name).color(color).strong());
                    let side=ui.available_width().min(156.0);
                    ui.add(egui::Image::new((texture.id(),egui::vec2(side,side))).uv(uv));
                    ui.label(egui::RichText::new(if i==0{crate::tr!("打开微信扫一扫", "Scan in WeChat")}else{crate::tr!("打开支付宝扫一扫", "Scan in Alipay")}).size(11.0));
                });
            }
        });
    }
    });
    let button=egui::Button::new(egui::RichText::new(if open{crate::tr!("返回", "Back")}else{crate::tr!("请喝咖啡 · 支持作者", "Buy the developer a coffee")}).color(Color32::from_rgb(33,27,51)))
        .fill(Color32::from_rgb(182,163,245)).corner_radius(8.0);
    if ui.add_sized([ui.available_width(),32.0],button).clicked(){
        ui.ctx().data_mut(|data|data.insert_temp(id,!open));
    }
    if open {ui.add_space(4.0);}
    ui.label(egui::RichText::new(crate::tr!("完全自愿 · 感谢每一份支持 · 不影响功能使用", "Contributions are optional. Thank you for your support.")).size(11.0).color(ui.visuals().weak_text_color()));
    if !open {
        ui.separator();
        let count = snapshot.map_or(BUNDLED_SUPPORTERS, |data| data.count);
        ui.label(crate::tr!("已有 {count} 位朋友请小唐喝过咖啡", "{count} people have supported Xiaotang";));
        let view_wall = ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(crate::tr!("最近支持", "Recent Supporters")).size(11.0).weak());
            let (version, bytes) = match snapshot {
                Some(data) => (data.version.as_str(), data.recent.as_ref()),
                None => ("bundled", include_bytes!("../assets/support/recent.webp").as_slice()),
            };
            add_support_image(ui, SUPPORT_RECENT, version, bytes, egui::vec2(190.0, 29.0),
                crate::tr!("最近支持的朋友", "Recent supporters"));
            ui.link(crate::tr!("查看感谢墙 →", "View supporters →")).clicked()
        }).inner;
        if view_wall {
            ui.ctx().data_mut(|data| data.insert_temp(wall_id, true));
            supporters.refresh_on_open(ui.ctx());
        }
    } else {
        release_support_image(ui.ctx(), SUPPORT_RECENT);
    }
    });
}

type SupportTexture = (String, usize, egui::TextureHandle);

fn add_support_image(ui: &mut egui::Ui, key: &str, version: &str, bytes: &[u8], size: egui::Vec2, alt: &str) {
    let id = egui::Id::new(key);
    let limit = ui.input(|input| input.max_texture_side);
    let cached = ui.ctx().data(|data| data.get_temp::<SupportTexture>(id));
    let texture = match cached {
        Some((v, side, texture)) if v == version && side == limit => texture,
        _ => {
            let Ok(mut image) = image::load_from_memory(bytes) else { return };
            // 名单较长时只缩小显示用的贴图，保留原始缓存。
            if image.width().max(image.height()) as usize > limit {
                image = image.thumbnail(limit as u32, limit as u32);
            }
            let rgba = image.into_rgba8();
            let pixels = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba);
            let texture = ui.ctx().load_texture(key, pixels, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|data| data.insert_temp(id, (version.to_owned(), limit, texture.clone())));
            texture
        }
    };
    ui.add(egui::Image::new(&texture).fit_to_original_size(1.0).max_size(size).alt_text(alt));
}

fn release_support_image(ctx: &egui::Context, key: &str) {
    ctx.data_mut(|data| data.remove::<SupportTexture>(egui::Id::new(key)));
}

fn release_support_images(ctx: &egui::Context) {
    release_support_image(ctx, SUPPORT_RECENT);
    release_support_image(ctx, SUPPORT_WALL);
}

pub(crate) fn settings_control_row(ui:&mut egui::Ui,title:&str,label_width:f32,controls:impl FnOnce(&mut egui::Ui)->egui::Response)->egui::Response{
    ui.horizontal(|ui|{
        // 同一张卡片里的控件左缘对齐：标签列至少 SETTINGS_LABEL_W。
        let (label_rect,_)=ui.allocate_exact_size(egui::vec2(label_width.max(SETTINGS_LABEL_W),30.0),egui::Sense::hover());
        let content=controls(ui);
        // 无标题的续行仍占用标签列。空字形没有可用的中心坐标。
        if title.trim().is_empty(){return content;}
        let color=ui.visuals().text_color();
        let text=ui.painter().layout_no_wrap(title.to_owned(),egui::TextStyle::Body.resolve(ui.style()),color);
        ui.painter().galley(egui::pos2(label_rect.left(),content.rect.center().y-text.mesh_bounds.center().y),text,color);
        content
    }).inner
}
fn shortcut_control(ui: &mut egui::Ui, value: &mut String, example: &str, clear_label: Option<&str>) {
    use crate::model::KeyCombination;
    ui.push_id(example, |ui| {
        let state_id = ui.id().with("recorder");
        let manual_id = ui.id().with("manual");
        let active = ui.data(|d| d.get_temp::<egui::Id>(state_id));
        let mut manual = ui.data(|d| d.get_temp::<bool>(manual_id)).unwrap_or_default();
        let recording = active.is_some_and(|id| ui.memory(|m| m.has_focus(id)))
            && ui.input(|i| i.focused);
        if active.is_some() && !recording {
            ui.data_mut(|d| d.remove::<egui::Id>(state_id));
        }

        let mut clear = false;
        let response = settings_control_row(ui, crate::tr!("组合键", "Shortcut"), SETTINGS_LABEL_W, |ui| {
            let caption = if recording {
                crate::tr!("请按下组合键", "Press shortcut")
            } else if value.is_empty() {
                crate::tr!("点击设置", "Click to set")
            } else {
                value.as_str()
            };
            let mut button = egui::Button::new(caption).min_size(egui::vec2(138.0, 26.0));
            if recording {
                button = button.stroke(ui.visuals().selection.stroke);
            }
            let r = ui.add(button);
            if let Some(label) = clear_label.filter(|_| !value.is_empty()) {
                clear = ui.small_button("×").on_hover_text(label).clicked();
            }
            r
        });
        let mut stop = active.is_some() && !recording;
        if recording {
            let outside_click = ui.input(|i| {
                i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| response.rect.contains(p))
            });
            if outside_click {
                stop = true;
            } else {
                let event = ui.input(|i| i.events.iter().rev().find_map(|event| match event {
                    egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                }));
                if let Some((key, modifiers)) = event {
                    let key_name = key.name();
                    let mut parts = Vec::with_capacity(4);
                    if modifiers.ctrl { parts.push("Ctrl"); }
                    if modifiers.alt { parts.push("Alt"); }
                    if modifiers.shift { parts.push("Shift"); }
                    parts.push(key_name);
                    let candidate = parts.join("+");
                    if key == egui::Key::Escape || (!modifiers.mac_cmd && KeyCombination::parse(&candidate).is_some()) {
                        ui.input_mut(|i| i.consume_key(modifiers, key));
                        if key != egui::Key::Escape { *value = candidate; }
                        stop = true;
                    }
                }
            }
        } else if response.clicked() && !stop && !clear {
            response.request_focus();
            ui.data_mut(|d| d.insert_temp(state_id, response.id));
            ui.ctx().request_repaint();
        }
        if clear {
            value.clear();
            stop = true;
        }
        if stop {
            if let Some(id) = active { ui.memory_mut(|m| m.surrender_focus(id)); }
            ui.data_mut(|d| d.remove::<egui::Id>(state_id));
            ui.ctx().request_repaint();
        }
        settings_control_row(ui, "", SETTINGS_LABEL_W, |ui| {
            ui.horizontal(|ui| {
                let r = ui.small_button(if manual {
                    crate::tr!("收起手动输入", "Hide manual input")
                } else {
                    crate::tr!("手动输入", "Enter manually")
                });
                if r.clicked() {
                    manual = !manual;
                    ui.data_mut(|d| d.insert_temp(manual_id, manual));
                }
                if manual {
                    ui.add(egui::TextEdit::singleline(value).desired_width(124.0).char_limit(48)
                        .hint_text(example));
                }
                r
            }).inner
        });
    });
}

fn mail_connection_choice(ui: &mut egui::Ui, id_salt: impl std::hash::Hash, use_windows_proxy: &mut bool) -> bool {
    let before = *use_windows_proxy;
    let direct = crate::tr!("直连（默认）", "Direct (default)");
    let proxy = crate::tr!("使用 Windows 手动代理", "Use Windows manual proxy");
    settings_control_row(ui, crate::tr!("连接方式", "Connection"), 56.0, |ui| {
        egui::ComboBox::from_id_salt(id_salt).width(170.0)
            .selected_text(if before { proxy } else { direct })
            .show_ui(ui, |ui| {
                ui.selectable_value(use_windows_proxy, false, direct);
                ui.selectable_value(use_windows_proxy, true, proxy);
            }).response
    });
    *use_windows_proxy != before
}
fn setting_number<N:egui::emath::Numeric>(ui:&mut egui::Ui,title:&str,value:&mut N,min:N,max:N,suffix:&str,speed:f64)->bool{
    let mut changed=false;
    settings_control_row(ui,title,80.0,|ui|{
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
            ui.allocate_ui_with_layout(egui::vec2(140.0,30.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{
                changed=number_stepper(ui,value,min,max,suffix,N::from_f64(speed),76.0);
            });
        }).response
    });
    changed
}
fn number_stepper<N:egui::emath::Numeric>(ui:&mut egui::Ui,value:&mut N,min:N,max:N,suffix:&str,step:N,field_width:f32)->bool{
    let ctx=&ui.ctx().clone();
    let mut changed=false;
    ui.scope(|ui|{
        ui.spacing_mut().item_spacing.x=6.0;
        ui.spacing_mut().button_padding=egui::vec2(4.0,2.0);
        let button=|text|egui::Button::new(egui::RichText::new(text).size(16.0).color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))))
            .fill(settings_color(ctx,Color32::from_rgb(48,48,51),Color32::from_rgb(229,232,238))).stroke(egui::Stroke::NONE).corner_radius(13.0);
        let decrease=ui.add_enabled(*value>min,button("−").min_size(egui::vec2(26.0,26.0))).on_hover_text(crate::tr!("减少", "Decrease"));
        if decrease.clicked(){
            *value=N::from_f64((value.to_f64()-step.to_f64()).max(min.to_f64()));changed=true;
        }
        let field=ui.add_sized([field_width,28.0],egui::DragValue::new(value).range(min..=max).speed(step.to_f64()).suffix(suffix).fixed_decimals(if N::INTEGRAL{0}else{2}));
        changed|=field.changed();
        if ui.add_enabled(*value<max,button("+").min_size(egui::vec2(26.0,26.0))).on_hover_text(crate::tr!("增加", "Increase")).clicked(){
            *value=N::from_f64((value.to_f64()+step.to_f64()).min(max.to_f64()));changed=true;
        }
    });
    changed
}
/// 时段行的宽度：两个加减器（−、输入框、+ 各间隔 6）加中间的「至」和两侧间距。
/// 区域刚好装下内容，靠右放置时右边缘就和单个加减器对齐。
const TIME_RANGE_HOURS_W:f32=(26.0+6.0+48.0+6.0+26.0)*2.0+8.0+13.0+8.0;
const TIME_RANGE_CLOCK_W:f32=(26.0+6.0+56.0+6.0+26.0)*2.0+8.0+13.0+8.0;
/// 时刻加减器（一天中的分钟数，15 分钟一档，跨午夜循环），中间可直接输入 12:30。
pub(crate) fn time_stepper(ui:&mut egui::Ui,value:&mut u32,id:&str)->bool{
    let ctx=&ui.ctx().clone();
    let mut changed=false;
    ui.push_id(id,|ui|{
        ui.spacing_mut().item_spacing.x=6.0;
        ui.spacing_mut().button_padding=egui::vec2(4.0,2.0);
        let button=|text|egui::Button::new(egui::RichText::new(text).size(16.0).color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))))
            .fill(settings_color(ctx,Color32::from_rgb(48,48,51),Color32::from_rgb(229,232,238))).stroke(egui::Stroke::NONE).corner_radius(13.0);
        if ui.add(button("−").min_size(egui::vec2(26.0,26.0))).on_hover_text(crate::tr!("提前 15 分钟", "15 minutes earlier")).clicked(){*value=(*value+1440-15)%1440;changed=true;}
        let field=ui.add_sized([56.0,28.0],egui::DragValue::new(value).range(0..=1439).speed(1.0)
            .custom_formatter(|v,_|{let m=v as u32;format!("{:02}:{:02}",m/60,m%60)})
            .custom_parser(|t|{let (h,m)=t.trim().split_once([':','：'])?;Some((h.parse::<u32>().ok()?.min(23)*60+m.parse::<u32>().ok()?.min(59)) as f64)}));
        changed|=field.changed();
        if ui.add(button("+").min_size(egui::vec2(26.0,26.0))).on_hover_text(crate::tr!("推后 15 分钟", "15 minutes later")).clicked(){*value=(*value+15)%1440;changed=true;}
    });
    changed
}
fn setting_choices(ui:&mut egui::Ui,title:&str,value:&mut u32,values:[u32;3],unit:&str){
    let labels=values.map(|v|format!("{v} {unit}"));
    let options:Vec<(u32,&str)>=values.iter().zip(labels.iter()).map(|(v,l)|(*v,l.as_str())).collect();
    settings_control_row_right(ui,title,|ui|{settings_segmented(ui,value,&options,62.0);});
}
/// 带文字档位的分段选项（例如「实时」）。数值和标签分开给，方便一档不是一个整数。
fn setting_choices_text(ui:&mut egui::Ui,title:&str,value:&mut u32,options:&[(u32,&str)],item_w:f32){
    settings_control_row_right(ui,title,|ui|{settings_segmented(ui,value,options,item_w);});
}
/// 设置页分页序号。岛上入口和测试按序号跳转。
pub(crate) const SETTINGS_TAB_APPEARANCE: usize = 13;
pub(crate) const SETTINGS_TAB_POSITION: usize = 14;
pub(crate) const SETTINGS_TAB_PAGES: usize = 10;
pub(crate) const SETTINGS_TAB_WIRELESS: usize = 16;
#[cfg_attr(not(feature="sdk-js"),allow(dead_code))]
pub(crate) const SETTINGS_TAB_PLUGINS: usize = 17;
#[cfg(feature="sdk-js")]
pub(crate) const SETTINGS_TAB_PLUGIN_DETAIL: usize = 18;
pub(crate) const SETTINGS_TAB_TIME_ISLAND: usize = 19;
/// 验证器页（本分支独有）：追加在上游所有分页之后，不占用插件页 17 / 18 与时光岛 19。
pub(crate) const SETTINGS_TAB_TWOFA: usize = 20;
/// 侧栏：一项就是一页，不再有页内子标签。专注与健康（2、3）、待办与置物（4、5）各合成一页；
/// 插件和关于固定在左下角，上方一条细线和功能页分开。
/// 第四列是这一项之前的分组标题。
fn settings_groups()->[(&'static str,usize,usize,&'static str);17 + cfg!(feature="sdk-js") as usize] {
    [
        (crate::tr!("通用", "General"),0,0,crate::tr!("岛仔", "Daozai")),
        (crate::tr!("外观", "Appearance"),SETTINGS_TAB_APPEARANCE,SETTINGS_TAB_APPEARANCE,""),
        (crate::tr!("位置", "Position"),SETTINGS_TAB_POSITION,SETTINGS_TAB_POSITION,""),
        (crate::tr!("页面管理", "Pages"),SETTINGS_TAB_PAGES,SETTINGS_TAB_PAGES,""),
        (crate::tr!("音乐", "Music"),1,1,crate::tr!("功能", "Features")),
        (crate::tr!("专注与健康", "Focus & Health"),2,3,""),
        (crate::tr!("待办与置物", "Tasks & Shelf"),4,5,""),
        (crate::tr!("消息提醒", "Notifications"),6,6,""),
        (crate::tr!("邮箱", "Mail"),7,7,""),
        (crate::tr!("日程", "Calendar"),8,8,""),
        (crate::tr!("AI 额度", "AI Usage"),11,11,""),
        (crate::tr!("天气", "Weather"),12,12,""),
        (crate::tr!("时光岛", "Time Isle"),SETTINGS_TAB_TIME_ISLAND,SETTINGS_TAB_TIME_ISLAND,""),
        (crate::tr!("系统性能", "Performance"),15,15,""),
        (crate::tr!("无线设备", "Wireless Devices"),SETTINGS_TAB_WIRELESS,SETTINGS_TAB_WIRELESS,""),
        (crate::tr!("验证器", "Two-factor"),SETTINGS_TAB_TWOFA,SETTINGS_TAB_TWOFA,""),
        #[cfg(feature="sdk-js")]
        (crate::tr!("插件", "Plugins"),SETTINGS_TAB_PLUGINS,SETTINGS_TAB_PLUGINS,""),
        (crate::tr!("关于", "About"),9,9,""),
    ]
}
const SETTINGS_BOTTOM_ROWS: usize = if cfg!(feature="sdk-js") { 2 } else { 1 };
/// 分页标题；合并页（3→2、5→4）显示合并后的名字。
fn settings_tab_title(tab:usize)->&'static str{
    settings_groups().iter().find(|(_,start,end,_)|(*start..=*end).contains(&tab)).map_or(crate::tr!("通用", "General"),|g|g.0)
}
#[cfg(test)]
pub(crate) fn settings_tab_group_for_tests(tab:usize)->&'static str{settings_tab_title(tab)}

type SettingsText = (&'static str, &'static str);
const NO_SEARCH_ALIAS: SettingsText = ("", "");
const LYRICS_SECTION: SettingsText = ("歌词", "Lyrics");
const ISLAND_LYRICS_LABEL: SettingsText = ("岛上歌词", "Lyrics on the Island");
const EXPANDED_LYRICS_LABEL: SettingsText = ("展开时显示歌词", "Lyrics in Expanded View");
const LYRICS_OFFSET_LABEL: SettingsText = ("时间偏移", "Timing Offset");
#[cfg(feature="sdk-js")]
const ISLAND_LYRIC_STYLE_LABEL: SettingsText = ("岛上歌词样式", "Island lyric styling");
#[cfg(feature="sdk-js")]
const EXPANDED_LYRIC_STYLE_LABEL: SettingsText = ("展开页歌词样式", "Expanded lyric styling");
const LUNCH_TIME_LABEL: SettingsText = ("午休时间", "Lunch Break");
const VERTICAL_POSITION_LABEL: SettingsText = ("上下位置", "Vertical");
const HORIZONTAL_POSITION_LABEL: SettingsText = ("水平位置", "Horizontal");
const TOP_BAR_PLACEMENT_LABEL: SettingsText = ("显示方式", "Placement");
const BACKGROUND_BLUR_LABEL: SettingsText = ("背景模糊", "Background Blur");
const WEATHER_AUTO_LOCATE_LABEL: SettingsText = ("自动定位", "Auto-detect");

const TIME_ISLE_SHORTCUT_LABEL: SettingsText = ("快捷入口", "Shortcut");
#[cfg(windows)]
pub(crate) const SHELF_API_URL_LABEL: SettingsText = ("服务地址", "API URL");
#[cfg(windows)]
pub(crate) const SHELF_API_MODEL_LABEL: SettingsText = ("模型", "Model");
#[cfg(windows)]
pub(crate) const SHELF_API_KEY_LABEL: SettingsText = ("API 密钥", "API key");

pub(crate) fn settings_text((chinese, english): SettingsText) -> &'static str {
    if crate::locale::is_english() { english } else { chinese }
}

// 每项是一个控件的标题和检索别名。只有标题参与显示。
pub(crate) fn settings_search_items(tab: usize) -> &'static [(Target, SettingsText, SettingsText)] {
    match tab {
        0 => &[
            (Target::Language, ("界面语言", "Language"), NO_SEARCH_ALIAS),
            #[cfg(windows)]
            (Target::TrayButton, ("在岛上显示托盘按钮", "Show tray button on the island"), NO_SEARCH_ALIAS),
            (Target::OfficeMode, ("工作台", "Workbench"), ("办公模式|办公|快捷输入|演示保护|共享屏幕|下班收尾|下班时间|日报", "Office mode|Quick input|Presentation guard|Screen sharing|Wrap up|Off work|Daily report")),
            #[cfg(windows)]
            (Target::OpenIsland, ("呼出岛仔", "Open Daozai"), ("快捷键|临时细线|临时隐藏", "Shortcut|Shortcuts|Toggle strip")),
            #[cfg(windows)]
            (Target::MouseThrough, ("鼠标穿透", "Mouse click-through"), NO_SEARCH_ALIAS),
            #[cfg(windows)]
            (Target::ClickThroughKey, ("鼠标穿透快捷键", "Click-through key"), NO_SEARCH_ALIAS),
            (Target::Theme, ("主题", "Theme"), ("设置页外观|深色模式|暗色模式|深色|暗色|浅色模式|亮色模式|浅色|亮色|跟随系统",
                "Settings Appearance|Dark mode|Light mode|Dark|Light|Follow system")),
            (Target::ClockTimeZone, ("时区", "Time Zone"), ("城市时间", "Timezone")),
            (Target::TimeFormat, ("时间制式", "Time Format"), ("12小时|24小时|12小时制|24小时制|12/24小时制|时钟", "12-hour|24-hour|12/24-hour|Clock")),
            (Target::TimeOfDay, ("时段文字", "Time of Day"), NO_SEARCH_ALIAS),
            (Target::ClockSeconds, ("显示秒数", "Show Seconds"), NO_SEARCH_ALIAS),
            (Target::ResidentDate, ("日期常驻", "Show Date"), ("农历", "Lunar calendar")),
            (Target::Autostart, ("开机启动", "Start with Windows"), ("开机自启|自启动|自启", "Auto start|Startup")),
            (Target::Fullscreen, ("全屏时隐藏", "Hide in Full Screen"), ("全屏隐藏", "Fullscreen|Hide in fullscreen")),
            (Target::FullscreenGame, ("游戏全屏防误触", "Full-Screen Game Protection"), NO_SEARCH_ALIAS),
            (Target::CaptureExclusion, ("在截图和录屏中隐藏岛仔", "Hide Daozai from Screen Capture"),
                ("截图隐藏|录屏隐藏|隐藏截图|隐藏录屏", "Hide from screenshots|Hide from screen recording")),
            (Target::ExpandSpeed, ("展开速度", "Expansion speed"), ("点击展开|悬停展开|细线呼出范围", "Click to expand|Hover|Strip hover area")),
            (Target::HoverSwitchPages, ("悬停切换页面", "Switch pages on hover"), ("鼠标悬浮|插件切换|悬浮切换", "Mouse hover|Page shortcuts|Plugin navigation")),
            (Target::AutoAvoid, ("自动避让", "Auto-avoid apps"), ("避让应用", "Auto avoid|Auto-avoid")),
        ],
        1 => &[
            (Target::IslandLyrics, ISLAND_LYRICS_LABEL, NO_SEARCH_ALIAS),
            (Target::ExpandedLyrics, EXPANDED_LYRICS_LABEL, NO_SEARCH_ALIAS),
            (Target::LyricsOffset, LYRICS_OFFSET_LABEL, ("歌词|歌词延迟|歌词偏移|歌词不同步", "Lyrics|Lyrics delay|Lyrics offset|Lyrics out of sync")),
            (Target::BrowserAudio, ("浏览器媒体", "Browser media"), ("网页播放|网页音乐|浏览器音乐","Web audio|Browser music")),
        ],
        2 => &[
            (Target::FocusTime, ("专注", "Focus"), ("番茄钟|番茄", "Pomodoro")),
            (Target::BreakTime, ("休息", "Break"), NO_SEARCH_ALIAS),
        ],
        3 => &[
            (Target::Hydration, ("喝水提醒", "Hydration Alerts"), ("饮水", "Drink Water")),
            (Target::WaterInterval, ("提醒间隔", "Interval"), ("喝水间隔|饮水间隔", "Hydration interval")),
            (Target::ServingSize, ("每次记录", "Serving Size"), ("每次饮水量", "")),
            (Target::WaterGoal, ("每日目标", "Daily Goal"), ("饮水目标|喝水目标", "Hydration goal")),
            (Target::StandUp, ("久坐提醒", "Stand-up Alerts"), NO_SEARCH_ALIAS),
            (Target::SittingLimit, ("久坐时长", "Sitting Limit"), NO_SEARCH_ALIAS),
            (Target::AlertHours, ("提醒时段", "Alert Hours"), NO_SEARCH_ALIAS),
            (Target::PauseAtLunch, ("午休不提醒", "Pause at Lunch"), NO_SEARCH_ALIAS),
            (Target::LunchTime, LUNCH_TIME_LABEL, NO_SEARCH_ALIAS),
        ],
        4 => &[
            (Target::SyncTasks, ("同步待办", "Sync Tasks"), NO_SEARCH_ALIAS),
            (Target::AutoSyncTasks, ("自动同步待办", "Auto Sync Tasks"), ("待办自动同步", "Task auto sync")),
        ],
        5 => &[
            (Target::ClipboardHistory, ("记录剪贴板", "Clipboard History"), ("剪贴板历史|粘贴板|粘贴板历史", "")),
            (Target::OpenClipboard, ("打开剪贴板", "Open Clipboard"), NO_SEARCH_ALIAS),
            #[cfg(windows)]
            (Target::ShelfApiUrl, SHELF_API_URL_LABEL, ("翻译|润色|自备 API|翻译与润色|翻译与润色 · 自备 API",
                "Translate|Translation|Polish|Polishing|Your API|Bring your own API|Translate & polish|Translate & polish · Your API")),
            #[cfg(windows)]
            (Target::ShelfApiModel, SHELF_API_MODEL_LABEL, NO_SEARCH_ALIAS),
            #[cfg(windows)]
            (Target::ShelfApiKey, SHELF_API_KEY_LABEL, NO_SEARCH_ALIAS),
        ],
        6 => &[
            (Target::EnableAlerts, ("提醒总开关", "Enable Alerts"), ("通知", "Notification alerts")),
            (Target::Delivery, ("提醒方式", "Delivery"), ("提示音|播放提示音|系统通知 + 声音", "Sound|Play Sound|Windows + Sound")),
            (Target::SystemStatus, ("系统状态", "System Status"), ("音量提示|音量", "Volume alerts|Volume")),
            (Target::InputLanguage, ("输入法切换提示", "Input Language Alerts"), NO_SEARCH_ALIAS),
            (Target::BluetoothConnections, ("蓝牙设备连接", "Bluetooth Connections"), NO_SEARCH_ALIAS),
            (Target::WeChat, ("微信", "WeChat"), ("微信提醒", "WeChat alerts")),
            (Target::WeCom, ("企业微信", "WeCom"), ("企业微信提醒", "WeChat Work")),
            (Target::Feishu, ("飞书", "Feishu"), NO_SEARCH_ALIAS),
            (Target::DingTalk, ("钉钉", "DingTalk"), NO_SEARCH_ALIAS),
            (Target::QqApps, ("QQ 与其他应用", "QQ and Other Apps"), NO_SEARCH_ALIAS),
            (Target::NotificationText, ("显示通知正文", "Show Notification Text"), ("通知时长|通知显示时长|外部通知时长","Notification duration|Banner duration")),
        ],
        7 => &[
            (Target::VerificationOnly, ("仅提醒验证码邮件", "Only Alert for Verification Codes"), NO_SEARCH_ALIAS),
            (Target::VerificationHighlight, ("验证码高亮", "Highlight Verification Codes"), NO_SEARCH_ALIAS),
            (Target::HiddenCodes, ("避让时弹出验证码", "Show Codes While Hidden"), NO_SEARCH_ALIAS),
            (Target::SyncMailChanges, ("同步邮件操作到邮箱", "Sync Mail Changes"), NO_SEARCH_ALIAS),
            (Target::HideCodes, ("验证码隐藏", "Hide Codes"), NO_SEARCH_ALIAS),
            (Target::MailCheckInterval, ("检查间隔", "Check Interval"), NO_SEARCH_ALIAS),
        ],
        8 => &[
            (Target::CalendarSync, ("自动同步", "Auto Sync"), ("日程自动同步|自动同步日程", "Calendar auto sync|Auto sync calendar")),
            (Target::MeetingLead, ("会议提前", "Alert Lead"), ("会议提醒", "Meeting alert")),
        ],
        9 => &[
            (Target::AutomaticUpdates, ("自动更新", "Automatic updates"), ("自动升级", "Auto update")),
            (Target::CheckUpdates, ("检查更新", "Check for updates"), ("手动检查更新", "Manual update check")),
        ],
        12 => &[
            (Target::WeatherSource, ("天气来源", "Weather source"), ("天气源", "Weather provider")),
            (Target::WeatherLocation, WEATHER_AUTO_LOCATE_LABEL, ("天气定位", "Weather location")),
        ],
        SETTINGS_TAB_APPEARANCE => &[
            (Target::Skin, ("皮肤", "Skin"), ("岛体外观|主题", "Island Appearance|Theme")),
            (Target::Blur, BACKGROUND_BLUR_LABEL, NO_SEARCH_ALIAS),
            (Target::IslandShape, ("形状", "Shape"), ("岛形", "Island shape")),
            (Target::IslandSize, ("大小", "Size"), ("岛仔大小", "Island size")),
            (Target::Minimal, ("极简刘海", "Minimal Mode"), ("极简模式", "")),
            (Target::Mascot, ("岛仔吉祥物", "Daozai Mascot"), NO_SEARCH_ALIAS),
        ],
        SETTINGS_TAB_POSITION => &[
            (Target::Display, ("显示屏", "Display"), ("显示器|屏幕|跟随主屏|跟随鼠标", "Monitor|Primary display|Follow mouse")),
            (Target::Dock, ("停靠", "Dock"), ("停靠边缘|任务栏|任务栏位置|任务栏停靠", "Dock edge|Taskbar|Taskbar Spot|Taskbar Dock")),
            (Target::VerticalPosition, VERTICAL_POSITION_LABEL, ("位置偏移", "Position offset")),
            (Target::HorizontalPosition, HORIZONTAL_POSITION_LABEL, ("位置偏移", "Position offset")),
            (Target::TopBar, ("顶栏适配", "Top Bar"), NO_SEARCH_ALIAS),
            (Target::TopBarPlacement, TOP_BAR_PLACEMENT_LABEL, ("避开顶栏|岛仔置顶", "Below Top Bar|Above Top Bar")),
        ],
        15 => &[
            (Target::Temperature, ("温度监测", "Temperature monitoring"), ("CPU温度|显卡温度", "CPU temperature|GPU temperature")),
            (Target::PerformanceResident, ("显示在岛上", "Show on the island"), ("性能常驻|常驻显示", "Persistent display")),
            (Target::PerformanceView, ("展开页", "Expanded page"), ("性能展开页", "Performance expanded page")),
        ],
        SETTINGS_TAB_WIRELESS => &[
            (Target::WirelessBattery, ("无线设备电量", "Wireless Battery Levels"), ("蓝牙|蓝牙电量", "Bluetooth|Bluetooth battery")),
            (Target::IslandAlerts, ("岛上提示", "Island Alerts"), ("电量提醒", "Battery Alerts")),
        ],
        SETTINGS_TAB_TIME_ISLAND => &[(Target::TimeIsleShortcut, TIME_ISLE_SHORTCUT_LABEL, NO_SEARCH_ALIAS)],
        _ => &[],
    }
}

#[cfg(test)]
pub(crate) fn settings_search_catalog_for_tests() -> Vec<(settings_search_focus::Focus, &'static str)> {
    settings_groups().into_iter().flat_map(|(_, page, end, _)| {
        (page..=end).flat_map(move |tab| settings_search_items(tab).iter().map(move |&(target, text, _)| {
            (settings_search_focus::Focus { page, tab, target, phase: settings_search_focus::Phase::Find }, settings_text(text))
        }))
    }).collect()
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum SettingsSearchRank {
    ExactPage,
    PagePrefix,
    PageSubstring,
    ExactControl,
    Prefix,
    Substring,
    Alias,
    Related,
}

fn settings_search_normalize(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

fn settings_search_matches_english_word_start(title: &str, normalized: &str, query: &str) -> bool {
    let mut chars = title.chars().peekable();
    let mut previous = '\0';
    let mut offset = 0;
    while let Some(ch) = chars.next() {
        if !ch.is_whitespace() {
            // Keep the original case and whitespace to recognize WeChat and AIUsage.
            let starts_camel_word = ch.is_ascii_uppercase()
                && (previous.is_ascii_lowercase()
                    || previous.is_ascii_uppercase() && chars.peek().is_some_and(char::is_ascii_lowercase));
            if (!previous.is_ascii_alphanumeric() || starts_camel_word)
                && normalized[offset..].starts_with(query)
            {
                return true;
            }
            offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        }
        previous = ch;
    }
    false
}

fn settings_search_title_rank(title: &str, query: &str) -> Option<SettingsSearchRank> {
    let normalized = settings_search_normalize(title);
    if normalized == query {
        Some(SettingsSearchRank::ExactControl)
    } else if query.chars().count() < 2 {
        None
    } else if normalized.starts_with(query) {
        Some(SettingsSearchRank::Prefix)
    } else if normalized.contains(query) && (!query.bytes().all(|ch| ch.is_ascii_alphabetic())
        || settings_search_matches_english_word_start(title, &normalized, query))
    {
        Some(SettingsSearchRank::Substring)
    } else {
        None
    }
}

fn settings_search_alias_matches(aliases: &str, query: &str) -> bool {
    query.chars().count() >= 2 && aliases.split('|').any(|alias| settings_search_normalize(alias) == query)
}

fn settings_search_control_rank(title: &str, aliases: &str, query: &str) -> Option<SettingsSearchRank> {
    settings_search_title_rank(title, query)
        .or_else(|| settings_search_alias_matches(aliases, query).then_some(SettingsSearchRank::Alias))
}

fn settings_search_page_rank(title: &str, query: &str) -> Option<SettingsSearchRank> {
    if query.strip_suffix("设置").or_else(|| query.strip_suffix("settings"))
        .is_some_and(|name| name == settings_search_normalize(title))
    {
        return Some(SettingsSearchRank::ExactPage);
    }
    settings_search_title_rank(title, query).map(|rank| {
        match rank {
            SettingsSearchRank::ExactControl => SettingsSearchRank::ExactPage,
            SettingsSearchRank::Prefix => SettingsSearchRank::PagePrefix,
            SettingsSearchRank::Substring => SettingsSearchRank::PageSubstring,
            _ => rank,
        }
    })
}

fn settings_search_terms_rank(
    title: &str, aliases: &str, page: &str, module: Option<&str>, merged: bool, terms: &[&str],
) -> Option<SettingsSearchRank> {
    if terms.len() < 2 || terms.iter().any(|term| term.chars().count() < 2) { return None; }
    let mut covered_by_alias = vec![false; terms.len()];
    for alias in aliases.split('|').filter(|a| !a.is_empty()).map(settings_search_normalize) {
        for start in 0..terms.len() {
            let mut rest = alias.as_str();
            for (end, term) in terms.iter().enumerate().skip(start) {
                let Some(remaining) = rest.strip_prefix(*term) else { break; };
                if remaining.is_empty() {
                    covered_by_alias[start..=end].fill(true);
                    break;
                }
                rest = remaining;
            }
        }
    }
    let mut rank = None;
    for (term, alias_match) in terms.iter().zip(covered_by_alias) {
        let hit = settings_search_title_rank(title, term)
            .or(alias_match.then_some(SettingsSearchRank::Alias));
        if let Some(hit) = hit {
            rank = Some(rank.map_or(hit, |previous: SettingsSearchRank| previous.max(hit)));
        } else {
            // On merged pages a partial group name must not act as another submodule's name.
            let page_matches = settings_search_page_rank(page, term)
                .is_some_and(|rank| !merged || rank == SettingsSearchRank::ExactPage);
            let module_matches = module.is_some_and(|module| settings_search_page_rank(module, term).is_some());
            if !page_matches && !module_matches { return None; }
        }
    }
    // Page context may explain some words, but at least one must describe this control.
    rank
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum SettingsSearchDestination {
    Builtin(usize, usize),
    #[cfg(feature="sdk-js")]
    Plugin(usize),
}

struct SettingsSearchResult<'a> {
    title: &'a str,
    page: Option<&'static str>,
    destination: SettingsSearchDestination,
    rank: SettingsSearchRank,
    target: Option<(usize, Target)>,
}

const SETTINGS_SEARCH_ICON_INSET: f32 = 9.5;
const SETTINGS_SEARCH_FIELD_ICON_X: f32 = 16.0;
const SETTINGS_SEARCH_FIELD_TEXT_X: f32 = 28.0;
const SETTINGS_SEARCH_FIELD_FONT: f32 = 12.0;
const SETTINGS_SEARCH_ICON_SIZE: f32 = 23.0;
const SETTINGS_SEARCH_LINE_HEIGHT: f32 = 17.0;
const SETTINGS_SEARCH_SUBTITLE_HEIGHT: f32 = 15.0;
const SETTINGS_SEARCH_SUBTITLE_GAP: f32 = 2.0;
const SETTINGS_SEARCH_ROW_PADDING: f32 = 4.5;
const SETTINGS_SEARCH_CONTENT_GAP: f32 = 12.0;

fn settings_search_text(text: &str, size: f32, line_height: f32, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(size), color);
    job.sections[0].format.line_height = Some(line_height);
    job
}

fn settings_search_box(ui: &mut egui::Ui, search: &mut String) -> bool {
    let (_, rect) = ui.allocate_space(egui::vec2(160.0, 28.0));
    let text_color = settings_color(ui.ctx(), Color32::from_gray(218), Color32::from_gray(60));
    let cursor_color = settings_color(ui.ctx(), Color32::from_gray(230), Color32::from_gray(50));
    // 底板要反映本帧的焦点，先占位，输入框处理完再上色。
    let plate = ui.painter().add(egui::Shape::Noop);
    let clear_rect = Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), egui::Vec2::splat(24.0));
    let text_rect = Rect::from_min_max(
        egui::pos2(rect.left() + SETTINGS_SEARCH_FIELD_TEXT_X - 2.0, rect.top()), egui::pos2(clear_rect.left(), rect.bottom()),
    );
    let background = ui.interact(rect, ui.make_persistent_id("settings-search-background"), egui::Sense::CLICK)
        .on_hover_cursor(egui::CursorIcon::Text);
    let mut editor = ui.new_child(egui::UiBuilder::new().max_rect(text_rect)
        .layout(egui::Layout::top_down(egui::Align::Min)));
    editor.set_clip_rect(text_rect.intersect(ui.clip_rect()));
    editor.visuals_mut().text_cursor.stroke = egui::Stroke::new(1.0, cursor_color);
    editor.visuals_mut().text_cursor.preview = false;
    let mut layout_query = |ui: &egui::Ui, text: &str, _width: f32| {
        ui.fonts(|fonts| fonts.layout_job(settings_search_text(text, SETTINGS_SEARCH_FIELD_FONT, SETTINGS_SEARCH_LINE_HEIGHT, text_color)))
    };
    let hint = settings_search_text(
        crate::tr!("搜索设置", "Search settings"), SETTINGS_SEARCH_FIELD_FONT, SETTINGS_SEARCH_LINE_HEIGHT,
        settings_color(ui.ctx(), Color32::from_gray(146), Color32::from_gray(122)),
    );
    let input = editor.add(egui::TextEdit::singleline(search)
        .id(ui.make_persistent_id("settings-search-input"))
        .frame(false)
        .margin(egui::Margin { left: 2, right: 0, top: 2, bottom: 2 })
        .min_size(text_rect.size())
        .vertical_align(egui::Align::Center)
        .cursor_height(17.0)
        .text_color(text_color)
        .font(egui::FontId::proportional(SETTINGS_SEARCH_FIELD_FONT))
        .layouter(&mut layout_query)
        .hint_text(hint));
    let focused = input.has_focus();
    let field_fill = if focused {
        settings_color(ui.ctx(), Color32::from_rgb(52,52,58), Color32::WHITE)
    } else if ui.rect_contains_pointer(rect) {
        settings_color(ui.ctx(), Color32::from_rgb(46,46,52), Color32::from_rgb(252,253,255))
    } else {
        settings_color(ui.ctx(), Color32::from_rgb(40,40,45), Color32::from_rgb(248,249,252))
    };
    ui.painter().set(plate, egui::Shape::rect_filled(rect, 7.0, field_fill));
    let icon_ink = if focused {
        settings_color(ui.ctx(), Color32::from_gray(218), Color32::from_gray(60))
    } else {
        settings_color(ui.ctx(), Color32::from_gray(146), Color32::from_gray(122))
    };
    let lens = egui::pos2(rect.left() + SETTINGS_SEARCH_FIELD_ICON_X - 1.0, rect.center().y - 1.0);
    let icon_stroke = egui::Stroke::new(1.3, icon_ink);
    ui.painter().circle_stroke(lens, 4.2, icon_stroke);
    ui.painter().line_segment([lens + egui::Vec2::splat(3.0), lens + egui::Vec2::splat(6.0)], icon_stroke);
    let mut cleared = false;
    if !search.is_empty() {
        let clear_label = crate::tr!("清空搜索", "Clear search");
        let clear = ui.interact(clear_rect, ui.make_persistent_id("settings-search-clear"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(clear_label);
        clear.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), clear_label));
        let ink = settings_color(ui.ctx(), Color32::from_gray(213), Color32::from_gray(64));
        let center = clear_rect.center();
        if clear.hovered() {
            ui.painter().circle_filled(center, 9.0, settings_color(ui.ctx(), Color32::from_rgb(72,72,79), Color32::from_rgb(226,230,237)));
        }
        let half = 3.6;
        for delta in [egui::vec2(half, half), egui::vec2(half, -half)] {
            ui.painter().line_segment([center - delta, center + delta], egui::Stroke::new(1.0, ink));
        }
        if clear.clicked() {
            search.clear();
            cleared = true;
        }
    }
    if cleared || background.clicked() {
        input.request_focus();
        ui.ctx().request_repaint();
    }
    ui.add_space(6.0);
    input.changed() || cleared
}

pub(crate) fn settings_sidebar_selected_color(ctx: &egui::Context) -> Color32 {
    settings_color(ctx, Color32::from_rgb(43,43,46), Color32::from_rgb(214,221,232))
}

fn paint_settings_sidebar_selection(ui: &egui::Ui, response: &egui::Response, selected: bool) {
    if selected || response.hovered() {
        let fill = if selected {
            settings_sidebar_selected_color(ui.ctx())
        } else {
            settings_color(ui.ctx(), Color32::from_rgb(30,30,33), Color32::from_rgb(225,230,238))
        };
        ui.painter().rect_filled(response.rect, 7.0, fill);
    }
}

fn paint_settings_sidebar_icon(ui: &egui::Ui, rect: egui::Rect, icon: egui::ImageSource<'static>, wireless: bool) {
    if wireless { paint_wireless_settings_icon(ui, rect, icon); }
    else { egui::Image::new(icon).paint_at(ui, rect); }
}

fn settings_search_row(
    ui: &mut egui::Ui, title: &str, page: Option<&str>, selected: bool,
    paint_icon: impl FnOnce(&egui::Ui, egui::Rect),
) -> egui::Response {
    let line_height = SETTINGS_SEARCH_ICON_SIZE.max(SETTINGS_SEARCH_LINE_HEIGHT);
    let content_height = if page.is_some() { line_height + SETTINGS_SEARCH_SUBTITLE_GAP + SETTINGS_SEARCH_SUBTITLE_HEIGHT }
        else { line_height };
    let height = content_height + 2.0 * SETTINGS_SEARCH_ROW_PADDING;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), selected,
        page.map_or_else(|| title.to_owned(), |page| format!("{title} — {page}"))));
    if !ui.is_rect_visible(rect) { return response; }
    let pointed = ui.rect_contains_pointer(rect);
    if selected || pointed {
        paint_settings_sidebar_selection(ui, &response, selected);
    }
    let content_top = rect.top() + SETTINGS_SEARCH_ROW_PADDING;
    let title_center = content_top + line_height / 2.0;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + SETTINGS_SEARCH_ICON_INSET + SETTINGS_SEARCH_ICON_SIZE / 2.0, title_center),
        egui::Vec2::splat(SETTINGS_SEARCH_ICON_SIZE),
    );
    paint_icon(ui, icon_rect);
    let x = rect.left() + 40.0;
    let width = (rect.right() - x - 6.0).max(0.0);
    let paint_text = |text: &str, y: f32, size, line_height, color| {
        let label = egui::WidgetText::from(settings_search_text(text, size, line_height, color));
        let galley = label.into_galley(ui, Some(egui::TextWrapMode::Truncate), width, egui::TextStyle::Body);
        let top = y - galley.size().y / 2.0;
        let elided = galley.elided;
        ui.painter().galley(egui::pos2(x, top), galley, color);
        elided
    };
    let foreground = settings_color(ui.ctx(), Color32::from_gray(225), Color32::from_gray(38));
    let elided = paint_text(title, title_center, 13.0, SETTINGS_SEARCH_LINE_HEIGHT, foreground);
    let page_elided = page.is_some_and(|page| {
        let muted = settings_color(ui.ctx(), Color32::from_gray(185), Color32::from_gray(125));
        let center = content_top + line_height + SETTINGS_SEARCH_SUBTITLE_GAP + SETTINGS_SEARCH_SUBTITLE_HEIGHT / 2.0;
        paint_text(page, center, 11.0, SETTINGS_SEARCH_SUBTITLE_HEIGHT, muted)
    });
    if !pointed { return response; }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if elided || page_elided {
        response.on_hover_text(page.map_or_else(|| title.to_owned(), |page| format!("{title}\n{page}")))
    } else { response }
}

fn settings_sidebar_row(
    ui: &mut egui::Ui, name: &str, icon: egui::ImageSource<'static>, row_h: f32,
    selected: bool, wireless: bool, plugin: Option<&str>,
    #[cfg(feature="sdk-js")] navigation_icon: Option<&crate::sdk_spike::local::NavigationIcon>,
) -> egui::Response {
    let ctx = ui.ctx().clone();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), name));
    paint_settings_sidebar_selection(ui, &response, selected);
    let icon_bg = egui::Rect::from_center_size(egui::pos2(rect.left()+21.0,rect.center().y),egui::vec2(23.0,23.0));
    if let Some(id) = plugin {
        settings_plugin_icon(ui, icon_bg, id, #[cfg(feature="sdk-js")] navigation_icon);
    }
    else { paint_settings_sidebar_icon(ui, icon_bg, icon, wireless); }
    let color = if selected {
        settings_color(&ctx, Color32::WHITE, Color32::from_rgb(30,34,41))
    } else {
        settings_color(&ctx, Color32::from_gray(225), Color32::from_gray(55))
    };
    let mut text_clip = rect.shrink2(egui::vec2(5.0,0.0));
    #[cfg(feature="sdk-js")]
    if plugin.is_some() {
        text_clip.max.x -= 38.0;
        crate::sdk_spike::local::sidebar_plugin_tag(ui, rect);
    }
    ui.painter().with_clip_rect(text_clip).text(
        egui::pos2(rect.left()+40.0,rect.center().y), egui::Align2::LEFT_CENTER, name,
        egui::FontId::proportional(13.0), color,
    );
    response
}

fn settings_plugin_icon(
    ui: &egui::Ui, rect: egui::Rect, id: &str,
    #[cfg(feature="sdk-js")] navigation_icon: Option<&crate::sdk_spike::local::NavigationIcon>,
) {
    let painter = ui.painter();
    #[cfg(feature="sdk-js")]
    if let Some(icon) = navigation_icon {
        let [r, g, b] = icon.background();
        painter.rect_filled(rect, 6.0, Color32::from_rgb(r, g, b));
        crate::plugin_canvas_ui::draw_navigation_icon(painter, rect, icon.commands(), Color32::WHITE);
        return;
    }
    let bg = match id {
        "daozai.notes" => Color32::from_rgb(181, 119, 37),
        "daozai.gold" => Color32::from_rgb(162, 114, 24),
        "daozai.live-pay" => Color32::from_rgb(34, 142, 101),
        "daozai.world-clock" => Color32::from_rgb(57, 126, 175),
        _ => Color32::from_rgb(102, 86, 171),
    };
    painter.rect_filled(rect, 6.0, bg);
    let at = |x, y| rect.min + egui::vec2(x, y);
    let stroke = egui::Stroke::new(1.3, Color32::WHITE);
    let line = |a, b| { painter.line_segment([a, b], stroke); };
    let box_outline = |a, b| {
        painter.rect_stroke(egui::Rect::from_min_max(a, b), 2.0, stroke, egui::StrokeKind::Inside);
    };
    match id {
        "daozai.notes" => {
            box_outline(at(6.0, 5.0), at(17.0, 18.0));
            line(at(9.0, 9.0), at(14.0, 9.0));
            line(at(9.0, 12.0), at(14.0, 12.0));
            line(at(9.0, 15.0), at(12.0, 15.0));
        }
        "daozai.gold" => {
            painter.add(egui::Shape::closed_line(vec![at(4.5, 15.5), at(7.5, 8.0),
                at(15.5, 8.0), at(18.5, 15.5)], stroke));
            line(at(9.0, 10.5), at(14.0, 10.5));
        }
        "daozai.live-pay" => {
            box_outline(at(4.5, 6.0), at(18.5, 17.0));
            painter.circle_stroke(rect.center(), 2.6, stroke);
        }
        "daozai.world-clock" => {
            let center = rect.center();
            painter.circle_stroke(center, 6.5, stroke);
            line(at(11.5, 7.5), center);
            line(center, at(14.5, 13.0));
        }
        _ => {
            box_outline(at(6.0, 6.0), at(17.0, 17.0));
            line(at(11.5, 9.0), at(11.5, 14.0));
            line(at(9.0, 11.5), at(14.0, 11.5));
        }
    }
}

fn calendar_account_inputs(ui: &mut egui::Ui, form: &mut crate::app::CalendarForm, tasks_only: bool) -> bool {
    let ctx = &ui.ctx().clone();
    let mut pasted = false;
    ui.add_space(7.0);
    ui.horizontal_top(|ui|{
        ui.allocate_ui_with_layout(egui::vec2(50.0,18.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{ui.set_min_size(egui::vec2(50.0,18.0));ui.label(egui::RichText::new(crate::tr!("服务器", "Server")).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));});
        if form.provider.custom_server(){
            ui.add_sized([ui.available_width(),22.0],egui::TextEdit::singleline(&mut form.server).vertical_align(egui::Align::Center)
                .hint_text(egui::RichText::new(form.provider.server_hint()).color(settings_color(ctx,Color32::from_gray(155),Color32::from_gray(100)))));
        }else{
            ui.add(egui::Label::new(egui::RichText::new(form.provider.server()).size(12.0).color(settings_color(ctx,Color32::from_gray(205),Color32::from_gray(55)))).wrap());
        }
    });
    settings_label(ui,crate::tr!("连接账号", "Connect Account"));
    ui.scope(|ui|{
        ui.visuals_mut().extreme_bg_color=settings_color(ctx,Color32::from_rgb(25,25,28),Color32::from_rgb(244,246,249));
        let input_width=(ui.available_width()-50.0-48.0-2.0*ui.spacing().item_spacing.x).max(80.0);
        ui.horizontal(|ui|{
            ui.allocate_ui_with_layout(egui::vec2(50.0,30.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{ui.set_min_size(egui::vec2(50.0,30.0));ui.label(egui::RichText::new(crate::tr!("用户名", "Username")).size(13.0).color(settings_color(ctx,Color32::from_gray(210),Color32::from_gray(55))));});
            let user=ui.add_sized([input_width,30.0],egui::TextEdit::singleline(&mut form.username).vertical_align(egui::Align::Center)
                .hint_text(egui::RichText::new(crate::tr!("输入用户名或粘贴账号信息", "Enter a username or paste account details")).color(settings_color(ctx,Color32::from_gray(155),Color32::from_gray(100)))));
            if user.changed(){
                if let Some((u,p))=crate::calendar::parse_paste(&form.username){
                    form.username=u;
                    form.password=p;
                    pasted = true;
                }
            }
        });
        ui.add_space(5.0);
        ui.horizontal(|ui|{
            ui.allocate_ui_with_layout(egui::vec2(50.0,30.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{ui.set_min_size(egui::vec2(50.0,30.0));ui.label(egui::RichText::new(crate::tr!("密码", "Password")).size(13.0).color(settings_color(ctx,Color32::from_gray(210),Color32::from_gray(55))));});
            ui.add_sized([input_width,30.0],egui::TextEdit::singleline(&mut form.password).vertical_align(egui::Align::Center)
                .password(!form.show).hint_text(egui::RichText::new(crate::tr!("输入平台生成的密码", "Enter the password generated by your provider")).color(settings_color(ctx,Color32::from_gray(155),Color32::from_gray(100)))));
            if ui.add_sized([48.0,30.0],egui::Button::new(if form.show{crate::tr!("隐藏", "Hide")}else{crate::tr!("显示", "Show")})).clicked(){form.show=!form.show;}
        });
    });
    ui.add_space(7.0);
    let guide=if form.guide_open{crate::tr!("如何获取用户名和密码？（点击收起）", "How do I get my username and password? ▴")}else{crate::tr!("如何获取用户名和密码？", "How do I get my username and password?")};
    if ui.link(egui::RichText::new(guide).color(settings_color(ctx,Color32::from_rgb(120,185,245),Color32::from_rgb(26,100,177)))).clicked(){form.guide_open=!form.guide_open;}
    if form.guide_open{
        ui.add_space(4.0);
        let mut steps = form.provider.guide();
        if tasks_only && form.provider == crate::calendar::Provider::Custom {
            steps[2] = crate::tr!("岛仔会查找账号里支持同步的待办清单", "Daozai looks for task lists that can sync");
        }
        for(i,step)in steps.iter().enumerate(){
            ui.label(egui::RichText::new(format!("{}. {}",i+1,step)).size(12.0).color(settings_color(ctx,Color32::from_gray(200),Color32::from_gray(55))));
        }
    }
    pasted
}

fn calendar_connection_input(form: &crate::app::CalendarForm) -> Result<crate::calendar::Config, String> {
    let server = if form.provider.custom_server() {
        Some(crate::calendar::normalize_server(&form.server).ok_or_else(|| crate::tr!(
            "请填写以 https:// 开头的 CalDAV 服务器地址",
            "Enter a CalDAV server URL starting with https://."
        ).to_owned())?)
    } else { None };
    let username = form.username.trim();
    if username.is_empty() {
        return Err(crate::tr!("请先填用户名", "Enter a username.").into());
    }
    if form.password.is_empty() {
        return Err(crate::tr!("请先填密码", "Enter a password.").into());
    }
    Ok(crate::calendar::Config { provider: form.provider, username: username.to_owned(), href: None, server })
}

fn calendar_test_button(ui: &mut egui::Ui, busy: bool) -> bool {
    let ctx = &ui.ctx().clone();
    let label = if busy { crate::tr!("正在测试连接…", "Testing connection…") } else { crate::tr!("测试并保存", "Test and Save") };
    let button = egui::Button::new(egui::RichText::new(label).size(13.0).strong().color(Color32::WHITE))
        .fill(if busy { settings_color(ctx, Color32::from_rgb(70,70,76), Color32::from_rgb(213,219,227)) } else { Color32::from_rgb(45,105,165) })
        .corner_radius(7.0);
    ui.add_enabled_ui(!busy, |ui| ui.add_sized([130.0,32.0],button)).inner.clicked()
}

impl App {
    fn task_calendar_settings(&mut self, ui: &mut egui::Ui) {
        use crate::calendar::Provider;
        let ctx = ui.ctx().clone();
        let dedicated = self.task_calendar_is_dedicated();
        let has_accounts = self.task_calendar_accounts().next().is_some();
        let busy = self.task_calendar_testing();
        settings_label(ui, crate::tr!("CalDAV 待办", "CalDAV Tasks"));
        settings_card(ui, |ui| {
            settings_search_focus::row(ui, Target::SyncTasks, |ui| setting_row(ui, crate::tr!("同步待办", "Sync Tasks"),
                crate::tr!("读取远端待办，在岛上标记为「只读」", "Show remote tasks on the island as read only"),
                &mut self.settings.calendar_read_tasks));
            ui.add_enabled_ui(self.settings.calendar_read_tasks && has_accounts, |ui| {
                settings_search_focus::row(ui, Target::AutoSyncTasks, |ui| setting_row(ui, crate::tr!("自动同步待办", "Auto Sync Tasks"),
                    crate::tr!("每 5 分钟更新一次，也可立即同步", "Refresh every 5 minutes, with manual sync available"),
                    &mut self.settings.calendar_tasks_auto_sync));
            });
            ui.separator();
            if has_accounts {
                let source = if dedicated { crate::tr!("待办专用账号", "Task-only Account") }
                    else { crate::tr!("复用已连接的日历账号", "Use Connected Calendar Accounts") };
                ui.label(source);
                for config in self.task_calendar_accounts() {
                    let provider = config.provider.label();
                    let user = &config.username;
                    let label = crate::tr!("{provider} · {user}", "{provider} · {user}";);
                    let state = self.task_calendar.feed(config);
                    let status = if !self.settings.calendar_read_tasks {
                        label
                    } else if let Some(batch) = state.and_then(|state| state.batch.as_ref()) {
                        let count = batch.tasks.len();
                        let issue = state.filter(|state| !state.error.is_empty()).map_or(batch.warning.as_str(), |state| state.error.as_str());
                        if issue.is_empty() { crate::tr!("{label} · 已读取 {count} 条待办", "{label} · {count} tasks read";) }
                        else { crate::tr!("{label} · 已读取 {count} 条待办 · {issue}", "{label} · {count} tasks read · {issue}";) }
                    } else if let Some(error) = state.map(|state| state.error.as_str()).filter(|error| !error.is_empty()) {
                        crate::tr!("{label} · {error}", "{label} · {error}";)
                    } else {
                        crate::tr!("{label} · 正在读取待办…", "{label} · Reading tasks…";)
                    };
                    settings_hint(ui, &status);
                }
            } else {
                settings_hint(ui, crate::tr!("连接 CalDAV 后即可同步待办", "Connect a CalDAV account to sync tasks"));
            }
            ui.horizontal_wrapped(|ui| {
                let connect = if dedicated { crate::tr!("更换待办账号", "Change Task Account") }
                    else { crate::tr!("连接待办专用账号", "Connect Task-only Account") };
                if ui.add_enabled(!busy, egui::Button::new(connect)).clicked() {
                    self.open_task_calendar_form();
                }
                if has_accounts && ui.add_enabled(self.settings.calendar_read_tasks,
                    egui::Button::new(crate::tr!("立即同步", "Sync Now"))).clicked()
                {
                    self.pending.push(Cmd::TaskCalendarSync);
                }
                if dedicated && ui.add_enabled(!busy, egui::Button::new(crate::tr!("断开待办账号", "Disconnect Task Account"))).clicked() {
                    self.disconnect_task_calendar();
                }
            });
            if !self.task_calendar.form.open && !self.task_calendar.note.is_empty() {
                settings_hint(ui, &self.task_calendar.note);
            }
        });
        if !self.task_calendar.form.open { return; }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("settings-task-caldav-add"))
            .frame(settings_modal_frame(&ctx)).backdrop_color(Color32::from_black_alpha(110))
            .show(&ctx, |ui| {
                ui.set_width(460.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                settings_apply_style(ui);
                close = settings_modal_title(ui, crate::tr!("连接待办 CalDAV", "Connect CalDAV Tasks"));
                let mut provider = self.task_calendar.form.provider;
                ui.add_enabled_ui(!busy, |ui| {
                    if settings_segmented(ui, &mut provider, &[
                        (Provider::Custom, Provider::Custom.label()),
                        (Provider::ICloud, Provider::ICloud.label()),
                        (Provider::Feishu, Provider::Feishu.label()),
                        (Provider::DingTalk, Provider::DingTalk.label()),
                    ], 104.0) {
                        let form = &mut self.task_calendar.form;
                        form.provider = provider;
                        form.server.clear();
                        form.username.clear();
                        form.password.clear();
                        form.show = false;
                    }
                    if calendar_account_inputs(ui, &mut self.task_calendar.form, true) {
                        self.task_calendar.note = crate::tr!("已从粘贴内容中填入用户名和密码", "Filled in the username and password from the pasted text").into();
                        self.task_calendar.note_error = false;
                    }
                });
                ui.add_space(9.0);
                if calendar_test_button(ui, busy) {
                    match calendar_connection_input(&self.task_calendar.form) {
                        Ok(config) => self.test_task_calendar(config, self.task_calendar.form.password.clone()),
                        Err(error) => { self.task_calendar.note = error; self.task_calendar.note_error = true; }
                    }
                }
                settings_hint(ui, crate::tr!("连接成功后，密码存入 Windows 凭据管理器。此账号仅用于待办。",
                    "The password is saved in Windows Credential Manager after connecting. This account is used for tasks."));
                if !self.task_calendar.note.is_empty() {
                    let color = if self.task_calendar.note_error {
                        settings_color(&ctx, Color32::from_rgb(255,125,125), Color32::from_rgb(184,34,34))
                    } else { settings_color(&ctx, Color32::from_gray(210), Color32::from_gray(55)) };
                    ui.add(egui::Label::new(egui::RichText::new(&self.task_calendar.note).color(color)).wrap());
                }
            });
        if close || modal.should_close() { self.close_task_calendar_form(); }
    }

    fn settings_tab_visible(&self, tab: usize) -> bool {
        settings_tab_module(tab).is_none_or(|page| !self.settings.hidden_settings_pages[page])
    }

    fn settings_group_visible(&self,start:usize,end:usize)->bool{
        (start..=end).any(|tab| self.settings_tab_visible(tab))
    }

    fn settings_search_page_alias(&self, start: usize, end: usize, query: &str) -> bool {
        (start..=end).filter(|&tab| self.settings_tab_visible(tab)).any(|tab| {
            let aliases = match tab {
                4 => crate::tr!("任务清单|到期提醒", "Task Lists|Due Alerts"),
                9 => crate::tr!("版本", "Version"),
                12 => crate::tr!("七日预报|天气预报", "Seven-day Forecast|Weather forecast"),
                15 => crate::tr!("CPU|GPU|处理器|显卡", "CPU|GPU|Processor|Graphics card"),
                _ => "",
            };
            settings_search_alias_matches(aliases, query)
        })
    }

    fn settings_search_control_visible(&self, label: SettingsText) -> bool {
        use crate::weather_source_ui::Provider;
        // Disabled rows are still drawn. Only gate rows missing from the destination page.
        match label {
            LUNCH_TIME_LABEL => self.settings.lunch_rest,
            VERTICAL_POSITION_LABEL => self.settings.dock.is_side(),
            HORIZONTAL_POSITION_LABEL => !self.settings.dock.is_side(),
            TOP_BAR_PLACEMENT_LABEL => self.settings.avoid_top_bar,
            BACKGROUND_BLUR_LABEL => self.effective_skin().is_glass(),
            WEATHER_AUTO_LOCATE_LABEL => self.weather_source.selected == Provider::OpenMeteo
                && self.weather_source.displayed == Provider::OpenMeteo,
            _ => true,
        }
    }

    fn settings_search_candidates<'a>(
        &self, query: &str,
        #[cfg(feature="sdk-js")] plugin_pages: &'a [(String, String)],
    ) -> Vec<SettingsSearchResult<'a>> {
        let terms: Vec<_> = query.split_whitespace().collect();
        let phrase = settings_search_normalize(query);
        let query = phrase.as_str();
        let mut rows = Vec::new();
        for (name, start, end, _) in settings_groups() {
            if !self.settings_group_visible(start, end) { continue; }
            let destination = SettingsSearchDestination::Builtin(start, end);
            let visible_tabs = (start..=end).filter(|&tab| self.settings_tab_visible(tab));
            let all_visible = visible_tabs.clone().count() == end - start + 1;
            // 半隐藏时仍可按侧栏全名搜索。部分词只匹配仍可见的子模块。
            let group_rank = settings_search_page_rank(name, query).filter(|rank| {
                *rank == SettingsSearchRank::ExactPage || all_visible
            });
            let modules: Vec<_> = visible_tabs.clone().filter_map(|tab| {
                let name = self.navigation_page_name(settings_tab_module(tab)?);
                Some((tab, settings_search_page_rank(name, query)?))
            }).collect();
            let page_rank = group_rank.into_iter().chain(modules.iter().map(|&(_, rank)| rank)).min();
            let related_group = group_rank == Some(SettingsSearchRank::ExactPage)
                || (group_rank.is_some() && modules.is_empty());
            let initial = rows.len();
            for tab in visible_tabs {
                let related = related_group || modules.iter().any(|&(module_tab, _)| module_tab == tab);
                let module = settings_tab_module(tab).map(|page| self.navigation_page_name(page));
                let mut add_control = |target, title, aliases| {
                    let rank = settings_search_control_rank(title, aliases, query)
                        .or_else(|| settings_search_terms_rank(title, aliases, name, module, start != end, &terms))
                        .or(related.then_some(SettingsSearchRank::Related));
                    if let Some(rank) = rank {
                        rows.push(SettingsSearchResult { title, page: Some(name), destination, rank, target: Some((tab, target)) });
                    }
                };
                for &(target, label, aliases) in settings_search_items(tab) {
                    if self.settings_search_control_visible(label) {
                        add_control(target, settings_text(label), settings_text(aliases));
                    }
                }
                #[cfg(feature="sdk-js")]
                if tab == 1 {
                    use crate::sdk_spike::local::appearance_assets::Kind;
                    for (target, title, visible) in [
                        (Target::LyricsPicker, Kind::Lyrics.label(), self.plugins.appearance_choices(Kind::Lyrics).next().is_some()),
                        (Target::IslandLyricStyle, settings_text(ISLAND_LYRIC_STYLE_LABEL), self.plugins.lyrics_surface(true).is_some()),
                        (Target::ExpandedLyricStyle, settings_text(EXPANDED_LYRIC_STYLE_LABEL), self.plugins.lyrics_surface(false).is_some()),
                    ] {
                        if visible { add_control(target, title, settings_text(LYRICS_SECTION)); }
                    }
                }
            }
            let rank = page_rank.or_else(|| {
                (rows.len() == initial && self.settings_search_page_alias(start, end, query))
                    .then_some(SettingsSearchRank::Alias)
            });
            if let Some(rank) = rank {
                rows.push(SettingsSearchResult { title: name, page: None, destination, rank, target: None });
            }
        }
        #[cfg(feature="sdk-js")]
        for (index, (id, name)) in plugin_pages.iter().enumerate() {
            if self.plugins.status_page_settings_hidden(id) { continue; }
            if let Some(rank) = settings_search_page_rank(name, query) {
                rows.push(SettingsSearchResult { title: name, page: None, destination: SettingsSearchDestination::Plugin(index), rank, target: None });
            }
        }
        // Exact aliases and title substrings share a tier. Keep row order within it.
        rows.sort_by_key(|row| if row.rank == SettingsSearchRank::Alias { SettingsSearchRank::Substring } else { row.rank });
        let mut seen = std::collections::HashSet::new();
        rows.retain(|row| seen.insert((row.destination, row.title)));
        rows
    }

    #[cfg(test)]
    pub(crate) fn settings_search_result_order_for_test(&self, query: &str) -> Vec<(String, Option<&'static str>)> {
        #[cfg(feature="sdk-js")]
        let plugin_pages: Vec<_> = self.plugins.standalone_settings_pages()
            .map(|(id, name)| (id.to_owned(), name.to_owned())).collect();
        self.settings_search_candidates(&query.trim().to_lowercase(), #[cfg(feature="sdk-js")] &plugin_pages)
            .into_iter().map(|row| (row.title.to_owned(), row.page)).collect()
    }

    #[cfg(test)]
    pub(crate) fn settings_search_has_target_for_tests(&self, label: &str, focus: settings_search_focus::Focus) -> bool {
        self.settings_search_candidates(&label.to_lowercase(), #[cfg(feature="sdk-js")] &[])
            .iter().any(|row| row.target == Some((focus.tab, focus.target))
                && matches!(row.destination, SettingsSearchDestination::Builtin(page, _) if page == focus.page))
    }

    fn settings_search_results(
        &mut self, ui: &mut egui::Ui, query: &str, query_changed: bool,
        #[cfg(feature="sdk-js")] plugin_pages: &[(String, String)],
    ) {
        let rows = self.settings_search_candidates(query, #[cfg(feature="sdk-js")] plugin_pages);
        if !rows.is_empty() {
            // 让首行的上留白也进入裁剪区，图标和文字仍从原位置开始。
            ui.add_space(-SETTINGS_SEARCH_ROW_PADDING);
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt("settings-search-results").auto_shrink([false, false]);
        if query_changed { scroll = scroll.vertical_scroll_offset(0.0); }
        scroll.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = SETTINGS_SEARCH_CONTENT_GAP - 2.0 * SETTINGS_SEARCH_ROW_PADDING;
                if rows.is_empty() {
                    let text_area = Rect::from_min_max(
                        ui.cursor().min + egui::vec2(SETTINGS_SEARCH_ICON_INSET, 0.0), ui.max_rect().max,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(text_area)
                        .layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
                        let label = settings_search_text(
                            crate::tr!("未找到匹配的设置", "No matching settings"),
                            13.0, SETTINGS_SEARCH_LINE_HEIGHT, Color32::from_gray(158),
                        );
                        ui.add(egui::Label::new(label).truncate());
                    });
                    return;
                }
                let mut clicked = None;
                for SettingsSearchResult { title, page, destination, target, .. } in rows {
                    let (id, response) = match destination {
                        SettingsSearchDestination::Builtin(start, end) => {
                            let id = ui.make_persistent_id((start, title, page));
                            let selected = self.settings_search_selection == Some(id) && (start..=end).contains(&self.settings_tab);
                            let response = ui.push_id(id, |ui| {
                                settings_search_row(ui, title, page, selected, |ui, rect| {
                                    paint_settings_sidebar_icon(ui, rect, self.settings_sidebar_builtin_icon(start), start == SETTINGS_TAB_WIRELESS);
                                })
                            }).inner;
                            (id, response)
                        }
                        #[cfg(feature="sdk-js")]
                        SettingsSearchDestination::Plugin(index) => {
                            let plugin_id = &plugin_pages[index].0;
                            let id = ui.make_persistent_id(("plugin", plugin_id));
                            let selected = self.settings_tab == SETTINGS_TAB_PLUGIN_DETAIL
                                && self.settings_plugin.as_ref() == Some(plugin_id)
                                && self.settings_search_selection == Some(id);
                            let response = ui.push_id(id, |ui| {
                                settings_search_row(ui, title, page, selected, |ui, rect| {
                                    settings_plugin_icon(ui, rect, plugin_id, self.plugins.navigation_icon(plugin_id));
                                })
                            }).inner;
                            (id, response)
                        }
                    };
                    if response.clicked()
                        && response.interact_pointer_pos().is_none_or(|pos| response.interact_rect.contains(pos))
                    {
                        clicked = Some((destination, id, target));
                    }
                }
                if let Some((destination, id, target)) = clicked {
                    self.settings_search_focus = None;
                    match destination {
                        SettingsSearchDestination::Builtin(start, _) => {
                            self.select_settings_tab(start);
                            self.settings_search_focus = target.map(|(tab, target)| settings_search_focus::Focus {
                                page: start, tab, target, phase: settings_search_focus::Phase::Find,
                            });
                        }
                        #[cfg(feature="sdk-js")]
                        SettingsSearchDestination::Plugin(index) => {
                            let plugin_id = &plugin_pages[index].0;
                            if self.settings_tab != SETTINGS_TAB_PLUGIN_DETAIL || self.settings_plugin.as_ref() != Some(plugin_id) {
                                self.open_plugin_settings(plugin_id);
                            }
                        }
                    }
                    self.settings_search_selection = Some(id);
                    ui.ctx().request_repaint();
                }
            });
    }

    fn select_settings_tab(&mut self, tab: usize) {
        self.settings_tab = tab;
        self.settings_search_focus = None;
        #[cfg(feature="sdk-js")]
        { self.settings_plugin = None; }
    }

    fn settings_sidebar_builtin_icon(&self, start: usize) -> egui::ImageSource<'static> {
        let icon = match start {
            SETTINGS_TAB_WIRELESS=>egui::include_image!("../assets/device-icons/bluetooth-linear.svg"),
            0=>egui::include_image!("../assets/settings-icons/system/general.svg"),
            11=>egui::include_image!("../assets/settings-icons/system/quota.svg"),
            10=>egui::include_image!("../assets/settings-icons/system/pages.svg"),
            1=>egui::include_image!("../assets/settings-icons/system/music.svg"),
            2=>egui::include_image!("../assets/settings-icons/system/focus.svg"),
            4=>egui::include_image!("../assets/settings-icons/system/tasks.svg"),
            6=>egui::include_image!("../assets/settings-icons/system/notifications.svg"),
            15=>egui::include_image!("../assets/settings-icons/system/performance.svg"),
            12=>egui::include_image!("../assets/settings-icons/system/weather.svg"),
            SETTINGS_TAB_TIME_ISLAND=>egui::include_image!("../assets/settings-icons/system/time-island.svg"),
            7=>egui::include_image!("../assets/settings-icons/system/mail.svg"),
            8=>egui::include_image!("../assets/settings-icons/system/calendar.svg"),
            SETTINGS_TAB_APPEARANCE=>egui::include_image!("../assets/settings-icons/system/appearance.svg"),
            SETTINGS_TAB_POSITION=>egui::include_image!("../assets/settings-icons/system/position.svg"),
            SETTINGS_TAB_TWOFA=>egui::include_image!("../assets/settings-icons/system/twofa.svg"),
            #[cfg(feature="sdk-js")]
            SETTINGS_TAB_PLUGINS=>egui::include_image!("../assets/settings-icons/system/shelf.svg"),
            _=>egui::include_image!("../assets/settings-icons/system/about.svg"),
        };
        #[cfg(feature="sdk-js")]
        let icon = settings_tab_module(start).and_then(|page|self.plugins.appearance_icon(page,true)).unwrap_or(icon);
        icon
    }

    fn settings_sidebar_builtin(
        &mut self, ui: &mut egui::Ui, (name, start, end): (&str, usize, usize),
        row_h: f32, row_gap: f32,
    ) {
        let icon = self.settings_sidebar_builtin_icon(start);
        let selected = (start..=end).contains(&self.settings_tab);
        let response = settings_sidebar_row(
            ui, name, icon, row_h, selected, start == SETTINGS_TAB_WIRELESS, None,
            #[cfg(feature="sdk-js")]
            None,
        );
        #[cfg(all(windows, feature="sdk-js"))]
        let opened_listings = start == SETTINGS_TAB_PLUGINS && self.plugins.sidebar_market_listings(ui, &response);
        #[cfg(not(all(windows, feature="sdk-js")))]
        let opened_listings = false;
        if opened_listings || (response.clicked() && !selected) {
            self.select_settings_tab(start);
        }
        ui.add_space(row_gap);
    }

    #[cfg(feature="sdk-js")]
    fn apply_settings_navigation(&mut self, route: crate::sdk_spike::local::SettingsNavigation) {
        use crate::sdk_spike::local::SettingsNavigation;
        match route {
            SettingsNavigation::Tab(tab) => self.select_settings_tab(tab),
            SettingsNavigation::Plugin(id) => self.open_plugin_settings(&id),
            SettingsNavigation::OpenStatus(id) => self.show_status_page(&id),
            SettingsNavigation::Mail => self.open_mail_plugin(),
        }
    }

    /// 功能页顶部卡片：名称、说明和开启状态。开关统一在「页面管理」；关闭时这里给出「开启」入口。
    /// 返回功能是否开启，调用方据此把下面的设置置灰。
    fn settings_feature_header(&mut self,ui:&mut egui::Ui,page:usize,description:&str,extra:impl FnOnce(&mut Self,&mut egui::Ui))->bool{
        let ctx=&ui.ctx().clone();
        let on=self.module_on(page);
        let (mut enable,mut open)=(false,false);
        settings_card(ui,|ui|{
            ui.horizontal(|ui|{
                let icon=settings_page_icon(page);
                #[cfg(feature="sdk-js")]
                let icon=self.plugins.appearance_icon(page,false).unwrap_or(icon);
                if page==crate::app::BLUETOOTH_PAGE {
                    let (rect,_)=ui.allocate_exact_size(egui::vec2(36.0,36.0),egui::Sense::hover());
                    paint_wireless_settings_icon(ui,rect,icon);
                }else{
                    ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(36.0,36.0)));
                }
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    // 每个功能卡片同一个位置：开着时「打开」跳到岛上对应页面，关着时「开启」。
                    if on {open=ui.button(crate::tr!("打开", "Open")).on_hover_text(crate::tr!("在岛上打开「{}」", "Open {} on the island"; self.navigation_page_name(page))).clicked();extra(self,ui);} else {enable=ui.button(crate::tr!("开启", "Enable")).clicked();}
                    settings_state_chip(ui,on);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min),|ui|{
                        ui.spacing_mut().item_spacing.y=2.0;
                        ui.label(egui::RichText::new(self.navigation_page_name(page)).size(15.0).strong().color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))));
                        ui.add(egui::Label::new(egui::RichText::new(description).size(11.5).color(settings_color(ctx,Color32::from_gray(175),Color32::from_gray(90)))).wrap());
                    });
                });
            });
            if !on {
                ui.label(egui::RichText::new(crate::tr!("「{}」已关闭，不会在后台同步或提醒", "{} is off. Background syncing and alerts are paused."; self.navigation_page_name(page))).size(12.0).color(settings_color(ctx,Color32::from_rgb(238,181,91),Color32::from_rgb(139,88,12))));
            }
        });
        if enable {self.set_page_visible(page,true);}
        if open {
            self.settings_open=false;
            if page==crate::app::CALENDAR_PAGE {self.open_calendar(None);}
            else {if page==crate::app::SHELF_PAGE {self.shelf_tab=0;} self.show_page(page);}
        }
        self.module_on(page)
    }
    pub fn settings_viewport_id() -> egui::ViewportId {
        egui::ViewportId::from_hash_of("daozai-settings")
    }

    fn close_settings_layout(&mut self,ctx:&egui::Context) {
        if !self.open {self.settings_snapshot = None;}
        if !self.window_layout().close() {return;}
        release_support_images(ctx);
        #[cfg(feature="sdk-js")]
        crate::sdk_spike::local::release_settings_covers(ctx);
        #[cfg(all(windows,feature="sdk-js"))]
        self.plugins.release_market_images();
    }

    pub fn settings_ui(&mut self,ctx:&egui::Context,autostart:impl Into<crate::model::AutostartState>){
        let autostart=autostart.into();
        // 设置弹窗独立于页面的灰显区域。模块关掉后撤下弹窗，避免继续操作。
        if !self.module_on(crate::app::MAIL_PAGE) {self.mail.form.open=false;}
        if !self.module_on(crate::app::CALENDAR_PAGE) {self.calendar.form.dismiss_add_dialog();}
        if self.task_calendar.form.open && (!self.settings_open || self.settings_tab != 4 || !self.module_on(crate::app::TODO_PAGE)) {
            self.close_task_calendar_form();
        }
        if !self.module_on(crate::app::QUOTA_PAGE)&&self.quota.connect_open {self.quota_close_connection();}
        if !self.settings_open{
            self.settings_search.clear();
            self.settings_search_selection = None;
            self.settings_search_focus = None;
            self.close_settings_layout(ctx);
            release_support_codes(ctx);
            self.music_picker.open=false;
            self.weather_source.close();
        }
        self.updates.poll(ctx);
        self.updates.dialog_ui(ctx);
        if !self.settings_open{return;}
        let id=Self::settings_viewport_id();
        let focus_requested=std::mem::take(&mut self.settings_focus_requested);
        let opening=self.window_layout().open();
        ctx.show_viewport_immediate(id,egui::ViewportBuilder::default().with_title(crate::tr!("岛仔设置", "Daozai Settings")).with_icon(theme::app_icon()).with_inner_size([690.0,560.0]).with_min_inner_size([600.0,450.0]).with_visible(false).with_active(false).with_window_level(egui::WindowLevel::Normal),|ctx,_|{
            let restored=opening && self.window_layout().restore(ctx);
            if !restored{self.window_layout().observe(ctx);}
            let dark=self.settings.settings_theme.dark(crate::settings_theme::system_dark(ctx));
            let original_style=ctx.style();
            let mut style=(*original_style).clone();
            style.visuals=if dark{egui::Visuals::dark()}else{egui::Visuals::light()};
            // 侧栏与正文之间的竖线、弹窗里的分隔线都用这条淡线；浅色模式不再是一条深灰粗线。
            // 侧栏边框已去掉，这里是唯一的一条：浅色模式一条淡线，深色模式不画线，靠两块底色区分。
            style.visuals.widgets.noninteractive.bg_stroke=if dark{egui::Stroke::NONE}else{egui::Stroke::new(1.0,Color32::from_rgb(226,229,234))};
            ctx.set_style(style);
            self.window_layout().apply_theme(ctx,dark);
            if self.settings.settings_theme==crate::settings_theme::SettingsTheme::System {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
            if focus_requested {
                // Glow 在首帧交换缓冲后执行窗口命令，避免先显示白色空窗口。
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            if ctx.input(|i|i.viewport().close_requested()){self.settings_open=false;self.settings_search_focus=None;self.quota_close_connection();self.calendar.form.dismiss_add_dialog();self.close_task_calendar_form();}
            self.sync_settings_snapshot();
            #[cfg(all(windows, feature="sdk-js"))]
            ctx.request_repaint_after(self.plugins.poll_market_listings());
            #[cfg(feature="sdk-js")]
            let plugin_pages: Vec<_> = self.plugins.standalone_settings_pages()
                .map(|(id, name)| (id.to_owned(), name.to_owned())).collect();
            #[cfg(not(feature="sdk-js"))]
            let plugin_pages: &[(String, String)] = &[];
            #[cfg(feature="sdk-js")]
            if self.settings_tab == SETTINGS_TAB_PLUGIN_DETAIL
                && !plugin_pages.iter().any(|(id, _)| self.settings_plugin.as_ref() == Some(id))
            {
                self.settings_tab = SETTINGS_TAB_PLUGINS;
                self.settings_plugin = None;
            }
            egui::SidePanel::left("settings-sidebar").resizable(false).exact_width(180.0).frame(egui::Frame::new().fill(settings_color(ctx,Color32::from_rgb(29,29,32),Color32::from_rgb(237,239,243))).stroke(egui::Stroke::NONE).inner_margin(egui::Margin::symmetric(10,12))).show(ctx,|ui|{
                ui.add_space(2.0);
                let query_changed = settings_search_box(ui, &mut self.settings_search);
                if query_changed {
                    self.settings_search_selection = None;
                    self.settings_search_focus = None;
                }
                let query = self.settings_search.trim().to_lowercase();
                if !query.is_empty() {
                    self.settings_search_results(ui, &query, query_changed, #[cfg(feature="sdk-js")] &plugin_pages);
                    return;
                }
                let groups = settings_groups();
                let builtin_rows=groups.iter().filter(|&&(_,start,end,_)|self.settings_group_visible(start,end)).count();
                #[cfg(feature="sdk-js")]
                let plugin_rows=plugin_pages.iter().filter(|(id,_)|!self.plugins.status_page_settings_hidden(id)).count();
                #[cfg(not(feature="sdk-js"))]
                let plugin_rows=0;
                let per=(ui.available_height()-80.0)/(builtin_rows+plugin_rows) as f32;
                // 23 点图标放在至少 26 点的行内，连同默认行距至少留 6 点，空间不足时滚动。
                let row_h=(per-6.0).clamp(26.0,32.0);
                let row_gap=(per-3.0-row_h).clamp(0.0,3.0);
                let (main, bottom) = groups.split_at(groups.len()-SETTINGS_BOTTOM_ROWS);
                let (general, features) = main.split_at(4);
                let builtin_order = self.settings.page_order;
                let plugin_order = self.settings.plugin_page_order.clone();
                let order = crate::model::ordered_pages(&builtin_order, &plugin_order, plugin_pages.iter().map(|(id, _)| id.as_str()));
                let footer_height = bottom.len() as f32*(row_h+row_gap+ui.spacing().item_spacing.y)+17.0;
                let main_height = (ui.available_height()-footer_height).max(0.0);
                egui::ScrollArea::vertical().id_salt("settings-sidebar-scroll").max_height(main_height)
                    .auto_shrink([false,false]).show(ui, |ui| {
                        let heading = |ui: &mut egui::Ui, label: &str, space| {
                            ui.add_space(space);
                            let color = settings_color(ui.ctx(), Color32::from_gray(150), Color32::from_gray(105));
                            ui.label(egui::RichText::new(label).size(11.0).color(color));
                            ui.add_space(3.0);
                        };
                        heading(ui, general[0].3, 2.0);
                        for &(name, start, end, _) in general {
                            if self.settings_group_visible(start,end) {
                                self.settings_sidebar_builtin(ui, (name, start, end), row_h, row_gap);
                            }
                        }
                        heading(ui, features[0].3, 8.0);
                        let mut shown = std::collections::HashSet::new();
                        for page in order {
                            match page {
                                crate::model::OrderedPage::Builtin(page) => {
                                    // 消息提醒没有岛上页面，在邮箱入口前显示。
                                    let tab = crate::app::PAGE_SETTINGS_TABS[page];
                                    for &(name, start, end, _) in features.iter().filter(|&&(_, start, end, _)| {
                                        (start..=end).contains(&tab) || (start == 6 && page == crate::app::MAIL_PAGE)
                                    }) {
                                        if shown.insert(start) {
                                            if self.settings_group_visible(start,end) {
                                                self.settings_sidebar_builtin(ui, (name, start, end), row_h, row_gap);
                                            }
                                        }
                                    }
                                }
                                crate::model::OrderedPage::Plugin(_plugin_id) => {
                                    #[cfg(feature="sdk-js")]
                                    {
                                        let Some((id, name)) = plugin_pages.iter().find(|(id, _)| id == _plugin_id) else { continue; };
                                        if self.plugins.status_page_settings_hidden(id) {continue;}
                                        let selected = self.settings_tab == SETTINGS_TAB_PLUGIN_DETAIL
                                            && self.settings_plugin.as_ref() == Some(id);
                                        let icon = egui::include_image!("../assets/settings-icons/system/shelf.svg");
                                        let response = ui.push_id(("plugin-settings-sidebar", id), |ui| {
                                            settings_sidebar_row(
                                                ui, name, icon, row_h, selected, false, Some(id),
                                                self.plugins.navigation_icon(id),
                                            ).on_hover_text(name)
                                        }).inner;
                                        if selected && focus_requested && !ui.clip_rect().contains_rect(response.rect) {
                                            response.scroll_to_me(Some(egui::Align::Center));
                                        }
                                        if response.clicked() && !selected { self.open_plugin_settings(id); }
                                        ui.add_space(row_gap);
                                    }
                                }
                            }
                        }
                    });
                ui.add_space(4.0);
                ui.painter().hline(ui.max_rect().x_range().shrink(4.0), ui.cursor().top(), egui::Stroke::new(1.0,
                    settings_color(ctx, Color32::from_rgb(46,46,51), Color32::from_rgb(218,222,229))));
                ui.add_space(9.0);
                for &(name, start, end, _) in bottom {
                    self.settings_sidebar_builtin(ui, (name, start, end), row_h, row_gap);
                }
            });
            egui::CentralPanel::default().frame(egui::Frame::new().fill(settings_color(ctx,Color32::from_rgb(25,25,27),Color32::from_rgb(246,247,249))).inner_margin(egui::Margin::symmetric(22,16))).show(ctx,|ui|{
                settings_apply_style(ui);
                #[cfg(feature="sdk-js")]
                let plugin = plugin_pages.iter().find(|(id, _)| {
                    self.settings_tab == SETTINGS_TAB_PLUGIN_DETAIL && self.settings_plugin.as_ref() == Some(id)
                });
                let title = settings_tab_title(self.settings_tab);
                #[cfg(feature="sdk-js")]
                let title = plugin.map_or(title, |(_, name)| name.as_str());
                ui.horizontal(|ui|{
                    let label = egui::RichText::new(title).size(18.0).strong()
                        .color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41)));
                    #[cfg(feature="sdk-js")]
                    if let Some((id, _)) = plugin {
                        let can_open = self.plugins.status_pages().any(|(page, _)| page == id);
                        let title_width = (ui.available_width() - if can_open { 106.0 } else { 0.0 }).max(90.0);
                        ui.allocate_ui_with_layout(egui::vec2(title_width, 24.0),
                            egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.scope(|ui| {
                                    ui.set_max_width((title_width - 58.0).max(20.0));
                                    ui.add(egui::Label::new(label).truncate()).on_hover_text(title);
                                });
                                crate::sdk_spike::local::plugin_tag(ui);
                            });
                        if can_open {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(crate::tr!("打开功能页", "Open Page")).clicked() {
                                    self.settings_open = false;
                                    self.show_status_page(id);
                                }
                            });
                        }
                        return;
                    }
                    ui.label(label);
                    // 插件页：「集市 / 已安装」切换放在标题同一行的右侧。
                    #[cfg(feature="sdk-js")]
                    if self.settings_tab==SETTINGS_TAB_PLUGINS {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|self.plugins.header_tabs(ui));
                    }
                });
                ui.add_space(6.0);
                // 合并页：健康（3）并入专注（2），置物（4→5）并入待办，旧序号仍能打开对应页面。
                let tab=match self.settings_tab {3=>2,5=>4,t=>t};
                let focus = self.settings_search_focus.filter(|focus| focus.page == tab && self.settings_tab_visible(focus.tab));
                if focus.is_some_and(|f| matches!(f.target, Target::HideCodes | Target::MailCheckInterval)
                    && f.phase == settings_search_focus::Phase::Find) {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("settings-advanced", "settings-mail-advanced")), true));
                }
                if tab != 9 { release_support_images(ctx); }
                let scroll = egui::ScrollArea::vertical().auto_shrink([false,false])
                    .animated(!focus.is_some_and(|f| f.phase == settings_search_focus::Phase::Find));
                #[cfg(feature="sdk-js")]
                let scroll = if let Some((id, _)) = plugin { scroll.id_salt(("settings-plugin-scroll", id)) }
                    else { scroll.id_salt(("settings-scroll",tab)) };
                #[cfg(all(windows, feature="sdk-js"))]
                let scroll = if tab == SETTINGS_TAB_PLUGINS && plugin.is_none() {
                    scroll.id_salt(self.plugins.settings_scroll_id(ui))
                } else { scroll };
                #[cfg(not(feature="sdk-js"))]
                let scroll = scroll.id_salt(("settings-scroll",tab));
                let _scroll_output=scroll.show(ui,|ui|{
                    if let Some(focus) = focus { settings_search_focus::begin(ctx, focus, ui.clip_rect()); }
                    // 右侧给滚动条留出空隙，卡片和开关不会被它压住。
                    ui.set_width((ui.available_width()-12.0).max(240.0));
                    #[cfg(feature="sdk-js")]
                    if let Some((id, _)) = plugin {
                        self.plugins.standalone_settings(ui, id);
                        #[cfg(windows)]
                        if id == crate::christmas_desktop::PLUGIN_ID {
                            self.christmas_settings(ui);
                        }
                        return;
                    }
                    #[cfg(any(feature="sdk-js",feature="sdk-wasm"))]
                    if tab==4 {crate::sdk_spike::live_settings(ui);}
                    match tab {
                    15=>{
                        let on=self.settings_feature_header(ui,crate::app::PERFORMANCE_PAGE,crate::tr!("查看硬件负载和实时吞吐量", "Hardware load and throughput in real time"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|self.performance_settings(ui));
                    }
                    SETTINGS_TAB_WIRELESS=>{
                        let on=self.settings_feature_header(ui,crate::app::BLUETOOTH_PAGE,crate::tr!("查看蓝牙电量和 2.4G 接收器状态", "Bluetooth battery levels and 2.4 GHz receiver status"),|_,_|{});
                        #[cfg(all(windows,feature="sdk-js"))]
                        self.plugins.wireless_settings(ui, &self.wireless_enhancement, on, &self.wireless_devices);
                        ui.add_enabled_ui(on,|ui|{
                            settings_label(ui,crate::tr!("岛上常驻", "Always on the Island"));
                            settings_card(ui,|ui|{
                                settings_search_focus::row(ui, Target::WirelessBattery, |ui| resident_setting_row(ui,crate::tr!("无线设备电量", "Wireless Battery Levels"),
                                    crate::tr!("收起时显示耳机、鼠标等设备的电量，最多两台。台式机也可用",
                                        "When collapsed, show battery levels for up to two devices, such as headphones or a mouse. Works on desktops."),
                                    on,&mut self.settings.show_bluetooth));
                                if self.settings.show_bluetooth {
                                    settings_separator(ui);
                                    self.wireless_resident_settings(ui);
                                }
                            });
                            settings_label(ui,crate::tr!("电量提醒", "Battery Alerts"));
                            settings_card(ui,|ui|{
                                settings_search_focus::row(ui, Target::IslandAlerts, |ui| setting_row(ui,crate::tr!("岛上提示", "Island Alerts"),crate::tr!("接上电源、充满或电量偏低时提醒", "Show alerts when plugged in, fully charged, or low"),&mut self.settings.bluetooth_battery_notifications));
                            });
                        });
                    }
                    #[cfg(feature="sdk-js")]
                    SETTINGS_TAB_PLUGINS=>{
                        let on=self.module_on(crate::app::TODO_PAGE);
                        let calendar_on=self.module_on(crate::app::CALENDAR_PAGE);
                        let quota_on=self.quota_active();
                        if let Some(route)=self.plugins.manage(ui,on,calendar_on,quota_on,
                            #[cfg(all(windows,feature="sdk-material"))] self.material_active_id.as_deref().filter(|_| self.material_capture_forced),
                        ){self.apply_settings_navigation(route);}
                    }
                    12=>{
                        let on=self.settings_feature_header(ui,crate::app::WEATHER_PAGE,crate::tr!("当地天气与七日预报", "Local weather and a seven-day forecast"),|_,_|{});
                        ui.add_space(4.0);
                        ui.add_enabled_ui(on,|ui|self.weather_settings(ui));
                    }
                    SETTINGS_TAB_TIME_ISLAND=>{
                        use crate::app::{TIME_ISLAND_PAGE, WEATHER_PAGE, CALENDAR_PAGE, TODO_PAGE, PAGE_SETTINGS_TABS};
                        let on=self.settings_feature_header(ui,TIME_ISLAND_PAGE,crate::tr!("拖动时间轴，查看天气与安排", "Drag through forecasts and plans"),|_,_|{});
                        settings_label(ui,crate::tr!("关联功能", "Connected features"));
                        ui.add_enabled_ui(on,|ui|settings_card(ui,|ui|{
                            for (page,description) in [
                                (WEATHER_PAGE,crate::tr!("显示逐小时预报，关闭后仍有昼夜风景", "Show hourly forecasts. Day and night scenery stays visible when off.")),
                                (CALENDAR_PAGE,crate::tr!("查看未来 24 小时的日程，含全天安排", "See events in the next 24 hours, including all-day events")),
                                (TODO_PAGE,crate::tr!("查看未完成的待办，含未设提醒的事项", "See unfinished tasks, including those without reminders")),
                            ] {
                                if page!=WEATHER_PAGE {settings_separator(ui);}
                                ui.horizontal(|ui|{
                                    let text_width=ui.available_width()-140.0;
                                    setting_row_text(ui,self.navigation_page_name(page),description,text_width);
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                                        if ui.button(crate::tr!("设置 ›", "Settings ›")).clicked(){self.settings_tab=PAGE_SETTINGS_TABS[page];}
                                        settings_state_chip(ui,self.module_on(page));
                                    });
                                });
                            }
                            settings_hint(ui,crate::tr!("有多项安排时，点击岛上的日程或待办可展开列表。", "When several plans are available, click the event or task to see the list."));
                            settings_separator(ui);
                            let mut shortcut=self.settings.time_island_shortcut;
                            let hidden=crate::tr!("隐藏", "Hide");
                            let selected=match shortcut {
                                Some(page) if !self.module_on(page)=>crate::tr!("{}（已关闭）", "{} (Off)";self.navigation_page_name(page)),
                                Some(page)=>self.navigation_page_name(page).to_owned(),
                                None=>hidden.to_owned(),
                            };
                            settings_search_focus::row(ui, Target::TimeIsleShortcut, |ui| {
                                settings_control_row(ui,settings_text(TIME_ISLE_SHORTCUT_LABEL),SETTINGS_LABEL_W,|ui|{
                                    egui::ComboBox::from_id_salt("time-island-shortcut").width(170.0).selected_text(selected).show_ui(ui,|ui|{
                                        ui.selectable_value(&mut shortcut,None,hidden);
                                        for page in self.shortcut_pages() {
                                            ui.selectable_value(&mut shortcut,Some(page),self.navigation_page_name(page));
                                        }
                                    }).response
                                });
                                settings_hint(ui,crate::tr!("选择时光岛底部的快捷入口。所选页面关闭后，入口自动隐藏。", "Choose a shortcut for the bottom of Time Isle. It hides when the selected page is off."));
                            });
                            self.settings.time_island_shortcut=shortcut;
                        }));
                    }
                    11=>{
                        let on=self.settings_feature_header(ui,crate::app::QUOTA_PAGE,crate::tr!("每 3 分钟自动更新剩余额度", "Refresh remaining usage every 3 minutes"),|_,_|{});
                        ui.add_space(4.0);
                        ui.add_enabled_ui(on,|ui|{
                            self.quota_settings(ui);
                            #[cfg(feature="sdk-js")]
                            self.plugins.settings(ui,"quota",on);
                        });
                    }
                    SETTINGS_TAB_TWOFA=>{
                        self.twofa_settings(ui);
                    }
                    SETTINGS_TAB_PAGES=>{
                        ui.label(egui::RichText::new(crate::tr!("选择需要的页面和状态组件。", "Choose which pages and status items to show.")).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                        // 岛上显示：收起时的常驻内容在这里统一排序和开关；岛上歌词属于音乐的显示方式，在音乐页设置。
                        settings_label(ui,crate::tr!("岛上显示", "Island Display"));
                        settings_card(ui,|ui|{
                            self.resident_order_settings(ui);
                            ui.separator();
                            setting_row(ui,crate::tr!("时间", "Time"),crate::tr!("关闭后仍可在展开顶栏查看", "Time stays visible in the expanded header"),&mut self.settings.show_clock);
                            ui.separator();
                            setting_row(ui,crate::tr!("电脑电量", "Computer Battery"),
                                crate::tr!("显示电脑自带电池的电量，无电池时自动隐藏", "Show this computer’s battery level. Hidden if it has no battery."),
                                &mut self.settings.show_battery);
                            ui.separator();
                            resident_setting_row(ui,crate::tr!("天气", "Weather"),crate::tr!("天气图标和温度，点击打开天气页", "Show a weather icon and temperature. Click to open Weather."),
                                self.module_on(crate::app::WEATHER_PAGE),&mut self.settings.show_weather);
                            ui.separator();
                            resident_setting_row(ui,crate::tr!("无线设备电量", "Wireless Battery Levels"),
                                crate::tr!("收起时显示耳机、鼠标等设备的电量，最多两台。台式机也可用",
                                    "When collapsed, show battery levels for up to two devices, such as headphones or a mouse. Works on desktops."),
                                self.module_on(crate::app::BLUETOOTH_PAGE),&mut self.settings.show_bluetooth);
                            ui.separator();
                            ui.add_enabled_ui(self.module_on(crate::app::PERFORMANCE_PAGE),|ui|setting_row(ui,crate::tr!("系统性能", "Performance"),crate::tr!("点击常驻指标打开性能页", "Click a metric to open Performance"),&mut self.settings.show_performance));
                            ui.separator();
                            let before=self.quota.config.compact;
                            resident_setting_row(ui,crate::tr!("AI 额度", "AI Usage"),crate::tr!("在 AI 额度设置中拖动账号可调整显示顺序", "Drag accounts in AI Usage settings to change the display order"),
                                self.module_on(crate::app::QUOTA_PAGE),&mut self.quota.config.compact);
                            if before!=self.quota.config.compact {self.quota.config.save();}
                        });
                        #[cfg(feature="sdk-js")] self.plugins.settings(ui,"pages",true);
                        settings_label(ui,crate::tr!("功能页面", "Feature Pages"));
                        settings_card(ui,|ui|{
                            #[cfg(feature = "sdk-js")]
                            if self.plugins.page_shortcut_settings(ui,&mut self.settings.show_page_shortcuts,&mut self.settings.hide_page_arrows) {
                                ui.separator();
                            }
let descriptions:[&str;crate::app::PAGE_NAMES.len()]=[crate::tr!("播放控制与同步歌词", "Playback controls and synced lyrics"),crate::tr!("番茄钟与休息计时", "Pomodoro and break timers"),crate::tr!("喝水与久坐提醒", "Hydration and stand-up alerts"),crate::tr!("临时收纳文件位置", "Temporarily hold files"),crate::tr!("任务清单与到期提醒", "Task lists and due alerts"),crate::tr!("邮件摘要与验证码", "Mail summaries and verification codes"),crate::tr!("Agent 剩余额度和账号切换", "Remaining AI usage and account switching"),crate::tr!("月历、邮件邀请与工作日程", "Calendar, email invitations, and work events"),crate::tr!("当地天气与七日预报", "Local weather and a seven-day forecast"),crate::tr!("处理器、显卡、内存、网络与磁盘", "CPU, GPU, memory, network, and disk"),crate::tr!("蓝牙设备连接状态与多来源电量", "Bluetooth connection status and battery levels"),crate::tr!("拖动时间轴，查看天气与安排", "Drag through forecasts and plans"),crate::tr!("日程、待办、文件和剪贴板放在一页", "Schedule, tasks, files and clipboard in one page"),crate::tr!("两步验证动态码，点击复制", "Two-factor codes. Click to copy.")];
                            settings_hint(ui,crate::tr!("拖动左侧手柄调整岛上顺序。关闭后暂停后台运行，保留已有数据。选择「关闭并隐藏」可从设置左栏收起入口，合并入口需隐藏组内所有功能。", "Drag the handles to reorder pages. Turning a feature off pauses it and keeps its data. To hide a group from the sidebar, hide all its features."));
                            use crate::model::OrderedPage;
                            #[derive(Clone)]
                            struct PageDrag(egui::Id);
                            #[cfg(feature = "sdk-js")]
                            let plugins: Vec<_> = self.plugins.independent_status_page_preferences()
                                .filter(|(_, _, enabled, _)| *enabled)
                                .map(|(id, _, _, _)| id.to_owned()).collect();
                            #[cfg(not(feature = "sdk-js"))]
                            let plugins: Vec<String> = Vec::new();
                            let builtin = self.settings.page_order;
                            let saved_plugins = self.settings.plugin_page_order.clone();
                            let mut order: Vec<_> = crate::model::ordered_pages(&builtin, &saved_plugins, plugins.iter().map(String::as_str)).collect();
                            let rows: Vec<_> = order.iter().copied().enumerate().filter(|(_, page)| match page {
                                OrderedPage::Builtin(_) => true,
                                OrderedPage::Plugin(id) => plugins.iter().any(|installed| installed == id),
                            }).collect();
                            let drag_index = |payload: &PageDrag| rows.iter().find_map(|(index, page)| {
                                (egui::Id::new(page) == payload.0).then_some(*index)
                            });
                            let mut movement=None;
                            let mut jump=None;
                            let row_w=ui.available_width();
                            for (row_index, &(index, page)) in rows.iter().enumerate() {
                                if row_index > 0 {ui.separator();}
                                let row=ui.push_id(("page-order",page),|ui|ui.horizontal(|ui|{
                                    ui.set_max_width(row_w);
                                    let (rect,handle)=ui.allocate_exact_size(egui::vec2(20.0,40.0),egui::Sense::drag());
                                    for x in [-3.0,3.0] {for y in [-6.0,0.0,6.0] {
                                        ui.painter().circle_filled(rect.center()+egui::vec2(x,y),1.4,settings_color(ctx,Color32::from_gray(155),Color32::from_gray(100)));
                                    }}
                                    handle.on_hover_cursor(egui::CursorIcon::Grab).dnd_set_drag_payload(PageDrag(egui::Id::new(page)));
                                    match page {
                                        OrderedPage::Builtin(page) => {
                                            let mut visible=self.settings.visible_pages[page];
                                            let hidden=self.settings.hidden_settings_pages[page];
                                            let can_disable=!visible || self.settings.visible_pages.iter().filter(|enabled|**enabled).count()>1;
                                            let jump_w=if crate::locale::is_english() {68.0} else {58.0};
                                            let text_w=ui.available_width()-jump_w-SETTINGS_SWITCH_W-PAGE_VISIBILITY_ACTION_WIDTH-3.0*ui.spacing().item_spacing.x;
                                            setting_row_text(ui,self.navigation_page_name(page),descriptions[page],text_w);
                                            ui.add_enabled_ui(can_disable,|ui|switch(ui,&mut visible));
                                            let change_hidden=page_visibility_action(ui,visible,hidden,can_disable);
                                            if ui.add_sized([jump_w,26.0],egui::Button::new(egui::RichText::new(crate::tr!("设置 ›", "Settings ›")).size(12.0)).frame(false)).on_hover_text(crate::tr!("打开「{}」设置", "Open {} settings"; self.navigation_page_name(page))).clicked(){jump=Some(crate::app::PAGE_SETTINGS_TABS[page]);if page==crate::app::OFFICE_PAGE {self.focus_office_settings();}}
                                            if change_hidden {
                                                self.set_page_settings_hidden(page,!hidden);
                                            } else if visible!=self.settings.visible_pages[page] {
                                                self.set_page_visible(page,visible);
                                                ctx.request_repaint();
                                            }
                                        }
                                        OrderedPage::Plugin(_id) => {
                                            #[cfg(feature="sdk-js")]
                                            if let Some(route) = self.plugins.status_page_settings(ui, _id) {
                                                self.apply_settings_navigation(route);
                                            }
                                        }
                                    }
                                })).inner.response;
                                if let Some(from) = row.dnd_hover_payload::<PageDrag>()
                                    .and_then(|payload| drag_index(&payload)).filter(|from| *from != index)
                                {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                    let y = if from < index { row.rect.bottom() } else { row.rect.top() };
                                    ui.painter().line_segment([egui::pos2(row.rect.left(),y),egui::pos2(row.rect.right(),y)],egui::Stroke::new(2.0,Color32::from_rgb(70,150,255)));
                                }
                                if let Some(from) = row.dnd_release_payload::<PageDrag>().and_then(|payload| drag_index(&payload)) {
                                    movement = Some((from, index));
                                }
                            }
                            if egui::DragAndDrop::has_payload_of_type::<PageDrag>(ctx) {
                                let clip = ui.clip_rect();
                                if let Some(pointer) = ctx.pointer_hover_pos().filter(|pos| clip.contains(*pos)) {
                                    let edge = 26.0;
                                    let up = (clip.top() + edge - pointer.y).max(0.0);
                                    let down = (pointer.y - clip.bottom() + edge).max(0.0);
                                    let delta = (up - down) * 14.0 * ctx.input(|i| i.stable_dt.min(1.0 / 30.0));
                                    if delta != 0.0 {
                                        ui.scroll_with_delta_animation(egui::vec2(0.0, delta), egui::style::ScrollAnimation::none());
                                        ctx.request_repaint();
                                    }
                                }
                            }
                            if let Some(tab)=jump {self.settings_tab=tab;}
                            if let Some((from, to)) = movement.filter(|(from, to)| from != to) {
                                if from < to { order[from..=to].rotate_left(1); }
                                else { order[to..=from].rotate_right(1); }
                                self.settings.plugin_page_order.clear();
                                let mut slot = 0;
                                for page in order {
                                    match page {
                                        OrderedPage::Builtin(page) => {
                                            self.settings.page_order[slot] = page;
                                            slot += 1;
                                        }
                                        OrderedPage::Plugin(id) => self.settings.plugin_page_order.push((id.to_owned(), slot)),
                                    }
                                }
                                ctx.request_repaint();
                                ctx.request_repaint_of(egui::ViewportId::ROOT);
                            }
                            if self.settings.visible_pages.iter().filter(|enabled|**enabled).count()==1 {
                                ui.add_space(5.0);
                                ui.label(egui::RichText::new(crate::tr!("至少保留一个页面。", "Keep at least one page.")).size(11.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                            }
                        });
                    }
                    0=>{
                        settings_card(ui,|ui|{
                            use crate::locale::Language;
                            settings_search_focus::row(ui, Target::Language, |ui| settings_control_row_right(ui,crate::tr!("界面语言", "Language"),|ui|{
                                let languages=[(Language::Chinese,"简体中文"),(Language::English,"English")];
                                if settings_segmented(ui,&mut self.settings.language,&languages,74.0) {
                                    crate::locale::set(self.settings.language);
                                    ctx.request_repaint();
                                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                                }
                            }));
                        });
                        #[cfg(windows)]
                        {
                            settings_label(ui,crate::tr!("系统托盘", "System tray"));
                            settings_card(ui,|ui|{
                                let before=self.settings.show_tray_shortcut;
                                settings_search_focus::row(ui, Target::TrayButton, |ui| setting_row(ui,crate::tr!("在岛上显示托盘按钮", "Show tray button on the island"),
                                    "",&mut self.settings.show_tray_shortcut));
                                if self.settings.show_tray_shortcut!=before {ctx.request_repaint_of(egui::ViewportId::ROOT);}
                                ui.separator();
                                crate::settings_window::hidden_icons_action(ui);
                            });
                        }
                        #[cfg(windows)]
                        {
                            settings_label(ui, crate::tr!("快捷键", "Shortcuts"));
                            settings_card(ui, |ui| {
                                let enabled = self.settings.island_hotkey_enabled;
                                let mut requested = enabled;
                                settings_search_focus::row(ui, Target::OpenIsland, |ui| {
                                    setting_row(ui, if self.settings.island_hotkey_minimal {crate::tr!("临时细线", "Toggle strip")} else {crate::tr!("呼出岛仔", "Open Daozai")},
                                        crate::tr!("可切换展开收起或临时细线。", "Choose open / close or a temporary strip."),
                                        &mut requested);
                                    if enabled {
                                        settings_control_row_right(ui, crate::tr!("快捷键作用", "Shortcut action"), |ui| {
                                            settings_segmented(ui, &mut self.settings.island_hotkey_minimal, &[
                                                (false, crate::tr!("展开收起", "Open / close")),
                                                (true, crate::tr!("临时细线", "Toggle strip")),
                                            ], 99.0);
                                        });
                                    }
                                    if enabled && self.settings.island_hotkey_minimal {
                                        settings_hint(ui,crate::tr!("保留原来的外观和避让设置。停靠在任务栏时仍切换展开收起。", "Keeps your appearance and auto-avoid settings. In the taskbar, the shortcut opens or closes the panel."));
                                    }
                                });
                                let draft_id = ui.id().with("island-hotkey-draft");
                                let mut key = ui.data(|data| data.get_temp::<String>(draft_id))
                                    .unwrap_or_else(|| self.settings.island_hotkey.clone());
                                shortcut_control(ui, &mut key, crate::model::DEFAULT_ISLAND_HOTKEY, None);
                                if key.trim() == self.settings.island_hotkey {
                                    ui.data_mut(|data| data.remove::<String>(draft_id));
                                } else {
                                    ui.data_mut(|data| data.insert_temp(draft_id, key.clone()));
                                }
                                let valid = crate::model::KeyCombination::parse_island(key.trim()).is_some();
                                let apply = key.trim() != self.settings.island_hotkey
                                    && ui.add_enabled(valid, egui::Button::new(crate::tr!("应用组合键", "Apply shortcut"))).clicked();
                                if !valid {
                                    settings_hint(ui, crate::tr!("请输入有效的组合键，例如 Ctrl+Shift+F11。", "Enter a valid shortcut such as Ctrl+Shift+F11."));
                                }
                                if self.island_hotkey_error {
                                    settings_hint(ui, crate::tr!("这组快捷键无法注册，可能已被其他应用占用。", "Could not register the shortcut. Another app may already use it."));
                                }
                                if apply || requested != enabled {
                                    let key = if apply { key.trim().into() } else { self.settings.island_hotkey.clone() };
                                    self.pending.push(Cmd::SetIslandHotkey { enabled: requested, key });
                                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                                }
                            });
                        }
                        #[cfg(windows)]
                        settings_card(ui, |ui| {
                            settings_search_focus::row(ui, Target::MouseThrough, |ui| setting_row(ui, crate::tr!("鼠标穿透", "Mouse click-through"),
                                crate::tr!("开启后，按住下方快捷键再点击，可操作岛仔下方的应用。", "Enable to hold the key below and click through to the app behind Daozai."),
                                &mut self.settings.mouse_passthrough_enabled));
                            ui.separator();
                            let key = &mut self.settings.mouse_passthrough_key;
                            settings_search_focus::row(ui, Target::ClickThroughKey, |ui| settings_control_row(ui, crate::tr!("鼠标穿透快捷键", "Click-through key"), 122.0, |ui| {
                                egui::ComboBox::from_id_salt("mouse-passthrough-key").width(100.0)
                                    .selected_text(key.name()).show_ui(ui, |ui| {
                                        for &(name, choice) in crate::model::MousePassthroughKey::CHOICES {
                                            ui.selectable_value(key, choice, name);
                                        }
                                    }).response
                            }));
                        });
                        settings_label(ui,crate::tr!("设置页外观", "Settings Appearance"));
                        settings_card(ui,|ui|{
                            use crate::settings_theme::SettingsTheme;
                            settings_search_focus::row(ui, Target::Theme, |ui| {
                                settings_control_row_right(ui,crate::tr!("主题", "Theme"),|ui|{
                                    if settings_segmented(ui,&mut self.settings.settings_theme,&[(SettingsTheme::System,crate::tr!("跟随系统", "System")),(SettingsTheme::Light,crate::tr!("浅色", "Light")),(SettingsTheme::Dark,crate::tr!("深色", "Dark"))],52.0) {ctx.request_repaint();}
                                });
                                settings_hint(ui,crate::tr!("仅影响设置页，岛的外观保持不变。", "Applies to the settings window."));
                            });
                        });
                        settings_label(ui,crate::tr!("时间日期格式", "Date & Time"));
                        settings_card(ui,|ui|{
                            let system=crate::tr!("跟随系统", "System");
                            let zone_label=if self.settings.clock_timezone.is_empty(){system}else{crate::timezones::timezone_name(&self.settings.clock_timezone).unwrap_or(&self.settings.clock_timezone)}.to_owned();
                            settings_search_focus::row(ui, Target::ClockTimeZone, |ui| settings_control_row(ui,crate::tr!("时区", "Time Zone"),56.0,|ui|{
                                egui::ComboBox::from_id_salt("clock-timezone").selected_text(zone_label).width(ui.available_width().min(210.0))
                                    .close_behavior(egui::popup::PopupCloseBehavior::CloseOnClickOutside)
                                    .show_ui(ui,|ui|{
                                        let mut zone=None;
                                        if ui.selectable_label(self.settings.clock_timezone.is_empty(),system).clicked(){zone=Some(String::new());}
                                        ui.separator();
                                        if let Some(city)=crate::timezones::timezone_search(ui,ui.make_persistent_id("clock-timezone-search"),&self.settings.clock_timezone){zone=Some(city.zone.to_owned());}
                                        if let Some(zone)=zone{
                                            self.settings.clock_timezone=zone;
                                            ui.memory_mut(|memory|memory.close_popup());
                                            ctx.request_repaint_of(egui::ViewportId::ROOT);
                                        }
                                    }).response
                            }));
                            ui.separator();
                            settings_search_focus::row(ui, Target::TimeFormat, |ui| settings_control_row_right(ui,crate::tr!("时间制式", "Time Format"),|ui|{settings_segmented(ui,&mut self.settings.clock_12h,&[(false,crate::tr!("24 小时", "24-hour")),(true,crate::tr!("12 小时", "12-hour"))],72.0);}));
                            settings_search_focus::row(ui, Target::TimeOfDay, |ui| settings_control_row_right(ui,crate::tr!("时段文字", "Time of Day"),|ui|{settings_segmented(ui,&mut self.settings.clock_period,&[(0,crate::tr!("不显示", "Hidden")),(1,crate::tr!("上午 / 下午", "AM / PM")),(2,crate::tr!("详细时段", "Detailed"))],72.0);}));
                            if self.settings.clock_period==2 {settings_hint(ui,crate::tr!("详细时段：凌晨、上午、中午、下午、傍晚、晚上", "Detailed labels include early morning, morning, noon, afternoon, evening, and night."));}
                            ui.separator();
                            settings_search_focus::row(ui, Target::ClockSeconds, |ui| setting_row(ui,crate::tr!("显示秒数", "Show Seconds"),crate::tr!("时间显示为 14:32:08", "Show time as 14:32:08"),&mut self.settings.clock_seconds));
                            ui.separator();
                            let mut date_modes=|ui:&mut egui::Ui|{
                                use crate::model::ResidentDate;
                                let modes=[
                                    (ResidentDate::Off,crate::tr!("关闭", "Off")),
                                    (ResidentDate::LunarOnly,crate::tr!("仅农历", "Lunar Only")),
                                    (ResidentDate::Gregorian,crate::tr!("仅公历", "Gregorian Only")),
                                    (ResidentDate::Lunar,crate::tr!("公历＋农历", "Both")),
                                ];
                                if settings_segmented(ui,&mut self.settings.resident_date,&modes,52.0) {
                                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                                }
                            };
                            settings_search_focus::row(ui, Target::ResidentDate, |ui| {
                                if ui.available_width()<360.0 {
                                    ui.label(crate::tr!("日期常驻", "Show Date"));
                                    date_modes(ui);
                                } else {
                                    settings_control_row_right(ui,crate::tr!("日期常驻", "Show Date"),date_modes);
                                }
                            });
                        });
                        settings_label(ui,crate::tr!("启动", "Startup"));
                        settings_card(ui,|ui|{
                            use crate::model::AutostartState;
                            let enabled=autostart==AutostartState::On;
                            let mut a=enabled;
                            let hint=if autostart==AutostartState::DisabledByWindows {
                                crate::tr!("Windows 已禁用此启动项。点击开关前往系统设置。", "Windows has disabled this startup entry. Use the switch to open Windows Settings.")
                            }else{""};
                            settings_search_focus::row(ui, Target::Autostart, |ui| setting_row(ui,crate::tr!("开机启动", "Start with Windows"),hint,&mut a));
                            if a!=enabled{self.pending.push(Cmd::SetAutostart(a));}
                            ui.separator();
                            settings_search_focus::row(ui, Target::Fullscreen, |ui| setting_row(ui,crate::tr!("全屏时隐藏", "Hide in Full Screen"),crate::tr!("全屏隐藏岛仔，健康提醒静默保留", "Hide Daozai during full-screen activity. Health alerts stay quiet."),&mut self.settings.hide_fullscreen));
                            ui.separator();
                            settings_search_focus::row(ui, Target::FullscreenGame, |ui| setting_row(ui,crate::tr!("游戏全屏防误触", "Full-Screen Game Protection"),crate::tr!("识别到同屏全屏游戏时收起岛仔，鼠标经过也不会展开", "Keep Daozai closed while a full-screen game is active on this display."),&mut self.settings.fullscreen_game_guard));
                            ui.separator();
                            #[cfg(windows)]
                            let supported = crate::native::Window::capture_exclusion_supported();
                            #[cfg(not(windows))]
                            let supported = false;
                            #[cfg(all(windows,feature="sdk-material"))]
                            let material_forced = self.material_capture_forced;
                            #[cfg(not(all(windows,feature="sdk-material")))]
                            let material_forced = false;
                            let mut enabled = self.settings.exclude_from_capture || material_forced;
                            ui.add_enabled_ui(supported && !material_forced, |ui| {
                                settings_search_focus::row(ui, Target::CaptureExclusion, |ui| setting_row(ui, crate::tr!("在截图和录屏中隐藏岛仔", "Hide Daozai from Screen Capture"), crate::tr!("桌面上照常显示，支持的截图和录屏工具会略过岛仔。", "Keep Daozai on your desktop while hiding it from supported capture tools."), &mut enabled));
                            });
                            if material_forced {
                                settings_hint(ui,crate::tr!("材质生效时需隐藏岛仔自身，才能读取它背后的画面。停用材质后恢复原设置。", "The material needs a capture of the desktop behind Daozai. Turning it off restores your original setting."));
                            } else if enabled != self.settings.exclude_from_capture {
                                self.capture_exclusion_request = Some(enabled);
                                self.capture_exclusion_error = None;
                            }
                            let error = self.capture_exclusion_error.as_deref()
                                .or((!supported).then_some(crate::tr!("当前系统不支持在截图和录屏中隐藏岛仔。", "This version of Windows cannot hide Daozai from screen capture.")));
                            if let Some(error) = error {
                                ui.add(egui::Label::new(egui::RichText::new(error).size(11.5)
                                    .color(settings_color(ctx, Color32::from_rgb(238,181,91), Color32::from_rgb(139,88,12)))).wrap());
                            }
                        });
                        settings_card(ui, |ui| {
                            use crate::model::ExpandSpeed;
                            settings_search_focus::row(ui, Target::ExpandSpeed, |ui| {
                                settings_control_row_right(ui, crate::tr!("展开方式", "Open with"), |ui| {
                                    settings_segmented(ui, &mut self.settings.expand_on_click, &[
                                        (false, crate::tr!("悬停", "Hover")),
                                        (true, crate::tr!("点击", "Click")),
                                    ], 80.0);
                                });
                                if !self.settings.expand_on_click {
                                    setting_row(ui,crate::tr!("放宽细线呼出范围", "Widen strip hover area"),
                                        crate::tr!("不用对准细线，悬停等待和普通模式相同。点击仍会穿透。", "Hover near the strip with the normal delay. Clicks still pass through."),
                                        &mut self.settings.wide_minimal_hover);
                                }
                                settings_control_row_right(ui, crate::tr!("展开速度", "Expansion speed"), |ui| {
                                    let speeds = [
                                        (ExpandSpeed::Fast, crate::tr!("快速", "Fast")),
                                        (ExpandSpeed::Standard, crate::tr!("标准", "Standard")),
                                        (ExpandSpeed::Gentle, crate::tr!("舒缓", "Gentle")),
                                    ];
                                    settings_segmented(ui, &mut self.settings.expand_speed, &speeds, 64.0);
                                });
                                settings_hint(ui, crate::tr!("快速档无需悬停等待，收成细线时也生效。", "Fast opens without a hover delay, even when collapsed to a strip."));
                            });
                        });
                        settings_card(ui, |ui| {
                            settings_search_focus::row(ui, Target::HoverSwitchPages, |ui| setting_row(ui,
                                crate::tr!("悬停切换页面", "Switch pages on hover"),
                                crate::tr!("在常驻功能或快捷入口上停留约 200 毫秒即可切页。开启点击展开后，收起时仍需点击。", "Hover over a pinned item or shortcut for 200 ms to switch pages. Click-to-open still requires a click when collapsed."),
                                &mut self.settings.hover_switch_pages));
                        });
                        self.avoidance.settings(ui,&mut self.settings);
                        #[cfg(windows)]
                        self.mcp_settings(ui);
                        settings_label(ui, crate::tr!("工作台", "Workbench"));
                        settings_card(ui, |ui| {
                            use crate::office::Size;
                            let before = (self.settings.office_merged, self.settings.office_size, self.settings.office_auto_protect, self.settings.office_wrap, self.settings.office_off_work, self.settings.office_hotkey.clone());
                            let mut on = self.office_on();
                            settings_search_focus::row(ui, Target::OfficeMode, |ui| setting_row(ui, crate::tr!("工作台", "Workbench"),
                                crate::tr!("多一个独立的页面，日程、待办、文件和剪贴板都能在里面直接用。", "Adds a page for your schedule, tasks, files and clipboard."), &mut on));
                            if on != self.office_on() {
                                self.set_page_visible(crate::app::OFFICE_PAGE, on);
                                if on { self.go(crate::app::OFFICE_PAGE, 1.0); }
                                self.settings.save();
                                ctx.request_repaint_of(egui::ViewportId::ROOT);
                            }
                            if self.office_on() {
                                settings_control_row_right(ui, crate::tr!("页面大小", "Size"), |ui| {
                                    settings_segmented(ui, &mut self.settings.office_size, &[(Size::Standard, crate::tr!("标准", "Standard")), (Size::Full, crate::tr!("加大", "Large"))], 62.0);
                                });
                                ui.separator();
                                settings_hint(ui, crate::tr!("这些功能工作台里都有。打开后不再单独占一页，提醒和同步照常。", "These are already in the workbench. Turn on to hide their separate pages. Alerts and sync keep working."));
                                for (slot, page, label) in [
                                    (0, crate::app::TODO_PAGE, crate::tr!("隐藏「待办」页面", "Hide the Tasks page")),
                                    (1, crate::app::CALENDAR_PAGE, crate::tr!("隐藏「日程」页面", "Hide the Calendar page")),
                                    (2, crate::app::SHELF_PAGE, crate::tr!("隐藏「置物架」页面", "Hide the Shelf page")),
                                ] {
                                    if self.module_on(page) { setting_row(ui, label, "", &mut self.settings.office_merged[slot]); }
                                }
                                ui.separator();
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new(crate::tr!("快捷输入", "Quick input")).size(13.0));
                                    settings_hint(ui, crate::tr!("在任何程序里按下快捷键，直接记待办或搜索。", "Add a task or search from any app."));
                                });
                                let draft_id = ui.id().with("office-hotkey-draft");
                                let mut key = ui.data(|data| data.get_temp::<String>(draft_id)).unwrap_or_else(|| self.settings.office_hotkey.clone());
                                shortcut_control(ui, &mut key, crate::office::DEFAULT_HOTKEY, None);
                                let key = key.trim().to_owned();
                                let valid = crate::model::KeyCombination::parse(&key).is_some_and(|parsed| Some(parsed) != crate::model::KeyCombination::parse(&self.settings.island_hotkey).filter(|_| self.settings.island_hotkey_enabled));
                                if key == self.settings.office_hotkey { ui.data_mut(|data| data.remove::<String>(draft_id)); }
                                else {
                                    ui.data_mut(|data| data.insert_temp(draft_id, key.clone()));
                                    if ui.add_enabled(valid, egui::Button::new(crate::tr!("应用组合键", "Apply shortcut"))).clicked() { self.settings.office_hotkey = key; }
                                }
                                if self.office.hotkey_error { settings_hint(ui, crate::tr!("这组快捷键无法注册，可能已被其他应用占用，换一组试试。", "This shortcut is already in use. Try another one.")); }
                                ui.separator();
                                setting_row(ui, crate::tr!("开会时自动开启演示保护", "Guard presentations automatically"),
                                    crate::tr!("腾讯会议、飞书、钉钉、Teams、Zoom 等使用麦克风时，截图和共享屏幕里看不到岛仔，消息先存着，结束后一起给你看。只检查麦克风是否被占用，不会录音。", "While a meeting app uses the microphone, Daozai is hidden from screen sharing and messages are held until you finish. Audio is never recorded."), &mut self.settings.office_auto_protect);
                                ui.separator();
                                setting_row(ui, crate::tr!("下班前提醒收尾", "Remind me to wrap up"),
                                    crate::tr!("工作日到点提醒一次。", "Once each weekday."), &mut self.settings.office_wrap);
                                if self.settings.office_wrap {
                                    settings_control_row_right(ui, crate::tr!("下班时间", "Off work at"), |ui| { time_stepper(ui, &mut self.settings.office_off_work, "office-off-work"); });
                                }
                            }
                            if before != (self.settings.office_merged, self.settings.office_size, self.settings.office_auto_protect, self.settings.office_wrap, self.settings.office_off_work, self.settings.office_hotkey.clone()) {
                                self.settings.save();
                                ctx.request_repaint_of(egui::ViewportId::ROOT);
                            }
                        });
                        ui.add_space(8.0);
                        settings_card(ui,|ui|{
                            settings_advanced(ui,"settings-general-advanced",|ui|{
                                let before=self.settings.render_compat;
                                setting_row(ui,crate::tr!("兼容渲染（Direct3D 12）", "Compatibility Rendering (Direct3D 12)"),crate::tr!("出现黑框、闪烁或打开设置后崩溃时开启；切换后重启岛仔生效", "Enable if you see black borders, flicker, or crashes when opening settings. Restart Daozai to apply."),&mut self.settings.render_compat);
                                // 手动关闭后不再显示自动切换的原因；再次开启视为手动开启。
                                if before!=self.settings.render_compat {self.settings.render_compat_reason.clear();crate::renderer::clear_vulkan_preference();}
                                if !self.settings.render_compat_reason.is_empty() {settings_hint(ui,&self.settings.render_compat_reason);}
                            });
                            // 待重启的提示不折叠，收起「高级」也能看到。
                            let needs_restart = self.settings.render_compat != self.render_compat_running;
                            #[cfg(all(windows, feature="sdk-js", feature="sdk-material"))]
                            let needs_restart = needs_restart && !self.effective_skin().is_lens();
                            if needs_restart {
                                ui.horizontal(|ui|{
                                    ui.label(egui::RichText::new(crate::tr!("兼容渲染重启岛仔后生效", "Restart Daozai to apply compatibility rendering.")).size(12.0).color(Color32::from_rgb(230,150,40)));
                                    if ui.button(crate::tr!("立即重启", "Restart Now")).clicked(){self.pending.push(Cmd::RestartApp);}
                                });
                            }
                        });
                    }
                    SETTINGS_TAB_APPEARANCE=>{
                        settings_label(ui,crate::tr!("岛体外观", "Island Appearance"));
                        settings_card(ui,|ui|{
                            use crate::model::{self as model,Skin};
                            #[cfg(all(windows, feature="sdk-js", feature="sdk-material"))]
                            let was_lens = self.effective_skin().is_lens();
                            let skin = settings_search_focus::row(ui, Target::Skin, |ui| {
                                #[cfg(feature="sdk-js")]
                                let plugin_picker=self.plugins.appearance_picker(ui,crate::sdk_spike::local::appearance_assets::Kind::Skin,Some(&mut self.settings.skin));
                                #[cfg(not(feature="sdk-js"))]
                                let plugin_picker=false;
                                if !plugin_picker {
                                    let skins:Vec<(Skin,&str)>=Skin::ALL.iter().map(|s|(*s,s.label())).collect();
                                    settings_control_row_right(ui,crate::tr!("皮肤", "Skin"),|ui|{settings_segmented(ui,&mut self.settings.skin,&skins,64.0);});
                                }
                                let skin = self.effective_skin();
                                settings_hint(ui,skin.description());
                                skin
                            });
                            #[cfg(all(windows, feature="sdk-js", feature="sdk-material"))]
                            {
                                let lens = skin.is_lens();
                                if lens != was_lens {
                                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                                }
                                if lens {
                                    settings_hint(ui,crate::tr!(
                                        "折射使用 Direct3D 12，切换时可能重启岛仔。生效时岛仔会从截图和录屏中隐藏。",
                                        "Refraction uses Direct3D 12 and may restart Daozai. Daozai is hidden from screenshots and recordings while refraction is active."
                                    ));
                                }
                            }
                            if skin.is_glass() {
                                let mut blur=self.settings.glass_blur;
                                settings_search_focus::row(ui, Target::Blur, |ui| setting_row(ui,settings_text(BACKGROUND_BLUR_LABEL),crate::tr!("需开启系统“透明效果”；关闭后改为烟熏半透明", "Requires Windows transparency effects. When off, the background is translucent."),&mut blur));
                                self.settings.glass_blur=blur;
                            }
                            #[cfg(all(windows,feature="sdk-js",feature="sdk-material"))]
                            {
                                let active=self.material_active_id.as_deref();
                                if skin.is_lens() && self.plugins.previewing_material() {
                                    settings_hint(ui,crate::tr!("当前皮肤自带材质。请在上方切换到普通皮肤再预览。", "Switch to a skin without a built-in material to preview."));
                                }
                                if self.plugins.material_settings(ui,active,self.settings.render_compat) {
                                    self.settings.render_compat=true;
                                    self.settings.render_compat_reason.clear();
                                    self.pending.push(Cmd::RestartApp);
                                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                                }
                            }
                            #[cfg(feature="sdk-js")]
                            self.plugins.appearance_picker(ui,crate::sdk_spike::local::appearance_assets::Kind::Icon,None);
                            ui.separator();
                            let taskbar=self.settings.in_taskbar();
                            let shapes:Vec<(model::IslandShape,&str)>=model::IslandShape::ALL.iter().map(|s|(*s,s.label())).collect();
                            settings_search_focus::row(ui, Target::IslandShape, |ui| {
                                ui.add_enabled_ui(!taskbar,|ui|{settings_control_row_right(ui,crate::tr!("形状", "Shape"),|ui|{settings_segmented(ui,&mut self.settings.island_shape,&shapes,64.0);});});
                                settings_hint(ui,if taskbar {crate::tr!("已停靠在任务栏，形状、极简和像素偏移不生效。换到其他停靠位置后恢复。", "Docked in the taskbar, so shape, minimal mode, and pixel shift have no effect. They return when you change the dock.")}else{self.settings.island_shape.description()});
                            });
                            ui.separator();
                            settings_search_focus::row(ui, Target::IslandSize, |ui| {
                                settings_control_row(ui,crate::tr!("大小", "Size"),56.0,|ui|{
                                    ui.horizontal_wrapped(|ui|{
                                        // 给百分比和恢复按钮留出空间，宽窗口仍使用原来的轨道长度。
                                        ui.spacing_mut().slider_width=(ui.available_width()-150.0).clamp(64.0,180.0);
                                        island_size_slider(ui,&mut self.settings.island_size);
                                        if ui.add_enabled(self.settings.island_size!=100,egui::Button::new(crate::tr!("恢复默认", "Reset"))).clicked(){self.settings.island_size=100;}
                                    }).response
                                });
                                settings_hint(ui,crate::tr!("只调整岛体大小。展开面板放不下时会自动缩小。", "Only resizes the island. Large panels scale down to fit the screen."));
                            });
                        });
                        settings_label(ui,crate::tr!("岛体显示", "Island Display"));
                        settings_card(ui,|ui|{
                            let taskbar=self.settings.in_taskbar();
                            let mut minimal=self.settings.minimal;
                            ui.add_enabled_ui(!taskbar,|ui|{settings_search_focus::row(ui, Target::Minimal, |ui| setting_row(ui,crate::tr!("极简刘海", "Minimal Mode"),crate::tr!("收起时显示一条细线", "Show a thin line when collapsed"),&mut minimal));});
                            if minimal!=self.settings.minimal {self.set_minimal(minimal);}
                            ui.separator();
                            let mut pet=self.settings.pet;
                            settings_search_focus::row(ui, Target::Mascot, |ui| setting_row(ui,crate::tr!("岛仔吉祥物", "Daozai Mascot"),crate::tr!("收起时常驻，播放音乐时一起唱歌", "Show the mascot when collapsed and animate it during music playback"),&mut pet));
                            if pet!=self.settings.pet {self.set_pet(pet);}
                            if crate::app::test_scenes_enabled() {crate::pet::preview::settings(ui);}
                            #[cfg(feature="sdk-js")]
                            {
                                use crate::sdk_spike::local::appearance_assets::Kind;
                                self.plugins.appearance_picker(ui, Kind::PetBody, None);
                                if self.plugins.appearance_id(Kind::PetBody).is_none() {
                                    self.plugins.appearance_picker(ui, Kind::Pet, None);
                                }
                            }
                            settings_advanced(ui,"settings-appearance-advanced",|ui|{
                                ui.add_enabled_ui(!taskbar,|ui|{setting_row(ui,crate::tr!("OLED 像素偏移", "OLED Pixel Shift"),crate::tr!("防止 OLED 屏幕烧屏：收起静止时让岛体缓慢移动几个像素，不改动你保存的位置", "Move the collapsed island a few pixels to reduce OLED burn-in. Your saved position is preserved."),&mut self.settings.oled_shift);});
                            });
                        });
                    }
                    SETTINGS_TAB_POSITION=>{
                        settings_card(ui,|ui|{
                            let selected=self.displays.iter().find(|d|d.id==self.settings.display_id);
                            let follow_cursor=self.follows_cursor();
                            let label=if self.settings.display_id.is_empty(){crate::tr!("跟随主屏", "Primary Display")}
                                else if follow_cursor {crate::tr!("跟随鼠标", "Follow Mouse")}
                                else{selected.map_or(crate::tr!("所选屏幕未连接", "Display disconnected"),|d|d.label.as_str())};
                            settings_search_focus::row(ui, Target::Display, |ui| settings_control_row(ui,crate::tr!("显示屏", "Display"),56.0,|ui|{
                                egui::ComboBox::from_id_salt("island-display").selected_text(label).width(ui.available_width().min(300.0)).truncate().show_ui(ui,|ui|{
                                    ui.selectable_value(&mut self.settings.display_id,String::new(),crate::tr!("跟随主屏", "Primary Display"));
                                    if self.displays.len()>1 || follow_cursor {
                                        ui.selectable_value(&mut self.settings.display_id,crate::follow_display::FOLLOW_CURSOR.to_owned(),crate::tr!("跟随鼠标", "Follow Mouse"));
                                    }
                                    for display in &self.displays {ui.selectable_value(&mut self.settings.display_id,display.id.clone(),&display.label);}
                                }).response
                            }));
                            // 只在所选屏幕断开时说明，平时不占位置。
                            if !self.settings.display_id.is_empty()&&!follow_cursor&&selected.is_none(){settings_hint(ui,crate::tr!("暂时显示在主屏，重新连接所选屏幕后自动恢复。", "Using the primary display until the selected display reconnects."));}
                            ui.separator();
                            // 停靠边缘：上下为横向；左右为竖向排列，展开面板从边缘滑出。
                            let mut docks:Vec<((crate::model::Dock,bool),&str)>=crate::model::Dock::ALL.iter().map(|d|((*d,false),d.label())).collect();
                            docks.push(((crate::model::Dock::Bottom,true),crate::tr!("任务栏", "Taskbar")));
                            settings_search_focus::row(ui, Target::Dock, |ui| settings_control_row_right(ui,crate::tr!("停靠", "Dock"),|ui|{
                                // 换边后偏移的含义变了（水平 ↔ 上下），回到居中。
                                let mut dock=(self.settings.dock,self.settings.in_taskbar());
                                if settings_segmented(ui,&mut dock,&docks,52.0) {
                                    (self.settings.dock,self.settings.taskbar)=dock;
                                    self.settings.island_offset=0;
                                }
                            }));
                            if self.settings.dock.is_side() {settings_hint(ui,crate::tr!("左右停靠时竖向排列；吉祥物和岛上歌词在顶部或底部停靠时显示。", "Side docking uses a vertical layout. Dock at the top or bottom for the mascot and lyrics."));}
                            let taskbar=self.settings.in_taskbar();
                            if taskbar {settings_hint(ui,crate::tr!("仅支持底部横向任务栏。竖向任务栏可改选左侧或右侧停靠。展开后岛仔停在任务栏上方，按住日期时间可拖进或拖出任务栏。空位不足时从末尾收起常驻组件，放不下或任务栏自动隐藏时改为底部停靠。", "Only bottom taskbars are supported. For a vertical taskbar, choose Left or Right. The island opens above the taskbar. Drag the date and time to move it in or out. Items hide from the end as space runs out. If nothing fits or the taskbar auto-hides, the island docks at the bottom."));}
                            if taskbar {
                                settings_control_row_right(ui,crate::tr!("任务栏位置", "Taskbar Spot"),|ui|{
                                    let spots=crate::model::TaskbarSpot::ALL.map(|spot|(spot,spot.label()));
                                    settings_segmented(ui,&mut self.settings.taskbar_spot,&spots,64.0);
                                });
                                settings_control_row_right(ui,crate::tr!("样式", "Style"),|ui|{
                                    settings_segmented(ui,&mut self.settings.taskbar_pill,&[(false,crate::tr!("嵌入", "Embedded")),(true,crate::tr!("胶囊", "Pill"))],64.0);
                                });
                                settings_hint(ui,if self.settings.taskbar_pill {crate::tr!("保留岛体的胶囊外形和皮肤底色。", "Keeps the pill outline and skin background.")}
                                    else {crate::tr!("收起时不画岛体，内容直接显示在任务栏上，文字随任务栏深浅变化。展开后使用所选皮肤。", "Shows content directly on the taskbar with no island background. Text follows the taskbar's light or dark color. The expanded panel uses your skin.")});
                            }
                            let side=self.settings.dock.is_side();
                            settings_search_focus::row(ui, if side { Target::VerticalPosition } else { Target::HorizontalPosition }, |ui| settings_control_row(ui,settings_text(if side { VERTICAL_POSITION_LABEL } else { HORIZONTAL_POSITION_LABEL }),56.0,|ui|{
                                ui.horizontal_wrapped(|ui|{
                                    if taskbar {ui.disable();}
                                    let limit=crate::model::ISLAND_OFFSET_MAX;
                                    let offset=&mut self.settings.island_offset;
                                    let (less,more,less_tip,more_tip)=if side{("↑","↓",crate::tr!("向上微调", "Move Up"),crate::tr!("向下微调", "Move Down"))}else{("←","→",crate::tr!("向左微调", "Move Left"),crate::tr!("向右微调", "Move Right"))};
                                    if ui.add_enabled(*offset>-limit,egui::Button::new(less).min_size(egui::vec2(26.0,22.0))).on_hover_text(less_tip).clicked(){*offset=(*offset-5).max(-limit);}
                                    // 左侧微调按钮已占位，剩余宽度还要容纳右侧微调和恢复居中。
                                    ui.spacing_mut().slider_width=(ui.available_size_before_wrap().x-134.0).clamp(64.0,150.0);
                                    ui.add(egui::Slider::new(&mut *offset,-limit..=limit).show_value(false));
                                    if ui.add_enabled(*offset<limit,egui::Button::new(more).min_size(egui::vec2(26.0,22.0))).on_hover_text(more_tip).clicked(){*offset=(*offset+5).min(limit);}
                                    if ui.add_enabled(*offset!=0,egui::Button::new(crate::tr!("恢复居中", "Center"))).clicked(){*offset=0;}
                                }).response
                            }));
                            let offset=self.settings.island_offset;
                            let (less,more)=if side{(crate::tr!("偏上", "Up"),crate::tr!("偏下", "Down"))}else{(crate::tr!("偏左", "Left"),crate::tr!("偏右", "Right"))};
                            let position=match offset {0=>crate::tr!("居中", "Centered").to_string(),o if o<0=>format!("{less} {}%",-o),o=>format!("{more} {o}%")};
                            if !taskbar {settings_hint(ui,&crate::tr!("当前：{position}。也可以展开后按住日期时间直接拖动。", "Position: {position}. Drag the date and time in the expanded view to move the island.";));}
                            ui.separator();
                            ui.add_enabled_ui(!taskbar,|ui|{settings_search_focus::row(ui, Target::TopBar, |ui| setting_row(ui,crate::tr!("顶栏适配", "Top Bar"),crate::tr!("顶部有菜单栏或任务栏时使用", "Use when a menu bar or taskbar is docked at the top"),&mut self.settings.avoid_top_bar));});
                            if self.settings.avoid_top_bar && !taskbar {
                                settings_search_focus::row(ui, Target::TopBarPlacement, |ui| settings_control_row_right(ui,settings_text(TOP_BAR_PLACEMENT_LABEL),|ui|{
                                    settings_segmented(ui,&mut self.settings.top_bar_on_top,&[(false,crate::tr!("避开顶栏", "Below Top Bar")),(true,crate::tr!("岛仔置顶", "Above Top Bar"))],90.0);
                                }));
                                if self.settings.top_bar_on_top {
                                    settings_hint(ui,crate::tr!("岛体显示在顶栏上方。", "The island appears above the top bar."));
                                } else {
                                    let reserved=crate::display_layout::selected(&self.displays,self.island_display_id()).map_or(0,|d|{
                                        let b=crate::display_layout::placement_bounds(d,true);(b.top-d.bounds.top).max(0)
                                    });
                                    settings_hint(ui,&if reserved>0 {crate::tr!("已检测到顶栏，岛体下移 {reserved} 像素。", "Top bar detected. The island moved down {reserved} pixels.";)}else{crate::tr!("未检测到顶栏；没有向系统登记的顶栏可尝试“岛仔置顶”。", "No top bar detected. Choose Above Top Bar for bars Windows does not detect.").to_string()});
                                }
                            }
                        });
                    }
                    1=>{
                        let on=self.settings_feature_header(ui,crate::app::MUSIC_PAGE,crate::tr!("播放控制与同步歌词", "Playback controls and synced lyrics"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|{
                            settings_label(ui,settings_text(LYRICS_SECTION));
                            settings_card(ui,|ui|{
                                settings_search_focus::row(ui, Target::IslandLyrics, |ui| setting_row(ui,settings_text(ISLAND_LYRICS_LABEL),crate::tr!("播放时收起的岛显示当前句，其他常驻图标暂时隐藏；无同步歌词时显示封面和歌名", "Show the current lyric while collapsed, or show artwork and the track title when synced lyrics are unavailable."),&mut self.settings.island_lyrics));
                                ui.separator();
                                settings_search_focus::row(ui, Target::ExpandedLyrics, |ui| setting_row(ui,settings_text(EXPANDED_LYRICS_LABEL),crate::tr!("在播放器右侧同步滚动", "Scroll synced lyrics beside playback controls"),&mut self.settings.lyrics_enabled));
                                self.show_lyrics=self.settings.lyrics_enabled;
                                #[cfg(feature="sdk-js")]
                                {
                                    settings_search_focus::row(ui, Target::LyricsPicker, |ui| self.plugins.appearance_picker(ui,crate::sdk_spike::local::appearance_assets::Kind::Lyrics,None));
                                    if self.plugins.lyrics_surface(true).is_some() {
                                        if settings_search_focus::row(ui, Target::IslandLyricStyle, |ui| crate::sdk_spike::local::plugin_setting_switch_row(ui,"island-lyric-style",
                                            settings_text(ISLAND_LYRIC_STYLE_LABEL),
                                            crate::tr!("收起时使用所选插件样式","Use the selected plugin style when collapsed"),self.settings.island_lyric_style,true)) {
                                            self.settings.island_lyric_style=!self.settings.island_lyric_style;
                                        }
                                    }
                                    if self.plugins.lyrics_surface(false).is_some() {
                                        if settings_search_focus::row(ui, Target::ExpandedLyricStyle, |ui| crate::sdk_spike::local::plugin_setting_switch_row(ui,"expanded-lyric-style",
                                            settings_text(EXPANDED_LYRIC_STYLE_LABEL),
                                            crate::tr!("展开时使用所选插件样式","Use the selected plugin style in the expanded view"),self.settings.expanded_lyric_style,true)) {
                                            self.settings.expanded_lyric_style=!self.settings.expanded_lyric_style;
                                        }
                                    }
                                }
                                ui.separator();
                                settings_search_focus::row(ui, Target::LyricsOffset, |ui| {
                                    let mut advance=-self.settings.lyric_delay_ms as f64/1000.0;
                                    if setting_number(ui,settings_text(LYRICS_OFFSET_LABEL),&mut advance,-5.0,5.0,crate::tr!(" 秒", " sec"),0.1){self.settings.lyric_delay_ms=(-advance*1000.0).round()as i32;}
                                    settings_hint(ui,crate::tr!("歌词和歌声对不上时调整：正数提前，负数延后；默认提前 0.35 秒。", "Use positive values to show lyrics sooner and negative values to delay them. Default: 0.35 seconds sooner."));
                                });
                            });
                            settings_card(ui,|ui|{
                                settings_search_focus::row(ui,Target::BrowserAudio,|ui|setting_row(ui,
                                    crate::tr!("浏览器媒体","Browser media"),
                                    crate::tr!("在音乐页控制浏览器标为音乐的内容。只有标题时不查询歌词。","Control browser sessions marked as music. Titles alone are never used for lyrics."),
                                    &mut self.settings.browser_audio));
                            });
                            self.music_launcher.settings(ui,&mut self.settings,&mut self.music_picker);
                        });
                        #[cfg(feature="sdk-js")]
                        self.plugins.settings(ui,"music",on);
                    }
                    2=>{
                        let on=self.settings_feature_header(ui,crate::app::FOCUS_PAGE,crate::tr!("番茄钟与休息计时", "Pomodoro and break timers"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|{
                            settings_card(ui,|ui|{
                                settings_search_focus::row(ui, Target::FocusTime, |ui| setting_number(ui,crate::tr!("专注", "Focus"),&mut self.settings.focus_minutes,1,180,crate::tr!(" 分钟", " min"),1.0));
                                ui.separator();
                                settings_search_focus::row(ui, Target::BreakTime, |ui| setting_number(ui,crate::tr!("休息", "Break"),&mut self.settings.rest_minutes,1,60,crate::tr!(" 分钟", " min"),1.0));
                                settings_hint(ui,crate::tr!("调整后从下一阶段开始生效。", "Changes apply to the next phase."));
                            });
                        });
                        ui.add_space(12.0);
                        let on=self.settings_feature_header(ui,crate::app::WATER_PAGE,crate::tr!("喝水与久坐提醒", "Hydration and stand-up alerts"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|{
                            settings_card(ui,|ui|{
                                // 喝水：开关一行，数量与间隔紧随其后。
                                let old_remind=self.water.remind;
                                settings_search_focus::row(ui, Target::Hydration, |ui| setting_row(ui,crate::tr!("喝水提醒", "Hydration Alerts"),crate::tr!("确认或喝水后重新计时；达标后停止提醒", "Dismiss or log a drink to reset the timer. Alerts stop once you reach your goal."),&mut self.water.remind));
                                if self.water.remind!=old_remind{self.water.save();self.confirm_health_reminder(HealthReminder::Water);}
                                ui.add_enabled_ui(self.water.remind,|ui|{
                                    settings_search_focus::row(ui, Target::WaterInterval, |ui| setting_number(ui,crate::tr!("提醒间隔", "Interval"),&mut self.settings.water_minutes,5,180,crate::tr!(" 分钟", " min"),1.0));
                                    settings_search_focus::row(ui, Target::ServingSize, |ui| setting_number(ui,crate::tr!("每次记录", "Serving Size"),&mut self.settings.serving_ml,50,1000," ml",25.0));
                                    if settings_search_focus::row(ui, Target::WaterGoal, |ui| setting_number(ui,crate::tr!("每日目标", "Daily Goal"),&mut self.water.goal_ml,500,6000," ml",50.0)){self.water.save();}
                                });
                                ui.separator();
                                let old_sit=self.settings.sit_remind;
                                settings_search_focus::row(ui, Target::StandUp, |ui| setting_row(ui,crate::tr!("久坐提醒", "Stand-up Alerts"),crate::tr!("确认提醒或点「起身了」后重新计时", "Dismiss the alert or select Stood Up to reset the timer"),&mut self.settings.sit_remind));
                                if self.settings.sit_remind!=old_sit {self.confirm_health_reminder(HealthReminder::Sit);}
                                ui.add_enabled_ui(self.settings.sit_remind,|ui|{
                                    settings_search_focus::row(ui, Target::SittingLimit, |ui| setting_number(ui,crate::tr!("久坐时长", "Sitting Limit"),&mut self.settings.sit_minutes,15,180,crate::tr!(" 分钟", " min"),1.0));
                                });
                                ui.separator();
                                // 提醒时段与午休对喝水和久坐都生效。
                                // 喝水和久坐提醒都关掉时，时段和午休不起作用，一起置灰。
                                let any_reminder=self.water.remind||self.settings.sit_remind;
                                ui.add_enabled_ui(any_reminder,|ui|{
                                    settings_search_focus::row(ui, Target::AlertHours, |ui| settings_control_row(ui,crate::tr!("提醒时段", "Alert Hours"),80.0,|ui|{
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                                            // 区域宽度正好等于两个加减器加「至」，靠右放置后与上面单个加减器的右边缘对齐。
                                            ui.allocate_ui_with_layout(egui::vec2(TIME_RANGE_HOURS_W,30.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{
                                                number_stepper(ui,&mut self.settings.water_start,0,23,crate::tr!(" 时", ":00"),1,48.0);
                                                ui.label(crate::tr!("至", "to"));
                                                number_stepper(ui,&mut self.settings.water_end,0,24,crate::tr!(" 时", ":00"),1,48.0);
                                            });
                                        }).response
                                    }));
                                    settings_search_focus::row(ui, Target::PauseAtLunch, |ui| setting_row(ui,crate::tr!("午休不提醒", "Pause at Lunch"),crate::tr!("午休时间内喝水和久坐都不弹提醒", "Pause hydration and stand-up alerts during lunch"),&mut self.settings.lunch_rest));
                                    if self.settings.lunch_rest {
                                        settings_search_focus::row(ui, Target::LunchTime, |ui| settings_control_row(ui,settings_text(LUNCH_TIME_LABEL),80.0,|ui|{
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                                                ui.allocate_ui_with_layout(egui::vec2(TIME_RANGE_CLOCK_W,30.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{
                                                    time_stepper(ui,&mut self.settings.lunch_start,"lunch-start");
                                                    ui.label(crate::tr!("至", "to"));
                                                    time_stepper(ui,&mut self.settings.lunch_end,"lunch-end");
                                                });
                                            }).response
                                        }));
                                    }
                                    settings_hint(ui,crate::tr!("提醒时段和午休对喝水、久坐都生效；专注计时进行中不打扰，结束后再提醒。", "Alert hours and lunch breaks apply to both hydration and stand-up alerts. Alerts pause during focus sessions."));
                                });
                            });
                        });
                    }
                    4=>{
                        let on=self.settings_feature_header(ui,crate::app::TODO_PAGE,crate::tr!("任务清单与到期提醒", "Task lists and due alerts"),|_,_|{});
                        ui.add_enabled_ui(on, |ui| self.task_calendar_settings(ui));
                        #[cfg(feature="sdk-js")] self.plugins.settings(ui,"tasks",on);
                        ui.add_space(12.0);
                        let on=self.settings_feature_header(ui,crate::app::SHELF_PAGE,crate::tr!("临时收纳文件与剪贴板", "Temporary file shelf and clipboard"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|{
                            settings_card(ui,|ui|{
                                ui.label(egui::RichText::new(crate::tr!("当前 {} 项 · 移除条目不会删除原文件", "Items: {} · Removing an item keeps the original file";self.shelf.items.len())).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                                ui.separator();
                                settings_search_focus::row(ui, Target::ClipboardHistory, |ui| setting_row(ui,crate::tr!("记录剪贴板", "Clipboard History"),crate::tr!("在置物架的「剪贴板」里查看最近复制的文字，点一下再次复制", "View and re-copy recent text in the Shelf's Clipboard tab"),&mut self.settings.clipboard_history));
                                settings_hint(ui,&crate::tr!("本机保存最近 {} 条；密码管理器标记为敏感的内容不会记录。", "Keep the last {} entries on this PC. Items marked as sensitive by password managers are skipped.";crate::clipboard::MAX_RECENT));
                                if settings_search_focus::row(ui, Target::OpenClipboard, |ui| ui.button(crate::tr!("打开剪贴板", "Open Clipboard"))).clicked(){self.settings_open=false;self.shelf_tab=1;self.show_page(3);}
                            });
                            #[cfg(windows)]
                            settings_card(ui,|ui| self.shelf_api_settings(ui));
                        });
                    }
                    6=>{
                        let sub=|ui:&mut egui::Ui,title:&str,description:&str,value:&mut bool|{
                            ui.horizontal(|ui|{ui.add_space(22.0);ui.vertical(|ui|setting_row(ui,title,description,value));});
                        };
                        settings_label(ui,crate::tr!("提醒", "Alerts"));
                        settings_card(ui,|ui|{
                            settings_search_focus::row(ui, Target::EnableAlerts, |ui| setting_row(ui,crate::tr!("提醒总开关", "Enable Alerts"),crate::tr!("关闭后饮水、专注、待办及聊天软件提醒都不显示", "Show alerts for hydration, focus, tasks, and chat apps"),&mut self.settings.notifications));
                            ui.separator();
                            ui.add_enabled_ui(self.settings.notifications,|ui|{
                                settings_search_focus::row(ui, Target::Delivery, |ui| settings_control_row_right(ui,crate::tr!("提醒方式", "Delivery"),|ui|{
                                    settings_segmented(ui,&mut self.settings.system_notify,&[(false,crate::tr!("仅岛上", "Island Only")),(true,crate::tr!("加系统通知", "Add Windows"))],96.0);
                                }));
                                let hint=if self.settings.system_notify {
                                    crate::tr!("发送 Windows 系统通知时播放声音", "Play a sound with Windows notifications")
                                } else {
                                    crate::tr!("健康、专注、待办、会议、邮件和插件提醒只响一声，不发系统通知", "Chime for reminders, mail and plugins without a Windows notification")
                                };
                                setting_row(ui,crate::tr!("播放提示音", "Play Sound"),hint,&mut self.settings.sound);
                                ui.separator();
                                setting_row(ui,crate::tr!("消息亮光", "Message Light"),crate::tr!("来消息时，一束光沿岛的轮廓滑过一次", "A light sweeps once around the island when a message arrives"),&mut self.settings.message_light);
                            });
                        });
                        settings_label(ui,crate::tr!("系统提示", "System Alerts"));
                        settings_card(ui,|ui|{
                            settings_search_focus::row(ui, Target::SystemStatus, |ui| setting_row(ui,crate::tr!("系统状态", "System Status"),crate::tr!("音量、充电、网络和键盘状态", "Volume, charging, network, and keyboard status"),&mut self.settings.system_hud));
                            ui.add_enabled_ui(self.settings.system_hud,|ui|{
                                settings_search_focus::row(ui, Target::InputLanguage, |ui| sub(ui,crate::tr!("输入法切换提示", "Input Language Alerts"),crate::tr!("切换中英文或输入语言时，在岛上显示短提示", "Show a brief alert on the island when switching input languages"),&mut self.settings.input_language_hud));
                            });
                            ui.separator();
                            settings_search_focus::row(ui, Target::BluetoothConnections, |ui| setting_row(ui,crate::tr!("蓝牙设备连接", "Bluetooth Connections"),crate::tr!("连接与断开时提醒", "Show alerts when devices connect or disconnect"),&mut self.settings.bluetooth_notifications));
                        });
                        // 聊天软件：一个软件一行、一个开关；附属选项缩进跟在所属软件下面。
                        let master=self.settings.notifications;
                        settings_label(ui,crate::tr!("聊天软件", "Chat Apps"));
                        if !master {
                            ui.label(egui::RichText::new(crate::tr!("提醒总开关已关闭，打开后下面的提醒才会生效", "Turn on alerts to receive notifications from the apps below.")).size(12.0).color(Color32::from_rgb(230,150,40)));
                        }
                        let mut open_connect=false;
                        settings_card(ui,|ui|{
                            ui.add_enabled_ui(master,|ui|{
                                settings_search_focus::row(ui, Target::WeChat, |ui| setting_row(ui,crate::tr!("微信", "WeChat"),crate::tr!("根据任务栏闪动提醒，不读取联系人或聊天正文", "Detects taskbar flashes without reading contacts or messages"),&mut self.settings.wechat_notifications));
                                if self.settings.wechat_notifications {
                                    use crate::model::{WechatWakeMethod,KeyCombination};
                                    ui.horizontal(|ui|{ui.add_space(22.0);ui.vertical(|ui|{
                                        setting_row(ui,crate::tr!("托盘一键唤起", "Open from the Tray"),crate::tr!("微信缩在托盘时，点提醒直接唤起微信", "Click an alert to open WeChat when it is in the system tray"),&mut self.settings.wechat_tray_open);
                                        if !self.settings.wechat_tray_open {return;}
                                        settings_control_row_right(ui,crate::tr!("托盘唤起方式", "Open WeChat"),|ui|{
                                            settings_segmented(ui,&mut self.settings.wechat_wake_method,&[
                                                (WechatWakeMethod::Tray,crate::tr!("系统托盘", "System Tray")),
                                                (WechatWakeMethod::Shortcut,crate::tr!("快捷键优先", "Shortcut First")),
                                            ],72.0);
                                        });
                                        settings_hint(ui,match self.settings.wechat_wake_method {
                                            WechatWakeMethod::Tray=>crate::tr!("适合微信缩进托盘或同时使用多个账号。Windows 可能会展开隐藏图标。", "Use when WeChat is in the tray or multiple accounts are open. Windows may expand hidden tray icons."),
                                            WechatWakeMethod::Shortcut=>crate::tr!("适合微信单开且缩进托盘。点击提醒时模拟一次按键，未能唤起时改用系统托盘。", "Use with one WeChat account in the tray. Clicking an alert tries the shortcut first, then the system tray."),
                                        });
                                        if self.settings.wechat_wake_method==WechatWakeMethod::Shortcut {
                                            shortcut_control(ui, &mut self.settings.wechat_wake_shortcut, "Ctrl+Alt+W",
                                                Some(crate::tr!("清除微信组合键", "Clear WeChat shortcut")));
                                            settings_hint(ui,crate::tr!("先在岛仔录入组合键，再到微信「设置 → 快捷键」，把「显示/隐藏窗口」设成同一组键。如果微信已占用这组键，请在岛仔点「手动输入」。", "Record the shortcut in Daozai first, then set the same keys for Show/Hide Window in WeChat Settings → Shortcuts. If WeChat already uses those keys, choose Enter manually in Daozai."));
                                            if !self.settings.wechat_wake_shortcut.trim().is_empty() && KeyCombination::parse(&self.settings.wechat_wake_shortcut).is_none() {
                                                ui.add(egui::Label::new(egui::RichText::new(crate::tr!("当前使用系统托盘。组合键需用 Ctrl、Alt 或 Shift 搭配字母、数字、空格或 F1–F12。", "Using the system tray. Use Ctrl, Alt, or Shift with a letter, number, Space, or F1–F12.")).size(11.5).color(Color32::from_rgb(230,150,40))).wrap());
                                            }
                                        }
                                    });});
                                }
                                if master && !self.messenger_status(crate::app::Messenger::Wechat).is_empty(){settings_hint(ui,&self.messenger_status(crate::app::Messenger::Wechat));}
                                ui.separator();
                                settings_search_focus::row(ui, Target::WeCom, |ui| setting_row(ui,crate::tr!("企业微信", "WeCom"),"",&mut self.settings.wecom_notifications));
                                settings_search_focus::row(ui, Target::Feishu, |ui| setting_row(ui,crate::tr!("飞书", "Feishu"),"",&mut self.settings.feishu_notifications));
                                settings_search_focus::row(ui, Target::DingTalk, |ui| setting_row(ui,crate::tr!("钉钉", "DingTalk"),"",&mut self.settings.dingtalk_notifications));
                                settings_hint(ui,crate::tr!("企业微信、飞书、钉钉需在客户端开启任务栏闪动；点击提醒打开对应窗口。", "Enable taskbar flashing in WeCom, Feishu, or DingTalk. Click an alert to open its window."));
                                for client in crate::messenger::Messenger::OFFICE {
                                    if client.enabled(&self.settings) && !self.messenger_status(client).is_empty(){settings_hint(ui,&self.messenger_status(client));}
                                }
                                ui.separator();
                                settings_search_focus::row(ui, Target::QqApps, |ui| ui.horizontal(|ui|{
                                    ui.vertical(|ui|{
                                        ui.spacing_mut().item_spacing.y=2.0;
                                        ui.label(egui::RichText::new(crate::tr!("QQ 与其他应用", "QQ and Other Apps")).size(13.0).color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))));
                                        ui.label(egui::RichText::new(&self.listener_status).size(11.5).color(settings_color(ctx,Color32::from_gray(175),Color32::from_gray(90))));
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                                        if self.settings.read_notifications {
                                            if ui.button(if self.settings.qq_only{crate::tr!("断开 QQ 通知", "Disconnect QQ")}else{crate::tr!("断开系统通知", "Disconnect Windows Notifications")}).clicked(){self.pending.push(Cmd::DisconnectNotifications);}
                                        } else if ui.button(crate::tr!("连接…", "Connect…")).clicked(){open_connect=true;}
                                    });
                                }));
                                settings_search_focus::row(ui, Target::NotificationText, |ui| sub(ui,crate::tr!("显示通知正文", "Show Notification Text"),crate::tr!("适用于 QQ、Windows 通知和本机接入；屏幕共享时建议关闭", "Applies to QQ, Windows notifications, and local integrations. Turn off when sharing your screen."),&mut self.settings.notification_preview));
                                settings_control_row_right(ui,crate::tr!("外部通知时长","Banner duration"),|ui|{
                                    settings_segmented(ui,&mut self.settings.notification_duration_ds,&[
                                        (45,crate::tr!("4.5 秒","4.5 s")),(80,crate::tr!("8 秒","8 s")),(120,crate::tr!("12 秒","12 s"))
                                    ],63.0);
                                });
                                // 收到过通知的应用可能有几十个：默认收起，展开后用可点选的标签排成几行，不再一应用一行。
                                let before_apps=self.notification_apps.items.clone();
                                let total=self.notification_apps.items.len();
                                if total>0 {
                                    let on_count=self.notification_apps.items.iter().filter(|(_,_,enabled)|*enabled).count();
                                    ui.horizontal(|ui|{ui.add_space(22.0);ui.vertical(|ui|{
                                        egui::CollapsingHeader::new(egui::RichText::new(crate::tr!("按应用接收（已开 {on_count} / 共 {total}）", "Apps ({on_count} of {total} enabled)";)).size(12.5)).id_salt("settings-notification-apps").default_open(false).show(ui,|ui|{
                                            ui.horizontal_wrapped(|ui|{
                                                ui.spacing_mut().item_spacing=egui::vec2(6.0,6.0);
                                                for (_,name,enabled) in &mut self.notification_apps.items {
                                                    if settings_toggle_chip(ui,name,*enabled).clicked(){*enabled=!*enabled;}
                                                }
                                            });
                                            settings_hint(ui,crate::tr!("点选切换；绿色为接收，灰框为不接收。应用会在收到通知后出现在这里。", "Click an app to toggle its notifications. Green means enabled. Apps appear here after sending a notification."));
                                        });
                                    });});
                                }
                                if before_apps!=self.notification_apps.items{self.notification_apps.save();}
                            });
                        });
                        let connect_id=egui::Id::new("settings-notify-connect");
                        if open_connect {ctx.data_mut(|d|d.insert_temp(connect_id,true));}
                        if ctx.data(|d|d.get_temp::<bool>(connect_id)).unwrap_or(false) {
                            let mut close=false;
                            let modal=egui::Modal::new(connect_id.with("modal")).frame(settings_modal_frame(ctx)).backdrop_color(Color32::from_black_alpha(110)).show(ctx,|ui|{
                                ui.set_width(360.0);
                                settings_apply_style(ui);if settings_modal_title(ui,crate::tr!("连接 QQ 与其他应用", "Connect QQ and Other Apps")){close=true;}
                                if ui.add_sized([ui.available_width(),30.0],egui::Button::new(crate::tr!("只连接 QQ", "Connect Only QQ"))).clicked(){self.pending.push(Cmd::RequestQqNotifications);close=true;}
                                settings_hint(ui,crate::tr!("QQ 需开启系统通知；新通知在岛上显示约 4.5 秒，默认隐藏正文。", "Enable Windows notifications in QQ. New alerts appear on the island for about 4.5 seconds, with message text hidden by default."));
                                ui.add_space(6.0);
                                if ui.add_sized([ui.available_width(),30.0],egui::Button::new(crate::tr!("连接所有应用通知", "Connect All App Notifications"))).clicked(){self.pending.push(Cmd::RequestNotifications);close=true;}
                                settings_hint(ui,crate::tr!("只接收 Windows 通知中心可见的内容；应用会在收到通知后出现在列表里。", "Only receives notifications shown in Windows Notification Center. Apps appear in the list after sending a notification."));
                                ui.add_space(8.0);
                                if ui.button(crate::tr!("取消", "Cancel")).clicked(){close=true;}
                            });
                            if close || modal.should_close() {ctx.data_mut(|d|d.remove::<bool>(connect_id));}
                        }
                        #[cfg(windows)]
                        self.plugin_notice_settings(ui);
                    }
                    7=>{
                        let mut add_mail=false;
                        let on=self.settings_feature_header(ui,crate::app::MAIL_PAGE,crate::tr!("新邮件提醒与验证码；岛上歌词模式显示右侧图标", "Mail and verification code alerts, with an icon next to island lyrics"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|{
                        settings_label(ui,crate::tr!("设置", "Settings"));
                        settings_card(ui,|ui|{
settings_search_focus::row(ui, Target::VerificationOnly, |ui| setting_row(ui,crate::tr!("仅提醒验证邮件", "Only Alert for Verification Mail"),crate::tr!("验证码或验证链接邮件才提醒；其他邮件静默收进列表，可随时查看。", "Only verification codes and links alert you. Other mail still appears in the inbox."),&mut self.settings.mail_code_only_notifications));
                            ui.separator();
                            settings_search_focus::row(ui, Target::VerificationHighlight, |ui| setting_row(ui,crate::tr!("验证码高亮", "Highlight Verification Codes"),crate::tr!("识别到验证码时在岛上放大显示，点击即复制", "Show a large code on the island. Click to copy."),&mut self.settings.mail_code));
                            ui.separator();
                            setting_row(ui,crate::tr!("验证时自动弹出邮件", "Open Mail for Verification"),crate::tr!("收到验证码或验证链接时，岛仔自动切到邮件页并展开，点击即可复制或打开链接", "When a code or verification link arrives, open the mail page and expand it. Click to copy the code or open the link."),&mut self.settings.mail_auto_open);
                            ui.separator();
                            ui.add_enabled_ui(self.settings.mail_code,|ui|{
settings_search_focus::row(ui, Target::HiddenCodes, |ui| setting_row(ui,crate::tr!("避让时弹出验证码", "Show Codes While Hidden"),crate::tr!("自动避让时短暂显示新收到的验证码，点击即可复制；需要开启「浏览器前台时极简」", "Briefly show new codes even when the island hides automatically. Requires the browser minimal mode. Click to copy."),&mut self.settings.mail_code_popup));
                            });
                            ui.separator();
                            let sync_before=self.settings.mail_sync_operations;
                            ui.add_enabled_ui(self.mail.manage.pending.is_empty(),|ui|{
                                settings_search_focus::row(ui, Target::SyncMailChanges, |ui| setting_row(ui,crate::tr!("同步邮件操作到邮箱", "Sync Mail Changes"),crate::tr!("已读、删除和恢复同步到邮箱；关闭时只整理岛仔里的记录，切换不会补交之前的操作", "Sync read, delete, and restore actions to your mail server. Changes made while this setting is off stay in Daozai."),&mut self.settings.mail_sync_operations));
                            });
                            if sync_before!=self.settings.mail_sync_operations{self.mail_manage_mode_changed();}
                            ui.separator();
                            ui.horizontal(|ui|{
                                ui.vertical(|ui|{
                                    ui.spacing_mut().item_spacing.y=2.0;
                                    ui.label(egui::RichText::new(crate::tr!("会议提前", "Meeting Alert Lead Time")).size(13.0).color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))));
                                    ui.label(egui::RichText::new(crate::tr!("{} 分钟 · 与日程共用", "{} min · Shared with Calendar";self.settings.mail_ics)).size(11.5).color(settings_color(ctx,Color32::from_gray(175),Color32::from_gray(90))));
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{if ui.button(crate::tr!("在日程中设置 ›", "Open Calendar Settings ›")).clicked(){self.settings_tab=8;}});
                            });
                            settings_advanced(ui,"settings-mail-advanced",|ui|{
settings_search_focus::row(ui, Target::HideCodes, |ui| setting_choices(ui,crate::tr!("验证码隐藏", "Hide Codes"),&mut self.settings.mail_code_hide_seconds,[15,60,300],crate::tr!("秒", "s")));
                                settings_hint(ui,crate::tr!("验证码或验证链接卡片到点自动收起，岛体同时收回；邮件里写明更短有效期时提前隐藏。隐藏不代表失效，主动查看后 15 秒再次隐藏。", "Codes and verification-link cards hide automatically when they expire, and the island collapses too. A shorter validity stated in the mail hides them sooner. Hiding does not invalidate a code; viewing it hides it again after 15 seconds."));
                                settings_search_focus::row(ui, Target::MailCheckInterval, |ui| setting_choices_text(ui,crate::tr!("检查间隔", "Check Interval"),&mut self.settings.mail_interval,&[(10,crate::tr!("实时", "Real-time")),(60,crate::tr!("60 秒", "60 s")),(120,crate::tr!("120 秒", "120 s")),(300,crate::tr!("300 秒", "300 s"))],56.0));
                                settings_hint(ui,crate::tr!("支持推送的邮箱始终实时收信；「实时」每 10 秒检查一次，其余档位只用于不支持推送的邮箱。", "Accounts with push get mail in real time. Real-time checks every 10 seconds; other intervals apply to accounts without push."));
                            });
                        });
                        ui.horizontal(|ui|{
                            settings_label(ui,crate::tr!("邮箱账号", "Mail Accounts"));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM),|ui|{if ui.button(crate::tr!("＋ 添加邮箱", "＋ Add Account")).clicked(){add_mail=true;}});
                        });
                        settings_card(ui,|ui|{
                            if self.mail.accounts.is_empty(){ui.label(egui::RichText::new(crate::tr!("还没有邮箱。点「＋ 添加邮箱」，保存后自动连接。", "Add a mail account to connect.")).size(12.0).color(settings_color(ctx,Color32::from_gray(195),Color32::from_gray(60))));}
                            let total=self.mail.accounts.len();
                            let(mut changed,mut remove,mut test)=(false,None,None);
                            for i in 0..total{
                                let(email,provider)=(self.mail.accounts[i].email.clone(),self.mail.accounts[i].provider);
                                let status=self.mail.status_of(&email).label();
                                let mut on=self.mail.accounts[i].enabled;
                                if i>0{ui.separator();}
                                // 点邮箱地址即复制：地址是这行里最常被拿走的内容，不额外挤一个按钮。
                                let copy_id=ui.make_persistent_id(("mail-email-copy",i));
                                let copied=ui.data(|d|d.get_temp::<f64>(copy_id)).is_some_and(|at|self.t-at<1.6);
                                let text=if copied{"已复制".to_string()}else{email.clone()};
                                let color=if copied{settings_color(ctx,Color32::from_rgb(120,215,170),Color32::from_rgb(24,120,80))}else{settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))};
                                let row=ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(color)).sense(egui::Sense::click())).on_hover_text("点击复制邮箱地址");
                                if row.hovered(){ctx.set_cursor_icon(egui::CursorIcon::PointingHand);}
                                if row.clicked(){self.pending.push(Cmd::Copy(email.clone()));ui.data_mut(|d|d.insert_temp(copy_id,self.t));ctx.request_repaint_after(std::time::Duration::from_millis(400));}
                                ui.label(egui::RichText::new(format!("{} · {}",provider.label(),status)).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                                if provider != crate::mail::Provider::Microsoft
                                    && mail_connection_choice(ui, ("mail-account-connection", email.as_str()), &mut self.mail.accounts[i].use_windows_proxy)
                                {
                                    changed = true;
                                    self.mail.note = crate::tr!("{email}：连接方式已更新", "{email}: Connection updated";);
                                }
                                ui.horizontal(|ui|{
                                    if ui.add_sized([66.0,30.0],egui::Button::new(crate::tr!("测试", "Test"))).clicked(){test=Some(i);}
                                    if ui.add_sized([66.0,30.0],egui::Button::new(crate::tr!("删除", "Remove"))).clicked(){remove=Some(i);}
                                    ui.add_space(8.0);
                                    ui.label(egui::RichText::new(crate::tr!("启用", "Enabled")).size(12.0).color(settings_color(ctx,Color32::from_gray(190),Color32::from_gray(65))));
                                    if switch(ui,&mut on){self.mail.accounts[i].enabled=on;changed=true;}
                                });
                            }
                            // 导出含明文授权码，先让用户确认一步，再写文件并定位到资源管理器。
                            // Outlook / Hotmail 用浏览器登录，本机只有 refresh token、没有授权码，不参与导出。
                            if !self.mail.accounts.is_empty(){
                                ui.separator();
                                let confirm_id=ui.make_persistent_id("mail-export-confirm");
                                let result_id=ui.make_persistent_id("mail-export-result");
                                let confirming=ui.data(|d|d.get_temp::<bool>(confirm_id)).unwrap_or(false);
                                let exportable=crate::mail::exportable(&self.mail.accounts).len();
                                let skipped=self.mail.accounts.len()-exportable;
                                if exportable==0{
                                    ui.label(egui::RichText::new(format!("这 {skipped} 个邮箱都用浏览器登录，本机没有授权码，不需要导出")).size(11.5).color(settings_color(ctx,Color32::from_gray(195),Color32::from_gray(60))));
                                }else if !confirming{
                                    ui.horizontal_wrapped(|ui|{
                                        if ui.button("导出邮箱与授权码").clicked(){ui.data_mut(|d|d.insert_temp(confirm_id,true));}
                                        let note=if skipped>0{format!("导出为文本文件，保存在数据目录的 exports 文件夹；{skipped} 个 Outlook / Hotmail 无授权码，不导出")}else{"导出为文本文件，保存在数据目录的 exports 文件夹".to_string()};
                                        ui.label(egui::RichText::new(note).size(11.5).color(settings_color(ctx,Color32::from_gray(195),Color32::from_gray(60))));
                                    });
                                }else{
                                    let warning=if skipped>0{format!("将把 {exportable} 个邮箱的授权码以明文写入本机文件（跳过 {skipped} 个 Outlook / Hotmail），确认导出？")}else{format!("将把 {exportable} 个邮箱的授权码以明文写入本机文件，确认导出？")};
                                    ui.label(egui::RichText::new(warning).size(12.0).color(settings_color(ctx,Color32::from_rgb(235,180,90),Color32::from_rgb(150,90,20))));
                                    ui.horizontal(|ui|{
                                        if ui.button("确认导出").clicked(){
                                            let report=crate::mail::export(&self.mail.accounts);
                                            ui.data_mut(|d|d.insert_temp(confirm_id,false));
                                            match report{
                                                Ok(export)=>{
                                                    let missing=if export.missing>0{format!("，{} 个未取到授权码",export.missing)}else{String::new()};
                                                    let skipped=if export.skipped>0{format!("，跳过 {} 个浏览器登录账号",export.skipped)}else{String::new()};
                                                    ui.data_mut(|d|d.insert_temp(result_id,(format!("已导出 {} 个邮箱{missing}{skipped}：{}",export.accounts,export.path.display()),self.t)));
                                                    self.pending.push(Cmd::Reveal(export.path));
                                                }
                                                Err(error)=>{ui.data_mut(|d|d.insert_temp(result_id,(format!("导出失败：{error}"),self.t)));}
                                            }
                                        }
                                        if ui.button("取消").clicked(){ui.data_mut(|d|d.insert_temp(confirm_id,false));}
                                    });
                                }
                                if let Some((text,_))=ui.data(|d|d.get_temp::<(String,f64)>(result_id)).filter(|(_,at)|self.t-*at<10.0){
                                    ui.label(egui::RichText::new(text).size(11.5).color(settings_color(ctx,Color32::from_gray(210),Color32::from_gray(55))));
                                }
                            }
                            if changed{self.mail_accounts_changed();}
                            if let Some(i)=remove{
                                let email=self.mail.accounts[i].email.clone();
                                let credential=self.mail.accounts[i].credential_key();
                                self.mail.accounts.remove(i);
                                crate::mail::secrets::delete(&credential);
                                self.mail.status.remove(&email.to_ascii_lowercase());
                                self.mail.note=crate::tr!("{email}：已移除，凭据已从系统凭据管理器删除", "{email}: Account and stored credentials removed";);
                                self.mail_accounts_changed();
                            }
                            if let Some(i)=test{
                                let account=self.mail.accounts[i].clone();
                                if let Err(error)=account.endpoint(){
                                    self.mail.note=error;
                                }else{
                                match crate::mail::secrets::load(&account.credential_key()){
                                    Ok(pass)=>{self.mail.testing=Some(account.email.clone());self.mail.note=crate::tr!("{}：正在测试连接…", "{}: Testing connection…";account.email);self.pending.push(Cmd::MailTest(account,pass));}
                                    Err(e)=>self.mail.note=format!("{}：{e}",account.email),
                                }
                                }
                            }
                                                    if !self.mail.note.is_empty(){ui.add_space(3.0);ui.add(egui::Label::new(egui::RichText::new(&self.mail.note).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75)))).wrap());}
                        });
                        });
                        // 浏览器登录在后台线程等待回调，这里每帧取一次结果。
                        if let Some(rx)=self.mail.form.signin.take(){
                            match rx.try_recv(){
                                Ok(Ok(signed))=>{
                                    if !signed.email.is_empty(){self.mail.form.email=signed.email;}
                                    self.mail.form.password=signed.refresh;
                                    self.mail.note=format!("{}：Microsoft 登录完成，点「保存并开始监控」",self.mail.form.email);
                                }
                                Ok(Err(error))=>self.mail.note=error,
                                Err(std::sync::mpsc::TryRecvError::Empty)=>self.mail.form.signin=Some(rx),
                                Err(std::sync::mpsc::TryRecvError::Disconnected)=>self.mail.note="浏览器登录线程意外结束，请重试".into(),
                            }
                        }
                        #[cfg(feature="sdk-js")]
                        self.plugins.settings(ui,"mail",on);
                        // 添加邮箱：一次性的长表单放进弹窗，页面上只保留账号列表。
                        let form_id=egui::Id::new("settings-mail-add");
                        if add_mail {self.mail.form.open=true;self.mail.note.clear();}
                        if self.mail.form.open {
                            let mut close=false;
                            let modal=egui::Modal::new(form_id).frame(settings_modal_frame(ctx)).backdrop_color(Color32::from_black_alpha(110)).show(ctx,|ui|{
                            ui.set_width(440.0);
                            settings_apply_style(ui);if settings_modal_title(ui,crate::tr!("添加邮箱", "Add Mail Account")){close=true;}
                            ui.spacing_mut().item_spacing.y=8.0;
                            settings_control_row(ui,crate::tr!("邮箱服务", "Provider"),56.0,|ui|{
                                let width=if crate::locale::is_english(){188.0}else{160.0};
                                egui::ComboBox::from_id_salt("mail-provider").width(width).selected_text(self.mail.form.provider.label()).show_ui(ui,|ui|{
                                    for p in crate::mail::Provider::ALL{if ui.selectable_label(self.mail.form.provider==p,p.label()).clicked(){self.mail.form.provider=p;}}
                                }).response
                            });
                            ui.add_space(5.0);
                            let microsoft=self.mail.form.provider==crate::mail::Provider::Microsoft;
                            ui.label(egui::RichText::new(if microsoft{crate::tr!("连接微软邮箱", "Connect a Microsoft Account")}else{crate::tr!("获取授权码或专用密码", "Get an app password or authorization code")}).size(12.5).strong());
                            ui.add(egui::Label::new(egui::RichText::new(self.mail.form.provider.hint()).size(12.0).color(settings_color(ctx,Color32::from_gray(200),Color32::from_gray(55)))).wrap());
                            let (label,url)=self.mail.form.provider.setup_link();
                            if !url.is_empty() && ui.link(label).clicked(){self.pending.push(Cmd::OpenUrl(url.into()));}
                            ui.add_space(8.0);
                            if self.mail.form.provider==crate::mail::Provider::Custom {
                                settings_control_row(ui,crate::tr!("IMAP 主机", "IMAP Host"),80.0,|ui|{ui.text_edit_singleline(&mut self.mail.form.custom.host)});
                                settings_control_row(ui,crate::tr!("TLS 端口", "TLS Port"),80.0,|ui|{ui.add(egui::DragValue::new(&mut self.mail.form.custom.port).range(1..=65535))});
                                settings_control_row(ui,crate::tr!("登录用户名", "Username"),80.0,|ui|{ui.add(egui::TextEdit::singleline(&mut self.mail.form.custom.username).vertical_align(egui::Align::Center).hint_text(crate::tr!("留空使用邮箱地址", "Leave blank to use your email address")))});
                            }
                            let input_width=(ui.available_width()-56.0-48.0-2.0*ui.spacing().item_spacing.x).max(100.0);
                            settings_control_row(ui,crate::tr!("邮箱", "Email"),56.0,|ui|{
                                ui.add_sized([input_width,30.0],egui::TextEdit::singleline(&mut self.mail.form.email).vertical_align(egui::Align::Center).hint_text(crate::tr!("输入邮箱地址", "Enter email address")))
                            });
                            mail_connection_choice(ui, "mail-form-connection", &mut self.mail.form.use_windows_proxy);
                            settings_hint(ui,if self.mail.form.use_windows_proxy{
                                crate::tr!("仅支持无需认证的手动 HTTP 代理。代理需允许连接 IMAP 端口，暂不支持 PAC 自动配置。","Requires a manual HTTP proxy that allows IMAP without authentication. PAC is unsupported.")
                            }else{
                                crate::tr!("收信需要 IMAP 加密连接（通常为 993 端口）。公司或校园网络可能限制访问。","Mail uses IMAP over TLS, usually on port 993. Your network may restrict IMAP.")
                            });
                            let target = crate::mail::Account {
                                custom: (self.mail.form.provider == crate::mail::Provider::Custom).then(|| self.mail.form.custom.clone()),
                                email: self.mail.form.email.trim().to_owned(),
                                provider: self.mail.form.provider,
                                enabled: true,
                                use_windows_proxy: self.mail.form.use_windows_proxy,
                            };
                            if microsoft{
                                let pending=self.mail.form.signin.is_some();
                                let signed=!self.mail.form.password.is_empty();
                                ui.horizontal(|ui|{
                                    if ui.add_enabled(!pending,egui::Button::new(if pending{"等待浏览器…"}else{"用浏览器登录 Microsoft"})).clicked(){
                                        let email=self.mail.form.email.trim().to_string();
                                        if !email.contains('@'){self.mail.note="请先填邮箱地址".into();}
                                        else{match crate::microsoft_oauth::begin(&email){
                                            Ok(flow)=>{
                                                let url=flow.url().to_string();
                                                self.pending.push(Cmd::OpenUrl(url));
                                                let (tx,rx)=std::sync::mpsc::channel();
                                                std::thread::spawn(move||{let _=tx.send(crate::microsoft_oauth::wait(flow));});
                                                self.mail.form.signin=Some(rx);
                                                self.mail.note="已打开浏览器，请登录并同意授权…".into();
                                            }
                                            Err(error)=>self.mail.note=error,
                                        }}
                                    }
                                    ui.label(egui::RichText::new(if pending{"浏览器里完成后自动回到这里"}else if signed{"已取得登录，点保存"}else{"不需要授权码"}).size(11.5).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                                });
                            }else{
                                if let Err(error)=target.endpoint(){ui.add(egui::Label::new(error).wrap());}
                                settings_control_row(ui,crate::tr!("授权码", "App Password"),56.0,|ui|{
                                    let field=ui.add_sized([input_width,30.0],egui::TextEdit::singleline(&mut self.mail.form.password).vertical_align(egui::Align::Center).password(!self.mail.form.show).hint_text(crate::tr!("输入邮箱授权码", "Enter mail app password")));
                                    if ui.add_sized([48.0,30.0],egui::Button::new(if self.mail.form.show{crate::tr!("隐藏", "Hide")}else{crate::tr!("显示", "Show")})).clicked(){self.mail.form.show=!self.mail.form.show;}
                                    field
                                });
                            }
                            ui.horizontal(|ui|{
                                let test = ui.button(crate::tr!("测试连接", "Test Connection")).clicked();
                                let save = ui.button(crate::tr!("保存并开始监控", "Save and Connect")).clicked();
                                if test || save {
                                    let email = target.email.clone();
                                    if !email.contains('@'){self.mail.note=crate::tr!("请先填邮箱地址", "Enter an email address.").into();}
                                    else if let Err(error)=target.endpoint(){self.mail.note=error;}
                                    else if self.mail.form.password.is_empty(){self.mail.note=if microsoft{crate::tr!("请先点「用浏览器登录 Microsoft」", "Sign in with Microsoft in the browser first.").into()}else{crate::tr!("请先填授权码（不是邮箱登录密码）", "Enter an app password or authorization code.").into()};}
                                    else if test {
                                        self.mail.testing=Some(email.clone());
                                        self.mail.note=crate::tr!("{email}：正在测试连接…", "{email}: Testing connection…";);
                                        self.pending.push(Cmd::MailTest(target, self.mail.form.password.clone()));
                                    } else {
                                        match crate::mail::secrets::save(&target.credential_key(),&self.mail.form.password){
                                            Ok(())=>{
                                                if let Some(slot)=self.mail.accounts.iter_mut().find(|a|a.email.eq_ignore_ascii_case(&email)){*slot=target;}else{self.mail.accounts.push(target);}
                                                self.mail.form.password.clear();
                                                self.mail.note=crate::tr!("{email}：已保存，正在连接…", "{email}: Saved. Connecting…";);
                                                self.mail_accounts_changed();
                                            }
                                            Err(e)=>self.mail.note=e,
                                        }
                                    }
                                }
                            });
                            // 测试连接、保存与浏览器登录的提示必须画在弹窗里：写在背后的账号列表会被遮罩挡住，等于没提示。
                            if !self.mail.note.is_empty(){
                                let failed=self.mail.note.contains("失败")||self.mail.note.contains("无法")||self.mail.note.contains("请先")||self.mail.note.contains("意外");
                                let color=if failed{settings_color(ctx,Color32::from_rgb(240,96,96),Color32::from_rgb(184,34,34))}else{settings_color(ctx,Color32::from_gray(200),Color32::from_gray(55))};
                                ui.add(egui::Label::new(egui::RichText::new(&self.mail.note).size(12.0).color(color)).wrap());
                            }
                            ui.label(egui::RichText::new(if microsoft{"登录凭据（refresh token）保存在 Windows 凭据管理器中。"}else{"授权码存储在 Windows 凭据管理器中。"}).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                            ui.label(egui::RichText::new("图片中的验证码请在邮箱查看。").size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                            });
                            // 保存后弹窗保持打开，结果和「测试连接」都在这里；用户自己关闭。
                            if close || modal.should_close() {
                                self.mail.form.open = false;
                                self.mail.form.use_windows_proxy = false;
                            }
                            }
                        }
                    8=>{
                        ui.spacing_mut().item_spacing.y=4.0;
                        let mut open_add=false;
                        let on=self.settings_feature_header(ui,crate::app::CALENDAR_PAGE,crate::tr!("月历、邮件邀请与工作日程", "Calendar, email invitations, and work events"),|_,_|{});
                        ui.add_enabled_ui(on,|ui|{
                        settings_label(ui,crate::tr!("设置", "Settings"));
                        settings_card(ui,|ui|{
                            settings_search_focus::row(ui, Target::CalendarSync, |ui| setting_row(ui,crate::tr!("自动同步", "Auto Sync"),crate::tr!("每 5 分钟更新日程；关闭后可点「立即同步」", "Refresh events every 5 minutes. You can also sync manually."),&mut self.settings.calendar_auto_sync));
                            ui.separator();
                            settings_search_focus::row(ui, Target::MeetingLead, |ui| {
                                setting_choices(ui,crate::tr!("会议提前", "Alert Lead"),&mut self.settings.mail_ics,[5,15,30],crate::tr!("分钟", " min"));
                                settings_hint(ui,crate::tr!("与邮件中的会议邀请共用提醒，同一场会议只提醒一次。", "Calendar and email invitations share one alert per meeting."));
                            });
                        });
                        #[cfg(feature="sdk-js")] self.plugins.settings(ui,"calendar",on);
                        settings_label(ui,crate::tr!("日历账号", "Calendar Account"));
                        let mut import=false;
                        settings_card(ui,|ui|{
                        if let Some(cfg)=self.calendar.config.clone(){
                                let n=self.calendar.events.len();
                                // 一行：平台图标、名称与状态，右侧立即同步和断开。
                                ui.horizontal(|ui|{
                                    let (rect,_)=ui.allocate_exact_size(egui::vec2(28.0,28.0),egui::Sense::hover());
                                    ui.painter().rect_filled(rect,7.0,Color32::from_rgb(51,112,255));
                                    ui.painter().text(rect.center(),egui::Align2::CENTER_CENTER,cfg.provider.label().chars().next().unwrap_or('日'),egui::FontId::proportional(13.0),Color32::WHITE);
                                    ui.vertical(|ui|{
                                        ui.spacing_mut().item_spacing.y=2.0;
                                        ui.label(egui::RichText::new(crate::tr!("{} · 最后同步 {}", "{} · Last synced {}";cfg.provider.label(),if self.calendar.last_sync.is_empty(){"—".to_string()}else{self.calendar.last_sync.clone()})).size(13.0).color(settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))));
                                        let status = if self.calendar.connected {
                                            if n == 0 && !self.calendar.warning.is_empty() { crate::tr!("● 已连接 · 日程同步不完整", "● Connected · Incomplete sync").into() }
                                            else { crate::tr!("● 已连接 · 未来 24 小时 {n} 个日程", "● Connected · {n} events in the next 24 hours";) }
                                        } else if self.calendar.failures == 0 { crate::tr!("● 正在连接…", "● Connecting…").into() }
                                        else { crate::tr!("● 上次连接失败 · 已知 {n} 个日程", "● Last connection failed · {n} known events";) };
                                        ui.label(egui::RichText::new(status).size(11.5).color(if self.calendar.connected{settings_color(ctx,Color32::from_rgb(120,220,160),Color32::from_rgb(24,121,64))}else{settings_color(ctx,Color32::from_rgb(240,180,110),Color32::from_rgb(145,89,12))}));
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                                        if ui.add_enabled(!self.calendar.testing,egui::Button::new(crate::tr!("断开", "Disconnect"))).clicked(){self.pending.push(Cmd::CalendarForget);}
                                        if ui.button(crate::tr!("立即同步", "Sync Now")).clicked(){self.calendar.note=crate::tr!("正在同步…", "Syncing…").into();self.calendar.note_error=false;self.pending.push(Cmd::CalendarSync);}
                                    });
                                });
                                if let Some(feed)=self.calendar.feeds.iter().find(|feed|feed.config==cfg) {
                                    let status=if feed.month.loading {crate::tr!("正在同步本月日程…", "Syncing this month's events…").to_owned()}
                                        else if !feed.month.error.is_empty(){crate::tr!("本月同步失败：{}", "Monthly sync failed: {}";feed.month.error)}
                                        else if feed.month.loaded==Some(self.calendar.view.month){crate::tr!("{} {} {} 个日程", "{} · {} · Events: {}";self.calendar.view.month.format("%Y-%m"),if feed.month.warning.is_empty(){crate::tr!("已同步", "Synced")}else{crate::tr!("已读取", "Loaded")},feed.month.events.len())}
                                        else {String::new()};
                                    if !status.is_empty(){ui.add(egui::Label::new(egui::RichText::new(status).size(12.0)).wrap());}
                                    if !feed.month.warning.is_empty(){ui.add(egui::Label::new(egui::RichText::new(crate::tr!("本月部分日程未同步：{}", "Some events this month did not sync: {}";feed.month.warning)).size(12.0).color(settings_color(ctx,Color32::from_rgb(238,181,91),Color32::from_rgb(139,88,12)))).wrap());}
                                }
                                if !self.calendar.warning.is_empty(){ui.add(egui::Label::new(egui::RichText::new(crate::tr!("同步提示：{}", "Sync notice: {}";self.calendar.warning)).size(12.0).color(settings_color(ctx,Color32::from_rgb(238,181,91),Color32::from_rgb(139,88,12)))).wrap());}
                                if !self.calendar.error.is_empty(){
                                    ui.add(egui::Label::new(egui::RichText::new(&self.calendar.error).size(12.0).color(settings_color(ctx,Color32::from_rgb(240,96,96),Color32::from_rgb(184,34,34)))).wrap());
                                }
                                ui.separator();
                        }else{
                            ui.label(egui::RichText::new(crate::tr!("还没有连接日历。添加飞书、钉钉等日历，或导入 .ics 文件。", "Connect a calendar such as Feishu or DingTalk, or import an .ics file.")).size(12.0).color(settings_color(ctx,Color32::from_gray(195),Color32::from_gray(60))));
                        }
                        ui.horizontal(|ui|{
                            if ui.button(if self.calendar.config.is_some(){crate::tr!("更换日历", "Change Calendar")}else{crate::tr!("＋ 添加日历", "＋ Add Calendar")}).clicked(){open_add=true;}
                            if ui.button(crate::tr!("导入 .ics 文件", "Import .ics")).clicked(){import=true;}
                        });
                        if !self.calendar.import_note.is_empty(){settings_hint(ui,&self.calendar.import_note);}
                        });
                        if import {self.pending.push(Cmd::CalendarImport);}
                        });
                        // 添加日历：选平台、填账号、获取方法、导入 .ics 都在弹窗里。
                        let add_id=egui::Id::new("settings-calendar-add");
                        if open_add {self.calendar.form.show_add_dialog();}
                        if self.calendar.form.open {
                            let mut close=false;
                            let modal=egui::Modal::new(add_id.with("modal")).frame(settings_modal_frame(ctx)).backdrop_color(Color32::from_black_alpha(110)).show(ctx,|ui|{
                            ui.set_width(460.0);
                            ui.spacing_mut().item_spacing.y=6.0;
                            settings_apply_style(ui);if settings_modal_title(ui,crate::tr!("添加日历", "Add Calendar")){close=true;}
                            settings_label(ui,crate::tr!("选择日历平台", "Calendar Provider"));
                            egui::Frame::new().fill(settings_color(ctx,Color32::from_rgb(29,29,31),Color32::from_rgb(236,239,244))).corner_radius(8.0).inner_margin(3).show(ui,|ui|{
                                ui.set_min_width(ui.available_width());
                                ui.spacing_mut().item_spacing.x=2.0;
                                // 六个平台分两行：飞书 / 钉钉 / 企业微信，iCloud / CalDAV / Exchange。
                                let width=((ui.available_width()-4.0)/3.0).max(80.0);
                                for row in crate::calendar::Provider::ALL.chunks(3){
                                    ui.horizontal(|ui|{
                                        for &p in row{
                                            let selected=self.calendar.form.provider==p;
                                            let button=egui::Button::new(egui::RichText::new(p.label()).size(13.0).color(if selected{settings_color(ctx,Color32::WHITE,Color32::from_rgb(30,34,41))}else{settings_color(ctx,Color32::from_gray(190),Color32::from_gray(65))}))
                                                .fill(if selected{settings_color(ctx,Color32::from_rgb(81,81,85),Color32::from_rgb(208,217,231))}else{Color32::TRANSPARENT})
                                                .stroke(egui::Stroke::NONE).corner_radius(6.0);
                                            let button=ui.add_enabled_ui(!self.calendar.testing,|ui|ui.add_sized([width,30.0],button)).inner;
                                            let button=match p{
                                                crate::calendar::Provider::ICloud=>button.on_hover_text(crate::tr!("苹果日历：Apple ID + App 专用密码", "Apple Calendar: Use your Apple ID and an app-specific password")),
                                                crate::calendar::Provider::Custom=>button.on_hover_text(crate::tr!("任意 CalDAV 日历：Nextcloud、群晖、Fastmail 等", "Any CalDAV calendar, including Nextcloud, Synology, and Fastmail")),
                                                crate::calendar::Provider::Exchange=>button.on_hover_text(crate::tr!("公司自建或第三方 Exchange 日历（ActiveSync），只读同步", "Read-only sync for company or third-party Exchange calendars (ActiveSync)")),
                                                _=>button,
                                            };
                                            if button.clicked() && !selected{
                                                self.select_calendar_provider(p);
                                            }
                                        }
                                    });
                                }
                            });
                            if calendar_account_inputs(ui, &mut self.calendar.form, false) {
                                self.calendar.note=crate::tr!("已从粘贴内容中填入用户名和密码", "Filled in the username and password from the pasted text").into();
                                self.calendar.note_error=false;
                            }
                            ui.add_space(9.0);
                            if calendar_test_button(ui, self.calendar.testing) {
                                match calendar_connection_input(&self.calendar.form) {
                                    Ok(config) => {
                                        self.calendar.testing = true;
                                        self.calendar.form.close_after_save = true;
                                        self.calendar.test_password = self.calendar.form.password.clone();
                                        self.calendar.note = crate::tr!("正在连接日历…", "Connecting to calendar…").into();
                                        self.calendar.note_error = false;
                                        self.pending.push(Cmd::CalendarTest(config, self.calendar.form.password.clone()));
                                    }
                                    Err(error) => { self.calendar.note = error; self.calendar.note_error = true; }
                                }
                            }
                            ui.add_space(5.0);
                            ui.label(egui::RichText::new(crate::tr!("连接成功后保存，密码存储在 Windows 凭据管理器中。", "After a successful connection, the password is saved in Windows Credential Manager.")).size(11.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                            if !self.calendar.note.is_empty(){
                                ui.add_space(5.0);
                                let color=if self.calendar.note_error{settings_color(ctx,Color32::from_rgb(255,125,125),Color32::from_rgb(184,34,34))}else{settings_color(ctx,Color32::from_gray(210),Color32::from_gray(55))};
                                ui.add(egui::Label::new(egui::RichText::new(&self.calendar.note).size(12.0).color(color)).wrap());
                            }
                            });
                            if close || modal.should_close() {self.calendar.form.dismiss_add_dialog();}
                        }
                    }
                    _=>{
                        settings_label(ui,crate::tr!("岛仔 Daozai", "Daozai"));
                        settings_card(ui,|ui|{
                            ui.spacing_mut().item_spacing.y=5.0;
                            settings_search_focus::row_for(ui, &[Target::AutomaticUpdates, Target::CheckUpdates], |ui| ui.horizontal(|ui|{
                                ui.label(egui::RichText::new(crate::tr!("版本 {}", "Version {}";env!("CARGO_PKG_VERSION"))).size(13.0));
                                ui.add_space(8.0);
                                let toggle = ui.add_enabled(crate::updates::AUTO_UPDATE_AVAILABLE, egui::Checkbox::new(
                                    &mut self.settings.auto_update, crate::tr!("自动更新", "Automatic updates")));
                                if toggle.changed() {
                                    self.updates.set_auto_update(self.settings.auto_update);
                                }
                                toggle.on_hover_text(crate::tr!("后台下载，从托盘退出岛仔时安装，下次打开即生效。", "Download updates in the background and install when you quit from the tray."))
                                    .on_disabled_hover_text(crate::tr!("自动更新仅在 Windows 正式版中可用。", "Automatic updates are available in Windows release builds."));
                                ui.vertical(|ui|self.updates.ui(ui));
                            }));
                            ui.label(egui::RichText::new(crate::tr!("桌面顶部的音乐、专注、提醒与日程小助手。", "Music, focus timers, alerts, and your calendar at the top of your desktop.")).size(12.0).color(settings_color(ctx,Color32::from_gray(180),Color32::from_gray(75))));
                            ui.horizontal_wrapped(|ui|{
                                ui.spacing_mut().button_padding.x=6.0;
                                ui.spacing_mut().item_spacing.x=6.0;
                                if ui.button(crate::tr!("打开本地数据目录", "Open Data Folder")).clicked(){self.pending.push(Cmd::Open(crate::model::config_dir()));}
                                if ui.button(crate::tr!("收集诊断", "Collect Diagnostics")).clicked(){
                                    // 另起 `daozai.exe --collect-diagnostics`：在新窗口里收集，诊断包保存到桌面并自动选中。
                                    if crate::diagnostics_tool::launch().is_err(){self.say(crate::tr!("无法启动诊断收集，请从开始菜单打开「收集岛仔诊断」", "Could not open diagnostics. Launch Daozai Diagnostics from the Start menu."));}
                                }
                                ui.label(egui::RichText::new(crate::tr!("设备图标：Solar Icons · 480 Design", "Device icons: Solar Icons · 480 Design")).size(11.0).color(settings_color(ctx,Color32::from_gray(150),Color32::from_gray(105))));
                                ui.hyperlink_to(egui::RichText::new("CC BY 4.0").size(11.0), "https://creativecommons.org/licenses/by/4.0/");
                            });
                        });
                        support_author(ui,&mut self.supporters);
                    }
                    }
                });
                self.settings_search_focus = settings_search_focus::finish(ctx)
                    .filter(|focus| self.settings_open && focus.page == match self.settings_tab {3=>2,5=>4,t=>t});
                #[cfg(all(windows,feature="sdk-js"))]
                if tab==SETTINGS_TAB_PLUGINS && plugin.is_none() && self.plugins.market_visible(ui) {
                    self.plugins.market_return_top(ui,&_scroll_output);
                }
            });
            if self.settings_open && self.settings_tab==1 && self.module_on(crate::app::MUSIC_PAGE) {
                self.music_picker.dialog_for(ctx,&mut self.settings,Some(&mut self.music_launcher));
            } else { self.music_picker.open=false; }
            self.avoidance.dialog(ctx,&mut self.settings);
            #[cfg(all(windows,feature="sdk-js"))]
            if self.plugins.appearance_trial_pending() {
                let timing=self.ly.lyrics.as_ref().filter(|l| l.synced && !self.music_lyrics_limited()
                    && crate::app::lyric_key_matches(&self.ly.key,&self.media))
                    .map(|l|l.lines.iter().any(|line|!line.spans.is_empty()));
                let player_lyrics=self.settings.lyrics_enabled;
                if let Some(music)=self.plugins.draw_appearance_trial(ctx,&mut self.settings,timing) {
                    self.select_settings_tab(if music {1} else {SETTINGS_TAB_APPEARANCE});
                }
                if self.settings.lyrics_enabled!=player_lyrics { self.show_lyrics=self.settings.lyrics_enabled; }
            }
            if self.sync_settings_snapshot(){self.settings.save();}
            ctx.set_style(original_style);
        });
        if !self.settings_open {self.close_settings_layout(ctx);}
        if self.settings_open&&self.module_on(crate::app::WEATHER_PAGE) {self.weather_tutorial_ui(ctx);}
        else {self.weather_source.close();}
    }
}

/// 收款码只在「支持作者」卡片展开时占用贴图；收起卡片或关闭设置窗口即释放。
fn release_support_codes(ctx:&egui::Context){
    ctx.data_mut(|data|for i in 0..2usize {data.remove::<egui::TextureHandle>(egui::Id::new(("support-author-qr",i)));});
}

/// 从原图裁出二维码区域 `[x, y, 边长]` 并缩放到 `pixels` 见方。
fn support_code_image(bytes:&[u8],crop:[f32;3],pixels:u32)->egui::ColorImage {
    let image=image::load_from_memory(bytes).expect("内置收款码图片有效");
    let side=(crop[2] as u32).min(image.width().saturating_sub(crop[0] as u32)).min(image.height().saturating_sub(crop[1] as u32));
    let code=image.crop_imm(crop[0] as u32,crop[1] as u32,side,side).resize_exact(pixels,pixels,image::imageops::FilterType::Lanczos3).to_rgba8();
    egui::ColorImage::from_rgba_unmultiplied([pixels as usize,pixels as usize],code.as_raw())
}

#[test]
fn support_codes_are_cropped_small_and_released_when_hidden(){
    for (bytes,crop) in [(include_bytes!("../assets/support/support-wechat-original.jpg").as_slice(),[330.0,370.0,600.0]),(include_bytes!("../assets/support/support-alipay-original.jpg").as_slice(),[200.0,660.0,860.0])] {
        let image=support_code_image(bytes,crop,360);
        assert_eq!(image.size,[360,360]);
        assert!(image.pixels.len()*4<=600*1024,"每张收款码贴图应小于 0.6MB");
        // 裁剪结果应是二维码本身：同时含有大量深色与浅色像素。
        let dark=image.pixels.iter().filter(|p|p.r()<80).count() as f32/image.pixels.len() as f32;
        assert!((0.2..0.8).contains(&dark),"裁剪区域不像二维码：深色占比 {dark}");
    }
    let ctx=egui::Context::default();
    let _=ctx.run(Default::default(),|ctx|{
        let texture=ctx.load_texture("qr",egui::ColorImage::new([4,4],Color32::WHITE),Default::default());
        ctx.data_mut(|data|data.insert_temp(egui::Id::new(("support-author-qr",0usize)),texture));
    });
    assert_eq!(ctx.tex_manager().read().allocated().filter(|(_,meta)|meta.name=="qr").count(),1);
    release_support_codes(&ctx);
    let _=ctx.run(Default::default(),|_|{});
    assert_eq!(ctx.tex_manager().read().allocated().filter(|(_,meta)|meta.name=="qr").count(),0,"收起后应释放收款码贴图");
}

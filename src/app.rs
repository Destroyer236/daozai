//! 灵动岛主体：状态、悬停形变、切页、顶栏与公共层。与平台无关——
//! Windows 外壳（`main.rs`）和无窗口录制器（`daozai-record`）共用同一份代码。
//!
//! 时间一律来自 `Env::t`（秒），不直接读系统时钟，所以录屏可逐帧复现。

use crate::extras::{Alert, HealthReminder, PetState};
use crate::anim::{self, lerp, smoothstep, Spring};
use crate::bar_layout::{self as bar, Layout};
use crate::calendar;
use crate::glass;
use crate::lyrics;
use crate::mail;
use crate::model;
#[cfg(all(windows, feature = "sdk-js"))]
#[path = "christmas_ui.rs"]
mod christmas_ui;
use crate::paint::{self, Card, H};
use crate::resident_date::ResidentDay;
use crate::shape;
use crate::hover_navigation::{HoverNavigation, HoverTarget};
use crate::smtc::{NowPlaying, Transport};
use crate::theme::{self, size, W};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

// ---------- 几何（逻辑点；原版 125% 截图 ÷ 1.25） ----------
pub const PW: f32 = 419.0; // 展开面板宽
pub const PH: f32 = 140.0; // 展开面板高
const NAV_ARROW_X: f32 = 21.0;
const NAV_ARROW_HIT_RADIUS: f32 = 13.0;
pub(crate) const STATUS_BODY_MARGIN: f32 = NAV_ARROW_X + NAV_ARROW_HIT_RADIUS + 4.0;
const PAGE_SHORTCUT_ROW_H: f32 = 24.0;
pub const MUSIC_PAGE: usize = 0;
pub const FOCUS_PAGE: usize = 1;
pub const WATER_PAGE: usize = 2;
/// 久坐提醒的标题（通知按钮据此区分喝水提醒）。
pub const SIT_TITLE: &str = "该起来活动了";

pub const SHELF_PAGE: usize = 3;
pub const TODO_PAGE: usize = 4;
pub const MAIL_PAGE: usize = 5;
pub const QUOTA_PAGE: usize = 6;
pub const CALENDAR_PAGE: usize = 7;
pub const WEATHER_PAGE: usize = 8;
pub const PERFORMANCE_PAGE: usize = 9;
pub const BLUETOOTH_PAGE: usize = 10;
pub const TIME_ISLAND_PAGE: usize = 11;
pub const OFFICE_PAGE: usize = 12;
/// v0.6.64：两步验证（TOTP）动态码页。上游工作台占用 12 后，验证器页顺延为 13。
pub const TWOFA_PAGE: usize = 13;

pub(crate) fn test_scenes_enabled()->bool {
    cfg!(test) || option_env!("DAOZAI_TEST_BUILD")==Some("1")
}
pub(crate) const WEATHER_H: f32 = 232.0;
pub(crate) const CALENDAR_H: f32 = 216.0;
pub(crate) const TWOFA_H: f32 = 196.0;
pub const BAR_W: f32 = 163.0; // 收起药丸宽
pub const BAR_H: f32 = 30.0; // 收起药丸高
pub(crate) const HUD_W: f32 = 260.0;
pub(crate) const LYRIC_BAR_W: f32 = 300.0;
/// 任务栏空位不足时，歌词条最窄缩到这里，再窄就显示常驻内容。
const LYRIC_BAR_MIN: f32 = 170.0;
pub(crate) const HUD_TRACK_X: f32 = 48.0;
pub(crate) const HUD_TRACK_W: f32 = 150.0;
pub const BAR_W_MIN: f32 = 44.0; // 极简小条
pub const BAR_H_MIN: f32 = 4.5;
const CLICK_BAR: (f32, f32) = (92.0, 20.0);
pub const FLARE: f32 = 17.6; // 顶部外翻肩宽
pub const FLARE_H: f32 = 16.0; // 外翻收敛高度
pub const RAD: f32 = 33.0; // 底部圆角
pub const WIN_W: f32 = 640.0; // 窗口（透明画布）
pub const CANVAS_W: f32 = WIN_W + 320.0; // 保留右侧通知及阴影的完整空间，原岛仍按 WIN_W 定位。
pub const WIN_H: f32 = 378.0 + PAGE_SHORTCUT_ROW_H; // 性能页展开 360 高，再留出投影
/// 胶囊皮肤与屏幕顶边的间隙。
pub const PILL_GAP: f32 = 6.0;

/// 胶囊的柔和投影：四周都有，多层叠加近似高斯。
/// 圆角矩形一圈轮廓点（顺时针、首尾闭合），用于沿胶囊外形逐段着色。
fn round_rect_points(r:Rect,radius:f32)->Vec<Pos2>{
    let radius=radius.min(r.width().min(r.height())*0.5).max(0.0);
    let corners=[
        (Pos2::new(r.right()-radius,r.top()+radius),-90.0f32),
        (Pos2::new(r.right()-radius,r.bottom()-radius),0.0),
        (Pos2::new(r.left()+radius,r.bottom()-radius),90.0),
        (Pos2::new(r.left()+radius,r.top()+radius),180.0),
    ];
    let mut points=Vec::with_capacity(4*9+1);
    for (c,a0) in corners {
        for i in 0..=8 {let a=(a0+90.0*i as f32/8.0).to_radians();points.push(c+Vec2::new(a.cos(),a.sin())*radius);}
    }
    points.push(points[0]);
    points
}

fn pill_shadow(painter:&egui::Painter,rect:Rect,radius:f32,strength:f32){
    if strength<=0.01 {return;}
    for (grow,a) in [(10.0f32,0.035f32),(6.5,0.05),(3.5,0.07),(1.5,0.09)] {
        let r=Rect::from_min_max(rect.min-Vec2::new(grow*0.6,grow*0.3),rect.max+Vec2::new(grow*0.6,grow));
        painter.rect_filled(r,radius+grow*0.8,Color32::from_black_alpha((255.0*a*strength) as u8));
    }
}
pub(crate) const PAGE_NAMES: [&str; 14] = ["音乐", "专注", "健康", "置物架", "待办", "邮箱", "AI 额度", "日程", "天气", "系统性能", "无线设备", "时光岛", "工作台", "验证器"];
const PAGE_NAMES_ENGLISH: [&str; PAGE_NAMES.len()] = ["Music", "Focus", "Health", "Shelf", "Tasks", "Mail", "AI Usage", "Calendar", "Weather", "Performance", "Wireless", "Time Isle", "Workbench", "Two-factor"];
pub(crate) const PAGE_SHORTCUT_KEYS: [&str; PAGE_NAMES.len()] = [
    "music", "focus", "health", "shelf", "tasks", "mail", "quota", "calendar", "weather",
    "performance", "wireless", "time-island", "workbench", "twofa",
];
pub(crate) const PAGE_SETTINGS_TABS: [usize; PAGE_NAMES.len()] = [1,2,3,5,4,7,11,8,12,15,crate::extras::SETTINGS_TAB_WIRELESS,crate::extras::SETTINGS_TAB_TIME_ISLAND,0,crate::extras::SETTINGS_TAB_TWOFA];

// ---------- 动效参数 ----------
/// 移开后等待多久开始收起；这段时间内回来不会收。
const LEAVE_DELAY: f64 = 0.12;
const PAGE_EDGE_OVERLAP: f32 = 8.0;
const SWELL: (f32, f32) = (1.075, 1.13);
// 展开：欠阻尼，末段约 5% 过冲后回落；高度略软于宽度，像「垂落」下来。
const OPEN_W: (f32, f32) = (330.0, 0.70);
const OPEN_H: (f32, f32) = (290.0, 0.74);
// 收起：临界阻尼，约 0.18 s 干净收回，无回弹。
const CLOSE: (f32, f32) = (620.0, 1.0);
/// 跟随鼠标换屏后从细线弹回：胶囊悬空，回弹多一点；刘海贴边，轻微过冲即止。
const ARRIVE_PILL: (f32, f32) = (300.0, 0.62);
const ARRIVE_NOTCH: (f32, f32) = (420.0, 0.78);
const SWELL_K: (f32, f32) = (420.0, 0.8);
const PAGE_SLIDE: f32 = 32.0;
const PAGE_TURN_DURATION: f32 = 0.34;
/// 手指点按展开或触摸操作后保持的时长：抬手后光标可能停在原地，先别急着收起。
const TOUCH_HOLD: f64 = 3.0;
/// 触摸收起后，指针要在岛外连续稳定停留这么久才重新允许悬停展开（秒），避开触摸残留光标的延迟落点。
const TOUCH_HOVER_GUARD_RELEASE: f64 = 0.25;

pub struct Options {
    /// 是否联网查歌词（录制/测试时关掉）。
    pub fetch_lyrics: bool,
    /// 吉祥物在多久无操作后出现（秒）。
    pub pet_idle: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self { fetch_lyrics: true, pet_idle: 45.0 }
    }
}

/// 每帧由外壳提供的外部世界。
#[derive(Clone)]
pub struct Env {
    pub t: f64,
    /// 岛所在屏幕的短交互动效帧间隔。
    pub interaction_interval: Duration,
    /// `HH:MM:SS`
    pub clock: String,
    /// `YYYY-MM-DD`
    pub today: String,
    /// 顶栏日期，例如 `10月28日 周三`
    pub date: String,
    /// 选了自定义时区时，时钟和日期按这个时间显示。提醒、日程等仍按上面的本机时间计算。
    pub shown: Option<crate::clock_zone::ShownTime>,
    pub battery: Option<u8>,
    pub charging: bool,
    /// 互联网连接状态；未知时不触发表情提醒。
    pub network: Option<bool>,
    /// 光标位置（与 `frame` 传入的 `win` 同一坐标系）；不在窗口附近时为 None。
    pub cursor: Option<Pos2>,
    /// Windows 虚拟桌面中的鼠标物理坐标，跨屏时独立于岛体窗口。
    pub desktop_cursor: Option<(i32,i32)>,
    pub cancel_position_drag: bool,
    /// 窗口移开后也能在原生桌面上识别松手。
    pub primary_down: Option<bool>,
    pub idle_seconds: Option<f64>,
    /// 当前会话是否处于锁屏（Win + L、自动锁屏、唤醒后的登录界面）。
    pub screen_locked: bool,
    /// 正在生成岛仔演示录屏。
    pub recording: bool,
    /// 所在屏幕已触发全屏隐藏或游戏防误触。
    pub fullscreen_hidden: bool,
    pub island_hotkey_pressed: bool,
    pub office_hotkey_pressed: bool,
    /// 前台浏览器的顶部是否与岛重叠；岛仔自身窗口或暂不可读时为 None。
    pub browser_at_top: Option<bool>,
    pub media: NowPlaying,
    /// 系统主音量（0..100, 是否静音）；v0.5.4 音量条与系统双向同步。
    pub volume: Option<(u32, bool)>,
    /// 蓝牙设备快照：连接状态、电量来源及本次会话的断开记录。
    pub bt: Vec<crate::bt::Device>,
    /// 蓝牙服务是否已经完成首次扫描。
    pub bt_ready: bool,
    /// Windows 当前识别到的 2.4G USB 接收器。
    pub receivers: Vec<crate::bt::Device>,
    /// 岛所在屏幕（与 `win` 同一坐标系，逻辑点）；用于让通知详情留在屏幕内。
    pub screen: Option<Rect>,
    /// 毛玻璃皮肤：岛体四周采样得到的背景色（sRGB 0..1）。
    pub backdrop: Option<[f32; 3]>,
    /// 毛玻璃皮肤：系统背景模糊当前是否生效。
    pub glass_blur: bool,
    /// 不支持逐像素透明的兼容后端需要按内容轮廓裁剪窗口。
    pub opaque_surface: bool,
    #[cfg(all(windows, feature = "sdk-material"))]
    pub material_active: bool,
    #[cfg(all(windows, feature = "sdk-material"))]
    pub material_appearance: crate::material::Appearance,
}

/// 时钟和日期显示用的时间 `(clock, today, date)`：选了自定义时区时用该时区，否则用本机时间。
pub(crate) fn shown_time(env: &Env) -> (&str, &str, &str) {
    env.shown.as_ref().map_or((&env.clock, &env.today, &env.date), |shown| (&shown.clock, &shown.today, &shown.date))
}

impl Default for Env {
    fn default() -> Self {
        Self {
            t: 0.0,
            interaction_interval: crate::display_layout::DEFAULT_INTERACTION_INTERVAL,
            clock: String::new(), today: String::new(), date: String::new(), shown: None,
            battery: None, charging: false, network: None, cursor: None, desktop_cursor: None,
            cancel_position_drag: false, primary_down: None, idle_seconds: None, screen_locked: false,
            recording: false, fullscreen_hidden: false, island_hotkey_pressed: false, office_hotkey_pressed: false, browser_at_top: None, media: NowPlaying::default(),
            volume: None, bt: Vec::new(), bt_ready: false, receivers: Vec::new(),
            screen: None, backdrop: None, glass_blur: false, opaque_surface: false,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_active: false,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_appearance: Default::default(),
        }
    }
}

impl Env {
    pub fn hour(&self) -> usize {
        self.clock.get(0..2).and_then(|s| s.parse().ok()).unwrap_or(12)
    }
    pub fn minute(&self) -> u32 {
        self.clock.get(3..5).and_then(|s| s.parse().ok()).unwrap_or(0)
    }
}

pub use crate::messenger::{Messenger,Unread};

/// 展开后未读胶囊的宽度、离面板的间距和每个图标占的高度。
pub(crate) const UNREAD_W: f32 = 40.0;
pub(crate) const UNREAD_GAP: f32 = 8.0;
pub(crate) const UNREAD_SLOT: f32 = 36.0;
/// 收起时两个来源图标的间距：并排各占一格，不叠放。
fn unread_step(_horizontal: bool) -> f32 { 22.0 }

fn unread_hint(unread:Unread,name:&str)->String {
    if unread.source.adapter().dismiss_unread {
        crate::tr!("查看{name} · 右键关闭提醒", "Open {name} · Right-click to dismiss";)
    } else {
        crate::tr!("查看{name}", "Open {name}";)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationSound { Silent, System, Health }

/// 交给外壳执行的副作用。
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Media(Transport),
    OpenMusicPlayer(String),
    Open(PathBuf),
    ViewMessenger(Unread),
    #[cfg(windows)]
    OpenPluginNotice { source: String, id: String, session: String },
    OpenUrl(String),
    /// 需要键盘输入：外壳应让窗口可激活并取得焦点。
    Focus,
    Reveal(PathBuf),
    Copy(String),
    CopyCode(String),
    Notify(String, String, NotificationSound),
    PlayReminderSound,
    RequestNotifications,
    RequestQqNotifications,
    DisconnectNotifications,
    SetAutostart(bool),
    #[cfg(windows)]
    SetIslandHotkey { enabled: bool, key: String },
    AddFiles,
    DragFiles(Vec<PathBuf>),
    DragText(String),
    QuotaRefresh,
    QuotaConnected,
    QuotaChooseFile,
    /// 把系统主音量设为 0..100（v0.5.4 音量条）。
    SetVolume(u32),
    /// 切换系统静音。
    ToggleMute,
    /// 音量命令携带点击时的播放器身份，避免切换歌曲来源后误调其他应用。
    MusicVolume(Transport,String),
    /// v0.5.5：账号清单变了，让外壳重新同步收信线程。
    MailSync,
    /// 测试某个邮箱的连接（授权码只在内存里传给工作线程）。
    MailTest(mail::Account, String),
    MailManage(crate::mail_manage::Request),
    /// v0.5.6：用临时密码试连日历，成功后才允许落盘。
    CalendarTest(calendar::Config, String),
    /// 让外壳立即同步一次日历。
    CalendarSync,
    TaskCalendarSync,
    TaskCalendarTest(u64, calendar::Config, String),
    CalendarMonth(chrono::NaiveDate),
    /// 断开并删除日历配置（凭据由界面删除）。
    CalendarForget,
    /// 选择 .ics 文件导入本机日程。
    CalendarImport,
    /// 重启岛仔（切换渲染方式后生效）。
    RestartApp,
}

/// 毛玻璃皮肤下原生窗口区域的组成部分（相对 `win` 左上角，逻辑点）。
/// 系统模糊只出现在窗口区域内，所以区域要贴合岛体轮廓，而不是外接矩形。
#[derive(Clone, Debug, PartialEq)]
pub enum GlassShape {
    /// 任意闭合轮廓。
    Outline(Vec<Pos2>),
    /// 岛体 / 通知胶囊：顶部外翻肩部 + 竖直侧边 + 底部圆角（参数同 `shape::fill`）。
    Notch { rect: Rect, flare: f32, flare_h: f32, radius: f32 },
    /// 停靠在左右边缘的岛体：肩部沿屏幕边缘展开（参数同 `shape::fill_docked`）。
    Docked { rect: Rect, dock: model::Dock, flare: f32, flare_h: f32, radius: f32 },
    /// 圆角矩形（通知详情、提示、浮动确认）。
    Round(Rect, f32),
}

impl GlassShape {
    /// 闭合轮廓（逻辑点）；窗口区域按它裁剪。
    pub fn outline(&self) -> Vec<Pos2> {
        match self {
            Self::Outline(points) => points.clone(),
            Self::Notch { rect, flare, flare_h, radius } => shape::outline(*rect, *flare, *flare_h, *radius),
            Self::Docked { rect, dock, flare, flare_h, radius } => shape::outline_docked(*rect, *dock, *flare, *flare_h, *radius),
            Self::Round(r, radius) => shape::outline(*r, 0.0, 0.5, *radius),
        }
    }
}

/// 一块系统模糊：物理像素的窗口坐标与圆角半径（0 = 直角）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurPiece {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

/// 把毛玻璃轮廓拆成合成引擎能直接表达的圆角矩形块：
/// 主体向上多延伸一个圆角半径，让顶部两角落在窗口外，只留下底部圆角；
/// 外翻的肩部按物理像素逐行拼出（相邻同宽的行合并），边缘误差不超过半个像素。
pub fn blur_pieces(shapes: &[GlassShape], ppp: f32) -> Vec<BlurPiece> {
    let mut out = Vec::new();
    for shape in shapes {
        match shape {
            GlassShape::Docked { rect, dock, flare, flare_h, radius } => {
                if rect.width() <= 0.0 || rect.height() <= 0.0 { continue; }
                // 在贴顶坐标系里按刘海拆块，再把每块映射到当前停靠边。
                let (map, frame) = shape::EdgeMap::of(*rect, *dock);
                let mut pieces = blur_pieces(&[GlassShape::Notch { rect: frame, flare: *flare, flare_h: *flare_h, radius: *radius }], ppp);
                let anchor=map.apply(Pos2::ZERO);
                let edge = (anchor.x * ppp).round();
                for p in &mut pieces {
                    let (x, y, w, h) = (p.x, p.y, p.w, p.h);
                    if *dock==model::Dock::Bottom {
                        p.y=(anchor.y*ppp).round()-y-h;
                        continue;
                    }
                    *p = BlurPiece { x: if *dock == model::Dock::Left { edge + y } else { edge - y - h }, y: x, w: h, h: w, radius: p.radius };
                }
                out.extend(pieces);
            }
            GlassShape::Notch { rect, flare, flare_h, radius } => {
                if rect.width() <= 0.0 || rect.height() <= 0.0 { continue; }
                let r = radius.min(rect.height() * 0.5).min(rect.width() * 0.5).max(0.0) * ppp;
                let fh = flare_h.min(rect.height() * 0.5).max(0.5) * ppp;
                let (x0, x1, y0, y1) = ((rect.left() * ppp).round(), (rect.right() * ppp).round(), (rect.top() * ppp).round(), (rect.bottom() * ppp).round());
                out.push(BlurPiece { x: x0, y: y0 - r, w: x1 - x0, h: y1 - y0 + r, radius: r });
                let rows = fh.ceil() as i32;
                let mut i = 0;
                while i < rows {
                    let wing = |row: i32| (flare * ppp * (1.0 - ((row as f32 + 0.5) / fh).min(1.0)).powf(2.4)).round();
                    let w = wing(i);
                    if w < 1.0 { break; }
                    let mut h = 1;
                    while i + h < rows && wing(i + h) == w { h += 1; }
                    let y = y0 + i as f32;
                    out.push(BlurPiece { x: x0 - w, y, w, h: h as f32, radius: 0.0 });
                    out.push(BlurPiece { x: x1, y, w, h: h as f32, radius: 0.0 });
                    i += h;
                }
            }
            GlassShape::Round(r, radius) => {
                let (x,y,right,bottom)=((r.left()*ppp).round(),(r.top()*ppp).round(),(r.right()*ppp).round(),(r.bottom()*ppp).round());
                let (w,h)=(right-x,bottom-y);
                if w<=0.0 || h<=0.0 {continue;}
                // 收起动画先按物理边界取整，再限制圆角，避免上下圆弧在中线交叠。
                out.push(BlurPiece { x,y,w,h,radius:(radius*ppp).max(0.0).min(w.min(h)*0.5) });
            }
            GlassShape::Outline(points) => {
                // 任意轮廓只能退化为外接矩形；岛体本身走 Notch，不会用到这里。
                let b = Rect::from_points(points);
                if b.is_positive() {
                    out.push(BlurPiece { x: (b.left() * ppp).round(), y: (b.top() * ppp).round(), w: (b.width() * ppp).round(), h: (b.height() * ppp).round(), radius: 0.0 });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod blur_piece_tests {
    use super::*;

    fn covered(pieces: &[BlurPiece], x: f32, y: f32) -> bool {
        pieces.iter().any(|p| {
            if !(x >= p.x && x < p.x + p.w && y >= p.y && y < p.y + p.h) { return false; }
            // 圆角：只判断四角的圆弧外侧
            let r = p.radius;
            let cx = x.clamp(p.x + r, p.x + p.w - r);
            let cy = y.clamp(p.y + r, p.y + p.h - r);
            (x - cx).powi(2) + (y - cy).powi(2) <= r * r + 1e-3
        })
    }

    #[test]
    fn blur_follows_the_island_outline_not_its_bounding_box() {
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let rect = Rect::from_min_size(Pos2::new(110.0, 0.0), Vec2::new(419.0, 140.0));
            let shape = GlassShape::Notch { rect, flare: 17.6, flare_h: 16.0, radius: 33.0 };
            let pieces = blur_pieces(std::slice::from_ref(&shape), ppp);
            let outline = shape.outline();
            // 轮廓内部的点都被模糊覆盖，外部（含底部圆角外、肩部外）都不覆盖；边缘留 1.5 像素容差。
            let inside = |x: f32, y: f32| {
                let mut c = false;
                let mut prev = *outline.last().unwrap();
                for &next in &outline {
                    if (next.y > y) != (prev.y > y) && x < (prev.x - next.x) * (y - next.y) / (prev.y - next.y) + next.x { c = !c; }
                    prev = next;
                }
                c
            };
            let mut checked = 0;
            for yi in 0..(150.0 * ppp) as i32 {
                for xi in ((80.0 * ppp) as i32..(560.0 * ppp) as i32).step_by(3) {
                    let (x, y) = (xi as f32 + 0.5, yi as f32 + 0.5);
                    let (lx, ly) = (x / ppp, y / ppp);
                    let deep_in = inside(lx, ly) && [(-1.5, 0.0), (1.5, 0.0), (0.0, 1.5), (0.0, -1.5)].iter().all(|(dx, dy)| inside(lx + dx / ppp, (ly + dy / ppp).max(0.01)));
                    let far_out = !inside(lx, ly) && [(-1.5, 0.0), (1.5, 0.0), (0.0, 1.5), (0.0, -1.5)].iter().all(|(dx, dy)| !inside(lx + dx / ppp, ly + dy / ppp));
                    if deep_in { assert!(covered(&pieces, x, y), "{ppp} 缩放下岛体内 ({x},{y}) 没有模糊"); checked += 1; }
                    if far_out && y >= 0.0 { assert!(!covered(&pieces, x, y), "{ppp} 缩放下岛体外 ({x},{y}) 不能出现模糊"); }
                }
            }
            assert!(checked > 1000);
            assert!(pieces.len() < 60, "肩部合并后块数应很少：{}", pieces.len());
        }
    }

    #[test]
    fn docked_blur_follows_the_mapped_outline() {
        for dock in [model::Dock::Left, model::Dock::Right, model::Dock::Bottom] {
            for ppp in [1.0, 1.5] {
                let x = if dock == model::Dock::Left { 0.0 } else { 81.0 };
                let shape = GlassShape::Docked { rect: Rect::from_min_size(Pos2::new(x, 200.0), Vec2::new(419.0, 140.0)), dock, flare: 17.6, flare_h: 16.0, radius: 33.0 };
                let pieces = blur_pieces(std::slice::from_ref(&shape), ppp);
                let outline = shape.outline();
                let inside = |x: f32, y: f32| {
                    let mut c = false;
                    let mut prev = *outline.last().unwrap();
                    for &next in &outline {
                        if (next.y > y) != (prev.y > y) && x < (prev.x - next.x) * (y - next.y) / (prev.y - next.y) + next.x { c = !c; }
                        prev = next;
                    }
                    c
                };
                let mut checked = 0;
                for yi in ((170.0 * ppp) as i32..(370.0 * ppp) as i32).step_by(2) {
                    for xi in (0..(500.0 * ppp) as i32).step_by(3) {
                        let (px, py) = (xi as f32 + 0.5, yi as f32 + 0.5);
                        let (lx, ly) = (px / ppp, py / ppp);
                        let near = [(-1.5, 0.0), (1.5, 0.0), (0.0, 1.5), (0.0, -1.5)];
                        let deep_in = inside(lx, ly) && near.iter().all(|(dx, dy)| inside((lx + dx / ppp).clamp(0.01, 499.99), ly + dy / ppp));
                        let far_out = !inside(lx, ly) && near.iter().all(|(dx, dy)| !inside(lx + dx / ppp, ly + dy / ppp));
                        if deep_in { assert!(covered(&pieces, px, py), "{dock:?} {ppp}: 岛体内 ({px},{py}) 没有模糊"); checked += 1; }
                        let on_canvas = lx > 0.5 && lx < 499.5 && (dock!=model::Dock::Bottom || ly<340.0);
                        if far_out && on_canvas { assert!(!covered(&pieces, px, py), "{dock:?} {ppp}: 岛体外 ({px},{py}) 不能有模糊"); }
                    }
                }
                assert!(checked > 1000);
            }
        }
    }

    #[test]
    fn collapsing_pill_blur_radius_fits_the_physical_bounds() {
        for ppp in [1.0,1.25,1.5,2.0] {
            for height in [30.02,30.3,30.49,30.5,30.8,31.0,31.2,32.1,35.3] {
                let rect=Rect::from_min_size(Pos2::new(230.23,6.0),Vec2::new(179.31,height));
                let radius=15.0+(height-30.0)*0.1;
                let pieces=blur_pieces(&[GlassShape::Round(rect,radius)],ppp);
                assert_eq!(pieces.len(),1);
                let p=pieces[0];
                assert!(p.radius*2.0<=p.w.min(p.h),"收起时圆弧不能超过物理边界：ppp={ppp}, height={height}, piece={p:?}");
                assert_eq!(p.x+p.w,(rect.right()*ppp).round(),"模糊与岛体右边界应使用同一像素位置");
                assert_eq!(p.y+p.h,(rect.bottom()*ppp).round(),"模糊与岛体下边界应使用同一像素位置");
            }
        }
    }

    #[test]
    fn rounded_rectangles_and_empty_shapes() {
        let pieces = blur_pieces(&[GlassShape::Round(Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(100.0, 40.0)), 10.0)], 1.5);
        assert_eq!(pieces, vec![BlurPiece { x: 15.0, y: 30.0, w: 150.0, h: 60.0, radius: 15.0 }]);
        assert!(blur_pieces(&[GlassShape::Notch { rect: Rect::NOTHING, flare: 5.0, flare_h: 8.0, radius: 12.0 }], 1.0).is_empty());
        // 极简细条：没有肩部，只有一块
        let tiny = blur_pieces(&[GlassShape::Notch { rect: Rect::from_min_size(Pos2::new(298.0, 0.0), Vec2::new(44.0, 4.5)), flare: 0.0, flare_h: 8.0, radius: 2.25 }], 1.25);
        assert_eq!(tiny.len(), 1);
    }
}

pub struct FrameOut {
    /// 原生窗口应保留的可见区域（相对 `win` 左上角）。
    pub region: Rect,
    /// 毛玻璃 + 系统模糊时，替代 `region` 的贴合轮廓；其余情况为 None。
    pub glass: Option<Vec<GlassShape>>,
    /// 是否在 glass 轮廓下方显示系统模糊；兼容渲染只借轮廓裁剪时为 false。
    pub blur: bool,
    #[cfg(all(windows, feature = "sdk-material"))]
    pub(crate) material_layer: Option<crate::material::Layer>,
    /// 常驻条实际占用的窗口轮廓，透明留白交给下层窗口。
    pub resident_clip: Option<Vec<GlassShape>>,
    /// 鼠标命中区（相对 `win` 左上角），区域外点击穿透到下层窗口。
    pub hit: Rect,
    /// 切到较矮页面时，原页边缘临时保留的续滚范围，不参与绘制或点击命中。
    pub page_scroll_area: Option<Rect>,
    /// 收起细线外的悬停感应区，只供原生窗口唤醒绘制，不参与点击或滚轮命中。
    pub strip_hover_area: Option<Rect>,
    /// 光标停在原触发区的岛外部分时，由原生监视线程检测移动。
    pub watch_outside_hover: bool,
    /// 悬停展开的极简细条将鼠标点击交给下面的应用。
    pub click_through: bool,
    pub notice_hit: Option<Rect>,
    /// 当前可点击的通知范围（相对 `win` 左上角），供顶部任务栏遮挡判断。
    pub top_bar_notice: Option<Rect>,
    /// 文件拖入感应区；独立于普通鼠标命中区。
    pub file_drop_zone: Option<Rect>,
    /// 展开状态立即生效，不等待展开动画结束。
    pub expanded: bool,
    pub editing: bool,
    pub animating: bool,
    /// 岛或浮层的外接范围还在变化，保持本轮动画的原生外框。
    pub geometry_transitioning: bool,
    /// 当前帧正在绘制翻页过渡。
    pub page_transition: bool,
    /// 喝水页的百分比环和柱状图正在切换。
    pub water_view_transition: bool,
    /// 展开、收起、翻页或内容滚动仍有画面需要逐帧交付。
    pub interactive_transition: bool,
    /// 换屏淡出淡入的后半段。画面没有可靠透明通道时，不透明度淡不掉岛体，由外壳按隐藏处理。
    pub handoff_hidden: bool,
    pub plugin_action_changed: bool,
    pub repaint_after: std::time::Duration,
    pub cmds: Vec<Cmd>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Focus,
    Rest,
}

impl Phase {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Phase::Focus => crate::tr!("专注时间", "Focus time"),
            Phase::Rest => crate::tr!("休息", "Break"),
        }
    }
}

pub(crate) struct Pomo {
    pub phase: Phase,
    pub remaining: f32,
    pub running: bool,
    pub(crate) completion_pending: bool,
    #[cfg(feature="sdk-js")]
    configured_minutes: u32,
}

impl Pomo {
    pub(crate) fn reset_remaining(&mut self, seconds: f32) {
        self.remaining=seconds;
        self.completion_pending=false;
        #[cfg(feature="sdk-js")]
        {self.configured_minutes=(seconds/60.0).round() as u32;}
    }
}

/// 本地歌词每 5 秒复查，最多约 1 分钟；网络失败每 30 秒重试，最多约 5 分钟。手动点重试会重新计数。
const NATIVE_RETRIES:u32=12;
const NETWORK_RETRIES:u32=10;

/// 与 `format!("{title}|{artist}|{duration:.0}")` 等价，但不分配内存：界面每帧要比较好几次。
pub(crate) fn lyric_key_matches(key:&str,media:&NowPlaying)->bool {
    use std::io::Write;
    let Some(rest)=key.strip_prefix(media.title.as_str()).and_then(|rest|rest.strip_prefix('|')) else{return false;};
    let Some(rest)=rest.strip_prefix(media.artist.as_str()).and_then(|rest|rest.strip_prefix('|')) else{return false;};
    let mut buffer=[0u8;32];
    let mut cursor=std::io::Cursor::new(&mut buffer[..]);
    if write!(cursor,"{:.0}",media.duration).is_err(){return rest==format!("{:.0}",media.duration);}
    let written=cursor.position() as usize;
    rest.as_bytes()==&buffer[..written]
}

#[test]
fn lyric_key_matches_the_formatted_key_without_allocating(){
    for (title,artist,duration) in [("歌","手",120.4),("A|B","C",0.0),("歌","",239.5),("歌","手",240.5),("","",f64::NAN),("t","a",1e30)] {
        let media=NowPlaying{title:title.into(),artist:artist.into(),duration,..Default::default()};
        let key=format!("{}|{}|{:.0}",title,artist,duration);
        assert!(lyric_key_matches(&key,&media),"{key}");
        assert!(!lyric_key_matches(&format!("{key}0"),&media));
        assert!(!lyric_key_matches(&format!("x{key}"),&media));
    }
}

/// 发起歌词查询时的歌曲信息，用来判断之后的变化是换歌还是信息补全。
#[derive(Clone,Debug,Default)]
pub(crate) struct LyricSong {pub source:String,pub title:String,pub artist:String,pub duration:f64,pub song_id:Option<u64>}
impl LyricSong {
    fn of(media:&NowPlaying)->Self {
        Self{source:media.source.clone(),title:media.title.clone(),artist:media.artist.clone(),duration:media.duration,song_id:media.song_id}
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum SongChange {
    /// 换了一首歌：立即清空旧歌词并重新查询。
    Different,
    /// 同一首，只是时长、写法等补全：已有同步歌词时不再查询。
    Same,
    /// 同一首，署名有补全：重新查询，但查询期间继续显示已有歌词。
    Refined,
}

fn song_change(previous:&LyricSong,media:&NowPlaying)->SongChange {
    if !previous.source.eq_ignore_ascii_case(&media.source) {return SongChange::Different;}
    match (previous.song_id,media.song_id) {
        (Some(old),Some(new))=>return if old==new {SongChange::Same}else{SongChange::Different},
        _=>{}
    }
    // 同名的不同版本（现场版、伴奏等）时长通常不同：两边都已知且相差超过 3 秒视为不同歌曲。
    if previous.duration>0.0 && media.duration>0.0 && (previous.duration-media.duration).abs()>3.0 {return SongChange::Different;}
    match lyrics::song_relation(&previous.title,&previous.artist,&media.title,&media.artist) {
        Some(true)=>SongChange::Same,
        Some(false)=>SongChange::Refined,
        None=>SongChange::Different,
    }
}

/// 等待旧请求结束后再发起的在线查询（同一时间只保留一个网络线程）。
pub(crate) struct LyricsJob {
    source:String,title:String,artist:String,duration:f64,song_id:Option<u64>,
    cached:Option<lyrics::Lyrics>,native_only:Option<lyrics::PlayerCache>,manual:bool,
}

#[derive(Default)]
pub(crate) struct LyricsState {
    pub key: String,
    /// 本次查询对应的歌曲；为空表示还没有按歌曲发起过查询。
    pub song: Option<LyricSong>,
    /// 旧请求未结束时排队的在线查询；本机歌词轮询不等它，换歌后立即开始。
    pub pending: Option<LyricsJob>,
    pub island_animation_started: bool,
    pub scroll_animation_started: bool,
    pub loading: bool,
    pub error: Option<lyrics::FetchError>,
    pub retry_at: Option<f64>,
    /// 查询时已知的歌曲 ID；稍后补全时可用于找本机缓存或补查缺失的歌词。
    pub song_id: Option<u64>,
    /// 同一首歌已自动重试的次数；达到上限后停止，避免整首歌期间反复读盘或联网。
    pub attempts: u32,
    /// 用户点了「重试」：下一次查询跳过近期「没有歌词」的记录。
    pub manual_retry: bool,
    pub lyrics: Option<lyrics::Lyrics>,
    pub rx: Option<std::sync::mpsc::Receiver<Result<(lyrics::Lyrics,bool), lyrics::FetchError>>>,
    pub native_rx: Option<std::sync::mpsc::Receiver<Option<lyrics::Lyrics>>>,
}

/// v0.5.5：邮件面板与设置表单的界面状态。正文只在内存里过一次，不落盘。
#[derive(Default)]
pub(crate) struct MailState {
    pub privacy:crate::mail_privacy::Privacy,
    pub manage:crate::mail_manage_ui::State,
    pub accounts: Vec<mail::Account>,
    /// 每个账号的连接状态，键是邮箱小写。
    pub status: HashMap<String, mail::Status>,
    /// 最近邮件，新的在前，最多 60 封。
    pub recent: Vec<mail::Item>,
    /// 等当前帧确认避让状态后再决定通知样式。
    code_alerts: Vec<(String, u32, String)>,
    /// 全屏避让、锁屏时画面看不见：先记下这封验证邮件，等能显示时再弹。新的在前。
    deferred: Vec<(String, u32)>,
    /// 设置页里「测试连接」的结果。
    pub note: String,
    pub testing: Option<String>,
    pub form: MailForm,
    /// 面板里点开的邮件（账号 + uid，避免两个账号 uid 撞车）。
    pub open_uid: Option<(String, u32)>,
    pub reading: Option<mail::Item>,
    pub reader_focus: bool,
    pub bell_at: Option<f64>,
    /// 已经提醒过的会议，键是 `UID + DTSTART`（邮件和日历两条来源共用）。
    pub fired: std::collections::HashSet<String>,
}

#[derive(Default)]
pub(crate) struct MailForm {
    pub provider: mail::Provider,
    pub custom: mail::CustomImap,
    pub use_windows_proxy: bool,
    pub email: String,
    pub password: String,
    pub show: bool,
    /// Microsoft 浏览器登录的等待通道：登录结果由后台线程送回，界面每帧取一次。
    pub signin: Option<std::sync::mpsc::Receiver<Result<crate::microsoft_oauth::SignedIn,String>>>,
    /// 设置页的「添加邮箱」弹窗是否打开。
    pub open: bool,
}

/// 验证器设置里的手动添加表单；`uri` 用于粘贴 otpauth 链接，`note` 显示上一次的结果。
#[derive(Default)]
pub(crate) struct TwofaForm {
    pub issuer: String,
    pub label: String,
    pub secret: String,
    pub uri: String,
    pub note: String,
    pub show_secret: bool,
}

impl MailState {
    /// 最近一封带验证码的邮件。
    pub fn code_item(&self) -> Option<&mail::Item> {self.recent.iter().find(|m|m.code.is_some())}
    pub(crate) fn alert_code_item(&self, account: &str, uid: u32, now: f64, hide_seconds: u32) -> Option<&mail::Item> {
        self.recent.iter().find(|item| {
            item.uid == uid && item.account.eq_ignore_ascii_case(account) && item.code.is_some()
                && !self.privacy.hidden(item, now, hide_seconds)
        })
    }
    pub fn status_of(&self, email: &str) -> mail::Status {
        self.status
            .get(&email.to_ascii_lowercase())
            .cloned()
            .unwrap_or(mail::Status::Idle)
    }
}

/// v0.5.6：日程（CalDAV）的界面状态。密码只在表单里暂存，保存后立刻清掉。
#[derive(Default)]
pub(crate) struct CalendarState {
    pub local: Vec<crate::local_calendar::Entry>,
    pub local_error: String,
    pub draft: Option<crate::local_calendar::Draft>,
    pub feeds: Vec<CalendarFeed>,
    pub config: Option<calendar::Config>,
    /// 未来 24 小时的日程（提醒也读这里）。
    pub events: Vec<mail::Meeting>,
    pub view: crate::calendar_ui::State,
    pub agenda: bool,
    pub agenda_first: usize,
    pub connected: bool,
    pub last_sync: String,
    /// 连续失败次数；>= 2 才在设置页显示红字。
    pub failures: u32,
    pub error: String,
    pub testing: bool,
    /// 设置表单里的提示（成功/失败/粘贴拆分的说明）。
    pub note: String,
    /// `note` 是不是错误提示（界面显示成红字）。
    pub note_error: bool,
    pub form: CalendarForm,
    /// 「测试并保存」用的临时密码，测试成功才落盘。
    pub test_password: String,
    /// 导入 .ics 文件的结果说明。
    pub import_note: String,
    pub warning:String,
}

pub(crate) struct CalendarFeed {
    pub config: calendar::Config,
    pub events: Vec<mail::Meeting>,
    pub month: crate::calendar_ui::State,
    pub connected: bool,
    pub last_sync: String,
    pub failures: u32,
    pub error: String,
    pub warning:String,
}

impl CalendarFeed {
    fn new(config: calendar::Config) -> Self {
        Self { config, events: vec![], month: Default::default(), connected: false,
            last_sync: String::new(), failures: 0, error: String::new(), warning:String::new() }
    }
}

#[derive(Default)]
pub(crate) struct CalendarForm {
    pub provider: calendar::Provider,
    /// 自定义 CalDAV 的服务器地址。
    pub server: String,
    pub username: String,
    pub password: String,
    pub show: bool,
    pub guide_open: bool,
    /// 设置页的「添加日历」弹窗是否打开。
    pub open: bool,
    /// 当前弹窗发起的保存成功后才自动关闭；手动关闭/重新打开会撤销。
    pub close_after_save: bool,
}

impl CalendarForm {
    pub(crate) fn show_add_dialog(&mut self) {
        // 重复打开同一个仍在显示的弹窗时，不丢失它自己的保存请求。
        if !self.open { self.close_after_save = false; }
        self.open = true;
        self.guide_open = true;
    }

    pub(crate) fn dismiss_add_dialog(&mut self) {
        self.open = false;
        self.close_after_save = false;
    }
}

impl CalendarState {
    pub fn load() -> Self {
        let config = calendar::load_config();
        let form = CalendarForm { provider: calendar::selected_provider(),
            username: config.as_ref().map(|cfg| cfg.username.clone()).unwrap_or_default(),
            server: config.as_ref().filter(|cfg| cfg.provider.custom_server()).and_then(|cfg| cfg.server.clone()).unwrap_or_default(), ..Default::default() };
        let feeds = calendar::load_configs().into_iter().map(CalendarFeed::new).collect();
        let (local,local_error)=match crate::local_calendar::load(){Ok(events)=>(events,String::new()),Err(error)=>(vec![],error)};
        Self { config, form, feeds, local, local_error, ..Default::default() }
    }

}

#[derive(Default)]
pub(crate) struct TaskCalendarState {
    pub account: Option<calendar::Config>,
    pub form: CalendarForm,
    pub note: String,
    pub note_error: bool,
    test_id: u64,
    pending_password: Option<String>,
    feeds: Vec<TaskCalendarFeed>,
}

pub(crate) struct TaskCalendarFeed {
    config: calendar::Config,
    dedicated: bool,
    pub batch: Option<calendar::TaskBatch>,
    pub error: String,
}

impl TaskCalendarState {
    fn load() -> Self {
        Self { account: calendar::load_task_config(), ..Self::default() }
    }

    pub(crate) fn feed(&self, config: &calendar::Config) -> Option<&TaskCalendarFeed> {
        let dedicated = self.account.is_some();
        self.feeds.iter().find(|feed| feed.config == *config && feed.dedicated == dedicated)
    }

    fn accept(&mut self, config: calendar::Config, dedicated: bool, result: Result<calendar::TaskBatch, String>) {
        // 同一平台只保留当前连接，等待其他账号的结果时仍可浏览其上次数据。
        self.feeds.retain(|feed| feed.config.provider != config.provider || (feed.config == config && feed.dedicated == dedicated));
        let index = self.feeds.iter().position(|feed| feed.config == config).unwrap_or_else(|| {
            self.feeds.push(TaskCalendarFeed { config, dedicated, batch: None, error: String::new() });
            self.feeds.len() - 1
        });
        let feed = &mut self.feeds[index];
        match result {
            Ok(batch) => {
                feed.error.clear();
                if let Some(previous) = feed.batch.as_mut().filter(|previous| batch.partial && !previous.partial) {
                    previous.warning = batch.warning;
                } else {
                    feed.batch = Some(batch);
                }
            }
            Err(error) => feed.error = error,
        }
    }
}

struct PositionDrag {
    original_display:String,
    original_monitor:Option<String>,
    start: Vec2,
    /// 本段拖动的起始偏移（未取整，换边后重置），单位与 `island_offset` 相同。
    offset: f32,
    original: (model::Dock, i32),
    /// 起点是否在任务栏里，以及原来选的位置。
    taskbar: (bool, model::TaskbarSpot),
    /// 起点的屏幕物理坐标。
    from: Option<(i32,i32)>,
    /// 从任务栏拿起后要先移开一小段才算离开，原地按住不会跑出去。
    moved: bool,
}

// ---------- 拖动位置动效 ----------
/// 原地按住这么久即「拿起」岛体，不必先移动鼠标。
const LIFT_HOLD: f64 = 0.12;
/// 拿起 / 放下：略欠阻尼，提起时轻轻弹一下，放下时回落。
const LIFT_K: (f32, f32) = (420.0, 0.38);
/// 拿起后放大：沿停靠边方向 / 离开停靠边方向。
const LIFT_SCALE: (f32, f32) = (0.08, 0.14);
/// 窗口跟手：明显拖尾并略微冲过光标；松手后落位回弹一两下。
const GLIDE_FOLLOW: (f32, f32) = (320.0, 0.72);
const GLIDE_SETTLE: (f32, f32) = (380.0, 0.38);
/// 移动越快沿运动方向拉得越长（最多 22%），厚度方向相应收窄。
const STRETCH_MAX: f32 = 0.22;
const STRETCH_SPEED: f32 = 1400.0;
/// 吸附范围（`island_offset` 单位）：居中和拖动前的位置。
const DRAG_MAGNET: f32 = 5.0;
/// 吸住居中后要拖出更远才松开，停在中间时稳稳「咬住」，不会被手抖带走。
const CENTER_RELEASE: f32 = 9.0;
/// 离居中多近开始浮现轮廓描边（`island_offset` 单位）。
const CENTER_GUIDE_RANGE: f32 = 24.0;
/// 吸附瞬间沿轮廓从中心向两端扫开的光，持续时长（秒）。
const CENTER_SWEEP: f64 = 0.55;
/// 已居中的提示色（绿）：岛体描边、外发光和扫光统一用它，颜色本身就是「对准了」。
const CENTER_TINT: (f32, f32, f32) = (88.0, 222.0, 140.0);

#[cfg(feature="sdk-js")]
#[derive(Default)]
pub(crate) struct PinnedFrame {
    repaint_after: Option<Duration>,
    animating: bool,
}

#[cfg(feature="sdk-js")]
impl PinnedFrame {
    pub(crate) fn include(&mut self, repaint_after: Option<Duration>, animating: bool) {
        let repaint_after = if animating {
            repaint_after.map(|delay| delay.max(Duration::from_nanos(33_333_334)))
        } else {
            repaint_after
        };
        self.repaint_after = self.repaint_after.into_iter().chain(repaint_after).min();
        self.animating |= animating;
    }
}

pub struct App {
    #[cfg(windows)]
    pub(crate) wireless_enhancement: crate::bt::halo_component::Component,
    #[cfg(feature="sdk-js")]
    pub(crate) plugins: crate::sdk_spike::local::LocalPlugins,
    #[cfg(all(windows, feature = "sdk-js"))]
    christmas: christmas_ui::ChristmasUi,
    #[cfg(feature="sdk-js")]
    plugin_form_focused: bool,
    #[cfg(feature="sdk-js")]
    plugin_keyboard: Option<crate::sdk_spike::local::plugin_keyboard::Session>,
    #[cfg(feature="sdk-js")]
    pub(crate) pinned_displays: Vec<crate::sdk_spike::local::PinnedDisplay>,
    #[cfg(feature="sdk-js")]
    pub(crate) visible_plugin_pins: Vec<usize>,
    #[cfg(feature="sdk-js")]
    pub(crate) pinned_entry_rects: Vec<(model::Dock, Rect)>,
    pub(crate) lyric_control_rects: Vec<(model::Dock, Rect)>,
    pub(crate) hover_page_rects: Vec<(model::Dock, bool, Rect, HoverTarget)>,
    hover_navigation: HoverNavigation,
    #[cfg(feature="sdk-js")]
    pinned_return_page: Option<usize>,
    #[cfg(feature="sdk-js")]
    pub(crate) pinned_frame: PinnedFrame,
    #[cfg(feature="sdk-js")]
    pinned_was_animating: bool,
    #[cfg(feature="sdk-js")]
    pinned_horizontal_width: f32,
    /// 收起的长条要过的最大宽度，只增不减。
    strip_width: f32,
    pub opts: Options,
    pub settings: model::Settings,
    pub(crate) settings_snapshot: Option<Box<model::Settings>>,
    /// 由主程序应用原生截图保护后再保存。
    pub capture_exclusion_request: Option<bool>,
    /// 截图和录屏隐藏未能生效时，在设置中显示原因。
    pub capture_exclusion_error: Option<String>,
    #[cfg(all(windows, feature = "sdk-material"))]
    pub material_capture_forced: bool,
    #[cfg(all(windows, feature = "sdk-material"))]
    pub material_active_id: Option<String>,
    #[cfg(all(windows, feature = "sdk-material"))]
    material_appearance: crate::material::Appearance,
    /// 本次运行实际使用兼容渲染（Direct3D 12）；设置里的开关与它不同时提示重启。
    pub render_compat_running: bool,
    pub(crate) todos: model::TodoList,
    pub(crate) water: model::Water,
    pub(crate) shelf: model::Shelf,

    // 形变
    pub(crate) w: Spring,
    pub(crate) h: Spring,
    /// 完全展开时的版面高度。切页时与外壳同步变化，开合进度不会因目标页变高而倒退。
    pub(crate) page_height: Spring,
    /// 展开面板的宽度，切到更宽的页面时和岛体一起变。
    pub(crate) page_width: Spring,
    /// 刚点过的翻页箭头（方向，窗口坐标）。页面宽度变了也先留在鼠标下，方便连续点。
    nav_hold: Option<(bool,Pos2)>,
    pub(crate) open: bool,
    pub(crate) hold_open: bool,
    pub(crate) hotkey_waiting_for_mouse: bool,
    hotkey_minimal: bool,
    /// 顶栏为图钉让位的动画进度。
    pub(crate) hold_slot: f32,
    hover_since: Option<f64>,
    pub(crate) leave_since: Option<f64>,
    /// 本次展开前的悬停范围，以画布中心为原点。
    hover_open_area: Option<Rect>,
    /// 前台切换导致的强制收起：光标离开前不再自动展开。
    pub hover_lock: bool,
    /// 触控层排队的手势，在下一帧开头按顺序执行，避免摸到动画中间的半成品状态。
    pub(crate) touch_pending: Vec<crate::touch::Gesture>,
    /// 触摸展开后的停留期限：只由触控层维护，点空白处或切走前台会提前清掉。
    touch_hold_until: f64,
    /// 最近一次收到触摸的时间段：常驻图标页面的 4 秒强制展开期间也允许点空白处立即收起。
    touch_recent_until: f64,
    /// 全屏隐藏期间触摸点击唤出的期限：到期后重新回到全屏隐藏。
    touch_reveal_until: f64,
    /// 本帧确认的轻点位置，供封面命中和岛外点按收起共用。
    touch_tap: Option<Pos2>,
    /// 这一次触摸把岛仔展开了（点击展开）。同一次触摸继续上滑不算收回。
    touch_opened_here: bool,
    /// 收起状态轻点岛仔后，等本帧界面先处理天气/系统性能等常驻图标点击；若界面没有展开岛仔，再展开页面管理中的第一个页面。
    touch_open_tap_pending: bool,
    /// 收起状态轻点顶部时间区域：本帧界面处理完后打开时光岛（未安装时仍打开页面管理中的第一个可用页面）。
    touch_open_time_pending: bool,
    /// 提醒/确认类按钮刚被触摸点击的时刻：同一次触摸抬起不应再触发岛仔展开。
    touch_notice_click_until: f64,
    /// 触摸上滑收起后屏蔽悬停自动展开：触摸提升出的系统光标常停在显示条上，不能让它把刚收起的岛仔再次弹开。
    touch_hover_guard: bool,
    /// 守卫期间指针在岛外连续停留的起始时刻；稳定离开后释放守卫，普通鼠标悬停照旧可用。
    touch_hover_out_since: Option<f64>,
    /// 上一帧的岛体命中区（画布逻辑坐标）。
    last_hit: Rect,
    /// 上一帧岛仔实际显示区域（画布逻辑坐标），用于校验点击是否落在岛仔显示区域内。
    pub(crate) last_island: Rect,
    /// 上一帧收起状态顶部时钟/日期区域（画布逻辑坐标），用于轻点时间区域打开时光岛。
    last_time_rect: Rect,
    pub(crate) reveal: f32,
    position_drag: Option<PositionDrag>,
    /// 拿起前光标的屏幕物理坐标。
    grab_cursor: Option<(i32,i32)>,
    /// 拖动中和松手落位期间的窗口位置（未取整），落定后回到 `settings.island_offset`。
    drag_glide: Option<anim::Spring>,
    /// 拿起程度 0..1（可略过冲）与速度拉伸量，只影响岛体外形，不影响展开进度。
    drag_lift: anim::Spring,
    seam_guide:f32,
    crossed_at:f64,
    drag_stretch: anim::Spring,
    /// 拖动时是否吸在居中；进入吸附的时刻用于触发扫光和「咔嗒」。
    pub(crate) center_locked: bool,
    center_lock_at: f64,
    /// 居中描边可见度 0..1（越靠近居中越清晰）与「已居中」点亮程度 0..1。
    pub(crate) center_guide: f32,
    pub(crate) center_lock_a: f32,
    /// 光标停在日期时间拖动区的起始时间：停留越久把手提示越明显，划过不打扰。
    grip_hover_since: Option<f64>,

    // 切页
    pub(crate) page: usize,
    page_from: usize,
    #[cfg(feature="sdk-js")]
    status_pages: Vec<(String, String)>,
    #[cfg(feature="sdk-js")]
    plugin_canvas_frame: Option<(usize, crate::plugin_status_ui::InteractionResponse)>,
    page_from_offset: f32,
    page_from_opacity: f32,
    page_from_title_opacity: f32,
    page_scroll_area: Option<Rect>,
    page_to_offset: f32,
pub(crate) page_t0: f64,
    dots: [Spring; PAGE_NAMES.len()],
    wheel_delta: f32,
    pub(crate) content_scroll: Option<(egui::Id, f32)>,
    wheel_at: f64,
    wheel_page_at: f64,

    // 拖入
    #[cfg(all(windows, feature="sdk-js"))]
    plugin_file_drop: crate::sdk_spike::local::plugin_file_drop::State,
    #[cfg(all(windows, feature="sdk-js"))]
    codex_live: crate::sdk_spike::codex_live::Client,
    #[cfg(all(windows, feature="sdk-js"))]
    codex_panel: crate::codex_live_ui::Panel,
    pub(crate) drag_hot: bool,
    drag_departing: bool,
    pub(crate) drag_a: f32,
    drag_saved: Option<usize>,

    // 置物架
    pub(crate) shelf_scroll: Spring,
    #[cfg(windows)]
    pub(crate) shelf_tools: crate::shelf_tools::Tools,
    pub(crate) shelf_first: usize,
    pub(crate) shelf_reorder: Option<crate::pages::ShelfReorder>,
    pub(crate) shelf_menu_rect: Option<Rect>,
    pub(crate) shelf_x: HashMap<PathBuf, Spring>,
    pub(crate) shelf_born: HashMap<PathBuf, f64>,
    pub(crate) icons: crate::icons::Cache,
    pub(crate) avoidance: crate::avoidance::Picker,
    pub(crate) confirm_clear: Option<f64>,
    /// 置物架页的两个分栏：0 = 文件，1 = 剪贴板。
    pub(crate) shelf_tab: usize,
    #[cfg(windows)]
    pub(crate) smart_shelf: crate::shelf_smart::SmartShelf,
    #[cfg(windows)]
    pub(crate) shelf_api: crate::shelf_smart::ShelfApi,
    pub clipboard: crate::clipboard::Shared,
    pub(crate) clip_first: usize,
    pub(crate) clip_confirm_clear: Option<f64>,

    // 饮水
    pub(crate) water_ring: Spring,
    pub(crate) water_ml: f32,
    pub(crate) water_view: usize,
    pub(crate) water_view_t: Spring,
    pub(crate) sit_view_t: Spring,
    /// 饮水页当前是否显示「站立提醒」。
    pub(crate) sit_mode: bool,
    /// 健康提醒设置里是否打开了「提醒时段」二级页（时段 + 午休）。
    pub(crate) health_time: bool,
    pub(crate) remind_t: Spring,
    pub(crate) last_reminder: f64,
    pub(crate) health_pending: [bool;2],
    pub(crate) fullscreen_hidden: bool,
    /// 久坐计时起点，确认提醒或点「起身了」后重置。
    pub(crate) sit_start: f64,
    pub(crate) sit_t: Spring,

    // 专注
    pub(crate) pomo: Pomo,
    pub(crate) settings_editing: bool,
    pub(crate) ring_shown: Spring,
    pub(crate) reset_spin: Spring,

    // 待办
    pub(crate) adding: bool,
    pub(crate) editing: Option<usize>,
    pub(crate) buf: String,
    pub(crate) todo_input_focused: bool,
    pub(crate) todo_pop: Spring,

    // 音乐
    pub(crate) ly: LyricsState,
    pub(crate) ly_worker: Option<std::thread::JoinHandle<()>>,
    pub(crate) show_lyrics: bool,
    island_lyric_layout: Option<std::sync::Arc<egui::Galley>>,
    #[cfg(feature="sdk-js")]
    island_lyric_style_map: Vec<(usize,bool)>,
    media_anchor: (String, f64, f64, bool),
    pub(crate) media: NowPlaying,
    pub(crate) music_artwork: Option<(std::sync::Arc<egui::ColorImage>,egui::TextureHandle)>,

    pub(crate) forced_open_until:f64,
    #[cfg(windows)]
    pub island_hotkey_error: bool,
    pub settings_open:bool,
    settings_window:std::sync::Arc<std::sync::Mutex<crate::settings_window::State>>,
    pub displays:Vec<crate::display_layout::Display>,
    /// 任务栏里的空位；为 None 时按普通停靠显示。
    taskbar_slot:Option<crate::taskbar_lane::Slot>,
    /// 拖动时可以放进去的任务栏空位。
    taskbar_drop:Option<crate::taskbar_lane::Slot>,
    pub(crate) taskbar_lane:Option<crate::taskbar_lane::Lane>,
    /// 0 = 落在任务栏里，1 = 停在任务栏上沿（展开或横幅）。
    pub(crate) taskbar_lift:Spring,
    browser_at_top:bool,
    browser_minimal_active:bool,
    /// 「跟随鼠标」的换屏状态与光标所在的屏幕。
    follow:crate::follow_display::Follow,
    cursor_display:Option<String>,
    /// 毛玻璃着色量（平滑过渡，避免背景变化时闪烁）；0 表示尚未初始化。
    glass_tint:f32,
    pub(crate) fluid:crate::fluid::Fluid,
    pub(crate) fluid_origin:Pos2,
    fluid_art:Option<egui::TextureId>,
    fluid_title:String,
    screen:Option<Rect>,
    horizontal_width: f32,
    pub(crate) settings_focus_requested:bool,
    pub(crate) settings_tab:usize,
    pub(crate) settings_search: String,
    pub(crate) settings_search_selection: Option<egui::Id>,
    pub(crate) settings_search_focus: Option<crate::settings_search_focus::Focus>,
    #[cfg(feature="sdk-js")]
    pub(crate) settings_plugin:Option<String>,
    pub(crate) settings_category:usize,
    pub messenger_statuses:std::collections::HashMap<Messenger,String>,
    pub(crate) notification_apps:model::NotificationApps,
    pub(crate) subpage:Option<usize>,
    pub(crate) task_dialog:Option<crate::extras::TaskDraft>,
    pub listener_status: String,
    pub(crate) notification_bell_until: f64,
    pub(crate) notification_bell_at: f64,
    pub(crate) message_light: crate::message_light::MessageLight,
    pub(crate) notice: Option<Alert>,
    pub(crate) hud_notice: Option<Alert>,
    hud_alpha: f32,
    notice_width: Spring,
    notice_details: bool,
    pub pending_messengers:Vec<Unread>,
    pub qq_order:Vec<Unread>,
    #[cfg(windows)]
    pub(crate) plugin_notice_ui: crate::plugin_notice_ui::NoticeUi,
    #[cfg(windows)]
    pub(crate) plugin_notice_host: crate::plugin_notice_settings::NoticeHost,
    messenger_scroll: f32,
    pub(crate) alerts: std::collections::VecDeque<Alert>,
    pub(crate) history: std::collections::VecDeque<Alert>,
    pub(crate) pending: Vec<Cmd>,
    pub(crate) todo_first: usize,
    pub(crate) todo_scroll_max: usize,
    pub(crate) todo_choosing: bool,
    /// 验证器页滚到第几条：一屏固定 3 行，滚轮逐行切换。
    pub(crate) twofa_first: usize,
    pub(crate) todo_input_rect: Option<Rect>,
    pub(crate) pet: crate::pet::Pet,
    pub(crate) last_drink: Option<(u32, usize)>,
    // 其它
    pub(crate) toast: Option<(String, f64)>,
    pub(crate) toast_below: bool,
    last_input: f64,
    system_idle: Option<f64>,
    last_cursor: Option<Pos2>,
    pet_a: f32,
    last_t: Option<f64>,
    pub(crate) t: f64,
    pub(crate) dt: f32,
    pub(crate) today: String,
    pub(crate) current_hour: usize,
    pub(crate) cursor_local: Option<Pos2>,
    started: bool,
    /// v0.5.4：音量条展示值（拖动时先用本地值，随后跟上系统回报）。
    pub(crate) volume_ui: Option<(u32, bool)>,
    /// 拖动/滚轮刚改过音量，这段时间内系统回声不再单独弹一条。
    pub(crate) volume_quiet_until: f64,
    /// 音量条填充的缓动量（0..1），让数值变化有「量感」。
    pub(crate) volume_a: f32,
    pub(crate) music_volume_ui: Option<(u32,bool)>,
    pub(crate) music_volume_quiet_until: f64,
    pub(crate) music_volume_open: bool,
    pub(crate) music_launcher: crate::music_launcher::Launcher,
    pub(crate) music_picker: crate::avoidance::Picker,
    /// 拖动进度条松手后先用本地目标值显示：播放器回报新位置有延迟，等追上、换歌或超时再交还（来自 PR #162）。
    pub(crate) music_seek_ui: Option<(f64,String)>,
    pub(crate) music_seek_quiet_until: f64,
    /// 点了上一首 / 下一首的时刻：先本地把进度归零，等播放器报回新歌位置再交还。
    pub(crate) music_restart_at: Option<f64>,
    /// 上一次看到的蓝牙设备，用来只在连接/断开时提示一次。
    pub(crate) bt_shown: Vec<crate::bt::Device>,
    pub(crate) wireless_devices: Vec<crate::bt::Device>,
    pub(crate) wireless_offset: usize,
    pub(crate) wireless_focus: Option<String>,
    /// 展开电量页的时刻，用于入场动效；离开页面或收起后清空。
    pub(crate) wireless_enter_at: Option<f64>,
    pub(crate) wireless_fx: std::collections::HashMap<String,crate::bluetooth_ui::WirelessFx>,
    pub(crate) wireless_alerted: std::collections::HashMap<(String,&'static str),f64>,
    /// 每台已连接设备第一次出现的时刻；用来区分“正在读取电量”和“设备不提供电量”。
    pub(crate) wireless_seen_at: std::collections::HashMap<String,f64>,
    bt_initialized: bool,
    /// v0.5.5：邮件账号、最近邮件与设置表单。
    pub(crate) mail: MailState,
    /// 岛内详情与独立阅读窗口各保留一份排版缓存。
    mail_lines_cache: Vec<(std::sync::Arc<str>, std::sync::Arc<str>, u32, std::sync::Arc<Vec<crate::mail_format::Line>>)>,
    /// v0.5.6：日历（CalDAV）配置、未来 24 小时事件与设置表单。
    pub(crate) calendar: CalendarState,
    pub(crate) task_calendar: TaskCalendarState,
    pub(crate) quota: crate::quota_ui::State,
    /// 天气页的当前数据与后台拉取状态。
    pub(crate) weather: crate::weather::State,
    pub(crate) office: crate::office::State,
    pub(crate) time_island: crate::time_island::State,
    pub(crate) weather_source: crate::weather_source_ui::State,
    /// 两步验证：账号清单与密钥缓存（密钥来自 Windows 凭据管理器）。
    pub(crate) twofa: crate::twofa::Vault,
    /// 验证器设置里的添加表单。
    pub(crate) twofa_form: TwofaForm,
    /// 验证器页的取码时刻；`None` 用真实时钟，测试里固定它来逐帧比对进度条。
    pub(crate) twofa_clock: Option<f64>,
    pub(crate) updates: crate::updates::State,
    pub(crate) supporters: crate::supporters::State,
    pub(crate) resident: bar::Motion,
    pub(crate) performance: crate::performance::Monitor,
    pub(crate) resident_power: (Option<u8>,bool),
}

impl App {
    pub fn new(ctx: &egui::Context, opts: Options) -> Self {
        theme::load_fonts(ctx);
        egui_extras::install_image_loaders(ctx);
        ctx.set_theme(egui::ThemePreference::Dark);
        ctx.set_visuals(egui::Visuals::dark());
        ctx.style_mut(|s| {
            s.interaction.selectable_labels = false;
            s.visuals.text_cursor.stroke = egui::Stroke::new(1.5_f32, theme::BLUE);
            s.visuals.selection.bg_fill = theme::alpha_blue(0.45);
        });
        let settings = model::Settings::load();
        let mut updates = crate::updates::State::load(model::config_dir().join("update-check.json"));
        updates.set_auto_update(settings.auto_update);
        crate::locale::set(settings.language);
        let clipboard_on = settings.clipboard_history;
        let (bw, bh) = if settings.minimal { (BAR_W_MIN, BAR_H_MIN) } else { (BAR_W, BAR_H) };
        let focus_seconds=settings.focus_minutes as f32*60.0;
        let initial_lyrics=settings.lyrics_enabled;
        #[cfg(feature="sdk-js")]
        let plugins = crate::sdk_spike::local::LocalPlugins::open(model::config_dir().join("local-plugins"));
        #[cfg(feature="sdk-js")]
        let status_pages: Vec<_> = plugins.status_pages().map(|(id, name)| (id.to_owned(), name.to_owned())).collect();
        #[cfg(not(feature="sdk-js"))]
        let status_pages = [];
        let initial_page = Self::visible_navigation_pages(&settings, &status_pages).next().unwrap_or(MUSIC_PAGE);
        let weather_source=crate::weather_source_ui::State::load();
        let mut weather=crate::weather::State::load(&settings.weather_city,settings.weather_position.as_ref());
        if weather_source.displayed==crate::weather_source_ui::Provider::Qweather {weather.snapshot=weather_source.runtime.snapshot();}
        let twofa=crate::twofa::Vault::load();
        Self {
            #[cfg(windows)]
            wireless_enhancement: crate::bt::halo_component::Component::load(model::config_dir().join("wireless-battery")),
            #[cfg(feature="sdk-js")]
            plugins,
            #[cfg(all(windows, feature = "sdk-js"))]
            christmas: christmas_ui::ChristmasUi::default(),
            #[cfg(feature="sdk-js")]
            plugin_form_focused: false,
            #[cfg(feature="sdk-js")]
            plugin_keyboard: None,
            #[cfg(feature="sdk-js")]
            pinned_displays: Vec::new(),
            #[cfg(feature="sdk-js")]
            visible_plugin_pins: Vec::new(),
            #[cfg(feature="sdk-js")]
            pinned_entry_rects: Vec::new(),
            lyric_control_rects: Vec::new(),
            hover_page_rects: Vec::new(),
            hover_navigation: HoverNavigation::default(),
            #[cfg(feature="sdk-js")]
            pinned_return_page: None,
            #[cfg(feature="sdk-js")]
            pinned_frame: PinnedFrame::default(),
            #[cfg(feature="sdk-js")]
            pinned_was_animating: false,
            #[cfg(feature="sdk-js")]
            pinned_horizontal_width: WIN_W, strip_width: WIN_W,
            opts,
            render_compat_running: settings.render_compat,
            settings,
            settings_snapshot: None,
            capture_exclusion_request: None,
            capture_exclusion_error: None,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_capture_forced: false,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_active_id: None,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_appearance: Default::default(),
            todos: model::TodoList::load(),
            water: model::Water::default(),
            shelf: model::Shelf::load(),
            w: Spring::new(bw, CLOSE.0, CLOSE.1),
            h: Spring::new(bh, CLOSE.0, CLOSE.1),
            page_height: Spring::new(PH, OPEN_H.0, OPEN_H.1),
            page_width: Spring::new(PW, OPEN_W.0, OPEN_W.1),
            nav_hold: None,
            open: false,
            hover_since: None,
            leave_since: None,
            hover_open_area: None,
            hover_lock: false,
            touch_pending: Vec::new(),
            touch_hold_until: 0.0,
            touch_recent_until: 0.0,
            touch_reveal_until: 0.0,
            touch_tap: None,
            touch_opened_here: false,
            touch_open_tap_pending: false,
            touch_open_time_pending: false,
            touch_notice_click_until: 0.0,
            touch_hover_guard: false,
            touch_hover_out_since: None,
            last_hit: Rect::NOTHING,
            last_island: Rect::NOTHING,
            last_time_rect: Rect::NOTHING,
            hold_open: false,
            hotkey_waiting_for_mouse: false,
            hotkey_minimal: false,
            hold_slot: 0.0,
            reveal: 0.0,
            position_drag: None,
            grab_cursor: None,
            drag_glide: None,
            seam_guide:0.0, crossed_at:f64::NEG_INFINITY,
            drag_lift: anim::Spring::new(0.0, LIFT_K.0, LIFT_K.1),
            drag_stretch: anim::Spring::new(0.0, 260.0, 0.6),
            center_locked: false,
            center_lock_at: -10.0,
            center_guide: 0.0,
            center_lock_a: 0.0,
            grip_hover_since: None,
            page: initial_page,
            page_from: initial_page,
            #[cfg(feature="sdk-js")]
            status_pages,
            #[cfg(feature="sdk-js")]
            plugin_canvas_frame: None,
            page_from_offset: 0.0,
            page_from_opacity: 0.0,
            page_from_title_opacity: 0.0,
            page_scroll_area: None,
            page_to_offset: 0.0,
            page_t0: -10.0,
            dots: std::array::from_fn(|i| Spring::new(if i == initial_page { 16.0 } else { 4.0 }, 380.0, 0.86)),
            wheel_delta: 0.0,
            content_scroll: None,
            wheel_at: -1.0,
            wheel_page_at: -1.0,
            #[cfg(all(windows, feature="sdk-js"))]
            plugin_file_drop: Default::default(),
            #[cfg(all(windows, feature="sdk-js"))]
            codex_live: Default::default(),
            #[cfg(all(windows, feature="sdk-js"))]
            codex_panel: Default::default(),
            drag_hot: false,
            drag_departing: false,
            drag_a: 0.0,
            drag_saved: None,
            shelf_scroll: Spring::new(0.0, 300.0, 0.9),
            #[cfg(windows)]
            shelf_tools: Default::default(),
            shelf_first: 0,
            shelf_reorder: None,
            shelf_menu_rect: None,
            shelf_x: HashMap::new(),
            shelf_born: HashMap::new(),
            icons: Default::default(), avoidance: Default::default(),
            confirm_clear: None,
            shelf_tab: 0,
            #[cfg(windows)]
            smart_shelf: Default::default(),
            #[cfg(windows)]
            shelf_api: Default::default(),
            clipboard: crate::clipboard::Shared::new(clipboard_on),
            clip_first: 0,
            clip_confirm_clear: None,
            water_ring: Spring::new(0.0, 120.0, 0.9),
            water_ml: 0.0,
            water_view: 0,
            water_view_t: Spring::new(0.0, 200.0, 0.9),
            sit_view_t: Spring::new(0.0, 200.0, 0.9),
            sit_mode: false,
            health_time: false,
            remind_t: Spring::new(1.0, 400.0, 0.8),
            last_reminder: 0.0,
            health_pending: model::load_health_pending(),
            office: Default::default(),
            fullscreen_hidden: false,
            sit_start: 0.0,
            sit_t: Spring::new(1.0, 400.0, 0.8),
            pomo: Pomo {
                phase: Phase::Focus, remaining: focus_seconds, running: false, completion_pending: false,
                #[cfg(feature="sdk-js")]
                configured_minutes: (focus_seconds/60.0).round() as u32,
            }, settings_editing:false,
            ring_shown: Spring::new(1.0, 160.0, 0.95),
            reset_spin: Spring::new(0.0, 160.0, 0.82),
            adding: false,
            todo_input_focused: false,
            editing: None,
            buf: String::new(),
            todo_pop: Spring::new(0.0, 500.0, 0.45),
            ly: LyricsState::default(),
            ly_worker: None,
            show_lyrics: initial_lyrics,
            island_lyric_layout: None,
            #[cfg(feature="sdk-js")]
            island_lyric_style_map: Vec::new(),
            media_anchor: (String::new(), 0.0, 0.0, false),
            media: NowPlaying::default(),
            music_artwork: None,
            settings_search: String::new(),
            settings_search_selection: None,
            settings_search_focus: None,
            #[cfg(feature="sdk-js")]
            settings_plugin:None,
            #[cfg(windows)]
            island_hotkey_error: false,
            forced_open_until:0.0, settings_open:false, settings_window:std::sync::Arc::new(std::sync::Mutex::new(crate::settings_window::State::load())), displays:Vec::new(), taskbar_slot:None, taskbar_drop:None, taskbar_lane:None, taskbar_lift:Spring::new(0.0,CLOSE.0,1.0), browser_at_top:false, browser_minimal_active:false, follow:Default::default(), cursor_display:None, glass_tint:0.0, fluid:Default::default(), fluid_origin:Pos2::ZERO, fluid_art:None, fluid_title:String::new(), screen:None, horizontal_width:WIN_W, settings_focus_requested:false, settings_tab:0, settings_category:0, messenger_statuses:Default::default(), notification_apps:model::NotificationApps::load(), subpage:None, task_dialog:None,
            listener_status: crate::tr!("尚未连接", "Not connected").into(),
            notification_bell_until: 0.0, notification_bell_at: -10.0, message_light: Default::default(), notice: None, hud_notice: None, hud_alpha: 0.0, notice_width:Spring::new(0.0,CLOSE.0,CLOSE.1), notice_details:false, pending_messengers:Vec::new(), qq_order:Vec::new(), messenger_scroll:0.0, alerts: Default::default(), history: Default::default(), pending: vec![],
            #[cfg(windows)]
            plugin_notice_ui: Default::default(),
            #[cfg(windows)]
            plugin_notice_host: Default::default(),
            todo_first: 0, todo_scroll_max: 0, todo_choosing: false, twofa_first: 0, todo_input_rect: None, pet: Default::default(), last_drink: None,
            toast: None, toast_below: false,
            last_input: 0.0, system_idle: None,
            last_cursor: None,
            pet_a: 0.0,
            last_t: None,
            t: 0.0,
            dt: 0.0,
            today: String::new(), current_hour: 0,
            cursor_local: None,
            started: false,
            volume_ui: None,
            volume_quiet_until: 0.0,
            volume_a: 0.0,
            music_volume_ui: None,
            music_volume_quiet_until: 0.0,
            music_volume_open: false,
            music_launcher: Default::default(),
            music_picker: Default::default(),
            music_seek_ui: None,
            music_seek_quiet_until: 0.0,
            music_restart_at: None,
            bt_shown: Vec::new(), wireless_devices:Vec::new(),wireless_offset:0,wireless_focus:None,wireless_enter_at:None,wireless_fx:Default::default(),wireless_alerted:Default::default(),wireless_seen_at:Default::default(),
            bt_initialized: false,
            mail: MailState { accounts: mail::load_accounts(), ..Default::default() },
            mail_lines_cache: Vec::new(),
            calendar: CalendarState::load(),
            task_calendar: TaskCalendarState::load(),
            quota: crate::quota_ui::State::load(),
            weather,
            weather_source,
twofa,
            twofa_form: TwofaForm::default(),
            twofa_clock: None,
            time_island: Default::default(),
            updates,
            supporters: crate::supporters::State::new(model::config_dir().join("supporters")),
            performance: Default::default(), resident: Default::default(), resident_power:(None,false),
        }
    }

    #[cfg(all(windows, feature="sdk-js"))]
    pub fn set_plugin_input_state(&mut self, state: crate::input::PluginInputState) {
        self.plugins.set_input_state(state);
    }

    #[cfg(windows)]
    pub fn wireless_compat_store(&self) -> crate::bt::compat::Store {
        #[cfg(feature = "sdk-js")]
        let store = self.plugins.wireless_store();

        #[cfg(not(feature = "sdk-js"))]
        let store = crate::bt::compat::Store::default();
        store.with_component(self.wireless_enhancement.clone())
    }

    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    pub fn material_spec(&self) -> Option<crate::sdk_spike::local::MaterialSpec<'_>> {
        let skin = self.effective_skin();
        if skin.is_lens() {
            let mut spec = crate::material::glass_lens_spec(bar::animations_enabled());
            if skin == model::Skin::Snow { spec.params = crate::weather_skin::lens_params(bar::animations_enabled(), self.dock(), self.pill()); }
            return Some(spec);
        }
        self.plugins.active_material()
    }

    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    pub fn material_preview_active(&self) -> bool { self.plugins.previewing_material() }

    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    pub fn deactivate_material(&mut self) -> Result<(), String> {
        if self.plugins.cancel_material_preview() { return Ok(()); }
        self.plugins.activate_material(None, false).map_err(|error| error.to_string())
    }

    pub fn say(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), self.t));
        self.toast_below = false;
    }

    pub fn messenger_unavailable(&mut self, message: impl Into<String>) {
        self.say(message);
        self.toast_below = true;
    }

    pub fn code_copy_result(&mut self, copied:bool) {
        self.say(if copied {crate::tr!("验证码已复制", "Code copied")} else {crate::tr!("复制失败，请重试", "Couldn't copy. Try again.")});
        self.toast_below = true;
    }

    pub(crate) fn verify_link_opened(&mut self) {
        self.say("已在浏览器打开验证链接");
        self.toast_below = true;
    }

    pub(crate) fn mail_code_hidden(&self,item:&mail::Item)->bool {
        self.mail.privacy.hidden(item,self.t,self.settings.mail_code_hide_seconds)
    }
    /// 验证链接卡片与验证码同一个时长：到点自动收起，岛体同时收回。
    pub(crate) fn mail_link_hidden(&self,item:&mail::Item)->bool {
        self.mail.privacy.link_hidden(item,self.t,self.settings.mail_code_hide_seconds)
    }
    pub(crate) fn reveal_mail_code(&mut self,item:&mail::Item){self.mail.privacy.reveal(item,self.t);}
    fn update_mail_code_alerts(&mut self, env: &Env) {
        use crate::extras::AlertSource::MailCode;
        let enabled = self.settings.mail_code_popup && self.settings.mail_code && self.settings.notifications && self.mail_active();
        let quiet = env.fullscreen_hidden || env.screen_locked;
        let avoiding = self.browser_minimal_active && !self.open && !self.hold_open && self.position_drag.is_none();
        let now = self.t;
        let hide_seconds = self.settings.mail_code_hide_seconds;
        let mail = &self.mail;
        let allowed = |a: &Alert| match &a.source {
            MailCode(account, uid) => enabled && !quiet && avoiding && now - a.at < a.duration
                && mail.alert_code_item(account, *uid, now, hide_seconds).is_some(),
            _ => true,
        };
        self.alerts.retain(&allowed);
        if self.notice.as_ref().is_some_and(|a| !allowed(a)) { self.notice = None; }
        if self.hud_notice.as_ref().is_some_and(|a| !allowed(a)) { self.hud_notice = None; }
        // 全屏或锁屏时岛上什么都看不见：队列原样留着，等画面恢复再弹，不能直接丢掉。
        if quiet { return; }
        self.flush_deferred_mail();
        let pending = std::mem::take(&mut self.mail.code_alerts);
        for (account, uid, body) in pending {
            // 已经不在列表里（被删除或清空）的邮件不再补弹；还在的照旧按避让状态选样式。
            let known = self.mail.recent.iter().any(|item| item.uid == uid
                && item.account.eq_ignore_ascii_case(&account));
            if !known { continue; }
            if enabled && avoiding && self.mail.alert_code_item(&account, uid, now, hide_seconds).is_some() {
                self.mail_code_alert(account, uid, body);
            } else {
                self.new_mail_alert(body);
            }
        }
    }

    /// 退出全屏或解锁后补弹：取最新一封还在列表里的验证邮件，按当前设置弹邮件页或提醒。
    fn flush_deferred_mail(&mut self) {
        if self.mail.deferred.is_empty() { return; }
        let deferred = std::mem::take(&mut self.mail.deferred);
        for (account, uid) in deferred {
            let item = self.mail.recent.iter()
                .find(|item| item.uid == uid && item.account.eq_ignore_ascii_case(&account))
                .cloned();
            let Some(item) = item else { continue; };
            let code = item.code.clone();
            let body = format!("{} · {}", item.from, item.subject);
            let body = code.as_ref().map(|code| crate::mail_privacy::mask(&body, code)).unwrap_or(body);
            // 排队期间已经过了显示窗口的，只在列表里留一条普通新邮件提醒，不再弹码或弹页。
            let expired = self.mail_code_hidden(&item) || self.mail_link_hidden(&item);
            let code_banner = code.is_some() && self.settings.mail_code_popup
                && self.settings.mail_code && self.settings.notifications;
            // 验证码仍受「验证码高亮」管；验证链接没有验证码，不受它影响。
            if !expired && Self::mail_is_verification(&item) && self.settings.mail_auto_open
                && (code.is_none() || self.settings.mail_code) {
                let hold = self.settings.mail_code_hide_seconds.clamp(15, 300) as f64;
                self.show_page_for(MAIL_PAGE, hold);
                self.mail.bell_at = Some(self.t);
            } else if !expired && code_banner {
                self.mail_code_alert(account, uid, body);
            } else {
                self.new_mail_alert(body);
            }
            return;
        }
    }
    /// 同一封邮件、同一段正文只解析一次排版，避免每帧重复切分几百个段落。
    pub(crate) fn mail_body_lines(&mut self, item: &mail::Item) -> std::sync::Arc<Vec<crate::mail_format::Line>> {
        // display_mail 每帧只 clone Arc：正文与 HTML 原文的指针都不变就说明是同一封邮件，
        // 长邮件不必每帧重新哈希几十 KB，更不必重新跑正则解析。
        if let Some((_,_,_,lines))=self.mail_lines_cache.iter().find(|(summary, html, uid, _)|
            *uid == item.uid
            && std::sync::Arc::ptr_eq(summary, &item.summary)
            && std::sync::Arc::ptr_eq(html, &item.html)){return lines.clone();}
        let lines=std::sync::Arc::new(crate::mail_format::item_lines(item));
        if self.mail_lines_cache.len()==2{self.mail_lines_cache.remove(0);}
        self.mail_lines_cache.push((item.summary.clone(),item.html.clone(),item.uid,lines.clone()));lines
    }

    pub(crate) fn display_mail(&self,item:&mail::Item)->mail::Item {
        let mut safe=item.clone();
        if self.mail_code_hidden(item) {
            if let Some(code)=&item.code {
                safe.subject=crate::mail_privacy::mask(&safe.subject,code);
                safe.from=crate::mail_privacy::mask(&safe.from,code);
                safe.summary=self.mail.privacy.masked_body(item);
                // HTML 原文里可能还有未遮蔽的验证码，隐藏时必须一起丢弃。
                // 用共享的空 Arc，让排版缓存对隐藏邮件也能按指针命中，不必每帧重解析。
                static EMPTY: std::sync::OnceLock<std::sync::Arc<str>> = std::sync::OnceLock::new();
                safe.html=EMPTY.get_or_init(||std::sync::Arc::from("")).clone();
                safe.links.clear(); // Avoid tooltip/URL/copy leaks while hidden.
                if let Some(event)=&mut safe.meeting {event.title=crate::mail_privacy::mask(&event.title,code);}
                safe.code=None;
            }
        }
        safe
    }

    /// 这封邮件是否带着验证码或验证链接（决定要不要自动弹出邮件页）。
    fn mail_is_verification(item:&mail::Item) -> bool {
        item.code.is_some()
            || crate::mail::verify_link(&item.subject, item.summary.as_ref(), &item.links).is_some()
    }

    /// 收信服务推来的事件；历史邮件静默，新邮件进入通知队列。
    pub fn mail_event(&mut self, ev: mail::Event) {
        if !self.module_on(MAIL_PAGE){return;}
        let watching=|email:&str|self.mail_active() && self.mail.accounts.iter().any(|a|a.enabled && a.email.eq_ignore_ascii_case(email));
        match ev {
            mail::Event::Managed(done)=>self.mail_managed(done),
            mail::Event::Status { account, status } => {
                if !watching(&account){return;}
                if status==mail::Status::Ready{
                    self.mail.manage.data.remove(&(account.to_ascii_lowercase(),crate::mail_manage::Folder::Inbox));self.mail.manage.next_refresh=0.0;
                    if (!self.mail.manage.trash_open||!self.settings.mail_sync_operations)&&self.mail.open_uid.as_ref().is_some_and(|(a,_)|a.eq_ignore_ascii_case(&account)){
                        self.mail.open_uid=None;self.mail.manage.auto_read=None;
                    }
                }
                self.mail.status.insert(account.to_ascii_lowercase(), status);
            }
            mail::Event::Mail { item, new } => {
                if !watching(&item.account){return;}
                if !new&&self.mail.manage.data.get(&(item.account.to_ascii_lowercase(),crate::mail_manage::Folder::Inbox)).is_some_and(|s|!s.entries.iter().any(|(uid,_)|*uid==item.uid)){return;}
                let first_new=self.mail.privacy.observe(&item,new,self.t,chrono::Utc::now().timestamp());
                if self.mail_locally_removed(&item){
                    self.mail.manage.trash.retain(|m|m.uid!=item.uid||!m.account.eq_ignore_ascii_case(&item.account));self.mail.manage.trash.insert(0,item);self.mail.manage.trash.truncate(60);return;
                }
                self.mail
                    .recent
                    .retain(|m| !(m.account.eq_ignore_ascii_case(&item.account) && m.uid == item.uid));
                // 验证链接邮件也算「验证邮件」：只看验证码会让它被静默掉，连带自动弹出和铃铛一起失效。
                let verification = Self::mail_is_verification(&item);
                let notify = new && (!self.settings.mail_code_only_notifications || verification);
                self.mail.recent.insert(0, item);
                self.mail.recent.truncate(60);
                if new{self.mail.manage.next_refresh=0.0;}
                self.mail.privacy.retain(self.mail.recent.iter().chain(&self.mail.manage.trash).chain(&self.mail.reading));
                if notify {
                    let (account, uid, code, body) = {
                        let item = &self.mail.recent[0];
                        let body = format!("{} · {}", item.from, item.subject);
                        let body = item.code.as_ref().map(|code| crate::mail_privacy::mask(&body, code)).unwrap_or(body);
                        (item.account.clone(), item.uid, item.code.clone(), body)
                    };
                    // 收到验证码或验证链接：按设置自动切到邮件页，让卡片直接出现在岛上。
                    // 验证码仍受「验证码高亮」管；验证链接本身不是验证码，不受它影响。
                    let can_show = !self.fullscreen_hidden;
                    let opened = verification && self.settings.mail_auto_open && can_show
                        && (code.is_none() || self.settings.mail_code);
                    if opened {
                        // 卡片停留多久，岛就展开多久：到点卡片和岛一起收回，不再一直挂着。
                        let hold = self.settings.mail_code_hide_seconds.clamp(15, 300) as f64;
                        self.show_page_for(MAIL_PAGE, hold);
                        self.mail.bell_at = Some(self.t);
                    } else if verification && !can_show {
                        // 全屏避让或锁屏时岛是藏起来的，此时展开只会空耗停留时长：先记下，等看得见再弹。
                        self.mail.deferred.retain(|(account, known)| !(known == &uid && account.eq_ignore_ascii_case(&self.mail.recent[0].account)));
                        self.mail.deferred.insert(0, (account, uid));
                        self.mail.deferred.truncate(8);
                        self.mail.bell_at = Some(self.t);
                    } else if code.is_some() && self.settings.mail_code_popup && self.settings.mail_code && self.settings.notifications {
                        // 先排队，等下一帧确认真的在避让时再决定是大卡还是普通提醒。
                        if first_new { self.mail.code_alerts.push((account, uid, body)); }
                    } else {
                        self.new_mail_alert(body);
                    }
                }
            }
            mail::Event::Test { account, ok, note } => {
                self.mail.testing = None;
                let detail = if ok { crate::tr!("连接成功", "Connected").to_string() } else { note };
                let detail = if detail.chars().count() > 120 {
                    format!("{}…", detail.chars().take(120).collect::<String>())
                } else {
                    detail
                };
                self.mail.note = format!("{account}：{detail}");
                self.say(if ok {
                    crate::tr!("{account} 连接成功", "Connected to {account}";)
                } else {
                    crate::tr!("{account} 连接失败", "Could not connect to {account}";)
                });
            }
        }
    }

    #[cfg(feature="sdk-js")]
    pub(crate) fn open_mail_plugin(&mut self) {
        if !self.module_on(MAIL_PAGE) {
            self.open_page_settings(MAIL_PAGE);
        } else if self.mail_accounts().is_empty() {
            self.open_mail_settings();
        } else {
            self.settings_open = false;
            self.show_page(MAIL_PAGE);
        }
    }

    /// 设置窗口第 8 个标签页：邮件。
    pub fn open_mail_settings(&mut self) {
        self.settings_tab = 7;
        // 从岛上「去添加」进来时直接打开添加邮箱弹窗。
        self.mail.form.open = true;
        self.open_settings();
    }

    /// v0.5.6：日历服务推来的事件。失败不弹窗，只累计次数（连续两次才显示红字）。
    pub fn calendar_event(&mut self, ev: calendar::Event) {
        if !self.module_on(CALENDAR_PAGE) {return;}
        match ev {
            calendar::Event::Test { ok, message, count, config } => {
                self.calendar.testing = false;
                let close_after_save = std::mem::take(&mut self.calendar.form.close_after_save);
                if !ok {
                    self.calendar.note = message;
                    self.calendar.note_error = true;
                    return;
                }
                let Some(cfg) = config else {
                    self.calendar.note = crate::tr!("服务器没有返回日历地址", "The server did not return a calendar URL").into();
                    self.calendar.note_error = true;
                    return;
                };
                if let Err(e) = calendar::save_connection(&cfg, &self.calendar.test_password, self.calendar.config.as_ref()) {
                    self.calendar.note = e;
                    self.calendar.note_error = true;
                    return;
                }
                self.calendar.note = if message.is_empty(){crate::tr!("已连接 · 未来 24 小时 {count} 个日程", "Connected · Events in the next 24 hours: {count}";)}else{crate::tr!("已连接 · {message}", "Connected · {message}";)};
                self.calendar.note_error = false;
                self.calendar.warning = message.clone();
                if self.calendar.config.as_ref()!=Some(&cfg) {
                    self.calendar.events.clear();
                    self.calendar.last_sync.clear();
                    self.calendar.view.events.clear();
                    self.calendar.view.loaded=None;
                    self.calendar.view.loading=false;
                    self.calendar.view.error.clear();
                }
                if !self.calendar.feeds.iter().any(|feed| feed.config == cfg) {
                    self.calendar.feeds.retain(|feed| feed.config.provider != cfg.provider);
                    self.calendar.feeds.push(CalendarFeed::new(cfg.clone()));
                }
                if let Some(feed) = self.calendar.feeds.iter_mut().find(|feed| feed.config == cfg) {
                    feed.connected = true;
                    feed.failures = 0;
                    feed.error.clear();
                    feed.warning = message;
                }
                self.calendar.config = Some(cfg);
                self.calendar.connected = true;
                self.calendar.failures = 0;
                self.calendar.error.clear();
                self.calendar.test_password.clear();
                self.calendar.form.password.clear();
                if close_after_save { self.calendar.form.dismiss_add_dialog(); }
                self.pending.push(Cmd::CalendarSync);
                self.request_calendar_month(true);
            }
            calendar::Event::Synced { config, events, at } => {
                if let Some(feed)=self.calendar.feeds.iter_mut().find(|feed|feed.config==config) {
                    feed.events=events.clone();feed.connected=true;feed.failures=0;feed.error.clear();feed.warning.clear();feed.last_sync=at.clone();
                }
                if self.calendar.config.as_ref()!=Some(&config){return;}
                self.calendar.events = events;
                self.calendar.connected = true;
                self.calendar.failures = 0;
                self.calendar.error.clear();
                self.calendar.last_sync = at;
                self.calendar.warning.clear();
            }
            calendar::Event::TasksLoaded { .. } | calendar::Event::TasksTested { .. } => {}
            calendar::Event::MonthLoaded { config, month, result } => {
                if !self.calendar.feeds.is_empty() {
                    if month!=self.calendar.view.month {return;}
                    let Some(feed)=self.calendar.feeds.iter_mut().find(|feed|feed.config==config) else{return;};
                    feed.month.loading=false;
                    feed.month.warning.clear();
                    match result {
                        Ok(events)=>{feed.month.events=events;feed.month.loaded=Some(month);feed.month.error.clear();}
                        Err(message)=>feed.month.error=message,
                    }
                    self.refresh_calendar_month_status();
                    return;
                }
                let view=&mut self.calendar.view;
                if month!=view.month || self.calendar.config.as_ref()!=Some(&config){return;}
                view.loading=false;
                view.warning.clear();
                match result {
                    Ok(events)=>{view.events=events;view.loaded=Some(month);view.error.clear();}
                    Err(message)=>view.error=message,
                }
            }
            calendar::Event::Warning{config,month,message}=>{
                if let Some(month)=month{
                    if month!=self.calendar.view.month{return;}
                    if self.calendar.feeds.is_empty(){
                        if self.calendar.config.as_ref()==Some(&config){self.calendar.view.warning=message;}
                    }else if let Some(feed)=self.calendar.feeds.iter_mut().find(|feed|feed.config==config){
                        feed.month.warning=message;self.refresh_calendar_month_status();
                    }
                }else{
                    if let Some(feed) = self.calendar.feeds.iter_mut().find(|feed| feed.config == config) {
                        feed.connected = true;
                        feed.failures = 0;
                        feed.error.clear();
                        feed.warning = message.clone();
                    }
                    if self.calendar.config.as_ref() == Some(&config) {
                        self.calendar.connected = true;
                        self.calendar.failures = 0;
                        self.calendar.error.clear();
                        self.calendar.warning = message;
                    }
                }
            }
            calendar::Event::Failed { config, message } => {
                if let Some(feed)=self.calendar.feeds.iter_mut().find(|feed|feed.config==config) {
                    feed.connected=false;feed.failures=feed.failures.saturating_add(1);feed.error=message.clone();feed.warning.clear();
                }
                if self.calendar.config.as_ref()==Some(&config) {
                    self.calendar.connected = false;
                    self.calendar.failures = self.calendar.failures.saturating_add(1);
                    self.calendar.error = message;
                    self.calendar.warning.clear();
                }
            }
        }
    }

    pub fn task_calendar_active(&self) -> bool {
        self.module_on(TODO_PAGE) && (self.settings.calendar_read_tasks || self.task_calendar_testing())
    }

    pub fn task_calendar_is_dedicated(&self) -> bool { self.task_calendar.account.is_some() }

    pub fn task_calendar_accounts(&self) -> impl Iterator<Item = &calendar::Config> {
        let dedicated = self.task_calendar.account.as_ref();
        let fallback = self.calendar.config.as_ref().filter(|_| self.calendar.feeds.is_empty());
        let shared = self.calendar.feeds.iter().map(|feed| &feed.config).chain(fallback);
        dedicated.into_iter().chain(shared.filter(move |cfg| dedicated.is_none() && !cfg.provider.exchange()))
    }

    pub(crate) fn synced_tasks(&self) -> impl Iterator<Item = &calendar::Task> {
        self.task_calendar_accounts()
            .filter(|_| self.settings.calendar_read_tasks)
            .filter_map(|config| self.task_calendar.feed(config)?.batch.as_ref())
            .flat_map(|batch| &batch.tasks)
    }

    pub(crate) fn open_task_calendar_form(&mut self) {
        let existing = self.task_calendar.account.as_ref();
        self.task_calendar.form = CalendarForm {
            provider: existing.map_or(calendar::Provider::Custom, |cfg| cfg.provider),
            server: existing.and_then(|cfg| cfg.server.clone()).unwrap_or_default(),
            username: existing.map(|cfg| cfg.username.clone()).unwrap_or_default(),
            ..Default::default()
        };
        self.task_calendar.note.clear();
        self.task_calendar.note_error = false;
        self.task_calendar.form.show_add_dialog();
    }

    pub(crate) fn task_calendar_testing(&self) -> bool { self.task_calendar.pending_password.is_some() }

    pub(crate) fn close_task_calendar_form(&mut self) {
        self.task_calendar.pending_password = None;
        self.task_calendar.form.password.clear();
        self.task_calendar.form.dismiss_add_dialog();
    }

    pub(crate) fn test_task_calendar(&mut self, config: calendar::Config, password: String) {
        self.task_calendar.test_id += 1;
        self.task_calendar.pending_password = Some(password.clone());
        self.task_calendar.note.clear();
        self.task_calendar.note_error = false;
        self.pending.push(Cmd::TaskCalendarTest(self.task_calendar.test_id, config, password));
    }

    pub(crate) fn disconnect_task_calendar(&mut self) {
        let Some(config) = self.task_calendar.account.as_ref() else { return; };
        if let Err(error) = calendar::forget_task_connection(config) {
            self.task_calendar.note = error;
            self.task_calendar.note_error = true;
            return;
        }
        self.task_calendar = TaskCalendarState { test_id: self.task_calendar.test_id, ..Default::default() };
        self.settings.calendar_read_tasks = false;
    }

    pub fn task_calendar_event(&mut self, event: calendar::Event) {
        if !self.module_on(TODO_PAGE) { return; }
        match event {
            calendar::Event::TasksLoaded { config, dedicated, result } => {
                if self.settings.calendar_read_tasks && self.task_calendar_is_dedicated() == dedicated
                    && self.task_calendar_accounts().any(|account| *account == config)
                {
                    self.task_calendar.accept(config, dedicated, result);
                }
            }
            calendar::Event::TasksTested { id, config, result } => {
                if self.task_calendar.test_id != id { return; }
                let Some(password) = self.task_calendar.pending_password.take() else { return; };
                match result.and_then(|batch| calendar::save_task_connection(&config, &password).map(|()| batch)) {
                    Ok(batch) => {
                        self.task_calendar.account = Some(config.clone());
                        self.task_calendar.feeds.clear();
                        self.task_calendar.accept(config, true, Ok(batch));
                        self.task_calendar.form.dismiss_add_dialog();
                        self.task_calendar.form.password.clear();
                        self.task_calendar.note.clear();
                        self.task_calendar.note_error = false;
                        self.settings.calendar_read_tasks = true;
                        self.settings.save();
                    }
                    Err(error) => {
                        self.task_calendar.note = error;
                        self.task_calendar.note_error = true;
                    }
                }
            }
            _ => {}
        }
    }

    /// 所有已连接的平台都参与同步，设置标签只决定正在编辑的账号。
    pub fn calendar_configs(&self) -> Vec<calendar::Config> {
        if self.calendar.feeds.is_empty() {self.calendar.config.clone().into_iter().collect()}
        else {self.calendar.feeds.iter().map(|feed|feed.config.clone()).collect()}
    }

    /// 等价于 `calendar_configs()==known`，外壳每帧调用，不复制配置。
    pub fn calendar_configs_match(&self, known: &[calendar::Config]) -> bool {
        if self.calendar.feeds.is_empty() {known==self.calendar.config.as_slice()}
        else {known.len()==self.calendar.feeds.len() && known.iter().zip(&self.calendar.feeds).all(|(known,feed)|*known==feed.config)}
    }

    pub(crate) fn refresh_calendar_month_status(&mut self) {
        let month=self.calendar.view.month;
        self.calendar.view.loading=self.calendar.feeds.iter().any(|feed|feed.month.loading);
        self.calendar.view.loaded=(!self.calendar.feeds.is_empty() && self.calendar.feeds.iter().all(|feed|feed.month.loaded==Some(month))).then_some(month);
        self.calendar.view.error=self.calendar.feeds.iter().filter(|feed|!feed.month.error.is_empty())
            .map(|feed|format!("{}：{}",feed.config.provider.label(),feed.month.error)).collect::<Vec<_>>().join("；");
        self.calendar.view.warning=self.calendar.feeds.iter().filter(|feed|feed.month.loaded==Some(month)&&!feed.month.warning.is_empty())
            .map(|feed|format!("{}：{}",feed.config.provider.label(),feed.month.warning)).collect::<Vec<_>>().join("；");
    }

    pub(crate) fn select_calendar_provider(&mut self, provider: calendar::Provider) {
        if self.calendar.testing || self.calendar.form.provider == provider { return; }
        if let Err(error) = calendar::select_provider(provider) {
            self.calendar.note = error;
            self.calendar.note_error = true;
            return;
        }
        let feed=self.calendar.feeds.iter().find(|feed|feed.config.provider==provider);
        self.calendar.config=feed.map(|feed|feed.config.clone());
        self.calendar.events=feed.map(|feed|feed.events.clone()).unwrap_or_default();
        self.calendar.connected=feed.is_some_and(|feed|feed.connected);
        self.calendar.last_sync=feed.map(|feed|feed.last_sync.clone()).unwrap_or_default();
        self.calendar.failures=feed.map(|feed|feed.failures).unwrap_or_default();
        self.calendar.error=feed.map(|feed|feed.error.clone()).unwrap_or_default();
        self.calendar.warning=feed.map(|feed|feed.warning.clone()).unwrap_or_default();
        self.calendar.form=CalendarForm{provider,open:self.calendar.form.open,guide_open:self.calendar.form.guide_open,username:self.calendar.config.as_ref().map(|cfg|cfg.username.clone()).unwrap_or_default(),
            server:self.calendar.config.as_ref().filter(|cfg|cfg.provider.custom_server()).and_then(|cfg|cfg.server.clone()).unwrap_or_default(),..Default::default()};
        self.calendar.note.clear();self.calendar.note_error=false;
    }

    /// 只移除正在管理的平台，保留其他平台的日程与提醒。
    pub fn forget_calendar(&mut self) -> Option<calendar::Config> {
        let old = self.calendar.config.take();
        if let Some(config)=&old {
            self.calendar.feeds.retain(|feed|feed.config!=*config);
            let is_old=|alert:&crate::extras::Alert|alert.meeting.as_ref().is_some_and(|(_,source)|source==config.provider.label());
            self.alerts.retain(|alert|!is_old(alert));
            if self.notice.as_ref().is_some_and(is_old){self.notice=None;}
        }
        self.calendar.connected = false;
        self.calendar.events.clear();
        self.calendar.view.events.clear();
        self.refresh_calendar_month_status();
        self.calendar.last_sync.clear();
        self.calendar.failures = 0;
        self.calendar.error.clear();
        self.calendar.note.clear();
        self.calendar.warning.clear();
        old
    }

    /// 外壳同步收信线程时读账号清单（不含任何凭据）。
    pub fn mail_accounts(&self) -> &[mail::Account] {
        &self.mail.accounts
    }

    /// 账号增删或开关变化后：落盘并让外壳重新对齐收信线程。
    pub(crate) fn mail_accounts_changed(&mut self) {
        self.mail_lines_cache.clear();
        let accounts=&self.mail.accounts;
        let known=&self.mail.manage.identities;
        let active=|email:&str|accounts.iter().any(|a|a.enabled && mail::key(a)==email && known.get(email).is_none_or(|old|old==a));
        self.mail.manage.data.retain(|(email,_),_|active(email));
        self.mail.recent.retain(|m|active(&m.account.to_ascii_lowercase()));
        self.mail.manage.trash.retain(|m|active(&m.account.to_ascii_lowercase()));
        if self.mail.reading.as_ref().is_some_and(|m|!active(&m.account.to_ascii_lowercase())){self.mail.reading=None;}
        if self.mail.open_uid.as_ref().is_some_and(|(email,_)|!active(&email.to_ascii_lowercase())){self.mail.open_uid=None;self.mail.manage.auto_read=None;}
        self.mail.manage.identities.retain(|_,old|accounts.contains(old));
        self.mail.manage.next_refresh=0.0;
        mail::save_accounts(accounts);
        self.pending.push(Cmd::MailSync);
    }

    /// 录制/截图用的邮件样例（只在 `record` feature 下编译）。
    ///
    /// `DAOZAI_MAIL_DEMO=1|code` 面板带验证码，`=list` 只列邮件，`=fail` 用假授权码走一次
    /// 「测试连接失败」，方便在没有真实邮箱时验收失败路径。
    #[cfg(feature = "record")]
    pub fn mail_demo(&mut self) {
        use mail::{Account, Item, Provider, Status};
        let mode = std::env::var("DAOZAI_MAIL_DEMO").unwrap_or_default();
        self.settings_tab = 7;
        if mode == "fail" {
            self.mail.form.provider = Provider::Qq;
            self.mail.form.email = "test@qq.com".into();
            self.mail.form.password = "invalid-auth-code".into();
            self.mail.note = "test@qq.com：正在测试连接…".into();
            self.pending.push(Cmd::MailTest(
                Account { use_windows_proxy: false, custom: None, email: "test@qq.com".into(), provider: Provider::Qq, enabled: true },
                "invalid-auth-code".into(),
            ));
            return;
        }
        self.mail.accounts = vec![
            Account { use_windows_proxy: false, custom: None, email: "demo@qq.com".into(), provider: Provider::Qq, enabled: false },
            Account { use_windows_proxy: false, custom: None, email: "demo@icloud.com".into(), provider: Provider::ICloud, enabled: false },
        ];
        for a in &self.mail.accounts {
            self.mail.status.insert(a.email.clone(), Status::Ready);
        }
        // 会议演示：开始时间设成 10 分钟后，正好落在默认 15 分钟提前量里，
        // 启动即触发一次「会议提醒」。
        let mstart = chrono::Local::now().timestamp() + 600;
        let mat = chrono::DateTime::from_timestamp(mstart, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let rows = [
            (
                "GitHub",
                "[GitHub] Please verify your device",
                "09:41",
                Some("482913"),
                "We noticed a sign-in attempt from a new device. Enter 482913 to finish signing in. If this wasn't you, secure your account now.",
                None,
            ),
            (
                "Apple",
                "Your Apple ID verification code",
                "09:38",
                None,
                "Your Apple ID code is 573104. Don't share it with anyone. If you didn't request it, you can ignore this message.",
                None,
            ),
            (
                "腾讯企业邮",
                "会议邀请：周五方案评审",
                "09:12",
                None,
                "本周五 14:30 在三楼会议室评审 v0.5.5 方案，请提前十分钟到场。会议邀请见附件。",
                Some((mstart, mat)),
            ),
            (
                "顺丰速运",
                "您的快件已到达菜鸟驿站",
                "08:57",
                None,
                "您的快件已到达菜鸟驿站（望京 SOHO T1 店），请凭取件码 6-3-2 在 20:00 前领取。",
                None,
            ),
        ];
        let with_code = mode != "list";
        self.mail.recent = rows
            .iter()
            .enumerate()
            .map(|(i, (from, subject, time, code, summary, meeting))| Item {
                received_unix: None, account: "demo@qq.com".into(),
                from: (*from).into(),
                subject: (*subject).into(),
                time: (*time).into(),
                code: if with_code { (*code).map(str::to_string) } else { None },
                summary: (*summary).into(),
                html: String::new().into(),
                links: Vec::new(),
                meeting: meeting.as_ref().map(|(start, at)| mail::Meeting {join:None, all_day:false, end:None, title: "周五方案评审".into(), start: *start, at: at.clone(), uid: "demo-ics-1".into() }),
                uid: 900 - i as u32,
            })
            .collect();
        self.mail.note = "demo@qq.com：连接成功".into();
        self.page = 5;
        self.dots_target();
    }

    /// 录制/截图用的日程样例（只在 `record` feature 下编译）。
    ///
    /// `DAOZAI_CAL_DEMO=paste|fail|connected|alert`。
    #[cfg(feature = "record")]
    pub fn calendar_demo(&mut self) {
        use calendar::Provider;
        let mode = std::env::var("DAOZAI_CAL_DEMO").unwrap_or_default();
        self.calendar.form.provider = Provider::Feishu;
        self.calendar.form.username = "demo***@feishu.example".into();
        self.settings_tab = 8;
        self.open_settings();
        self.settings.calendar_prompt = false;
        let later = |secs: i64| chrono::Local::now().timestamp() + secs;
        let label = |ts: i64| {
            chrono::DateTime::from_timestamp(ts, 0)
                .map(|d| d.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
                .unwrap_or_default()
        };
        let demo_cfg = calendar::Config {
            provider: Provider::Feishu,
            username: "demo***@feishu.example".into(),
            href: Some("https://caldav.feishu.cn/calendars/8f3c2d7a-1111-2222-3333-444455556666/".into()),
            server: None,
        };
        match mode.as_str() {
            "paste" => {
                self.calendar.form.username =
                    "服务器地址：https://caldav.feishu.cn/calendars/\n用户名：demo***@feishu.example\n密码：demo-pass-123".into();
                if let Some((u, p)) = calendar::parse_paste(&self.calendar.form.username) {
                    self.calendar.form.username = u;
                    self.calendar.form.password = p;
                    self.calendar.note = "已从粘贴内容拆出用户名和密码，服务器地址已按平台填好".into();
                }
            }
            "fail" => {
                self.calendar.form.password = "demo-pass-123".into();
                self.calendar.note = calendar::human_error(Provider::Feishu, Some(401));
                self.calendar.note_error = true;
            }
            "connected" => {
                let a = later(3600);
                let b = later(6 * 3600);
                self.calendar.form.password = "demo-pass-123".into();
                self.calendar.events = vec![
                    mail::Meeting {join:None, all_day:false, end:None, title: "产品评审".into(), start: a, at: label(a), uid: "demo-cal-1".into() },
                    mail::Meeting {join:None, all_day:false, end:None, title: "设计周会".into(), start: b, at: label(b), uid: "demo-cal-2".into() },
                ];
                self.calendar.config = Some(demo_cfg.clone());
                self.calendar.connected = true;
                self.calendar.last_sync = calendar::now_label();
                self.calendar.note.clear();
                self.calendar.note_error = false;
            }
            "alert" => {
                let s = later(600);
                self.calendar.events =
                    vec![mail::Meeting {join:None, all_day:false, end:None, title: "飞书日程：产品评审".into(), start: s, at: label(s), uid: "demo-cal-alert".into() }];
                self.calendar.config = Some(demo_cfg.clone());
                self.calendar.connected = true;
                self.calendar.last_sync = calendar::now_label();
                self.settings_open = false;
            }
            _ => {}
        }
    }

    /// v0.5.4：把系统音量与蓝牙设备状态同步进界面；只在连接/断开时提示一次。
    fn sync_device(&mut self, env: &Env) {
        if !(self.open&&self.page==BLUETOOTH_PAGE) {self.wireless_enter_at=None;}
        let wireless=self.module_on(BLUETOOTH_PAGE);
        let receivers=if wireless {env.receivers.as_slice()}else{&[]};
        let native=env.bt.iter().chain(receivers);
        #[cfg(all(windows,feature="sdk-js"))]
        let plugins=wireless&&self.plugins.wireless_sources().next().is_some();
        #[cfg(not(all(windows,feature="sdk-js")))]
        let plugins=false;
        // 插件读数按时间合并。纯系统列表只在扫描结果变化时重建，过期仍在绘制时判断。
        if plugins||self.wireless_devices.iter().ne(native.clone()) {
            let mut devices:Vec<_>=native.cloned().collect();
            #[cfg(all(windows,feature="sdk-js"))]
            if plugins {
                let now=std::time::Instant::now();
                let instances=self.plugins.wireless_store().usb_instances_at(now);
                crate::bt::plugin::merge(&mut devices,self.plugins.wireless_sources(),&instances,chrono::Utc::now(),now);
            }
            self.track_wireless_changes(&devices);
            self.wireless_devices=devices;
        }
        if self.wireless_focus.as_ref().is_some_and(|id|!self.wireless_devices.iter().any(|d|&d.id==id)) {
            self.wireless_focus=None;
        }
        if self.t >= self.volume_quiet_until {
            if let Some(v) = env.volume {
                self.volume_ui = Some(v);
            }
        }
        let battery_enabled=self.settings.bluetooth_battery_notifications&&self.module_on(BLUETOOTH_PAGE);
        let connection_enabled=self.settings.bluetooth_notifications;
        if !battery_enabled||!connection_enabled {
            let enabled=|a:&crate::extras::Alert| {
                a.source!=crate::extras::AlertSource::Internal||a.title!="蓝牙设备"||
                    if a.page==BLUETOOTH_PAGE {battery_enabled} else {connection_enabled}
            };
            self.alerts.retain(&enabled);
            if self.notice.as_ref().is_some_and(|a|!enabled(a)) {self.notice=None;}
        }
        if !connection_enabled {
            self.bt_shown.clear();
            self.bt_initialized=false;
            return;
        }
        if !env.bt_ready { return; }
        // 只把首次完整扫描作为基线，之后的连接变化都应提示。
        if !self.bt_initialized {
            self.bt_initialized = true;
            self.bt_shown = env.bt.iter().filter(|d|d.connected).cloned().collect();
            return;
        }
        if self.bt_shown.iter().eq(env.bt.iter().filter(|d|d.connected)){return;}
        let connected: Vec<_> = env.bt.iter().filter(|d| d.connected && !self.bt_shown.iter().any(|old| old.id == d.id)).cloned().collect();
        let disconnected: Vec<_> = self.bt_shown.iter().filter(|d| !env.bt.iter().any(|new| new.connected && new.id == d.id)).cloned().collect();
        for device in &connected { self.bluetooth_alert(device, true); }
        for device in &disconnected { self.bluetooth_alert(device, false); }
        self.bt_shown = env.bt.iter().filter(|d|d.connected).cloned().collect();
    }

    /// 距离上次交互的秒数（小精灵出现的依据）。
    pub fn idle_for(&self) -> f64 {
        self.system_idle.unwrap_or(self.t - self.last_input)
    }

    pub fn show_page(&mut self,page:usize) { self.show_page_for(page,4.0); }

    /// 展开到指定页并保持 `hold` 秒。验证码/验证链接卡片按设置的时长停留，到点自动收回。
    pub(crate) fn show_page_for(&mut self,page:usize,hold:f64) {
        if !self.module_on(page) {
            self.open_page_settings(page);
            return;
        }
        self.notice=None;
        // 已并入工作台的页面，直接打开工作台里对应的分栏。
        let page=self.office_route(page);
        self.go(page,1.0);
        self.expand_page();
self.forced_open_until=self.t+hold.max(1.0);
        // 触摸点开常驻图标时，强制展开期间手指点空白处也要能立刻收起。
        if self.t<self.touch_recent_until { self.touch_recent_until=self.touch_recent_until.max(self.forced_open_until); }
        // 全屏隐藏经触摸唤出后点开常驻图标：保持唤出状态直到强制展开期结束。
        if self.t<self.touch_reveal_until { self.touch_reveal_until=self.touch_reveal_until.max(self.forced_open_until); }
    }

    pub(crate) fn expand_page(&mut self) {
        if !self.open && self.page==TIME_ISLAND_PAGE {self.time_island=Default::default();}
        if !self.open && self.page==MAIL_PAGE {self.mail.manage.unread_only=true;}
        self.open=true;
        self.tune_opening();
        self.w.target=self.panel_width();self.h.target=self.expanded_height();
    }

    /// 触控层的手势入口：只排队，下一帧在 `touch_frame` 里按原有路径执行。
    pub fn touch_gesture(&mut self,gesture:crate::touch::Gesture) {
        self.touch_pending.push(gesture);
    }

    /// 触摸期间给展开状态续期：松手后岛仔再停留一会儿，不会一抬手就收起。
    pub fn touch_hold(&mut self) {
        let until=self.t+TOUCH_HOLD;
        self.touch_hold_until=self.touch_hold_until.max(until);
        self.touch_recent_until=self.touch_recent_until.max(until);
        if self.t<self.touch_reveal_until { self.touch_reveal_until=self.touch_reveal_until.max(until); }
    }

    /// 返回是否全屏隐藏、是否由同屏游戏防误触接管。切入游戏时结束已有唤醒，丢弃排队中的手势。
    pub fn update_fullscreen(&mut self, activity: Option<crate::display_layout::Fullscreen>, island: Option<crate::display_layout::Bounds>) -> (bool, bool) {
        let hidden = activity.filter(|active| active.hides_island(&self.settings, island, self.dragging_position()));
        let game_guard = self.settings.fullscreen_game_guard && hidden.is_some_and(|active| active.game);
        if game_guard {
            self.touch_reveal_until = 0.0;
            self.touch_hold_until = 0.0;
            self.touch_recent_until = 0.0;
            self.touch_pending.clear();
        }
        (hidden.is_some(), game_guard)
    }

    /// 全屏隐藏状态下是否正由触摸唤醒（外壳据此临时恢复窗口显示与交互）。
    pub fn touch_revealed(&self) -> bool {
        self.t<self.touch_reveal_until
    }

    /// 下一帧原生层是否需要监听岛仔窗口外的空白点击：触摸展开会话或常驻页强制展开期内临时开启低层钩子。
    pub fn touch_blank_watch_active(&self) -> bool {
        self.open && (self.t < self.touch_hold_until || self.t < self.touch_recent_until || self.t < self.forced_open_until)
    }

    /// 触点是否落在岛仔实际显示区域内；点击展开只认显示区域，避免透明边误触。
    fn touch_island_at(&self, at: Pos2) -> bool {
        self.last_island.expand(1.0).contains(at) || self.last_hit.contains(at)
    }

    /// 触摸手势展开：切到指定可用页面，清掉旧强制锁并续期停留时间，随后走原有展开动画。
    fn touch_open_page_here(&mut self, page: usize) {
        self.go(page,1.0);
        self.hover_lock=false;
        self.hover_open_area=None;
        self.leave_since=None;
        self.expand_page();
        let until=self.t+TOUCH_HOLD;
        self.touch_hold_until=self.touch_hold_until.max(until);
        self.touch_recent_until=self.touch_recent_until.max(until);
        self.touch_opened_here=true;
        self.touch_hover_guard=false;
        self.touch_hover_out_since=None;
    }

    /// 触摸手势展开：切到页面管理中的第一个可用页面。
    fn touch_open_here(&mut self) {
        let first=self.navigation_pages().next().unwrap_or(MUSIC_PAGE);
        self.touch_open_page_here(first);
    }

    /// 触摸点击时间区域：装了时光岛就打开时光岛，否则仍按通用轻点展开打开页面管理中的第一个可用页面。
    fn touch_open_time_here(&mut self) {
        let page=if self.module_on(TIME_ISLAND_PAGE) {TIME_ISLAND_PAGE} else {self.navigation_pages().next().unwrap_or(MUSIC_PAGE)};
        self.touch_open_page_here(page);
    }

    /// 收起状态点击提醒/确认类按钮时调用：同一次触摸不应在界面处理完后再触发展开。
    pub(crate) fn touch_consume_notice_click(&mut self) {
        self.touch_open_tap_pending=false;
        self.touch_open_time_pending=false;
        self.touch_notice_click_until=self.t+0.18;
    }

    /// 收起状态下鼠标点击时间区域：装了时光岛就打开时光岛，否则仍打开页面管理中的第一个可用页面。
    fn open_time_area(&mut self) {
        let page=if self.module_on(TIME_ISLAND_PAGE) {TIME_ISLAND_PAGE} else {self.navigation_pages().next().unwrap_or(MUSIC_PAGE)};
        if self.module_on(page) {
            self.hover_lock=false;
            self.hover_open_area=None;
            self.leave_since=None;
            self.show_page(page);
        }
    }

    /// 收起状态下轻点岛仔：先等本帧界面处理完（天气/系统性能等常驻图标点击会直接展开对应页），
    /// 界面没有展开岛仔时才走通用点击展开，并进入页面管理中的第一个可用页面。
    fn touch_finish_open_tap(&mut self) {
        let time=std::mem::take(&mut self.touch_open_time_pending);
        let generic=std::mem::take(&mut self.touch_open_tap_pending);
        if self.open || (!time && !generic) {return;}
        if time {self.touch_open_time_here();} else {self.touch_open_here();}
        // 同一次点击若还捎带一个残留空白点击标记，不能让它当帧把刚展开的岛仔收回去。
        self.touch_tap=None;
        let _=crate::touch::take_blank_tap();
    }

    /// 上滑收回：沿用 Esc / 切走前台时的强制收起（`hover_lock`），光标离开岛体前不再自动展开；
    /// 清掉触摸停留期、常驻图标页的强制展开期限并跳过离开延迟，当帧就走原有 `morph(false)` 的收拢动画。
    fn touch_collapse_here(&mut self) {
        self.hover_lock=true;
        self.hover_open_area=None;
        self.touch_hold_until=0.0;
        self.touch_recent_until=0.0;
        self.forced_open_until=0.0;
        self.touch_reveal_until=0.0;
        self.leave_since=Some(self.t-LEAVE_DELAY-1.0);
        self.touch_hover_guard=true;
        self.touch_hover_out_since=None;
    }

    /// 点击岛仔显示区域展开、左右滑动切页、上滑收回；分别复用鼠标悬停展开、左右箭头翻页和原有的收起路径。
    fn touch_frame(&mut self,ctx:&egui::Context,env:&Env) {
        self.touch_tap=None;
        if self.touch_pending.is_empty() {return;}
        if env.screen_locked {
            self.touch_pending.clear();
            self.touch_open_tap_pending=false;
            self.touch_open_time_pending=false;
            return;
        }
        let gestures=std::mem::take(&mut self.touch_pending);
        self.touch_open_tap_pending=false;
        self.touch_open_time_pending=false;
        if env.fullscreen_hidden {
            // 全屏隐藏：点击岛仔原本显示区域可临时唤出并展开页面管理中的第一个页面。
            let mut reveal=false;
            for gesture in gestures {
                match gesture {
                    crate::touch::Gesture::Press(..) => {
                        self.touch_opened_here=false;
                    }
                    crate::touch::Gesture::Tap(x,y) => {
                        if self.touch_island_at(Pos2::new(x,y)) { reveal=true; }
                    }
                    crate::touch::Gesture::NativeTap => { reveal=true; }
                    _ => {}
                }
            }
            if reveal {
                self.touch_reveal_until=self.t+TOUCH_HOLD;
                self.touch_open_here();
                // 展开这一下不能因为同一次触摸的残留 Tap/空白点击标记而立刻收回。
                self.touch_tap=None;
                let _=crate::touch::take_blank_tap();
            }
            return;
        }
        let notice_guard=self.t<self.touch_notice_click_until;
        for gesture in gestures {
            match gesture {
                // 收起状态轻点岛仔显示区域：先标记待展开，等本帧界面处理常驻图标点击后再决定。
                // 轻点顶部时间区域：已开启时光岛时优先打开时光岛，否则仍打开页面管理中的第一个可用页面。
                // 展开状态轻点只记下位置，等这一帧算完命中区和通知区后再判断是不是点在空白处。
                crate::touch::Gesture::Tap(x,y) => {
                    let at=Pos2::new(x,y);
                    if self.open {
                        self.touch_tap=Some(at);
                        continue;
                    }
                    if !self.touch_island_at(at) || notice_guard {continue;}
                    if self.module_on(TIME_ISLAND_PAGE) && self.last_time_rect.contains(at) {
                        self.touch_open_time_pending=true;
                    } else {
                        self.touch_tap=Some(at);
                        self.touch_open_tap_pending=true;
                    }
                    continue;
                }
                crate::touch::Gesture::NativeTap => {
                    // 原生窗口子类已经在命中区内校验过轻点起点，不依赖 egui 触摸坐标。
                    // 提醒确认按钮刚点过时忽略紧随其后的原生轻点兜底，避免把同一次点击当成展开岛仔。
                    if !self.open && !notice_guard { self.touch_open_tap_pending=true; }
                    continue;
                }
                crate::touch::Gesture::Press(..) => {
                    // 仅记录新一次触摸开始；按下本身不展开，轻点抬起时才展开，避免按住不放误触。
                    self.touch_opened_here=false;
                    continue;
                }
                _ => {}
            }
            // 正在拖动岛上的控件（音量、进度条、时间轴、拖动位置）时不抢手势。
            if self.open && ctx.dragged_id().is_some() {continue;}
            match gesture {
                crate::touch::Gesture::Press(..)|crate::touch::Gesture::Tap(..)|crate::touch::Gesture::NativeTap => {}
                crate::touch::Gesture::Collapse => {
                    // 上滑只负责收回展开的岛仔；收起状态不再用任何滑动展开。
                    if self.open && !self.touch_opened_here { self.touch_collapse_here(); }
                }
                crate::touch::Gesture::NextPage|crate::touch::Gesture::PrevPage => {
                    // 编辑中不翻页，避免滑动手势打断正在输入的内容。
                    if !self.open || self.is_editing() || self.reveal<=0.9 {continue;}
                    self.wheel_delta=0.0;
                    self.navigate_page(matches!(gesture,crate::touch::Gesture::NextPage));
                }
            }
        }
    }
    pub(crate) fn window_layout(&self)->std::sync::MutexGuard<'_,crate::settings_window::State>{
        self.settings_window.lock().unwrap_or_else(|e|e.into_inner())
    }

    pub fn save_window_before_exit(&self){self.window_layout().close();}

    #[cfg(windows)]
    pub fn start_tray(&self,state:crate::tray::State)->Option<crate::tray::Tray>{
        let layout=self.settings_window.clone();
        let update=self.updates.exit_action();
        // 原生文件选择框会占用界面线程，托盘退出时直接保存最近一次观察到的布局。
        crate::tray::Tray::start_with_exit(state,move||{
            layout.lock().unwrap_or_else(|e|e.into_inner()).close();
            update.apply();
        })
    }

    pub fn active_mouse_passthrough_key(&self) -> Option<crate::model::MousePassthroughKey> {
        self.settings.mouse_passthrough_enabled.then_some(self.settings.mouse_passthrough_key)
    }

    #[cfg(all(windows,feature="sdk-js"))]
    pub fn open_plugin_trial(&mut self){
        self.settings_tab=crate::extras::SETTINGS_TAB_PLUGINS;
        self.open_settings();
    }
    #[cfg(all(windows,feature="sdk-js"))]
    pub fn take_plugin_trial_switch(&mut self)->bool{
        std::mem::take(&mut self.plugins.switch_trial)
    }
    pub fn open_settings(&mut self){
        #[cfg(feature="sdk-js")]
        if self.settings_tab != crate::extras::SETTINGS_TAB_PLUGIN_DETAIL { self.settings_plugin = None; }
        self.settings_open=true;
        self.settings_focus_requested=true;
    }
    pub fn open_settings_category(&mut self,category:usize){
        self.settings_category=category.min(3);
        self.health_time=false;
        if category==0 || category>=3 {self.settings_tab=if category==0{0}else{6};self.open_settings();return;}
        let page=if category==1{2}else{1};
        self.show_page(page);
        if self.settings.visible_pages[page] && (category==1 || category==2) {self.subpage=Some(page);}
    }
    pub fn page(&self) -> usize {
        self.page
    }
    pub fn is_plugin_status_page(&self) -> bool {
        self.page >= PAGE_NAMES.len()
    }
    /// 打开健康提醒设置里的「提醒时段」二级页（演示录制用）。
    pub fn show_health_time(&mut self) { self.health_time = true; }
    /// 切到饮水页的久坐屏，并假定已连续久坐 minutes 分钟（演示录制用）。
    pub fn show_sit_view(&mut self, minutes: f64) {
        self.show_page(WATER_PAGE);
        self.sit_mode = true;
        self.sit_start = self.t - minutes * 60.0;
    }

    // ---------- 功能模块：页面开关即模块开关，关闭后页面隐藏、后台同步和提醒一并停止 ----------

    /// 模块是否开启（与「页面管理」里的页面开关一致）。
    pub fn module_on(&self,page:usize)->bool {
        self.settings.visible_pages.get(page).copied().unwrap_or_else(||page-PAGE_NAMES.len()<self.status_page_count())
    }
    /// 收信线程是否应运行：邮箱模块开启且打开了「新邮件提醒」。
    pub fn mail_active(&self)->bool {self.module_on(MAIL_PAGE) && self.settings.mail_enabled}
    /// 剪贴板监听是否应运行：置物架模块开启且打开了「记录剪贴板」。
    pub fn clipboard_active(&self)->bool {self.module_on(SHELF_PAGE) && self.settings.clipboard_history}
    /// 额度查询是否应运行：AI 额度模块开启且打开了「开启 AI 额度」。
    pub fn quota_active(&self)->bool {self.module_on(QUOTA_PAGE) && self.quota.config.enabled}
    /// 旧版设置页里「新邮件提醒」「开启 AI 额度」与页面管理的模块开关是两层开关。
    /// 合并后只保留模块开关：旧的内部开关关着时，迁移为模块关闭，内部开关恢复为开。
    /// 只剩这一个页面、模块关不掉时保持原样，不改变已有行为。
    pub fn migrate_merged_switches(&mut self){
        let mut settings_changed=false;
        if !self.settings.mail_enabled {
            self.set_page_visible(MAIL_PAGE,false);
            if !self.settings.visible_pages[MAIL_PAGE] {self.settings.mail_enabled=true;settings_changed=true;}
        }
        if !self.quota.config.enabled {
            self.set_page_visible(QUOTA_PAGE,false);
            if !self.settings.visible_pages[QUOTA_PAGE] {self.quota.config.enabled=true;self.quota.config.save();settings_changed=true;}
        }
        if settings_changed {self.settings.save();}
    }

    pub(crate) fn set_page_visible(&mut self,page:usize,visible:bool) {
        if !visible && self.settings.visible_pages.iter().filter(|enabled|**enabled).count()==1
            && self.settings.visible_pages[page] { return; }
        self.settings.visible_pages[page]=visible;
        if visible {self.settings.hidden_settings_pages[page]=false;}
        #[cfg(feature="sdk-js")]
        if !visible {
            let owner=match page {
                TODO_PAGE=>Some("tasks"),
                CALENDAR_PAGE=>Some("calendar"),
                QUOTA_PAGE=>Some("quota"),
                _=>None
            };
            if let Some(owner)=owner {
                self.plugins.pause_owner(owner);
                self.sync_status_pages();
            }
        }
        if page==SHELF_PAGE {self.clipboard.set_enabled(self.clipboard_active());}
        if !visible {
            match page {
                FOCUS_PAGE=>{
                    self.pomo.running=false;
                    self.pomo.completion_pending=false;
                },
                MAIL_PAGE=>self.close_mail_module(),
                CALENDAR_PAGE=>{
                    self.calendar.view.loading=false;
                    for feed in &mut self.calendar.feeds {feed.month.loading=false;}
                    self.calendar.testing=false;
                    self.calendar.test_password.clear();
                    self.calendar.form.dismiss_add_dialog();
                    self.pending.retain(|cmd|!matches!(cmd,Cmd::CalendarTest(..)|Cmd::CalendarSync|Cmd::CalendarMonth(_)|Cmd::CalendarForget|Cmd::CalendarImport));
                }
                TODO_PAGE=>{
                    self.close_task_calendar_form();
                    self.pending.retain(|cmd| !matches!(cmd, Cmd::TaskCalendarTest(..) | Cmd::TaskCalendarSync));
                }
                BLUETOOTH_PAGE=>{
                    self.wireless_focus=None;
                    self.wireless_offset=0;
                }
                _=>{}
            }
            self.clear_module_reminders(page);
        }
        if !self.module_on(self.page) {
            let first = self.navigation_pages().next();
            if let Some(first) = first { self.go(first, 1.0); }
        }
    }

    pub(crate) fn set_page_settings_hidden(&mut self,page:usize,hidden:bool) {
        if hidden && self.module_on(page) {self.set_page_visible(page,false);}
        self.settings.hidden_settings_pages[page]=hidden && !self.module_on(page);
    }

    fn status_page_count(&self) -> usize {
        #[cfg(feature="sdk-js")]
        { self.status_pages.len() }
        #[cfg(not(feature="sdk-js"))]
        { 0 }
    }

    fn navigation_pages(&self) -> impl Iterator<Item=usize> + '_ {
        #[cfg(feature="sdk-js")]
        let status_pages = self.status_pages.as_slice();
        #[cfg(not(feature="sdk-js"))]
        let status_pages = &[];
        Self::visible_navigation_pages(&self.settings, status_pages)
    }

    fn visible_navigation_pages<'a>(
        settings: &'a model::Settings,
        status_pages: &'a [(String, String)],
    ) -> impl Iterator<Item=usize> + 'a {
        use model::OrderedPage;
        model::ordered_pages(&settings.page_order, &settings.plugin_page_order, status_pages.iter().map(|(id, _)| id.as_str()))
            .filter_map(move |page| match page {
                OrderedPage::Builtin(page) => (settings.visible_pages[page] && !settings.merged_into_office(page)).then_some(page),
                OrderedPage::Plugin(id) => status_pages.iter().position(|(source, _)| source == id)
                    .map(|index| PAGE_NAMES.len() + index),
            })
    }

    pub(crate) fn navigation_page_name(&self, page: usize) -> &str {
        let names = if crate::locale::is_english() { &PAGE_NAMES_ENGLISH } else { &PAGE_NAMES };
        if let Some(name)=names.get(page) {return name;}
        #[cfg(feature="sdk-js")]
        if let Some((_,name))=self.status_pages.get(page-PAGE_NAMES.len()) {return name;}
        crate::tr!("页面管理", "Pages")
    }

    fn page_settings_tab(&self, page: usize) -> usize {
        PAGE_SETTINGS_TABS.get(page).copied().unwrap_or(crate::extras::SETTINGS_TAB_PAGES)
    }

    pub(crate) fn open_page_settings(&mut self, page: usize) {
        #[cfg(feature="sdk-js")]
        if let Some(id) = page.checked_sub(PAGE_NAMES.len())
            .and_then(|index| self.status_pages.get(index)).map(|(id, _)| id.clone())
        {
            self.open_plugin_settings(&id);
            return;
        }
        self.settings_tab = self.page_settings_tab(page);
        self.open_settings();
        if page==OFFICE_PAGE {self.focus_office_settings();}
    }

    #[cfg(feature="sdk-js")]
    pub(crate) fn open_plugin_settings(&mut self, id: &str) {
        if self.plugins.standalone_settings_pages().any(|(plugin, _)| plugin == id) {
            self.settings_plugin = Some(id.to_owned());
            self.settings_tab = crate::extras::SETTINGS_TAB_PLUGIN_DETAIL;
        } else {
            self.settings_plugin = None;
            self.settings_tab = self.plugins.settings_destination(id)
                .unwrap_or(crate::extras::SETTINGS_TAB_PLUGINS);
        }
        self.open_settings();
    }

    #[cfg(feature="sdk-js")]
    fn sync_status_pages(&mut self) {
        if self.status_pages.iter().map(|(id,name)|(id.as_str(),name.as_str())).eq(self.plugins.status_pages()) {
            return;
        }
        let pages:Vec<_>=self.plugins.status_pages().map(|(id,name)|(id.to_owned(),name.to_owned())).collect();
        // 数字页码只用于绘制和翻页，安装或停用其他插件时按 ID 找回原来的页面。
        let remap=|page:usize| {
            if page<PAGE_NAMES.len() {return Some(page);}
            let (id,_)=self.status_pages.get(page-PAGE_NAMES.len())?;
            pages.iter().position(|(other,_)|other==id).map(|index|PAGE_NAMES.len()+index)
        };
        let current=remap(self.page);
        let previous=remap(self.page_from);
        self.drag_saved=self.drag_saved.and_then(remap);
        // 插件列表变化时，用原插件 ID 找回临时查看前的页码。
        let saved=self.pinned_return_page.map(remap);
        self.status_pages=pages;
        self.hover_page_rects.clear();
        self.hover_navigation.reset();
        self.pinned_return_page=saved.map(|page|page.filter(|&page|self.module_on(page))
            .unwrap_or_else(||self.navigation_pages().next().unwrap_or(MUSIC_PAGE)));
        if let Some(page)=current {
            self.page=page;
            self.page_from=previous.unwrap_or(page);
        } else {
            let fallback=self.pinned_return_page.take()
                .unwrap_or_else(||self.navigation_pages().next().unwrap_or(MUSIC_PAGE));
            self.plugins.clear_pinned_entry();
            self.page=fallback;
            self.page_from=self.page;
            self.page_t0=self.t-PAGE_TURN_DURATION as f64;
            self.subpage=None;
            self.cancel_edit();
        }
        self.dots_target();
    }

    #[cfg(feature="sdk-js")]
    pub(crate) fn show_status_page(&mut self, id: &str) {
        if self.plugins.is_pinned_component(id) {
            self.open_plugin_settings(id);
            return;
        }
        self.sync_status_pages();
        if let Some(index)=self.status_pages.iter().position(|(source,_)|source==id) {
            self.settings_open=false;
            self.show_page(PAGE_NAMES.len()+index);
        }
    }

    #[cfg(feature="sdk-js")]
    pub(crate) fn click_pinned(&mut self, ctx: &egui::Context, id: &str, primary: crate::sdk_spike::local::PinnedPrimary) {
        use crate::sdk_spike::local::{PinnedActionResult, PinnedPrimary};
        if self.plugins.is_pinned_component(id) {
            self.open_plugin_settings(id);
            return;
        }
        self.sync_status_pages();
        let Some(index)=self.status_pages.iter().position(|(source,_)|source==id) else {return;};
        let page=PAGE_NAMES.len()+index;
        match primary {
            PinnedPrimary::Page => { self.show_page(page); return; }
            PinnedPrimary::View { view, item } => {
                if !self.plugins.open_pinned_entry(id, &view, item.as_deref()) {return;}
            }
            PinnedPrimary::Action { action, label } => {
                let feedback=match self.plugins.submit_pinned_action(ctx,id,&action,&label) {
                    PinnedActionResult::Copied => Some(crate::tr!("已复制", "Copied")),
                    PinnedActionResult::Opened => Some(crate::tr!("已打开链接", "Link opened")),
                    PinnedActionResult::Queued => Some(crate::tr!("执行中…", "Running…")),
                    PinnedActionResult::Unavailable => Some(crate::tr!("此操作暂不可用", "Action unavailable")),
                    PinnedActionResult::NeedsPage => None,
                };
                if let Some(message)=feedback {
                    self.say(message);
                    self.toast_below=true;
                    return;
                }
            }
        }
        self.pinned_return_page.get_or_insert(self.page);
        // 快捷动作刚创建的确认框由目标页接手，切入时应保留。
        self.turn_to_page(page,1.0);
        self.hover_lock=false;
        self.forced_open_until=0.0;
        self.expand_page();
    }

    #[cfg(feature="sdk-js")]
    pub(crate) fn pinned_has_hover_page(&self, id:&str) -> bool {
        !self.plugins.is_pinned_component(id) && self.status_pages.iter().any(|(source,_)|source==id)
    }

    pub(crate) fn register_resident_hover_page(&mut self,c:&Card,rect:Rect,target:HoverTarget) {
        if self.settings.hover_switch_pages && !self.open && c.live && rect.is_positive() {
            self.hover_page_rects.push((self.dock(),false,rect,target));
        }
    }

    /// 只执行页面导航，不调用常驻位的点击动作（复制、链接、插件动作等）。
    fn hover_to_page(&mut self, target:HoverTarget, was_open:bool) -> bool {
        let page=match target {
            HoverTarget::Page(page) => page,
            HoverTarget::Quota(id) => {
                if !self.module_on(QUOTA_PAGE) || !self.quota.config.accounts.iter().any(|a|a.id==id && a.enabled) {return false;}
                self.quota.hover_account=Some(id);
                QUOTA_PAGE
            },
            HoverTarget::Wireless(id) => {
                if !self.module_on(BLUETOOTH_PAGE) || !self.wireless_devices.iter().any(|device|device.id==id) {return false;}
                self.wireless_focus=Some(id);
                BLUETOOTH_PAGE
            },
            #[cfg(feature="sdk-js")]
            HoverTarget::Plugin(id) => {
                if self.plugins.is_pinned_component(&id) {return false;}
                let Some(index)=self.status_pages.iter().position(|(source,_)|source==&id) else {return false;};
                PAGE_NAMES.len()+index
            },
        };
        if !self.module_on(page) {return false;}
        let page=self.office_route(page);
        self.go(page, if page>=self.page {1.0}else{-1.0});
        if !was_open {
            // 收起时旧页面没有可见内容，不必把旧页淡出到新展开的面板上。
            self.page_from=self.page;
            self.page_t0=self.t-PAGE_TURN_DURATION as f64;
            if page==PERFORMANCE_PAGE {self.performance.view=None;}
        }
        true
    }

    fn navigate_page(&mut self,next:bool) {
        let pages:Vec<_>=self.navigation_pages().collect();
        let Some(position)=pages.iter().position(|&page|page==self.page) else {
            // 当前页已并入工作台、不在页码里时，翻页回到工作台。
            if self.settings.merged_into_office(self.page) {self.go(OFFICE_PAGE,if next {1.0}else{-1.0});}
            return;
        };
        let offset=if next {1} else {pages.len()-1};
        self.go(pages[(position+offset)%pages.len()],if next {1.0}else{-1.0});
    }

    /// OLED 像素偏移只在收起动画完成、没有鼠标交互、不在编辑时移动；
    /// 展开、点击、拖拽时保持当前位置，避免面板内容和位移一起跳。
    pub fn oled_shift_idle(&self,ctx:&egui::Context) -> bool {
        crate::oled_shift::should_move(self.open, self.position_drag.is_some() || self.drag_glide.is_some(), self.is_editing())
            && self.hover_since.is_none() && !self.drag_hot
            && self.w.settled(self.panel_width()) && self.h.settled(self.expanded_height())
            && self.drag_lift.settled(1.0) && self.drag_stretch.settled(1.0)
            && ctx.input(|i|!i.pointer.any_down() && !i.pointer.any_pressed() && i.raw.hovered_files.is_empty())
    }

    /// 慢帧日志用：当前页与展开状态。
    pub fn debug_state(&self) -> (usize, bool) {
        (self.page, self.open)
    }

    pub fn is_editing(&self) -> bool {
        #[cfg(feature="sdk-js")]
        if self.plugin_form_focused { return true; }
        self.office.typing || self.adding || self.editing.is_some() || self.task_dialog.is_some() || self.calendar.draft.is_some() || self.settings_editing
    }

    pub fn foreground_changed(&mut self,ctx:&egui::Context) {
        if ctx.viewport(|viewport|viewport.ime_owns_keys) {return;}
        self.hover_lock=!self.hold_open;
        // 切到别的程序时触摸的停留期也一并作废，和鼠标切走前台就收起一致。
        self.touch_hold_until=0.0;
        if self.adding && self.buf.trim().is_empty(){self.cancel_edit();}
        if self.office.typing && self.office.query.trim().is_empty() {self.office_stop_typing();}
    }

    /// 带过渡地切到某页。`dir` > 0 表示内容从右侧进入。
    pub(crate) fn go(&mut self, page: usize, dir: f32) {
        if !self.module_on(page) { return; }
        #[cfg(feature="sdk-js")]
        if self.pinned_return_page.take().is_some() {self.plugins.clear_pinned_entry();}
        if page == self.page {return;}
        #[cfg(feature="sdk-js")]
        self.plugins.clear_island_prompts();
        self.turn_to_page(page,dir);
    }

    fn turn_to_page(&mut self, page: usize, dir: f32) {
        if page == self.page {return;}
        if self.drag_departing {
            self.drag_departing=false;
            self.drag_saved=None;
        }
        self.music_volume_open=false;
        self.subpage=None;
        let elapsed = self.page_e();
        let outgoing = self.page_outgoing_opacity(elapsed);
        let returning = outgoing > 0.5 && page == self.page_from;
        let next_offset = if returning { self.page_from_offset } else { dir * PAGE_SLIDE };
        // 连续切页时保留较亮的一页淡出。若切回它，让它从原位置接回正文。
        if outgoing > 0.5 && !returning {
            self.page_from_opacity = outgoing;
            self.page_from_title_opacity = self.page_outgoing_title_opacity(elapsed);
        } else {
            self.page_from_offset = self.page_slide_offset(elapsed);
            self.page_from_opacity = 1.0 - outgoing;
            self.page_from_title_opacity = Self::page_header_alpha(elapsed);
            self.page_from = self.page;
        }
        self.page = page;
        if page==TIME_ISLAND_PAGE {self.time_island=Default::default();}
        if page==MAIL_PAGE {self.mail.manage.unread_only=true;}
        if page==CALENDAR_PAGE {self.request_calendar_month(false);}
        self.page_to_offset = next_offset;
        self.page_t0 = self.t;
        self.dots_target();
        self.cancel_edit();
    }

    fn page_e(&self) -> f32 {
        (self.t - self.page_t0) as f32
    }

    fn page_slide_offset(&self, elapsed: f32) -> f32 {
        self.page_to_offset * (1.0 - smoothstep(0.0, PAGE_TURN_DURATION, elapsed))
    }

    fn page_outgoing_opacity(&self, elapsed: f32) -> f32 {
        if self.page_from == self.page || !self.module_on(self.page_from) { return 0.0; }
        self.page_from_opacity * (1.0 - smoothstep(0.0, 0.20, elapsed))
    }

    fn page_outgoing_title_opacity(&self, elapsed: f32) -> f32 {
        self.page_from_title_opacity * (1.0 - smoothstep(0.0, 0.10, elapsed))
    }

    fn page_header_alpha(elapsed: f32) -> f32 {
        smoothstep(0.10, 0.23, elapsed)
    }

    fn dots_target(&mut self) {
        for (i, d) in self.dots.iter_mut().enumerate() {
            d.target = if i == self.page { 16.0 } else { 4.0 };
        }
    }

    pub(crate) fn cancel_edit(&mut self) {
        #[cfg(feature="sdk-js")]
        {self.plugin_form_focused=false;}
        self.settings_editing=false;
        self.adding = false;
        self.editing = None;
        self.task_dialog=None;
        self.calendar.draft=None;
        self.buf.clear();
        self.todo_input_focused=false;
        self.office_stop_typing();
    }

    /// 外壳据此调整音乐采样频率：看着音乐页时最快，收起显示歌词次之，其余只需跟上歌名和播放状态。
    pub fn media_poll_interval(&self)->std::time::Duration {
        if self.open && self.page==MUSIC_PAGE {crate::smtc::POLL_FAST}
        else if self.island_lyrics_active() && !self.open {crate::smtc::POLL_LYRICS}
        else {crate::smtc::POLL_BACKGROUND}
    }

    fn island_lyrics_active(&self)->bool {
        if self.side() {return false;}
        // 任务栏空位放不下最窄的歌词条时显示常驻内容。
        if self.lyric_base_width()<LYRIC_BAR_MIN {return false;}
        self.settings.island_lyrics && self.settings.visible_pages[0] && self.media.is_music() && self.media.playing
            && !self.browser_minimal_active && !self.hotkey_minimal && !self.follow.minimal()
    }
    pub(crate) fn compact_notices(&self)->bool {
        // 任务栏里没有放小图标的余地，提示统一在任务栏上方弹出。
        if self.taskbar_lane.is_some() {return false;}
        #[cfg(windows)]
        if self.notice.as_ref().is_some_and(|a| matches!(a.source, crate::extras::AlertSource::Plugin { .. })) {
            return false;
        }
        self.island_lyrics_active()&&!self.open&&!self.notice.as_ref().is_some_and(|a|a.meeting.is_some()||self.settings.notification_preview&&matches!(a.source,crate::extras::AlertSource::External(_)))
    }

    /// 换句、分段和展开高亮共用时间调整；正数延后，负数提前。
    pub(crate) fn lyric_position(&self)->f32 {(self.media.position-self.settings.lyric_delay_ms as f64/1000.0)as f32}

    /// 当前歌曲没有进度采样且备用读取不可用时，岛上显示歌名。
    pub(crate) fn music_lyrics_limited(&self)->bool {
        #[cfg(windows)] {self.media.sampled_at.is_none() && crate::smtc::music_compat::lyrics_limited(&self.media.source)}
        #[cfg(not(windows))] {false}
    }

    pub(crate) fn island_lyric(&self) -> Option<(usize,&str)> {
        if !self.island_lyrics_active() || self.music_lyrics_limited(){return None;}
        if !lyric_key_matches(&self.ly.key,&self.media) {return None;}
        let lyrics=self.ly.lyrics.as_ref().filter(|lyrics|lyrics.synced)?;
        let index=lyrics.index_at(self.lyric_position())?;
        let text=lyrics.lines.get(index)?.text.trim();
        (!text.is_empty()).then_some((index,text))
    }

    fn update_island_lyric_layout(&mut self,ctx:&egui::Context) {
        #[cfg(feature="sdk-js")]
        self.island_lyric_style_map.clear();
        if !self.island_lyrics_active(){self.island_lyric_layout=None;return;}
        let current=self.island_lyric();
        let limited=self.music_lyrics_limited();
        let lyrics=self.ly.lyrics.as_ref().filter(|lyrics|!limited && lyric_key_matches(&self.ly.key,&self.media)
            && lyrics.synced && lyrics.lines.iter().any(|line|!line.text.trim().is_empty()));
        let title=lyrics.is_none();
        let wrap=self.lyric_base_width()-80.0-self.music_bar_spacing().1;
        let text=if let Some((_,line))=current {line}
            else if let Some(lyrics)=lyrics {
                if lyrics.index_at(self.lyric_position()).is_none() {crate::tr!("前奏", "Intro")}
                else {crate::tr!("间奏", "Interlude")}
            } else {self.media.title.trim()};
        let ink=if current.is_some()||title{theme::WHITE}else{theme::GRAY};
        let layout=|text:String| {
            // 维语等从右往左的歌词：先按阅读顺序分行再逐行转换，否则折行后第一行会是句子的结尾（#200）。
            let font=theme::font(11.0,W::Semibold);
            let text=crate::rtl_text::display_wrapped(&text,wrap,|s|ctx.fonts(|fonts|fonts.layout_no_wrap(s.to_owned(),font.clone(),ink).size().x)).into_owned();
            let mut job=egui::text::LayoutJob::simple(text,font,ink,wrap);
            job.halign=egui::Align::Center;
            job.wrap.break_anywhere=true;
            if title {job.wrap.max_rows=1;}
            ctx.fonts(|fonts|fonts.layout_job(job))
        };
        #[cfg(feature="sdk-js")]
        if let Some((index,_))=current.filter(|_|text.len()<=crate::lyrics_style::STYLED_TEXT_LIMIT && self.settings.island_lyric_style && self.plugins.lyrics_surface(true).is_some()) {
            let font=theme::font(11.0,W::Semibold);
            let max=wrap;
            let (mut job,mut map)=crate::lyrics_style::job(text,font.clone(),ink,max,|s|
                ctx.fonts(|fonts|fonts.layout_no_wrap(s.to_owned(),font.clone(),ink).size().x));
            job.halign=egui::Align::Center;
            job.wrap.break_anywhere=true;
            let mut galley=ctx.fonts(|fonts|fonts.layout_job(job));
            if galley.rows.len()>1 {
                let lyrics=self.ly.lyrics.as_ref().unwrap();
                let line=&lyrics.lines[index];
                let end=lyrics.line_end(index,self.media.duration as f32);
                let progress=if end>line.t {((self.lyric_position()-line.t)/(end-line.t)).clamp(0.0,1.0)}else{0.0};
                let total=galley.rows.iter().map(|row|row.glyphs.len()).sum::<usize>();
                let mut count=0;
                let row=galley.rows.iter().find(|row|{count+=row.glyphs.len();progress*(total as f32)<count as f32}).unwrap_or(galley.rows.last().unwrap());
                let mut single=egui::text::LayoutJob::default();
                single.halign=egui::Align::Center;
                let format=egui::TextFormat::simple(font,ink);
                let mut new_map=Vec::new();
                for glyph in &row.glyphs {
                    if let Some(&source)=map.get(glyph.section_index as usize) {
                        single.append(glyph.chr.encode_utf8(&mut [0;4]),0.0,format.clone());
                        new_map.push(source);
                    }
                }
                map=new_map;
                galley=ctx.fonts(|fonts|fonts.layout_job(single));
            }
            self.island_lyric_style_map=map;
            self.island_lyric_layout=Some(galley);
            return;
        }
        let mut galley=layout(text.to_owned());
        if let Some((index,_))=current.filter(|_|galley.rows.len()>1) {
            let lyrics=self.ly.lyrics.as_ref().unwrap();
            let start=lyrics.lines[index].t;
            let end=lyrics.lines.iter().skip(index+1).find(|line|line.t>start).map_or(self.media.duration as f32,|line|line.t);
            let progress=if end>start {((self.lyric_position()-start)/(end-start)).clamp(0.0,1.0)}else{0.0};
            // 按当前句的时间范围与各段字数切换，暂停和跳转直接跟随播放位置。
            let total:usize=galley.rows.iter().map(|row|row.glyphs.len()).sum();
            let mut count=0;
            let page=galley.rows.iter().position(|row|{count+=row.glyphs.len();progress*(total as f32)<count as f32}).unwrap_or(galley.rows.len()-1);
            let segment=galley.rows[page].glyphs.iter().map(|glyph|glyph.chr).collect::<String>();
            galley=layout(segment.trim().to_owned());
        }
        self.island_lyric_layout=Some(galley);
    }

    pub(crate) fn effective_minimal(&self)->bool {
        // 落进任务栏后不遮挡内容，不需要收成细条。
        self.follow.minimal() || self.taskbar_lane.is_none() && (self.settings.minimal || self.browser_minimal_active || self.hotkey_minimal)
    }

    pub fn follows_cursor(&self)->bool {self.settings.display_id==crate::follow_display::FOLLOW_CURSOR}

    /// 岛体当前所在屏幕的 ID：跟随鼠标时是换屏后的屏幕，否则是设置里选的屏幕。
    /// 外壳先定位窗口再推进跟随状态，刚启动还没有岛体所在的屏幕时先按光标所在的屏幕放。
    pub fn island_display_id(&self)->&str {
        if self.follows_cursor() {self.follow.active().or(self.cursor_display.as_deref()).unwrap_or("")} else {&self.settings.display_id}
    }

    fn set_island_display(&mut self,id:String) {
        if self.follows_cursor() {self.follow.set_active(id);} else {self.settings.display_id=id;}
    }

    /// 外壳每帧告知光标所在的屏幕。
    pub fn set_cursor_display(&mut self,id:Option<String>) {self.cursor_display=id;}

    /// 跟随鼠标：岛体空闲时按光标所在的屏幕换屏。返回下一次需要检查的等待时间。
    /// `was_hidden` 是上一帧岛体是否被全屏程序隐藏。
    fn tick_follow(&mut self,env:&Env,was_hidden:bool)->Option<f64> {
        if !self.follows_cursor() {
            // 记住岛体现在所在的屏幕，切到跟随鼠标时从这里出发，不先跳回主屏。
            let here=crate::display_layout::selected(&self.displays,&self.settings.display_id).map(|d|d.id.as_str());
            if self.follow.active()!=here || self.follow.minimal() || self.follow.growing(env.t) {
                let here=here.map(str::to_owned);
                self.follow=Default::default();
                if let Some(id)=here {self.follow.set_active(id);}
            }
            return None;
        }
        // 在别的屏幕点一下就会让全屏程序失去前台，外壳同一帧便恢复显示原屏。
        // 上一帧还隐藏着也按隐藏处理，岛体直接去新屏，不在原屏露一下再走。
        let hidden=(env.fullscreen_hidden||was_hidden) && !env.screen_locked;
        let can_leave=!self.open && !self.hold_open && self.notice.is_none() && self.position_drag.is_none()
            && !self.drag_hot && !self.is_editing() && !env.screen_locked;
        let (bw,bh)=self.base_size();
        // 接近细线就开始淡出，不等弹簧完全停稳。
        let shrunk=(self.w.pos-bw).abs()<8.0 && (self.h.pos-bh).abs()<2.0;
        self.follow.step(self.cursor_display.as_deref(),env.t,can_leave,shrunk,hidden)
    }

    /// 收起时的弹簧：换屏后弹回原大小时，胶囊回弹更明显，刘海贴着屏幕边缘收敛得更稳。
    fn close_tune(&self)->(f32,f32) {
        if !self.follow.growing(self.t) {return CLOSE;}
        if self.pill() {ARRIVE_PILL} else {ARRIVE_NOTCH}
    }
    pub(crate) fn pet_enabled(&self)->bool {self.settings.pet && !self.effective_minimal() && !self.side()}
    pub(crate) fn pet_space(&self)->f32 {if self.pet_enabled(){44.0}else{0.0}}
    fn lyric_focus_space(&self)->f32 {if self.pomo.running{crate::focus_bar::LYRIC_WIDTH+10.0}else{0.0}}
    // 分别计算歌词条增加的宽度和悬停按钮在条内占用的宽度，避免压住长歌词。
    fn music_bar_spacing(&self)->(f32,f32) {
        #[cfg(feature="sdk-js")]
        if let Some((_,cfg))=self.plugins.active_music_bar() {
            use crate::music_bar::{ControlsVisibility::Hover,QuickControls};
            let inset=match (cfg.controls,cfg.visibility) {
                (QuickControls::PrevNext,Hover)=>cfg.controls_width()+6.0,
                (QuickControls::PrevPlayNext,Hover)=>cfg.controls_width()-cfg.spectrum_width(),
                _=>0.0,
            };
            return (cfg.extra_bar_width(),inset);
        }
        (0.0,0.0)
    }
    fn lyric_extra_width(&self)->f32 {(if self.pet_enabled(){48.0}else{0.0})+self.music_bar_spacing().0+self.lyric_focus_space()}
    /// 封面、歌词和声波占的宽度。任务栏空位不够时跟着收窄，长句按播放进度分段显示。
    fn lyric_base_width(&self)->f32 {
        self.taskbar_lane.map_or(LYRIC_BAR_W,|lane|(lane.width-self.unread_stack_len(true)-self.lyric_extra_width()).min(LYRIC_BAR_W))
    }
    fn lyric_bar_width(&self)->f32 {self.lyric_base_width()+self.lyric_extra_width()}
    fn notice_size(&self,a:&Alert)->(f32,f32) {
        if matches!(a.source, crate::extras::AlertSource::MailCode(..)) { return (270.0,60.0); }
        let (width,height)=if a.meeting.is_some(){(360.0,136.0)}else if a.source==crate::extras::AlertSource::Internal && a.title=="蓝牙设备"{(HUD_W,48.0)}else if a.is_hud(){(HUD_W,38.0)}else{(334.0,44.0)};
        (width,height)
    }
    pub fn set_pet(&mut self,enabled:bool) {
        self.settings.pet=enabled;if enabled {self.settings.minimal=false;}self.settings.save();
    }
    pub fn set_minimal(&mut self,enabled:bool) {
        self.settings.minimal=enabled;if enabled {self.settings.pet=false;}self.settings.save();
    }
    pub(crate) fn notification_bell(&self)->Option<f64>{
        let mail=self.mail.bell_at.filter(|at|self.module_on(MAIL_PAGE)&&self.t<at+6.0);
        if self.t<self.notification_bell_until {
            Some(mail.map_or(self.notification_bell_at,|at|self.notification_bell_at.max(at)))
        }else{mail}
    }
    fn base_size(&self) -> (f32, f32) {
        if !self.compact_notices()&&!self.open {
            if let Some(a)=&self.notice {let (width,height)=self.notice_size(a);return (width+self.pet_space(),height);}
        }
        if self.side() {
            // 左右停靠：竖向胶囊（通知仍是贴边滑出的横向卡片，见上）。
            return self.side_base_size(self.effective_minimal()&&(self.notification_bell().is_none()||self.follow.minimal()));
        }
        if self.island_lyrics_active() {
            (self.lyric_bar_width(),BAR_H)
        } else if self.effective_minimal()&&(self.notification_bell().is_none()||self.follow.minimal()) {
            (BAR_W_MIN, BAR_H_MIN)
        } else {
            (self.resident.target.width.min(self.resident_limit()), BAR_H)
        }
    }

    /// 常驻区比展开面板还宽时（比如开了综合监测），展开、收起途中岛宽会先窄于常驻内容。
    /// 这时常驻内容跟着岛宽一起等比收拢，而不是被岛的边缘直接切掉。
    fn resident_squeeze(&self)->f32 {
        if self.side()||self.island_lyrics_active()||self.notice.is_some() {return 1.0;}
        let content=self.resident.target.width.min(self.resident_limit());
        (self.w.pos/content.max(1.0)).clamp(0.5,1.0)
    }

    fn resident_fit(&self) -> f32 {
        #[cfg(feature = "sdk-js")]
        if !self.pinned_displays.is_empty() && self.resident.target.width<=self.resident_limit() { return 1.0; }
        if self.island_lyrics_active() { return 1.0; }
        (self.resident_limit() / self.resident.target.width).min(1.0) * self.resident_squeeze()
    }

    /// 按目标尺寸适配工作区，避免展开动画每帧换倍率、重建字形图集。
    pub fn island_scale_on(&self,display:&crate::display_layout::Display,zoom:f32)->f32 {
        let work=display.work;
        let width=(work.right-work.left) as f32;
        let height=(work.bottom-work.top) as f32;
        if width<=0.0 || height<=0.0 {return self.settings.island_scale();}
        let dpi=display.scale(zoom);
        let mut scale=self.settings.island_scale().min(width/(2.0*crate::display_layout::ISLAND_HALF_EXTENT*dpi));
        // 胶囊连同悬停时的微胀都留在任务栏里。
        if let Some(slot)=self.taskbar_slot {scale=scale.min(slot.height() as f32/((BAR_H*SWELL.1+4.0)*dpi));}
        if self.open {
            let margin=if self.side() {2.0*(FLARE+4.0)} else {PILL_GAP+2.0};
            scale=scale.min(height/((self.h.target+margin)*dpi));
            // 工作台比其他页面宽，屏幕放不下时整体缩小。
            if self.panel_width()>PW {scale=scale.min(width/((self.panel_width()+2.0*FLARE)*dpi));}
        }
        scale.max(0.5)
    }

    /// 岛体按胶囊绘制。任务栏里没有可贴的边，始终用胶囊。
    pub fn pill(&self)->bool {self.taskbar_lane.is_some() || self.settings.island_shape==model::IslandShape::Pill}

    pub fn set_taskbar_slot(&mut self,slot:Option<crate::taskbar_lane::Slot>) {self.taskbar_slot=slot;}

    pub fn set_taskbar_drop(&mut self,slot:Option<crate::taskbar_lane::Slot>) {self.taskbar_drop=slot;}

    pub fn taskbar_slot(&self)->Option<crate::taskbar_lane::Slot> {self.taskbar_slot}

    /// 按本帧的像素比换算任务栏空位。
    pub fn update_taskbar_lane(&mut self,screen:Option<crate::display_layout::Bounds>,ppp:f32) {
        let lane=self.taskbar_slot.zip(screen).and_then(|(slot,screen)|crate::taskbar_lane::Lane::new(&slot,screen,ppp));
        if lane.is_some()!=self.taskbar_lane.is_some() {self.taskbar_lift.snap(if self.taskbar_raised() {1.0}else{0.0});}
        self.taskbar_lane=lane;
    }

    /// 任务栏模式的画布中线（物理像素）和画布高度（逻辑点）。
    pub fn taskbar_placement(&self)->Option<(i32,f32)> {self.taskbar_lane.map(|lane|(lane.center,self.canvas_height()))}

    /// 横向停靠时的画布高度。任务栏模式下面板在任务栏上方，画布还要包含任务栏。
    pub fn canvas_height(&self)->f32 {
        let office=if self.office_on() {self.settings.office_size.height()+PAGE_SHORTCUT_ROW_H+PILL_GAP+24.0} else {0.0};
        WIN_H.max(office)+self.taskbar_lane.map_or(0.0,|lane|lane.height+PILL_GAP)
    }

    /// 横向停靠时画布的基础宽度。工作台更宽，两侧还要放得下未读胶囊和阴影。
    pub fn canvas_width(&self)->f32 {
        if !self.office_on() {return WIN_W;}
        let width=self.settings.office_size.width();
        // 岛体靠近屏幕边时，宽面板要往里挪，画布得留出这段距离。
        let inward=if self.taskbar_lane.is_some() || self.placement_offset()!=0.0 {width/2.0+FLARE-crate::display_layout::ISLAND_HALF_EXTENT} else {0.0};
        width+2.0*(inward+UNREAD_GAP+UNREAD_W+12.0)
    }

    /// 当前岛体需要的整块画布。
    pub fn canvas(&self,width:f32)->crate::display_layout::Canvas {
        use crate::side_dock::{SIDE_H,SIDE_HALF_EXTENT,SIDE_W};
        let side=if self.office_on() {
            let size=self.settings.office_size;
            // 岛体靠近屏幕上下边时，高面板要往里挪，画布上下得留出这段距离。
            let half=(size.height()+PAGE_SHORTCUT_ROW_H)/2.0+FLARE+4.0;
            (SIDE_W.max(size.width()+81.0),SIDE_H.max(2.0*(2.0*half-SIDE_HALF_EXTENT)+8.0))
        } else {(SIDE_W,SIDE_H)};
        crate::display_layout::Canvas {width:width.max(WIN_W),height:self.canvas_height(),side,half_extent:self.strip_half_extent()}
    }

    /// 收起的长条决定岛体能挪多远。工作台展开时自己收回屏幕内，不影响平时的位置。
    pub(crate) fn strip_half_extent(&self)->f32 {
        let width=if self.strip_width>WIN_W {(self.strip_width/64.0).ceil()*64.0} else {WIN_W};
        crate::display_layout::horizontal_half_extent(width.min(self.horizontal_width.max(WIN_W)))
    }

    /// 展开面板的宽度。
    pub(crate) fn panel_width(&self)->f32 {
        #[cfg(windows)]
        if self.plugin_notice_detail_open() {return PW;}
        if self.page==OFFICE_PAGE {self.settings.office_size.width()} else {PW}
    }

    /// 编辑表单在工作台里的位置。其他页面照旧占满整块面板。
    fn form_shift(&self)->Vec2 {
        if self.page!=OFFICE_PAGE {return Vec2::ZERO;}
        Vec2::new((self.page_width.pos-PW)/2.0,(self.settings.office_size.height()-self.form_height())/2.0+4.0)
    }

    pub(crate) fn form_height(&self)->f32 {if self.calendar.draft.is_some() {CALENDAR_H}else{PH}}

    /// 页面按自己的宽度排版，岛体变宽变窄时停在原位，由岛体边缘露出或盖住。
    fn page_shift(&self,page:usize)->f32 {
        let width=if page==OFFICE_PAGE {self.settings.office_size.width()} else {PW};
        (self.page_width.pos-width)*match self.dock() {model::Dock::Left=>0.0,model::Dock::Right=>1.0,_=>0.5}
    }

    /// 横幅和展开面板停在任务栏上沿，收起的胶囊落在任务栏中间。
    fn taskbar_raised(&self)->bool {self.open || self.notice.is_some() && !self.compact_notices()}

    /// 内容直接嵌在任务栏里的程度：1 = 不画岛体底色，展开或弹出提示时降到 0。
    pub(crate) fn taskbar_embed(&self)->f32 {
        if self.taskbar_lane.is_none() || self.settings.taskbar_pill {return 0.0;}
        1.0-smoothstep(0.0,0.35,self.taskbar_lift.pos)
    }

    /// 展开后胶囊原来的位置仍算悬停，鼠标从任务栏移向面板时不会收起。这里不接收点击。
    fn taskbar_bridge(&self,win:Rect,panel:Rect)->Option<Rect> {
        let lane=self.taskbar_lane.filter(|_|self.open)?;
        // 歌词和未读图标也属于原来的悬停区域。
        let width=(self.base_size().0+self.unread_stack_len(true)).min(lane.width);
        let x=win.center().x+lane.body_center(width);
        Some(Rect::from_min_max(Pos2::new(x-width/2.0,panel.bottom().min(win.bottom())),Pos2::new(x+width/2.0,win.bottom()+1.0)))
    }

    /// 收起的长条需要的画布宽度。
    fn strip_request(&self)->f32 {
        if self.taskbar_lane.is_some() {return WIN_W;}
        let native=if !self.side()&&!self.wireless_resident().is_empty() {
            (self.resident.target.width+32.0+self.unread_stack_len(true)).max(WIN_W)
        } else {WIN_W};
        #[cfg(feature = "sdk-js")]
        return self.pinned_horizontal_width.max(native);
        #[cfg(not(feature = "sdk-js"))]
        native
    }

    pub fn requested_horizontal_width(&self) -> f32 {
        // 任务栏空位决定收起宽度，不需要加宽画布。
        if self.taskbar_lane.is_some() {return self.canvas_width();}
        let wanted=self.strip_request().max(self.canvas_width());
        self.screen.map_or(wanted,|screen|wanted.min(screen.width().max(1.0)))
    }

    /// 0 = 药丸，1 = 完整面板（展开时可略超过 1）。
    #[cfg(test)]
    pub(crate) fn current_width(&self) -> f32 { self.w.pos+self.notice_width.pos }

    pub fn progress(&self) -> f32 {
        let (bw, bh) = self.base_size();
        // 靠近细线时只放大点击目标，不提前显示面板内容。
        if !self.open && self.settings.expand_on_click && self.effective_minimal()
            && (if self.side() {self.w.pos} else {self.h.pos}) <= CLICK_BAR.1+0.5 {return 0.0;}
        // 左右停靠时面板沿水平方向从边缘滑出，用宽度衡量展开程度。
        if self.side() {return (self.w.pos - bw) / (self.page_width.pos - bw).max(1.0);}
        (self.h.pos - bh) / (self.page_height.pos - bh).max(1.0)
    }

    pub fn cancel_page_scroll(&mut self) {
        self.page_scroll_area=None;
    }

    fn active_page_shortcut_colors(&self) -> Option<&std::collections::BTreeMap<String, [u8; 3]>> {
        #[cfg(feature = "sdk-js")]
        return self.plugins.active_page_shortcut_colors();
        #[cfg(not(feature = "sdk-js"))]
        { None }
    }

    fn page_shortcuts_enabled(&self) -> bool {
        self.settings.show_page_shortcuts
            && self.active_page_shortcut_colors().is_some()
            && self.navigation_pages().nth(1).is_some()
    }

    pub(crate) fn expanded_height(&self)->f32 {
        #[cfg(windows)]
        if self.plugin_notice_detail_open() { return crate::plugin_notice_ui::DETAIL_HEIGHT; }
        self.page_content_height() + if self.page_shortcuts_enabled() { PAGE_SHORTCUT_ROW_H } else { 0.0 }
    }

    #[cfg(feature="sdk-js")]
    fn plugin_page_has_native_dots(&self) -> bool {
        !self.page_shortcuts_enabled() && self.navigation_pages().nth(1).is_some()
    }

    fn page_content_height(&self)->f32 {
        if self.page==TIME_ISLAND_PAGE {return crate::time_island::HEIGHT;}
        if self.page==OFFICE_PAGE {return self.settings.office_size.height();}
        #[cfg(feature="sdk-js")]
        {
            if let Some(index)=self.page.checked_sub(PAGE_NAMES.len()) {
                let page=self.status_pages.get(index);
                #[cfg(windows)]
                if page.is_some_and(|(id, _)| id == crate::christmas_desktop::PLUGIN_ID) {
                    return christmas_ui::PAGE_HEIGHT;
                }
                #[cfg(windows)]
                if self.codex_panel.opened && page.is_some_and(|(id, _)| id == crate::codex_live_ui::SAMPLE_ID) {
                    return crate::codex_live_ui::PAGE_HEIGHT;
                }
                let height=page.map_or(
                    crate::plugin_status_ui::STATUS_PAGE_H, |(id,_)|self.plugins.status_height(id, self.plugin_page_has_native_dots()),
                );
                #[cfg(windows)]
                let height = height + page.map_or(0.0, |(id, _)| {
                    let attribution = if self.plugins.source_attribution(id).is_some() { crate::plugin_status_ui::ATTRIBUTION_HEIGHT } else { 0.0 };
                    let file_drop = if self.plugins.file_drop_spec(id).is_some() { crate::sdk_spike::local::plugin_file_drop::BAR_HEIGHT } else { 0.0 };
                    attribution + file_drop
                });
                return height;
            }
            if self.page==TODO_PAGE && self.plugins.has_card(){return PH+46.0;}
        }
        if self.page==TWOFA_PAGE {TWOFA_H}else if self.page==PERFORMANCE_PAGE {crate::performance_ui::PAGE_H}else if self.page==BLUETOOTH_PAGE {194.0}else if self.page==CALENDAR_PAGE {CALENDAR_H}else if self.page==WEATHER_PAGE {WEATHER_H}else if self.page==6{176.0}else if self.page==5&&self.mail.open_uid.is_some(){236.0}else{PH}
    }

    // ---------------------------------------------------------------
    // 每帧入口
    // ---------------------------------------------------------------
    pub fn frame(&mut self, ui: &mut egui::Ui, win: Rect, env: &Env) -> FrameOut {
        let ctx = ui.ctx().clone();
        #[cfg(feature="sdk-js")]
        {
            self.pet.expressions.set_sheets(self.plugins.appearance_pet());
            self.pet.set_body(self.plugins.appearance_pet_body());
            self.plugins.sync_canvas_fonts(&ctx);
        }
        #[cfg(all(windows, feature = "sdk-material"))]
        {
            self.material_appearance = if env.material_active && env.material_appearance.ready { env.material_appearance } else { Default::default() };
        }
        let dt = match self.last_t {
            Some(t0) => (env.t - t0).clamp(0.0, 0.1) as f32,
            None => 0.0,
        };
        let elapsed = self.last_t.map(|at| (env.t - at).max(0.0) as f32).unwrap_or(0.0);
        self.last_t = Some(env.t);
        self.t = env.t;
        self.touch_frame(&ctx,env);
        // 时间区域命中区每帧由顶部常驻栏重新写入；先清掉上一帧的值，避免提醒条或全屏隐藏时残留。
        self.last_time_rect=Rect::NOTHING;
        // 仅在触摸唤出全屏隐藏的岛时覆盖本帧状态，普通重绘直接借用媒体和设备快照。
        let revealed=(env.fullscreen_hidden && self.touch_revealed())
            .then(||Env{fullscreen_hidden:false,..env.clone()});
        let env=revealed.as_ref().unwrap_or(env);
        #[cfg(windows)]
        if let Some(error) = crate::settings_window::HiddenIconsEntry::Island.take_failure(&ctx) {
            use crate::wechat::HiddenIconsError;
            self.say(match error {
                HiddenIconsError::ButtonUnavailable => crate::tr!("没有可显示的隐藏图标", "No hidden icons available"),
                HiddenIconsError::Busy => crate::tr!("托盘正在响应，请稍后重试", "The tray is busy. Try again shortly."),
                HiddenIconsError::TaskbarUnavailable | HiddenIconsError::PanelUnavailable =>
                    crate::tr!("暂时无法打开托盘，请重试", "Could not open the tray. Try again."),
            });
            self.toast_below = !self.open;
        }
        let was_hidden=std::mem::replace(&mut self.fullscreen_hidden,env.fullscreen_hidden);
        if env.fullscreen_hidden { ui.disable(); }
        self.quota_tick();
        self.weather_tick();
        self.current_hour=env.hour();
        self.system_idle=env.idle_seconds;
        self.dt = dt;
        if let Some(at_top)=env.browser_at_top {self.browser_at_top=at_top;}
        self.screen=env.screen;
        if !self.side() { self.horizontal_width = win.width(); }
        self.strip_width = self.strip_width.max(self.strip_request());
        if self.effective_skin().is_glass() {
            let target=if self.effective_skin()==model::Skin::GlassLight {glass::light_tint(env.backdrop,env.glass_blur)}else{glass::glass_tint(env.backdrop,env.glass_blur)};
            self.glass_tint=if self.glass_tint<=0.0 {target}else{anim::approach(self.glass_tint,target,3.0,dt)};
        }
        let browser_minimal=self.settings.browser_minimal && self.browser_at_top && self.taskbar_lane.is_none();
        let toggle_strip = self.settings.island_hotkey_enabled && self.settings.island_hotkey_minimal && self.taskbar_lane.is_none();
        if !toggle_strip { self.hotkey_minimal=false; }
        if browser_minimal && !self.browser_minimal_active && !self.hold_open {
            self.open=false;
            self.hover_lock=true;
            self.hover_since=None;
            self.leave_since=None;
            self.hover_open_area=None;
            self.forced_open_until=0.0;
        }
        self.browser_minimal_active=browser_minimal;
        if !self.started {
            self.started = true;
            self.page_height.snap(self.expanded_height());
            self.page_width.snap(self.panel_width());
            self.last_input = env.t;
            self.last_reminder = env.t;
            self.sit_start = env.t;
            self.page_t0 = env.t - 10.0;
            if self.page==CALENDAR_PAGE {self.request_calendar_month(false);}
        }
        let mut cmds = Vec::new();

        #[cfg(all(windows, feature="sdk-js"))]
        {
            let safe = !env.recording && !env.screen_locked;
            self.plugins.poll_selection(&ctx, safe && !env.fullscreen_hidden);
            #[cfg(feature="sdk-material")]
            if self.plugins.previewing_material() {
                if self.plugins.poll_material_trial(self.material_active_id.as_deref(),std::time::Instant::now()) {
                    self.settings_tab=crate::extras::SETTINGS_TAB_APPEARANCE;
                    self.open_settings();
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
            self.plugins.topbar_layout(self.settings.island_size,self.settings.minimal);
            if let Some(id) = self.plugins.poll_native_sources(&ctx, &self.wireless_devices,
                safe, self.settings.notification_preview, self.settings.notifications)
            {
                self.open_plugin_settings(&id);
            }
        }
        self.tick(env, dt, elapsed);
        #[cfg(all(windows, feature="sdk-js"))]
        self.tick_codex_live(&ctx, env);
        #[cfg(feature="sdk-js")]
        if self.plugins.watch_files_enabled() { ctx.request_repaint_after(std::time::Duration::from_millis(200)); }
        self.sync_device(env);
        self.update_mail_code_alerts(env);
        if self.tick_alerts() && self.settings.notifications && !env.screen_locked && !env.fullscreen_hidden {
            if let Some(alert) = &self.notice {
                if self.settings.sound && !self.settings.system_notify && alert.can_chime() {
                    self.pending.push(Cmd::PlayReminderSound);
                }
                // 展开时没有横幅，只显示内置提醒标题，避免泄露邮件、会议和待办正文。
                if self.open && alert.source==crate::extras::AlertSource::Internal && !alert.is_hud()
                    && alert.title!="专注计时" {
                    self.say(alert.display_title().to_owned());
                }
            }
        }
        let light_allowed=self.settings.message_light && !self.open && !env.fullscreen_hidden && !env.screen_locked;
        let arrival=self.message_light.observe(self.notice.as_ref(),self.t,light_allowed);
        if !self.settings.message_light || env.fullscreen_hidden || env.screen_locked {self.message_light.stop();}
        if arrival==Some(crate::message_light::Arrival::FollowUp) && !self.compact_notices() && bar::animations_enabled() {
            // 横幅已经展开，轻轻一顿提示又来了一条。
            self.w.vel+=110.0;
            self.h.vel+=46.0;
        }
        #[cfg(windows)]
        self.tick_plugin_notices(&ctx, env);
        #[cfg(windows)]
        let plugin_notice_detail = self.plugin_notice_detail_open();
        #[cfg(not(windows))]
        let plugin_notice_detail = false;
        let hud_active=self.notice.clone();
        if hud_active.as_ref().map(|a|&a.title)!=self.hud_notice.as_ref().map(|a|&a.title)||hud_active.is_none(){self.notice_details=false;}
        if let Some(a)=&hud_active {self.hud_notice=Some(a.clone());}
        self.hud_alpha=anim::approach(self.hud_alpha,if hud_active.is_some(){1.0}else{0.0},if hud_active.is_some(){16.0}else{8.0},dt);
        if hud_active.is_none() && self.hud_alpha<0.003 {self.hud_notice=None;}
        let notice_target=if !self.notice.as_ref().is_some_and(|a|a.messenger().is_some()) && self.compact_notices()&&(self.notice.is_some()||self.notification_bell().is_some()) {44.0}else{0.0};
        self.notice_width.target=notice_target;
        if self.compact_notices(){self.notice_width.step(dt);}else{self.notice_width.snap(0.0);self.notice_details=false;}
        self.update_media(env,&ctx);
        #[cfg(windows)]
        if self.music_launcher.take_open_failure(&self.media.source) {
            self.say(crate::tr!("未能唤起当前播放器，请从任务栏或托盘打开", "Open the current player from the taskbar or system tray."));
            self.toast_below=!self.open;
        }
        let bell=self.notification_bell().is_some()&&!self.compact_notices();
        self.resident_power=(env.battery,env.charging);
        let mut layout=Layout::new(self.settings.show_battery&&env.battery.is_some(),self.quota_bar_indices().len(),self.media.is_music()&&!bell,self.pomo.running,bell,self.pet_enabled(),self.weather_pill().is_some());
        let performance_bar=self.performance_on_bar();
        let performance_requested=self.performance_bar_enabled() && self.settings.performance_bar==crate::performance::BarStyle::Custom;
        let performance_visible=!env.fullscreen_hidden && !env.screen_locked &&
            (if self.open {self.page==PERFORMANCE_PAGE} else {(performance_bar || performance_requested) && self.notice.is_none() && !self.island_lyrics_active()});
        let performance_detail=performance_visible && self.open && self.page==PERFORMANCE_PAGE;
        let resident_power=if performance_requested && performance_visible && !self.open { self.settings.performance_visible_metrics() & crate::performance::Metric::POWER_MASK } else {0};
        self.performance.tick_requested(self.module_on(PERFORMANCE_PAGE),performance_visible,performance_detail,self.settings.performance_temperature,resident_power,&ctx);
        // 鼠标移开收起再移回来，接着看刚才的详情；切到别的页面才回到设置里的起始页。
        if self.page!=PERFORMANCE_PAGE {self.performance.view=None;}
        if self.performance_on_bar() {layout.add_performance(self.settings.performance_bar.width(self.live_performance_metrics(),&self.settings.performance_metric_order));}
        for (position,extra) in self.quota_balance_layout(&ctx){layout.balance_tail(position,extra);}
        let resident_day=if self.settings.resident_date==model::ResidentDate::Off {None}else{
            chrono::NaiveDate::parse_from_str(shown_time(env).1,"%Y-%m-%d").ok()
                .and_then(|today|ResidentDay::new(self.settings.resident_date,today))
        };
        if let Some(day)=resident_day.as_ref() {
            let clock=self.settings.show_clock.then(||self.settings.clock_text(shown_time(env).0));
            layout.set_clock_width(day.group_width(&ctx,clock.as_deref()));
        }else {
            if self.settings.clock_period!=0 {layout.widen_clock(40.0);}
            if self.settings.clock_seconds {layout.widen_clock(24.0);}
        }
        if let Some(extra)=self.weather_pill_extra(&ctx){ layout.widen(bar::WEATHER,extra); }
        if resident_day.is_none() && !self.settings.show_clock {layout.hide_clock();}
        // 选中的无线设备参与透明窗口宽度计算。
        let wireless_w=self.wireless_bar_width();
        if wireless_w>0.0 {
            layout.append_bluetooth(wireless_w);
            let needed=(layout.width+32.0+self.unread_stack_len(true))
                .min(self.screen.map_or(f32::INFINITY,|screen|screen.width().max(1.0)));
            if !self.side()&&needed>self.horizontal_width {ctx.request_repaint();}
        }
        #[cfg(feature="sdk-js")]
        {
            let suppress = self.plugin_pins_suppressed(env);
            let (mut displays, repaint) = self.plugins.pinned_displays(self.open || suppress);
            self.pinned_frame = PinnedFrame { repaint_after: repaint, animating: false };
            for display in &mut displays { display.measure_width(ui); }
            let previous_pinned_width = self.pinned_horizontal_width;
            self.pinned_horizontal_width = WIN_W;
            if !self.side() {
                let widths: Vec<_> = displays.iter().map(|display| display.width(156.0)).collect();
                let pinned_width = if self.open && !suppress && self.render_compat_running
                    && self.placement_offset() == 0.0 && self.position_drag.is_none()
                    && self.drag_glide.is_none() && self.w.settled(self.panel_width()) && self.h.settled(self.expanded_height()) {
                    // 先扩背景交换链，收起时再按原节奏加入常驻项。
                    self.plugins.pinned_reserved_width(ui)
                } else {
                    widths.iter().map(|width| width + 12.0).sum()
                };
                if pinned_width > 0.0 {
                    self.pinned_horizontal_width =
                        (layout.width + pinned_width + 32.0 + self.unread_stack_len(true)).max(WIN_W);
                    if self.open && self.pinned_horizontal_width > previous_pinned_width
                        && self.pinned_horizontal_width > self.horizontal_width {
                        ctx.request_repaint();
                    }
                }
                // 任务栏里先压缩插件的可伸缩部分，仍放不下时再从末尾收起，不把组件挤没。
                let limit = if self.taskbar_lane.is_some() {
                    self.resident_limit().max(layout.width + widths.iter().map(|width| width.min(58.0) + 12.0).sum::<f32>())
                } else { self.resident_limit() };
                layout.append_pinned(&widths, limit);
            }
            self.pinned_displays = displays;
            self.visible_plugin_pins.clear();
        }
        if !self.settings.resident_order.is_empty() {
            let order: Vec<_> = self.settings.resident_order.iter().filter_map(|item| match item {
                bar::ResidentItem::Builtin(slot) => Some(*slot),
                #[cfg(feature="sdk-js")]
                bar::ResidentItem::Plugin(id) => layout.pinned_slots().zip(&self.pinned_displays)
                    .find_map(|(slot, display)| (display.plugin == *id).then_some(slot)),
                #[cfg(not(feature="sdk-js"))]
                bar::ResidentItem::Plugin(_) => None,
            }).collect();
            layout.reorder(&order);
        }
        if self.taskbar_lane.is_some() {layout.fit(self.resident_limit(),0.8,&[bar::BELL,bar::PET]);}
        if self.pet_enabled() {
            if let Some(a)=self.notice.as_ref().filter(|_|!self.compact_notices()&&!self.open){layout.x[bar::PET]=Some(22.0-(self.notice_size(a).0+self.pet_space())/2.0);}
            else if self.island_lyrics_active() {layout.x[bar::PET]=Some(60.0-self.lyric_bar_width()/2.0);}
        }
        let centered=!self.island_lyrics_active() && (self.notice.is_none() || self.open);
        self.resident.step(layout,dt,ctx.style().animation_time>0.0&&bar::animations_enabled(),centered);
        if self.opts.fetch_lyrics {
            self.poll_lyrics();
        }
        self.update_island_lyric_layout(&ctx);

        // 胶囊皮肤悬浮在屏幕顶边下方。
        let pill = self.pill();
        let top = win.top() + self.side_gap();
        let bottom=self.dock()==model::Dock::Bottom;
        let orient=|r:Rect| if bottom {
            let axis=win.top()+win.bottom();
            Rect::from_min_max(Pos2::new(r.left(),axis-r.bottom()),Pos2::new(r.right(),axis-r.top()))
        }else{r};
        let side = self.side();
        let dock = self.dock();

        // ---------- 输入：拖放 ----------
        let (hovering_files, dropped) = if env.fullscreen_hidden { (false, Vec::new()) } else { ctx.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect::<Vec<_>>(),
            )
        }) };
        #[cfg(all(windows, feature="sdk-js"))]
        let (plugin_drop_hovered, dropped) = {
            self.plugin_file_drop.poll(&self.plugins);
            // OLE 事件已命中岛体，按帧读取的光标位置可能已经变化，
            // 此时启动器也可能仍在展开。
            let launcher = self.launcher_drop_page(env).filter(|_| hovering_files || !dropped.is_empty()).map(str::to_owned);
            if launcher.is_some() {
                self.drag_hot = false;
                self.drag_departing = false;
                self.drag_saved = None;
                if !self.open { self.show_page(self.page); }
            }
            let target = launcher.as_deref().or_else(|| self.active_file_drop(env).filter(|_| {
                env.cursor.is_some_and(|cursor| self.file_drop_panel(win).contains(cursor))
            }));
            if let Some(id) = target.filter(|_| !dropped.is_empty()).map(str::to_owned) {
                ctx.input_mut(|input| input.raw.dropped_files.clear());
                let result = match self.plugins.try_drop_launch_apps(&id, &dropped) {
                    Some(result) => result.map_err(|error| error.to_string()),
                    None => self.plugin_file_drop.start(&self.plugins, &id, dropped, &ctx),
                };
                if let Err(error) = result {
                    self.messenger_unavailable(error);
                }
                ctx.request_repaint();
                (hovering_files, Vec::new())
            } else { (hovering_files && target.is_some(), dropped) }
        };
        #[cfg(not(all(windows, feature="sdk-js")))]
        let plugin_drop_hovered = false;
        let hovering_files = self.settings.visible_pages[3] && hovering_files && !plugin_drop_hovered;
        if !dropped.is_empty() && self.settings.visible_pages[3] {
            let from_office=self.page==OFFICE_PAGE || self.drag_saved==Some(OFFICE_PAGE);
            self.on_drop(dropped);
            if from_office {self.office_show_shelf();}else{self.show_page(3);}
        } else if hovering_files && !self.drag_hot {
            self.drag_hot = true;
            self.drag_departing = false;
            if self.page == OFFICE_PAGE || self.settings.merged_into_office(3) {
                // 工作台里有置物架分栏，就地接住。
                self.drag_saved = Some(self.page);
                self.cancel_edit();
                self.office_catch_files();
                if self.page != OFFICE_PAGE {self.go(OFFICE_PAGE,1.0);}
            } else if self.page != 3 {
                self.drag_saved = Some(self.page);
                self.go(3, if self.page < 3 { 1.0 } else { -1.0 });
            }
        } else if !hovering_files && self.drag_hot {
            self.drag_hot = false;
            self.drag_departing = true;
        }

        // ---------- 输入：悬停 ----------
        let p_prev = self.progress();
        let island_rect = self.island_rect(win,self.w.pos,self.h.pos);
        let (offset,badge,notice)=self.bar_parts(win,island_rect);
        self.last_island = island_rect.translate(offset);
        let cx=win.center().x+offset.x;
        let strip=self.effective_minimal() && !self.follow.minimal()
            && self.notice.is_none() && self.notification_bell().is_none() && !self.island_lyrics_active();
        let click_strip=strip && self.settings.expand_on_click;
        let hit = if click_strip && !self.open {self.last_island}
            else if side {self.side_hit_rect(win,p_prev,self.page_height.pos).translate(offset)} else {orient(self.hit_rect(cx, top, p_prev))};
        self.last_hit=hit;
        let page_before=self.page;
        let previous_menu=self.shelf_menu_rect.take();
        let over_bridge=self.taskbar_bridge(win,self.last_island).zip(env.cursor).is_some_and(|(r,c)|r.contains(c));
        let inside = !env.fullscreen_hidden && !env.screen_locked && env.cursor.is_some_and(|c| hit.contains(c) || over_bridge || previous_menu.is_some_and(|r|r.contains(c)));
        let can_keep_hover = !env.fullscreen_hidden && !env.screen_locked && self.position_drag.is_none();
        // 翻页和列表滚动会消耗滚轮增量，必须在处理它们之前记录手动输入。
        let hover_enabled=self.settings.hover_switch_pages && can_keep_hover;
        let manual=hover_enabled && (env.office_hotkey_pressed || env.island_hotkey_pressed ||
            ctx.input(|i|i.pointer.any_down() || i.pointer.any_released() || i.raw_scroll_delta!=Vec2::ZERO
                || i.events.iter().any(|e|matches!(e,egui::Event::Key{pressed:true,..}))));
        // 以静止细线为准，避免收起动画和悬停形变把感应区撑到标签栏以外。
        let strip_hover_area = (can_keep_hover && strip && (self.settings.wide_minimal_hover || self.settings.expand_on_click))
            .then(|| {
                let (w,h)=self.base_size();
                let margin=if side {Vec2::new(20.,42.)} else {Vec2::new(42.,20.)};
                self.island_rect(win,w,h).translate(offset).expand2(margin)
                    .intersect(env.screen.map_or(win,|screen|win.intersect(screen)))
            });
        // 和原生唤醒区一样，右边和下边不包括在内，避免吃到相邻屏幕的首个像素。
        let near_strip = !self.open && strip_hover_area.zip(env.cursor).is_some_and(|(area,point)| {
            (area.left()..area.right()).contains(&point.x) && (area.top()..area.bottom()).contains(&point.y)
        });
        // 先注册背景按钮，让后绘制的时钟、音乐和常驻入口优先处理各自的点击。
        let click_open = self.settings.expand_on_click && !self.open && can_keep_hover
            && !self.follow.minimal() && !self.touch_hover_guard && !self.drag_hot
            && (self.compact_notices() || self.notice.is_none())
            && ui.interact(hit,ui.id().with("click-open-island"),egui::Sense::click()).clicked() && inside;
        if !can_keep_hover {
            self.hotkey_waiting_for_mouse = false;
        } else if self.hotkey_waiting_for_mouse && inside {
            self.hotkey_waiting_for_mouse = false;
            self.hover_lock = false;
        }
        if !can_keep_hover || !self.open && !self.hover_lock {
            self.hover_open_area = None;
        }
        let cursor_from_center = env.cursor.map(|c| c - win.center().to_vec2());
        let opening_area_hovered = self.hover_open_area.zip(cursor_from_center)
            .is_some_and(|(area, cursor)| area.contains(cursor));
        self.page_scroll_area=self.page_scroll_area.filter(|area|self.open && !self.hover_lock
            && !env.fullscreen_hidden && !env.screen_locked && env.cursor.is_some_and(|c|area.contains(c))
            && !ctx.input(|i|i.pointer.any_pressed() || i.key_pressed(egui::Key::Escape)));
        let page_hover=inside || near_strip || self.page_scroll_area.is_some();
        // 展开时，穿过面板到通知图标之间的空隙也算悬停；按钮仍只在图标本身响应点击。
        let on_notice=env.cursor.is_some_and(|c|badge.into_iter().chain(notice).any(|mut r|{
            if self.open {
                r.extend_with_x(hit.x_range().clamp(r.center().x));
                if !side {r.extend_with_y(hit.top());}
            }
            r.contains(c)
        }) || self.notice_details_rect(notice).is_some_and(|r|r.contains(c)));
        if !inside && !near_strip && !opening_area_hovered {
            if self.touch_hover_guard {
                // 触摸收起后，系统会留下停在岛体位置上的模拟光标；指针在岛外稳定停留一阵才释放守卫。
                if env.cursor.is_some() {
                    let since=*self.touch_hover_out_since.get_or_insert(self.t);
                    if self.t-since>=TOUCH_HOVER_GUARD_RELEASE {
                        self.touch_hover_guard=false;
                        self.touch_hover_out_since=None;
                        self.hover_lock=false;
                    }
                } else {
                    self.touch_hover_out_since=None;
                }
            } else {
                self.hover_lock = false;
            }
        } else {
            self.touch_hover_out_since=None;
        }
        if env.cursor != self.last_cursor || ctx.input(|i| !i.events.is_empty()) {
            if inside || hovering_files || ctx.input(|i| !i.events.is_empty()) {
                self.last_input = env.t;
            }
            self.last_cursor = env.cursor;
        }
        if self.music_volume_open && ctx.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)) {
            self.music_volume_open=false;
        }
        #[cfg(feature="sdk-js")]
        if self.plugin_form_focused && !ctx.viewport(|viewport|viewport.ime_owns_keys)
            && ctx.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape))
        {
            ctx.memory_mut(|memory| {
                if let Some(id)=memory.focused() {memory.surrender_focus(id);}
            });
            self.plugin_form_focused=false;
        }
        #[cfg(feature="sdk-js")]
        self.handle_plugin_keyboard(&ctx, env, plugin_notice_detail);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.is_editing() {
            if self.calendar.draft.as_mut().is_none_or(|draft|draft.picker.take().is_none()) {
                self.cancel_edit();
            }
        }
        #[cfg(feature="sdk-js")]
        let island_prompt_pending = self.plugins.island_prompt_pending();
        #[cfg(not(feature="sdk-js"))]
        let island_prompt_pending = false;
        let editing = self.is_editing();
        let scrolling_todo_editor = self.page == TODO_PAGE && self.editing.is_some()
            && env.cursor.is_some_and(|pointer| {
                let cursor = pointer - (self.content_origin(win) + offset).to_vec2();
                crate::pages::TODO_LIST_RECT.contains(cursor)
            });
        // 手柄拖动独占这一次手势，避免 Esc 同时收起岛或滚轮切走页面。
        let sorting_shelf = self.shelf_reorder.is_some() || self.office.dragging();
        if sorting_shelf && (!self.open || self.shelf_reorder.is_some() && !self.shelf_files_shown() || self.office_drag_lost() || self.drag_hot
            || env.screen_locked || env.fullscreen_hidden || env.cancel_position_drag || island_prompt_pending || plugin_notice_detail
            || ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false)))
                || env.primary_down.is_none() && !i.pointer.primary_released() && !i.pointer.primary_down())) {
            self.cancel_shelf_reorder();
            self.office.cancel_drag();
            ctx.stop_dragging();
        }
        if !sorting_shelf && !island_prompt_pending && !plugin_notice_detail && (!editing || scrolling_todo_editor) && page_hover && self.open && self.reveal > 0.95 {
            let (scroll, left, right, esc) = ctx.input(|i| (i.raw_scroll_delta.y, i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::Escape)));
            if esc { self.hover_lock = true; }
            if !editing && (left || right) {
                self.wheel_delta=0.0;
                self.navigate_page(right);
            } else if scroll!=0.0 {
                let cursor=env.cursor.unwrap()-(self.content_origin(win)+offset).to_vec2();
                let mail_reading=inside && self.page==5 && self.mail.open_uid.is_some();
                let mail_list=self.page==5 && !self.mail.accounts.is_empty() && self.mail.open_uid.is_none() && self.mail_list_bounds().contains(cursor);
                let music_volume=self.page==0 && (Rect::from_min_max(Pos2::new(354.0,106.0),Pos2::new(380.0,130.0)).contains(cursor)
                    || self.music_volume_open && self.music_volume_bounds().contains(cursor));
                #[cfg(feature="sdk-js")]
                let status_scroll=self.plugin_canvas_frame.as_ref().is_some_and(|(page, frame)| {
                    let pointer = env.cursor.unwrap();
                    *page==self.page && (frame.canvas_scroll.is_some_and(|area|area.contains(pointer))
                        || frame.form_scroll_areas.iter().any(|area|area.contains(pointer)))
                }) || self.page.checked_sub(PAGE_NAMES.len())
                    .and_then(|index|self.status_pages.get(index))
                    .and_then(|(id,_)|{
                        let (_,status,health)=self.plugins.status_page(id)?;
                        if health!=crate::plugin_status::StatusHealth::Ready {return None;}
                        crate::plugin_status_ui::status_scroll_area(status?,self.plugins.status_layout(id)?)
                    }).is_some_and(|area|area.contains(cursor));
                #[cfg(not(feature="sdk-js"))]
                let status_scroll=false;
                if mail_reading || mail_list || music_volume || status_scroll {self.wheel_delta=0.0;}
                else {
                    // 累积高精度滚轮的小幅输入；停顿或反向时丢弃上一段余量。
                    if self.t-self.wheel_at>0.18 || self.wheel_delta*scroll<0.0 {self.wheel_delta=0.0;}
                    self.wheel_at=self.t;
                    self.wheel_delta+=scroll;
                    if self.wheel_delta.abs()>=8.0 {
                        let next=self.wheel_delta<0.0;
                        self.wheel_delta=0.0;
                        // 性能 CPU、内存详情的程序列表：滚轮在列表上只滚列表，滚到头也不翻页。
                        let performance_list=self.page==PERFORMANCE_PAGE && crate::performance_ui::list_area().contains(cursor);
                        let performance_max=if performance_list {self.performance_list_max()}else{0};
                        let clipboard_tab=self.page==3 && self.shelf_tab==1;
                        let clipboard_body=clipboard_tab && Rect::from_min_max(Pos2::new(42.0,31.0),Pos2::new(377.0,124.0)).contains(cursor);
                        let list=match self.page {
                            CALENDAR_PAGE=>self.calendar_scroll(cursor,env,0),
                            OFFICE_PAGE=>self.office_scroll(cursor,env),
                            TODO_PAGE if crate::pages::TODO_LIST_RECT.contains(cursor)
                                =>Some((&mut self.todo_first,self.todo_scroll_max)),
                            3 if clipboard_body
                                =>Some((&mut self.clip_first,self.clipboard.lock().items.len().saturating_sub(crate::pages::CLIP_ROWS))),
                            3 if !clipboard_tab && Rect::from_min_max(Pos2::new(36.0,28.0),Pos2::new(383.0,128.0)).contains(cursor)
                                =>Some((&mut self.shelf_first,self.shelf.items.len().saturating_sub(5))),
                            TWOFA_PAGE if Rect::from_min_max(Pos2::new(38.0,30.0),Pos2::new(381.0,172.0)).contains(cursor)
                                =>Some((&mut self.twofa_first,self.twofa.accounts.len().saturating_sub(3))),
                            PERFORMANCE_PAGE if performance_list && performance_max>0
                                =>Some((&mut self.performance.list_first,performance_max)),
                            _=>None,
                        };
                        let content_scrolls=list.as_ref().is_some_and(|(_,max)|*max>0);
                        let scrolled=list.is_some_and(|(first,max)|{
                            let target=if next {(*first+1).min(max)}else{first.saturating_sub(1)};
                            let changed=target!=*first;*first=target;changed
                        });
                        // 内容溢出时滚动列表并停在边界；未溢出时滚轮翻页。
                        if !editing && !scrolled && !content_scrolls && self.t-self.wheel_page_at>=0.08 {
                            self.navigate_page(next);
                            self.wheel_page_at=self.t;
                        }
                        ctx.input_mut(|i|{i.raw_scroll_delta=Vec2::ZERO;i.smooth_scroll_delta=Vec2::ZERO;});
                    }
                }
            }
        } else {self.wheel_delta=0.0;}
        let volume_dragging=self.music_volume_open && ctx.is_being_dragged(egui::Id::new(("card-drag",true,"m-volume-track")));
        let time_dragging=self.page==TIME_ISLAND_PAGE
            && ctx.is_being_dragged(egui::Id::new(("card-drag",true,"island-timeline")));
        // 切走窗口可能收不到抬起事件，不能让预览一直跟着鼠标。
        let cancel_time_drag=time_dragging && (env.screen_locked || env.fullscreen_hidden
            || ctx.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::WindowFocused(false)))));
        if cancel_time_drag {ctx.stop_dragging();}
        let time_dragging=time_dragging && !cancel_time_drag;
        if opening_area_hovered && !page_hover && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hover_lock = true;
        }
        let page_hover = page_hover && (self.open || !env.cursor.is_some_and(|point|
            self.lyric_control_rects.iter().any(|(edge,rect)|*edge==dock && rect.contains(point))));
        self.lyric_control_rects.clear();
        #[cfg(feature="sdk-js")]
        let page_hover = page_hover && (self.open || self.pinned_displays.is_empty()
            || !env.cursor.is_some_and(|point|self.pinned_entry_rects.iter().any(|(edge,rect)|*edge==dock && rect.contains(point))));
        #[cfg(feature="sdk-js")]
        self.pinned_entry_rects.clear();
        let was_open = self.open;
        // 上一帧实际绘制出的导航热区；收起时必须先选页再展开，避免旧页面闪现。
        let hover_target=if hover_enabled
            && (was_open || !self.settings.expand_on_click) && !self.follow.minimal()
            && !self.hover_lock && !self.touch_hover_guard && self.t>=self.touch_recent_until
            && !editing && !sorting_shelf && !self.drag_hot && !plugin_drop_hovered
            && !island_prompt_pending && !plugin_notice_detail && !volume_dragging && !time_dragging
            && self.notice.is_none()
            && !env.office_hotkey_pressed && !env.island_hotkey_pressed
        {
            env.cursor.and_then(|cursor|self.hover_page_rects.iter()
                .rposition(|(edge,open,rect,_)|*edge==dock && *open==was_open && rect.contains(cursor))
                .map(|index|(self.hover_page_rects.swap_remove(index).3,[cursor.x,cursor.y])))
        } else {None};
        self.hover_page_rects.clear();
        // 手动操作后等鼠标真正移开，避免底栏动画把页面切回去。
        let position=env.cursor.map(|p|[p.x,p.y]);
        let pressed_target=manual && hover_target.is_some();
        let (hover_ready,hover_wait)=if !hover_enabled {
            self.hover_navigation.reset();
            (None,None)
        } else if manual {
            self.hover_navigation.manual_input(position);
            (None,None)
        } else {
            self.hover_navigation.observe_position(position);
            self.hover_navigation.update(hover_target,self.t)
        };
        if let Some(wait)=hover_wait {ctx.request_repaint_after(Duration::from_secs_f64(wait));}
        let hover_opened=hover_ready.is_some_and(|target|self.hover_to_page(target,was_open));
        // 有明确的常驻功能目标时，在停留时间到达前不展开旧页面。
        let page_hover=hover_opened || page_hover && (was_open || !pressed_target && hover_wait.is_none());
        let mut hotkey_closed = false;
        if env.office_hotkey_pressed && self.office_on() && can_keep_hover && !island_prompt_pending && !plugin_notice_detail {self.office_quick();}
        if env.island_hotkey_pressed && can_keep_hover && !self.is_editing() && !island_prompt_pending {
            self.forced_open_until = 0.0;
            if toggle_strip { self.hotkey_minimal = !self.hotkey_minimal; }
            if self.open || toggle_strip {
                self.hold_open = false;
                self.hover_lock = true;
                #[cfg(windows)]
                if plugin_notice_detail { self.close_plugin_notice_detail(); }
                #[cfg(feature="sdk-js")]
                { self.plugin_keyboard = None; }
                self.hotkey_waiting_for_mouse = false;
                hotkey_closed = true;
            } else {
                self.leave_since = None;
                self.hover_lock = false;
                self.hotkey_waiting_for_mouse = !inside;
                self.expand_page();
            }
        }
        // 触摸展开后点屏幕空白处：立刻收起；没点空白处则仍由 touch_hold_until 定时收起。
        let blank_touch=crate::touch::take_blank_tap();
        if self.open && !self.hold_open && !editing && (self.t<self.touch_hold_until || self.t<self.touch_recent_until || self.t<self.forced_open_until) {
            // 岛体、通知图标、翻页后保留的滚轮带都算岛的一部分，点在它们上面不算空白处。
            let over_chrome=|c:Pos2| hit.contains(c) || previous_menu.is_some_and(|r|r.contains(c))
                || badge.into_iter().chain(notice).any(|mut r|{
                    if self.open { r.extend_with_x(hit.x_range().clamp(r.center().x)); if !side {r.extend_with_y(hit.top());} }
                    r.contains(c)
                }) || self.notice_details_rect(notice).is_some_and(|r|r.contains(c))
                || self.page_scroll_area.is_some_and(|r|r.contains(c));
            // 点在窗口透明边里的空白处：抬手时的触点不在岛体/通知上。
            let outside_tap=self.touch_tap.is_some_and(|p|!over_chrome(p));
            // 点在窗口外的屏幕空白处：原生低层钩子在触摸会话内直接记录；同时保留指针离开的兜底路径。
            let hook_tap=blank_touch;
            if outside_tap || hook_tap {
                self.hover_lock=true;
                self.hover_open_area=None;
                self.touch_hold_until=0.0;
                self.touch_recent_until=0.0;
                // 常驻图标页面的 4 秒强制展开也要让位给“点空白处立刻收起”。
                self.forced_open_until=0.0;
                self.touch_reveal_until=0.0;
                self.leave_since=Some(self.t-LEAVE_DELAY-1.0);
            }
        }
        let hover_wants_open = (self.open || !self.settings.expand_on_click)
            && (page_hover || self.open && opening_area_hovered) && !self.hover_lock && !self.touch_hover_guard
            && (self.compact_notices() || self.notice.is_none() || self.open);
        let want = plugin_notice_detail || self.hold_open || self.hotkey_waiting_for_mouse || hover_wants_open || self.open && on_notice || (self.open && self.t<self.forced_open_until) || (self.open && self.t<self.touch_hold_until) || self.drag_hot || plugin_drop_hovered || volume_dragging || time_dragging || self.shelf_reorder.is_some() || self.office.dragging() || (self.is_editing() && self.open);
        #[cfg(feature="sdk-js")]
        let want = {
            if crate::plugin_status_ui::plugin_actions_blocked(env) || plugin_notice_detail {
                self.plugins.clear_island_prompts();
            } else {
                self.plugins.expire_island_prompts();
            }
            let canvas_dragging = self.plugin_canvas_frame.as_ref()
                .is_some_and(|(page, frame)| *page == self.page && frame.canvas_dragging);
            want || self.open && (self.plugin_keyboard.is_some() || self.plugins.island_prompt_pending()
                || canvas_dragging && ctx.input(|input| input.pointer.primary_down()))
        };
        if let Some(wait)=self.tick_follow(env,was_hidden) {ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));}
        let alpha=self.follow.alpha(env.t);
        if alpha<1.0 {ui.multiply_opacity(alpha);}
        let want = want && !hotkey_closed && !self.follow.minimal();
        let hover_delay=if hover_opened {0.0} else {self.settings.expand_speed.hover_delay(self.effective_minimal() && !near_strip)};
        self.morph(want, hotkey_closed, hover_delay, env.t, dt, click_strip && near_strip);
        if !hover_enabled || !self.open || self.page!=QUOTA_PAGE || self.settings_open {
            self.quota.hover_account=None;
        }
        #[cfg(feature="sdk-js")]
        if !self.open || env.screen_locked || env.fullscreen_hidden {
            if let Some(saved) = self.pinned_return_page.take() {
                self.plugins.clear_pinned_entry();
                let page = if self.module_on(saved) { saved } else {
                    self.navigation_pages().next().unwrap_or(MUSIC_PAGE)
                };
                self.go(page, -1.0);
                self.page_from = self.page;
                self.page_t0 = self.t - PAGE_TURN_DURATION as f64;
            }
        }
        // 长条收窄后仍认原来的悬停位置，实际点击和滚轮继续按展开面板命中。
        if can_keep_hover && !was_open && self.open && hover_wants_open && !self.drag_hot {
            self.hover_open_area = Some(hit.translate(-win.center().to_vec2()));
        }
        let staying_open = self.open && want;
        if !self.drag_departing || staying_open {
            self.drag_a = anim::approach(self.drag_a, if self.drag_hot { 1.0 } else { 0.0 }, 16.0, dt);
        }
        if self.drag_departing && (staying_open && self.drag_a <= 0.004
            || !self.open && self.w.settled(self.panel_width()) && self.h.settled(self.expanded_height())) {
            // 先收完外形再静默恢复页面；保持展开时则等放置框淡出。
            self.drag_departing = false;
            self.drag_a = 0.0;
            if let Some(page) = self.drag_saved.take() {
                self.go(page, if page < SHELF_PAGE { -1.0 } else { 1.0 });
                self.page_from = self.page;
                self.page_t0 = self.t - 1.0;
            }
        }
        self.hold_slot=ctx.animate_bool_with_time(egui::Id::new("hold-open-slot"),self.shows_hold_open(),0.18);

        // ---------- 绘制 ----------
        let p = self.progress();
        let (sx, sy) = self.drag_scale();
        // 拿起放大不能超出透明画布，否则两端会被切掉。
        let (max_w, max_h) = if side {(win.width(), win.height())} else {(win.width(), win.height())};
        let (w, h) = ((self.w.pos * sx).min((max_w - 24.0).max(self.w.pos)), (self.h.pos * sy).min((max_h - 24.0).max(self.h.pos)));
        let panel = self.island_rect(win, w, h);
        let top = win.top() + self.side_gap();
        let (offset,messenger_rect,notice_rect)=self.bar_parts(win,panel);
        let panel=panel.translate(offset);
        let cx=panel.center().x;
        let pet_fit=if p<0.3 && self.notice.is_none() && (self.pet_a>0.004 || self.pet_enabled()) {self.resident_fit()}else{1.0};
        self.update_pet(env,cx+self.resident.position(bar::PET)*pet_fit,panel.top());
        let appear=self.messenger_appear();
        let outside_badge=messenger_rect.filter(|_|appear>0.02);
        let pc = anim::clamp01(p);
        let painter = ui.painter_at(ui.max_rect().expand(40.0));
        let feather = 1.0 / ctx.pixels_per_point();
        let notice_shape=notice_rect.map(|r|Rect::from_min_max(Pos2::new(r.left()-36.0,r.top()),r.max));
        let body=messenger_rect.filter(|_|outside_badge.is_none()).map_or(panel,|badge|panel.union(badge));
        let body=notice_shape.map_or(body,|notice|body.union(notice));
        let minimal_strip = self.effective_minimal() && !self.island_lyrics_active() && self.notice.is_none() && (self.notification_bell().is_none() || self.follow.minimal());
        let minimal_pill = minimal_strip && pc < 0.02;
        let skin = self.effective_skin();
        let flare = if minimal_pill || pill {
            0.0
        } else if skin.is_lens() {
            lerp(5.0, 0.0, smoothstep(0.0, 1.0, pc))
        } else {
            lerp(5.0, FLARE, pc)
        };
        let k = (w / self.page_width.pos).clamp(0.3, 1.1);
        let thickness = if side { crate::side_dock::SIDE_BAR_W } else { BAR_H };
        let radius = if minimal_pill { BAR_H_MIN / 2.0 } else if pill { (w.min(h) * 0.5).min(lerp(thickness * 0.5, 26.0, pc)) } else { lerp(12.5, RAD * k.min(1.0), pc) };
        let flare_h = lerp(8.0, FLARE_H, pc);
        let thick = glass::thickness(PH);
        let glass_skin = self.effective_skin().is_glass() && !self.glassy();
        let layer = painter.layer_id();
        let palette = self.island_palette();
        // 换色时跳过的图形范围（岛体底色、阴影、吉祥物）。
        let mut keep_colors:Vec<(usize,usize)>=Vec::new();
        // 毛玻璃：真实模糊下保留柔和投影增加层次；无模糊时阴影再减淡一些，保持轻盈。
        let skin_shadow = if !self.effective_skin().is_glass() {1.0} else if env.glass_blur {0.75} else {0.7};
        #[cfg(all(windows, feature = "sdk-material"))]
        let skin_shadow = self.material_appearance.shadow.unwrap_or(skin_shadow);
        let shadow_k = glass::shadow_alpha(0.0, thick) / 0.12 * skin_shadow;
        let island_shadow=|r:Rect,flare:f32,flare_h:f32,radius:f32,strength:f32| if pill {pill_shadow(&painter,r,radius,strength)} else if dock!=model::Dock::Top {shape::shadow_docked(&painter,r,dock,flare,flare_h,radius,strength)} else {shape::shadow(&painter,r,flare,flare_h,radius,strength)};
        // 拿起时投影加深，像被从屏幕边缘提起来。
        let lifted = self.drag_lift.pos.clamp(0.0, 1.2);
        island_shadow(body, flare, flare_h, radius, (smoothstep(0.1, 0.9, pc) + lifted * 0.9) * shadow_k);
        if let Some(r)=outside_badge{
            let appear=self.messenger_appear();
            painter.rect_filled(r,r.width()/2.0,paint::alpha(self.island_overlay_fill(),appear));
            if glass_skin {painter.rect_stroke(r,r.width()/2.0,egui::Stroke::new(1.0_f32,paint::alpha(self.glass_rim(),appear)),egui::StrokeKind::Inside);}
        }
        if !self.glassy() && self.effective_skin()==model::Skin::Fluid {
            self.fluid_origin=body.min;
            let art=self.music_artwork.as_ref().map(|(_,texture)|texture.id());
            if art!=self.fluid_art || self.media.title!=self.fluid_title {
                let tint=if self.media.title.is_empty(){crate::fluid::Fluid::neutral()}
                    else if let Some((image,_))=&self.music_artwork{crate::fluid::Fluid::tint_from_image(image)}
                    else{crate::fluid::Fluid::tint_from_title(&self.media.title)};
                self.fluid.set_tint(tint);
                self.fluid_art=art;
                self.fluid_title.clone_from(&self.media.title);
            }
            self.fluid.set_cursor(env.cursor.filter(|p|body.contains(*p)).map(|p|(p.x-body.left(),p.y-body.top())));
            if !self.open || self.page!=0 || self.media.title.is_empty(){self.fluid.set_seek(None,0.0);}
            self.fluid.advance(env.t,dt);
        }
        let embed = self.taskbar_embed();
        let mut body_painter = painter.clone();
        if embed > 0.0 {
            body_painter.multiply_opacity(1.0 - embed);
            // 极淡的底：分层画面据此确认岛体已经画好，鼠标也不会从字缝漏到任务栏。
            painter.rect_filled(body, radius, Color32::from_black_alpha(3));
            let hover = ctx.animate_bool_with_time(egui::Id::new("taskbar-hover"), inside && !self.open, 0.12) * embed;
            let highlight = if self.taskbar_slot.is_some_and(|slot| slot.light) { Color32::from_rgba_premultiplied(150, 150, 150, 150) } else { Color32::from_rgba_premultiplied(20, 20, 20, 20) };
            painter.rect_filled(body, 5.0, paint::alpha(highlight, hover));
        }
        let animated_surface = !self.glassy() && skin.has_animated_surface() && embed < 0.99
            && !minimal_pill && body.width() >= 12.0 && body.height() >= 12.0;
        #[cfg(all(windows, feature = "sdk-material"))]
        let animated_surface = animated_surface && !(skin.is_lens() && env.material_active);
        let surface_motion = animated_surface && !env.screen_locked && !env.fullscreen_hidden
            && bar::animations_enabled();
        let _body_slot = (!self.glassy()).then(|| self.paint_body(&body_painter, body, flare, flare_h, radius, feather));
        if animated_surface {
            let brightness = lerp(if inside { 1.0 } else { 0.78 }, 0.64, pc);
            crate::animated_skin::draw(&body_painter, body, radius, (!pill).then_some((dock, flare, flare_h)),
                skin, if surface_motion { self.t } else { 0.0 }, brightness, feather);
        }
        #[cfg(all(windows, feature = "sdk-material"))]
        // 材质由 GPU 回调绘制，不受 multiply_opacity 影响，换屏淡出淡入时和毛玻璃底板一起撤下。
        let material_layer = (env.material_active && alpha >= 0.5 && embed < 0.5).then(|| {
            let radius=if pill {radius.min(body.width().min(body.height())*0.5)} else {radius};
            let notch=(!pill).then_some((flare,flare_h));
            let fallback = if self.glassy() {
                egui::Shape::Rect(egui::epaint::RectShape::new(
                    body, radius, self.material_glass_fill(225),
                    egui::Stroke::new(1.0, Color32::from_white_alpha(80)), egui::StrokeKind::Inside,
                ))
            } else { egui::Shape::Noop };
            let base_slot = if skin.is_lens() { _body_slot } else { None };
            crate::material::Layer::reserve(&painter, ui.max_rect(), body, radius, pc, notch, dock, self.music_artwork.as_ref(), fallback, base_slot)
        });
        // 风景在标题、导航和装饰下方，拖动时仍能按本帧选中的时刻取色。
        self.time_island.repaint_after=None;
        if pc>0.45 && (self.page==TIME_ISLAND_PAGE || self.page_from==TIME_ISLAND_PAGE && self.page_e()<PAGE_TURN_DURATION) {
            self.time_island.backdrop=Some(crate::time_island::Backdrop{
                slot:painter.add(egui::Shape::Noop),rect:panel,radius,dock,
                shoulder:(!pill).then_some((flare,flare_h)),palette,
                translucent:skin.is_glass() || self.glassy() || skin.has_animated_surface()
                    || skin.is_lens() || skin==model::Skin::Fluid,
            });
        }
        if lifted > 0.01 {self.paint_lift_halo(&painter, body, flare, flare_h, radius, lifted.min(1.0));}
        let arrival=1.0-smoothstep(0.0,0.12,(self.t-self.crossed_at) as f32);
        if self.seam_guide>0.01 || arrival>0.0 {
            let (center,along)=match dock {
                model::Dock::Left=>(body.left_center()+Vec2::X*2.0,Vec2::Y),
                model::Dock::Right=>(body.right_center()-Vec2::X*2.0,Vec2::Y),
                model::Dock::Bottom=>(body.center_bottom()-Vec2::Y*2.0,Vec2::X),
                model::Dock::Top=>(body.center_top()+Vec2::Y*2.0,Vec2::X),
            };
            let strength=self.seam_guide.max(arrival);
            let length=lerp(6.0,20.0,strength)*(1.0-0.45*arrival);
            painter.line_segment([center-along*length,center+along*length],egui::Stroke::new(2.5,Color32::from_white_alpha((210.0*strength) as u8)));
        }
        let message_light=embed<0.5 && self.message_light.active(self.t);
        if message_light {
            let form=crate::message_light::Form{rect:body,dock,radius,shoulder:(!pill).then_some((flare,flare_h))};
            let light_skin=self.island_palette().is_some_and(|palette|palette.paper.iter().all(|&c|c>200));
            if let Some(mesh)=self.message_light.mesh(self.t,form,light_skin,1.0-smoothstep(0.0,0.4,pc),bar::animations_enabled(),feather) {
                crate::message_light::paint(&painter,mesh);
            }
        }
        let center_guide=self.paint_center_rim(&painter, body, panel, flare, flare_h, radius, env.screen);
        #[cfg(all(windows, feature = "sdk-js"))]
        if embed < 0.5 && !env.fullscreen_hidden && !env.screen_locked && self.plugins.christmas_effects().1 {
            let outline = (!pill && !minimal_pill).then(|| shape::outline_docked(body, dock, flare, flare_h, radius));
            crate::christmas_desktop::paint_island(&painter, body, outline.as_deref(), radius);
        }
        let content_from=crate::skin_paint::shape_count(&ctx,layer);
        if click_strip && minimal_pill {
            if inside {ctx.set_cursor_icon(egui::CursorIcon::PointingHand);}
            let opacity=smoothstep(BAR_H_MIN,CLICK_BAR.1,w.min(h));
            let size=if side {Vec2::new(3.0,28.0)}else{Vec2::new(28.0,3.0)};
            painter.rect_filled(Rect::from_center_size(panel.center(),size),1.5,paint::alpha(theme::WHITE,0.75*opacity));
        }

        // 内容只随形体「揭开」：不缩放，按面板裁剪，到 55% 才开始淡入
        let reveal = if self.open { smoothstep(0.50, 0.97, p) } else { smoothstep(0.55, 0.92, p) };
        self.reveal = reveal;
        let mut origin = self.content_origin(win)+offset;
        if bottom {origin.y=panel.top();}
        let clip = panel.intersect(win);
        let base = Card::new(ui, origin, clip);
        self.cursor_local = env.cursor.map(|p| base.to_local(p));

        let mut top_bar_notice=None;
        let banner=!self.compact_notices()&&self.notice.is_some()&&!self.open;
        let restoring_lyrics=!self.open&&self.notice.is_none()&&self.island_lyrics_active()&&self.hud_notice.as_ref().is_some_and(|a|a.meeting.is_some()||a.source!=crate::extras::AlertSource::Internal);
        let fading_hud=!self.compact_notices()&&!self.open&&self.hud_notice.as_ref().is_some_and(|a|a.is_hud())&&(banner||self.hud_alpha>0.003);
        if fading_hud {
            let from=if self.taskbar_lane.is_some() && self.island_lyrics_active() {self.lyric_bar_width()}else{self.resident.target.width};let to=HUD_W+self.pet_space();
            let width_progress=if (to-from).abs()<1.0 {if banner{1.0}else{0.0}}else{((self.w.pos-from)/(to-from)).clamp(0.0,1.0)};
            let (opacity,header_opacity)=if banner {(self.hud_alpha*smoothstep(0.45,0.85,width_progress),1.0-smoothstep(0.05,0.40,width_progress))}
                else {(self.hud_alpha*smoothstep(0.20,0.60,width_progress),1.0-smoothstep(0.05,0.25,width_progress))};
            if !minimal_pill||pc>0.0 {self.resident_header(&base.faded(header_opacity),panel,cx,pc,reveal,env,resident_day.as_ref(),&mut cmds);}
            if let Some(a)=self.hud_notice.clone(){
                let clip=panel.intersect(ui.max_rect());
                let interactive=opacity>=0.85 && banner;
                let overlay=Card::new(ui,panel.min+Vec2::new(self.pet_space(),0.0),clip).faded(opacity);
                let overlay=if interactive {overlay}else{overlay.ghost()};
                if interactive && a.title=="系统音量" {top_bar_notice=Some(clip);}
                self.draw_notice(&overlay,panel,&a,&mut cmds,env);
            }
        }else if banner {
            if let Some(a)=self.notice.clone(){
                let clip=panel.intersect(ui.max_rect());
                top_bar_notice=Some(clip);
                self.draw_notice(&Card::new(ui,panel.min+Vec2::new(self.pet_space(),0.0),clip),panel,&a,&mut cmds,env);
            }
        }else if !plugin_notice_detail && (!minimal_pill || pc > 0.0) {
            self.resident_header(&base, panel, cx, if restoring_lyrics{0.0}else{pc}, reveal, env, resident_day.as_ref(), &mut cmds);
        }
        if let Some(rect)=notice_rect {
            let c=Card::new(ui,rect.min,rect.intersect(ui.max_rect()));
            if let Some(a)=self.hud_notice.clone() {
                let opacity=self.hud_alpha*smoothstep(0.45,0.95,self.notice_width.pos/44.0);
                let interactive=self.notice.is_some()&&opacity>=0.85;
                let c=c.faded(opacity);let c=if interactive {c}else{c.ghost()};
                if a.source!=crate::extras::AlertSource::Internal {
                    paint::bell(&c.scaled(18.0,15.0,0.85),18.0,15.0,theme::WHITE,paint::bell_swing(self.t-a.at));
                    c.circle(22.0,10.5,2.0,Color32::from_rgb(255,72,72));
                }else{crate::extras::notice_badge(&c,18.0,15.0,&a);}
                let button=crate::quota_ui::bar_tooltip(c.hit(0.0,0.0,36.0,BAR_H,"notice-badge"),format!("{}\n{}",a.display_title(),a.display_body()));
                if interactive {top_bar_notice=Some(button.interact_rect);}
                if button.clicked(){
                    if let Some(kind)=a.health(){
                        self.touch_consume_notice_click();
                        self.confirm_health_reminder(kind);
                    }else{self.notice_details=!self.notice_details;}
                }
            }else if let Some(at)=self.notification_bell(){
                paint::bell(&c.scaled(20.0,14.0,1.2),20.0,14.0,theme::WHITE,paint::bell_swing(self.t-at));
                c.circle(24.0,9.5,2.0,Color32::from_rgb(255,72,72));
                if self.module_on(MAIL_PAGE) {
                    let button=c.hit(6.0,0.0,28.0,30.0,"bell-mail");
                    top_bar_notice=Some(button.interact_rect);
                    if button.clicked(){self.show_page(MAIL_PAGE);}
                }
            }
        }
        if let Some(rect)=messenger_rect {
            let from=crate::skin_paint::shape_count(&ctx,layer);
            let c=Card::new(ui,rect.min,rect.intersect(ui.max_rect()));
            if outside_badge.is_some() {
                let c=c.scaled(0.0,0.0,appear);
                self.draw_unread_capsule(&ctx,&c,rect,env.cursor,&mut cmds);
            }else{
                let horizontal=!(self.side() && self.notice.is_none());
                let scale=self.messenger_stack_appear();
                self.draw_unread_stack(&c.scaled(0.0,0.0,scale).faded(scale),horizontal,&mut cmds);
            }
            keep_colors.push((from,crate::skin_paint::shape_count(&ctx,layer)));
        }
        let notice_details=self.notice_details_rect(notice_rect);
        if let Some(rect)=notice_details {
            let radius=if self.hud_notice.as_ref().is_some_and(|a|a.meeting.is_some()){14.0}else{10.0};
            let from=crate::skin_paint::shape_count(&ctx,layer);
            shape::shadow(&painter,rect,0.0,0.0,radius,0.5*shadow_k);
            painter.rect_filled(rect,radius,self.island_overlay_fill());
            if glass_skin {
                painter.rect_stroke(rect,radius,egui::Stroke::new(1.0_f32,self.glass_rim()),egui::StrokeKind::Inside);
            }
            keep_colors.push((from,crate::skin_paint::shape_count(&ctx,layer)));
            self.draw_notice(&Card::new(ui,rect.min,rect.intersect(ui.max_rect())),rect,&self.hud_notice.clone().unwrap(),&mut cmds,env);
            if ctx.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|p|!rect.contains(p)&&!notice_rect.is_some_and(|r|r.contains(p)))){self.notice_details=false;}
        }
        if self.office.meeting.is_some() && self.notice.is_none() && self.hud_alpha<0.01 && !minimal_pill && !minimal_strip && pc<0.3 {
            self.draw_meeting_line(&painter.with_clip_rect(win),panel,radius,1.0-smoothstep(0.0,0.3,pc),crate::calendar_ui::calendar_now(env));
        }
        let pet_alpha=self.pet_a*(1.0-smoothstep(0.0,0.3,pc));
        if pet_alpha>0.004 && !minimal_pill {
            let y=(h.min(self.base_size().1)-BAR_H).max(0.0)/2.0;
            // 吉祥物跟随皮肤换色：浅色底上变成深色版本，保持清晰。
            self.pet.draw(&base.scaled(cx-origin.x,15.0,pet_fit).shifted(0.0,y).faded(pet_alpha),cx-origin.x+self.resident.position(bar::PET),self.t,palette);
        }
        let previous_scroll=self.content_scroll.take();
        self.todo_input_rect = None;
        #[cfg(feature="sdk-js")]
        if !was_open && self.open && self.pinned_return_page.is_some() {
            self.hover_open_area = Some(hit.translate(-win.center().to_vec2()));
        }
        let mut page_transition=false;
        #[cfg(feature="sdk-js")]
        {self.plugin_form_focused=false;self.plugin_canvas_frame=None;}
        if plugin_notice_detail {
            #[cfg(windows)]
            if self.open && reveal > 0.6 {
                self.draw_plugin_notice_detail(&base, &mut cmds);
            }
        } else if reveal > 0.004 && !banner && !restoring_lyrics {
            let c = base.shifted(0.0, (1.0 - reveal) * -5.0).faded(reveal);
            let c = if reveal < 0.6 { c.ghost() } else { c };
            if self.drag_departing {
                let c=c.ghost().faded(self.drag_a);
                if self.page==OFFICE_PAGE {self.office_drop_overlay(&c);} else {self.drag_overlay(&c);}
            } else if self.calendar.draft.is_some() || self.task_dialog.is_some() {
                let form=self.form_shift();
                let editor=c.shifted(form.x,form.y);
                if self.page==OFFICE_PAGE {
                    // 在工作台里改内容时，原来的画面留在后面，表单浮在中间。
                    self.panel_body(&c.ghost().faded(0.22),env,&mut Vec::new());
                    self.office_sheet(&editor);
                }
                if self.calendar.draft.is_some(){self.draw_calendar_editor(&editor);}else{self.draw_task_editor(&editor);}
            }else{page_transition=self.panel_body(&c, env, &mut cmds);}
            self.draw_hold_open(&c.shifted(self.page_width.pos-PW,0.0));
            if !self.toast_below {self.toast_layer(&c,if self.page==OFFICE_PAGE {self.settings.office_size.height()-58.0}else{106.0});}
        }
        // 岛下的确认提示使用独立裁剪区域，收起时跟随岛体下沿。
        let floating_toast=if self.toast_below && self.toast.is_some() {
            // 侧边停靠：提示出现在胶囊正下方，靠边时向内挪，保证完整显示。
            let toast_origin=if side {
                let center=if dock==model::Dock::Left {panel.center().x.max(win.left()+90.0)} else {panel.center().x.min(win.right()-90.0)};
                Pos2::new(center-self.page_width.pos/2.0,panel.top())
            } else if let Some(lane)=self.taskbar_lane {
                // 胶囊在任务栏里，提示放到任务栏上方，靠屏幕边时向内挪。
                let bounds=self.screen.map_or(win,|screen|screen.intersect(win));
                let (low,high)=(bounds.left()+176.0,bounds.right()-176.0);
                let center=if low<=high {panel.center().x.clamp(low,high)}else{bounds.center().x};
                Pos2::new(center-self.page_width.pos/2.0,panel.top().min(win.bottom()-lane.height))
            } else {origin};
            let from=crate::skin_paint::shape_count(&ctx,layer);
            let toast=self.toast_layer(&Card::new(ui,toast_origin,win),if bottom {-36.0}else{h+8.0});
            // 提示有自己的底色，不跟着任务栏取色。
            if embed>0.5 {keep_colors.push((from,crate::skin_paint::shape_count(&ctx,layer)));}
            toast
        }else{None};
        if reveal > 0.9 && self.page == TODO_PAGE && self.page_e() > 0.25 {
            if let Some(rect) = self.todo_input_rect {
                self.input_field(ui, rect, &mut cmds);
            } else if self.editing.is_some() {
                self.todo_input_focused = false;
            }
        }

        if !plugin_notice_detail && self.office.typing && self.page==OFFICE_PAGE && self.open && reveal>0.9 && self.page_e()>0.25 {self.office_input(ui,origin,&mut cmds);}
        if !plugin_notice_detail && self.task_dialog.is_some() && reveal>0.9 {self.task_editor_inputs(ui,origin+self.form_shift(),&mut cmds);}
        if !plugin_notice_detail && self.calendar.draft.is_some() && reveal>0.9 {self.calendar_editor_inputs(ui,origin+self.form_shift(),&mut cmds);}
        // 收起状态轻点的通用展开放在界面处理之后：常驻天气/系统性能等图标点击已在界面里展开对应页，不会被这里改走第一页。
        self.touch_finish_open_tap();
        if click_open && !self.open && !hotkey_closed && !on_notice {
            self.hover_lock=false;
            self.leave_since=None;
            self.expand_page();
            ctx.request_repaint();
        }

        // ---------- 输出 ----------
        let rel = |r: Rect| r.translate(-win.min.to_vec2());
        let mut region = if side {
            // 侧边：面板从边缘滑出，区域包含肩部（沿边缘上下）与外侧阴影，并一直延伸到屏幕边缘。
            let r=if p > 0.02 || self.open {
                let height=self.expanded_height().max(self.h.pos)*1.08+FLARE*2.0+24.0;
                self.island_rect(win,self.panel_width().max(self.w.pos)+20.0,height).union(panel.expand(20.0))
            } else {
                let (bw,bh)=self.base_size();
                self.island_rect(win,bw*SWELL.1+14.0,bh*SWELL.0+FLARE+16.0).union(panel.expand(12.0))
            };
            if dock==model::Dock::Left {Rect::from_min_max(Pos2::new(win.left(),r.top()),r.max)} else {Rect::from_min_max(r.min,Pos2::new(win.right(),r.bottom()))}
        } else if p > 0.02 || self.open {
            let height=self.expanded_height().max(self.h.pos)*1.08+16.0;
            // 常驻条比展开面板宽时（比如开了综合监测），展开开头和收起末尾岛还比面板宽；
            // 窗口区域按当前岛宽取大，否则两侧会被系统按面板宽度直接切掉。
            Rect::from_center_size(Pos2::new(cx, top + height/2.0), Vec2::new(self.panel_width().max(self.w.pos) + FLARE * 2.0 + 56.0, height))
        } else {
            let (bw, bh) = self.base_size();
            Rect::from_center_size(Pos2::new(cx, top + (bh * SWELL.1 + 12.0) / 2.0), Vec2::new(bw * SWELL.0 + 24.0, bh * SWELL.1 + 12.0))
        };
        region=orient(region);
        if click_strip && !self.open {region=panel;}
        if !self.open {self.nav_hold=None;}
        let nav_hold=self.nav_hold.map(|(_,at)|Rect::from_center_size(at,Vec2::splat((NAV_ARROW_HIT_RADIUS+4.0)*2.0)));
        if let Some(r)=nav_hold {region=region.union(r);}
        // 拿起放大、甩动拉伸以及加深的投影都要留在窗口区域内，否则两端会被系统裁掉。
        if self.drag_lift.pos.abs()>0.005 || self.drag_stretch.pos.abs()>0.001 {region=region.union(panel.expand2(Vec2::new(18.0,22.0)));}
        if let Some(r)=center_guide {region=region.union(r);}
        if message_light {region=region.union(crate::message_light::bounds(body));}
        if let Some(r)=messenger_rect{region=region.union(r.expand(5.0));}
        if let Some(rect)=notice_shape {region=region.union(rect.expand2(Vec2::new(12.0,8.0)));}
        if let Some(rect)=notice_details {region=region.union(rect.expand(12.0));}
        // 任务栏面板上移时，原生窗口下沿跟随面板，留出阴影。原位只跟踪悬停，让鼠标能重新进入面板。
        if pill && bottom {
            region.max.y=if self.open && self.taskbar_lane.is_some() {panel.bottom()+PILL_GAP}else{win.bottom()};
        } else if pill && !side {region.min.y=region.min.y.min(win.top());}
        // 浅色皮肤：把这一帧岛体内容统一换成皮肤配色。
        if let Some(palette)=palette {
            let end=crate::skin_paint::shape_count(&ctx,layer);
            let mut ranges=Vec::new();let mut at=content_from;
            keep_colors.sort();
            for (from,to) in keep_colors {if from>at {ranges.push((at,from));} at=at.max(to);}
            if end>at {ranges.push((at,end));}
            crate::skin_paint::recolor_layer(&ctx,layer,&ranges,&palette);
        }
        // 原生裁剪还需包含悬停提示；只扩大绘制区域，保持桌面点击穿透。
        let mut tooltips=Vec::new();
        ctx.memory(|memory|{
            for layer in memory.areas().visible_layer_ids() {
                if layer.order==egui::Order::Tooltip {
                    if let Some(rect)=memory.area_rect(layer.id){region=region.union(rect.expand(12.0));tooltips.push(rect);}
                }
            }
        });
        // 原生模糊与窗口裁剪共用岛体和浮层的绘制轮廓。
        let outlines=||{
            let outline=|r:Rect,flare:f32,flare_h:f32,radius:f32| if pill {GlassShape::Round(rel(r),radius.min(r.height().min(r.width())*0.5))}
                else if dock!=model::Dock::Top {GlassShape::Docked{rect:rel(r),dock,flare,flare_h,radius}} else {GlassShape::Notch{rect:rel(r),flare,flare_h,radius}};
            let mut shapes=vec![outline(body,flare,flare_h,radius)];
            if let Some(r)=outside_badge{shapes.push(GlassShape::Round(rel(r),r.width()/2.0));}
            if let Some(r)=notice_details {
                let radius=if self.hud_notice.as_ref().is_some_and(|a|a.meeting.is_some()){14.0}else{10.0};
                shapes.push(GlassShape::Round(rel(r),radius));
            }
            if let Some(r)=floating_toast {shapes.push(GlassShape::Round(rel(r),11.0));}
            shapes.extend(tooltips.iter().map(|r|GlassShape::Round(rel(*r),6.0)));
            shapes
        };
        // 常驻条两端的动画留白不能盖住相邻窗口按钮。
        let resident_clip=(!self.open && (click_strip || !side && !minimal_strip) && pc<=0.1 && lifted<0.001 && self.drag_stretch.pos.abs()<=0.001 && !self.drag_hot
            && self.w.settled(self.panel_width()) && self.h.settled(self.expanded_height()) && center_guide.is_none() && !message_light && self.shelf_menu_rect.is_none()).then(&outlines);
        let glass_region=(glass_skin && self.settings.glass_blur || env.opaque_surface)
            .then(||resident_clip.clone().unwrap_or_else(outlines));
        self.update_position_drag(&ctx,env,dt);
        let water_view_transition = self.open && self.page == WATER_PAGE && self.subpage.is_none() && !self.sit_mode
            // 点击在本帧推进弹簧之后处理，先识别尚未同步的目标。
            && (self.water_view_t.target != self.water_view as f32 || !self.water_view_t.settled(1.0));
        let scrolling=previous_scroll.zip(self.content_scroll).is_some_and(|((old_id,old_y),(id,y))| old_id==id && old_y!=y);
        let resizing=self.taskbar_lane.is_some() && !self.taskbar_lift.settled(1.0) || !self.w.settled(self.panel_width()) || !self.h.settled(self.expanded_height());
        #[cfg(windows)]
        let shelf_visible=matches!(self.smart_shelf,crate::shelf_smart::SmartShelf::Idle);
        #[cfg(not(windows))]
        let shelf_visible=true;
        let shelf_scrolling=shelf_visible && self.open && self.page==3 && self.shelf_tab==0 && !self.shelf.items.is_empty()
            && (self.shelf_scroll.target!=self.shelf_first as f32 || !self.shelf_scroll.settled(1.0)
                || self.shelf_x.values().any(|s|!s.settled(68.0)));
        let pet_fading=self.pet_a>0.001 && self.pet_a<0.999;
        let resident_moving=!self.resident.settled();
        let closing_tail=!self.open && (resident_moving || (!minimal_pill && pet_fading));
        let control_transition=self.open && match self.page {
            FOCUS_PAGE => !self.reset_spin.settled(1.0),
            WATER_PAGE => !self.water_ring.settled(1.0) || !self.sit_view_t.settled(1.0)
                || !self.remind_t.settled(1.0) || !self.sit_t.settled(1.0),
            TODO_PAGE => !self.todo_pop.settled(1.0),
            _ => false,
        };
        let interactive_transition=closing_tail || message_light || (self.hold_slot>0.0 && self.hold_slot<1.0) || resizing || page_transition || scrolling || shelf_scrolling || water_view_transition
            || self.position_drag.is_some() || self.drag_glide.is_some() || !self.drag_lift.settled(1.0) || !self.drag_stretch.settled(1.0)
            || self.center_guide>0.002 || self.center_lock_a>0.002 || self.t-self.center_lock_at<CENTER_SWEEP
            || (self.drag_a > 0.001 && self.drag_a < 0.999) || control_transition || self.follow.minimal();
        let transitioning = interactive_transition
            || self.page_e() < 0.7
            || self.dots.iter().any(|d| !d.settled(16.0))
            || self.hover_since.is_some() && !self.open
            || self.leave_since.is_some()
            || self.drag_hot
            || pet_fading || resident_moving
            || self.toast.is_some()
            || self.notification_bell().is_some_and(|at|self.t-at<0.95)
            || self.notice.as_ref().is_some_and(|a|a.source!=crate::extras::AlertSource::Internal&&self.t-a.at<0.95)
            || self.hud_alpha > 0.003 && self.hud_alpha < 0.997
            || !self.notice_width.settled(1.0);
        let pet_visible=self.pet_a>0.01 && !self.open && !minimal_pill;
        let ambient=!self.glassy() && self.effective_skin()==model::Skin::Fluid && self.fluid.animating() || self.pomo.running && (self.open && self.page==1 || !self.open && !minimal_pill && self.notice.is_none() && bar::animations_enabled())
            || self.media.playing && (self.open && self.page==0 || !self.open && !minimal_pill && self.notice.is_none() && self.media.is_music())
            || self.notice.as_ref().is_some_and(|notice|notice.meeting.is_some())
            || self.wireless_animating();
        // 验证器页：动态码与进度条都按真实时钟算，需要 60fps 重绘，
        // 切换窗口的时刻才不会被一帧 33ms 的节奏拖后。
        let twofa_ticking=self.open && self.page==TWOFA_PAGE && !self.twofa.accounts.is_empty();
        #[cfg(feature="sdk-js")]
        let (canvas_animating, canvas_scroll, canvas_repaint) = self.plugin_canvas_frame.as_ref().map_or(
            (false,None,None),
            |(_, frame)| (frame.canvas_animating,frame.canvas_scroll,frame.canvas_repaint),
        );
        #[cfg(not(feature="sdk-js"))]
        let (canvas_animating, canvas_scroll, canvas_repaint) = (false,None,None);
        #[cfg(feature="sdk-js")]
        let (pinned_repaint, pinned_animating, pinned_animation_ended) = {
            let active = self.pinned_frame.animating;
            let ended = std::mem::replace(&mut self.pinned_was_animating, active) && !active;
            (self.pinned_frame.repaint_after, active, ended)
        };
        #[cfg(not(feature="sdk-js"))]
        let (pinned_repaint, pinned_animating, pinned_animation_ended) = (None,false,false);
// 雨丝落得快，跟着屏幕刷新走才连贯。
        let rain_motion=surface_motion && skin==model::Skin::Rain;
        let animating=transitioning || ambient || surface_motion || canvas_animating || twofa_ticking || pinned_animating || pet_visible && self.pet.state!=PetState::Sleeping;
        // 交互形变随屏刷新，背景内容按各自节奏更新；验证器页按真实时钟走 60 帧。
        let repaint_after=if twofa_ticking {Duration::from_secs_f64(1.0/60.0)}
            else if interactive_transition {env.interaction_interval}
            else if transitioning {crate::display_layout::DEFAULT_INTERACTION_INTERVAL}
            else if rain_motion {crate::weather_skin::frame_interval(env.interaction_interval)}
            else if ambient || surface_motion && (inside || self.open) {Duration::from_secs_f64(1.0/30.0)}
            else if surface_motion {Duration::from_millis(50)}
            else {Duration::from_secs_f64(if pet_visible{if self.pet.state==PetState::Sleeping{0.1}else{0.05}}else{1.0})};
        let repaint_after=repaint_after
            .min(hover_wait.map_or(Duration::MAX,Duration::from_secs_f64))
            .min(canvas_repaint.unwrap_or(std::time::Duration::MAX))
            .min(pinned_repaint.unwrap_or(std::time::Duration::MAX));
        let repaint_after=if self.open && self.page==TIME_ISLAND_PAGE {
            repaint_after.min(self.time_island.repaint_after.unwrap_or(Duration::MAX))
        } else { repaint_after };
        #[cfg(feature="sdk-js")]
        let repaint_after=if pet_visible {
            repaint_after.min(self.pet.body_frame_delay().unwrap_or(std::time::Duration::MAX))
        } else { repaint_after };
        #[cfg(feature="sdk-js")]
        let repaint_after=if self.plugins.has_queued_status_action() {
            repaint_after.min(Duration::from_millis(32))
        } else { repaint_after };
        cmds.append(&mut self.pending);
        let next_hit=if click_strip && !self.open {panel}
            else if side {self.side_hit_rect(win,self.progress(),self.page_height.pos).translate(offset)} else {orient(self.hit_rect(cx,top,self.progress()))};
        #[cfg(feature="sdk-js")]
        if page_before!=self.page || !self.open || self.page<PAGE_NAMES.len()
            || self.status_values_blocked(env) {
            crate::plugin_status_ui::clear_sensitive_reveal(&ctx);
        }
        if page_before!=self.page && self.open {
            let previous=self.page_scroll_area.map_or(hit,|area|hit.union(area));
            // 滚轮续翻的空白带按最终页边界计算，点击区域则跟随当前画面。
            let next_hit=if side {self.side_hit_rect(win,self.progress(),self.expanded_height()).translate(offset)}else{next_hit};
            // 保留缩短一侧原有的整段宽度。和新页重叠一点，避免在边缘来回挪动时误收起。
            self.page_scroll_area=env.cursor.filter(|&c|previous.contains(c)).and_then(|c|{
                let mut band=previous;
                if previous.bottom()>next_hit.bottom() && c.y>=next_hit.bottom()-PAGE_EDGE_OVERLAP {
                    band.min.y=next_hit.bottom()-PAGE_EDGE_OVERLAP;
                } else if previous.top()<next_hit.top() && c.y<=next_hit.top()+PAGE_EDGE_OVERLAP {
                    band.max.y=next_hit.top()+PAGE_EDGE_OVERLAP;
                } else if previous.right()>next_hit.right() && c.x>=next_hit.right()-PAGE_EDGE_OVERLAP {
                    band.min.x=next_hit.right()-PAGE_EDGE_OVERLAP;
                } else if previous.left()<next_hit.left() && c.x<=next_hit.left()+PAGE_EDGE_OVERLAP {
                    band.max.x=next_hit.left()+PAGE_EDGE_OVERLAP;
                } else {
                    return None;
                }
                Some(band)
            });
        }
        // 滚动和翻页期间推迟收紧；常驻插件在固定范围内播放时仍可使用紧凑外框。
        let geometry_transitioning = resizing || message_light || scrolling || shelf_scrolling
            || !self.notice_width.settled(1.0) || !self.resident.settled()
            || !self.drag_lift.settled(1.0) || !self.drag_stretch.settled(1.0)
            || self.position_drag.is_some() || self.drag_glide.is_some() || self.drag_hot
            || self.hover_since.is_some() && !self.open || self.leave_since.is_some() || page_transition;
        let editing = self.is_editing();
        #[cfg(feature="sdk-js")]
        let editing = editing || self.plugin_keyboard.is_some() && self.open;
        let drop_approach = || if side {self.island_rect(win,self.panel_width(),self.expanded_height()).translate(offset)}
            else {orient(Rect::from_min_size(Pos2::new(cx-self.panel_width()/2.0,top),Vec2::new(self.panel_width(),96.0)))};
        let shelf_drop_zone = || self.settings.visible_pages[3].then(|| rel(
            if side {self.side_hit_rect(win,self.progress(),self.page_height.pos).translate(offset)} else {drop_approach()}
        ));
        #[cfg(all(windows, feature="sdk-js"))]
        let file_drop_zone = if self.launcher_drop_page(env).is_some() {
            Some(rel(panel.union(drop_approach()).intersect(win)))
        } else {
            self.active_file_drop(env).map(|_| rel(panel.intersect(win))).or_else(shelf_drop_zone)
        };
        #[cfg(not(all(windows, feature="sdk-js")))]
        let file_drop_zone = shelf_drop_zone();
        FrameOut {
            geometry_transitioning,
            region: rel(floating_toast.into_iter().chain(self.shelf_menu_rect.map(|r|r.union(r + ctx.style().visuals.popup_shadow.margin()).expand(1.0 / ctx.pixels_per_point()))).fold(region,Rect::union).intersect(ui.max_rect())),
            // 换屏淡出、淡入时细线随不透明度消失，系统模糊底板不能单独留在原处。
            glass: glass_region.filter(|_| alpha >= 0.5),
            handoff_hidden: env.opaque_surface && alpha < 0.5,
            blur: glass_skin && self.settings.glass_blur && embed < 0.5,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_layer,
            resident_clip,
            hit: rel(nav_hold.map_or(next_hit,|r|next_hit.union(r))),
            page_scroll_area:self.page_scroll_area.or(canvas_scroll).map(rel),
            strip_hover_area:strip_hover_area.filter(|_|minimal_strip && !self.open).map(rel),
            watch_outside_hover:opening_area_hovered && !inside || self.open && (over_bridge || self.t<self.touch_hold_until || self.t<self.touch_recent_until),
            click_through: minimal_strip && !click_strip && !self.open && self.position_drag.is_none(),
            notice_hit:notice_shape.into_iter().chain(notice_details).chain(messenger_rect).chain(self.shelf_menu_rect).reduce(|a,b|a.union(b)).map(rel),
            top_bar_notice:top_bar_notice.into_iter().chain(notice_details.map(|r|r.intersect(ui.max_rect()))).filter(|r|r.is_positive()).reduce(|a,b|a.union(b)).map(rel),
            file_drop_zone,
            expanded: self.open,
            editing,
            animating,
            page_transition,
            water_view_transition,
            // 常驻动画按环境帧交付，结束时交付一次完整的最终画面。
            interactive_transition:interactive_transition || rain_motion || canvas_animating || pinned_animation_ended,
            #[cfg(feature="sdk-js")]
            plugin_action_changed:self.plugins.take_action_update(),
            #[cfg(not(feature="sdk-js"))]
            plugin_action_changed:false,
            repaint_after,
            cmds,
        }
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn current_status_page_id(&self) -> Option<&str> {
        self.status_pages.get(self.page.checked_sub(PAGE_NAMES.len())?).map(|(id, _)| id.as_str())
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn launcher_page(&self) -> Option<&str> {
        self.current_status_page_id().filter(|id| self.plugins.accepts_launch_app_drop(id))
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn plugin_drop_available(&self, env: &Env) -> bool {
        !self.is_editing() && self.position_drag.is_none() && self.drag_glide.is_none()
            && !self.plugin_notice_detail_open() && !env.screen_locked && !env.fullscreen_hidden
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn launcher_drop_page(&self, env: &Env) -> Option<&str> {
        self.launcher_page().filter(|_| self.plugin_drop_available(env))
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn active_file_drop(&self, env: &Env) -> Option<&str> {
        if !self.open || self.reveal <= 0.95 || self.drag_hot || self.drag_departing
            || !self.plugin_drop_available(env)
            || self.page_from != self.page && self.page_e() < PAGE_TURN_DURATION
        {
            return None;
        }
        self.current_status_page_id().filter(|id| self.plugins.file_drop_spec(id).is_some())
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn file_drop_panel(&self, win: Rect) -> Rect {
        let panel = self.island_rect(win, self.w.pos, self.h.pos);
        panel.translate(self.bar_parts(win, panel).0).intersect(win)
    }

    fn hit_rect(&self, cx: f32, top: f32, p: f32) -> Rect {
        let r=self.hit_rect_base(cx,top,p);
        // 胶囊离屏幕顶边有一段空隙：把光标推到屏幕最顶端也要能唤出岛。
        if self.pill() {
            // 收起时一直延伸到屏幕边，展开后让出任务栏上的按钮。
            let gap=if self.open {PILL_GAP}else{self.side_gap()};
            Rect::from_min_max(Pos2::new(r.left(),r.top()-gap),r.max)
        } else {r}
    }

    fn hit_rect_base(&self, cx: f32, top: f32, p: f32) -> Rect {
        if self.effective_minimal() && !self.open {
            let (width,height)=self.base_size();
            let width=self.w.pos.min(width);
            let height=self.h.pos.min(height);
            Rect::from_min_size(Pos2::new(cx-width/2.0,top),Vec2::new(width,height))
        } else if self.notice.is_some()&&!self.compact_notices()&&!self.open {
            let (w,h)=self.base_size();Rect::from_min_size(Pos2::new(cx-(w+8.0)/2.0,top),Vec2::new(w+8.0,h+6.0))
        } else if p > 0.04 || self.open {
            let width = self.panel_width();
            Rect::from_min_size(Pos2::new(cx - width / 2.0 - 4.0, top), Vec2::new(width + 8.0, self.expanded_height() + 2.0))
        } else {
            let (bw,bh)=self.base_size();
            // 任务栏里的胶囊有一端固定，胀大时中心会移动，命中区要跟着变宽，否则停在固定端的鼠标会反复进出。
            let max_w=if self.taskbar_lane.is_some() {bw*SWELL.0}else{bw};
            let (hit_w,hit_h)=(self.w.pos.min(max_w),bh+4.0);
            Rect::from_min_size(Pos2::new(cx-hit_w/2.0,top),Vec2::new(hit_w,hit_h))
        }
    }

    /// 展开后未读胶囊的出现程度：面板基本展开后从面板旁淡入。
    pub(crate) fn messenger_appear(&self)->f32 {
        if self.calendar.draft.is_some() || self.task_dialog.is_some(){return 0.0;}
        smoothstep(0.0,1.0,anim::clamp01((self.progress()-0.7)/0.3))
    }
    fn messenger_stack_appear(&self)->f32 {1.0-smoothstep(0.04,0.30,self.progress())}
    /// 同一来源有多个账号时给图标编号（1、2…）；只有一个账号不编号。
    pub(crate) fn unread_tag(&self,i:usize)->Option<usize>{
        let unread=self.pending_messengers.get(i)?;let source=unread.source;
        if unread.unidentified(){return None;}
        if source==Messenger::Qq && !self.qq_order.is_empty(){
            return self.qq_order.iter().position(|u|u==unread).map(|i|i+1);
        }
        let known=|u:&&Unread|u.source==source && (!source.adapter().keep_unidentified || u.pid!=0);
        let same=self.pending_messengers.iter().filter(known).count();
        (same>1).then(||self.pending_messengers[..=i].iter().filter(known).count())
    }
    fn unread_id(&self,i:usize)->String{
        let name=self.pending_messengers[i].source.name();
        let n=self.pending_messengers[..=i].iter().filter(|u|u.source==self.pending_messengers[i].source).count();
        if n>1{format!("{name}{n}")}else{name.to_string()}
    }
    /// 展开胶囊高度：一个是圆，两个是短胶囊，三个及以上与面板等高（多出的滚动）。
    fn unread_capsule_height(&self,panel_h:f32)->f32 {
        let n=self.unread_count();
        if n>=3 {panel_h} else {4.0+UNREAD_SLOT*n as f32}
    }
    pub(crate) fn unread_top_inset(&self)->f32 {if self.dock()==model::Dock::Top {UNREAD_GAP}else{0.0}}
    fn unread_slot(&self,height:f32)->f32 {
        if self.unread_count()>=3 {(height-4.0)/3.0} else {UNREAD_SLOT}
    }
    fn focus_completion_visible(&self)->bool {
        self.open && self.pomo.completion_pending && self.settings.notifications && !self.fullscreen_hidden
    }
    fn unread_count(&self)->usize {
        let count=if self.office_protecting() {0}else{self.pending_messengers.len()}+self.health_badges().len()+usize::from(self.focus_completion_visible());
        #[cfg(windows)]
        let count=count+self.plugin_notice_ui.item_count();
        count
    }
    /// 收起时叠放的来源图标，每个客户端各占一个。
    fn unread_sources(&self)->Vec<Messenger>{
        let mut sources=Vec::new();
        if self.office_protecting() {return sources;}
        for u in &self.pending_messengers {if !sources.contains(&u.source){sources.push(u.source);}}
        sources
    }
    fn unread_icon_count(&self)->usize {
        let icons=self.unread_sources().len()+self.health_badges().len();
        #[cfg(windows)]
        let icons=icons+self.plugin_notice_ui.collapsed_count();
        icons
    }
    /// 任务栏空位里多个图标会挤掉常驻内容，占到四分之一以上就合成一个图标加数字。
    fn unread_merged(&self)->bool {
        let icons=self.unread_icon_count();
        icons>1 && self.taskbar_lane.is_some_and(|lane|32.0+unread_step(true)*(icons as f32-1.0)>lane.width*0.25)
    }
    /// 收起时叠放区沿胶囊方向的长度。
    fn unread_stack_len(&self,horizontal:bool)->f32 {
        let icons=self.unread_icon_count() as f32;
        if icons==0.0 {0.0}else if horizontal && self.unread_merged() {32.0}else{32.0+unread_step(horizontal)*(icons-1.0)}
    }

    pub(crate) fn resident_limit(&self)->f32 {
        let limit = if self.side() {
            self.screen.map_or(crate::side_dock::SIDE_H, |screen| screen.height().min(crate::side_dock::SIDE_H)) - 24.0
        } else {
            self.screen.map_or(self.horizontal_width, |screen| screen.width().min(self.horizontal_width)) - 32.0
        };
        let limit=self.taskbar_lane.map_or(limit,|lane|limit.min(lane.width));
        (limit - self.unread_stack_len(!self.side())).max(1.0)
    }

    /// 并入岛体的图标与主内容共用停靠中线；展开后独立显示的胶囊自行定位。
    fn bar_parts(&self,win:Rect,panel:Rect)->(Vec2,Option<Rect>,Option<Rect>) {
        let badge=self.messenger_badge_rect(win,panel);
        let notice=self.notice_rect(panel);
        let merged=badge.filter(|_|self.messenger_appear()<=0.02).into_iter().chain(notice);
        let body=merged.fold(panel,Rect::union);
        let bounds=self.screen.map_or(win,|screen|screen.intersect(win));
        let along=|center:f32,mid:f32,low:f32,high:f32|{
            let shift=center-mid;
            if low<=high {shift.clamp(low,high)}else{shift}
        };
        let offset=if self.side(){
            // 高面板展开时避开屏幕上下边缘，同时给肩部和阴影留空间。
            let margin=FLARE+4.0;
            let low=bounds.top()+margin-body.top();
            let high=bounds.bottom()-margin-body.bottom();
            let shift=if low<=high {along(win.center().y,body.center().y,low,high)}
                else {bounds.center().y-body.center().y};
            Vec2::new(0.0,shift)
        }else if body==panel && panel.width()<=2.0*crate::display_layout::ISLAND_HALF_EXTENT{
            Vec2::ZERO
        }else{
            Vec2::new(along(win.center().x,body.center().x,bounds.left()-body.left(),bounds.right()-body.right()),0.0)
        };
        let offset=if let Some(lane)=self.taskbar_lane {
            let slot=win.center().x+lane.body_center(body.width())-body.center().x;
            Vec2::new(lerp(slot,offset.x,anim::clamp01(self.taskbar_lift.pos)),offset.y)
        }else{offset};
        (offset,badge.map(|r|r.translate(offset)),notice.map(|r|r.translate(offset)))
    }

    pub(crate) fn messenger_badge_rect(&self,win:Rect,panel:Rect)->Option<Rect>{
        if self.unread_count()==0 || self.browser_minimal_active && !self.open {return None;}
        // 完整横幅已包含该来源图标。歌词模式和横幅收起后使用常驻入口。
        if !self.open && !self.compact_notices() && self.unread_count()==1 && self.pending_messengers.len()==1
            && self.notice.as_ref().and_then(|a|a.messenger())==self.pending_messengers.first().map(|u|u.source){return None;}
        let bounds=self.screen.map_or(win,|screen|screen.intersect(win));
        let appear=self.messenger_appear();
        if appear>0.02 {
            // 展开：贴在面板外侧、顶端对齐的竖向胶囊；顶部停靠和左停靠在右边，右停靠在左边。
            let full=self.island_rect(win,self.page_width.pos,self.page_height.pos);
            // 顶部停靠时面板贴着屏幕上沿，胶囊往下让一点，圆顶不会被屏幕边切掉。
            let inset=self.unread_top_inset();
            let height=self.unread_capsule_height(full.height()-inset);
            let left=self.dock()==model::Dock::Right || !self.side() && full.right()+UNREAD_GAP+UNREAD_W>bounds.right();
            // 胶囊在展开后的中心原地显现，避免跟着岛体边缘越过终点再弹回来。
            let cx=if left {full.left()-UNREAD_GAP-UNREAD_W/2.0}else{full.right()+UNREAD_GAP+UNREAD_W/2.0};
            let center=Pos2::new(cx,full.top()+inset+height/2.0);
            return Some(Rect::from_center_size(center,Vec2::new(UNREAD_W,height)*appear));
        }
        // 极简刘海：横幅照常弹出，收起后只留细线，未读不常挂在线条上；展开岛体时在面板旁出现。
        if self.effective_minimal(){return None;}
        let scale=self.messenger_stack_appear();
        if scale<0.02 || self.open && (self.calendar.draft.is_some() || self.task_dialog.is_some()){return None;}
        let side_column=self.side() && self.notice.is_none();
        let length=self.unread_stack_len(!side_column);
        if length==0.0{return None;}
        let (width,height)=if side_column {(32.0,length)}else{(length,BAR_H)};
        let (width,height)=(width*scale,height*scale);
        let (x,y)=if side_column {
            (panel.center().x-width/2.0,panel.bottom())
        }else{
            let right=panel.right()+self.notice_width.pos;
            let y=if self.notice.is_some() && !self.compact_notices(){panel.center().y-BAR_H/2.0}else{panel.top()};
            (if !self.side() || right+width<=bounds.right(){right}else{panel.left()-width},y)
        };
        Some(Rect::from_min_size(Pos2::new(x,y),Vec2::new(width,height)))
    }

    /// 展开后的未读胶囊：每个账号一个图标，点击跳到对应窗口；超过三个时滚轮翻看。
    fn draw_unread_capsule(&mut self,ctx:&egui::Context,c:&Card,rect:Rect,cursor:Option<Pos2>,cmds:&mut Vec<Cmd>){
        let n=self.unread_count();
        let height=rect.height()/c.s;
        let slot=self.unread_slot(height);
        let max_scroll=(n as f32-3.0).max(0.0)*slot;
        if max_scroll>0.0 && cursor.is_some_and(|p|rect.contains(p)) {
            let delta=ctx.input(|i|i.raw_scroll_delta.y);
            self.messenger_scroll-=delta*0.5;
        }
        self.messenger_scroll=self.messenger_scroll.clamp(0.0,max_scroll);
        let c=c.faded(self.messenger_appear());
        let inner=c.clipped(0.0,2.0,UNREAD_W,height-4.0);
        let x=UNREAD_W/2.0;
        let focus=usize::from(self.focus_completion_visible());
        if focus!=0 {
            let cy=2.0+slot*0.5-self.messenger_scroll;
            paint::stopwatch(&inner,x,cy,14.0,0.0,theme::WHITE);
            inner.circle(x+10.0,cy-9.0,2.6,Color32::from_rgb(255,59,48));
            let label=if self.pomo.phase==Phase::Rest {
                crate::tr!("专注时间到 · 点击确认", "Focus finished · Click to acknowledge")
            }else{crate::tr!("休息时间到 · 点击确认", "Break finished · Click to acknowledge")};
            let button=crate::quota_ui::bar_tooltip(inner.hit(0.0,cy-slot/2.0,UNREAD_W,slot,"focus-completion"),label.into());
            if button.clicked(){
                self.pomo.completion_pending=false;
                let is_focus=|alert:&Alert|alert.source==crate::extras::AlertSource::Internal && alert.page==FOCUS_PAGE;
                self.alerts.retain(|alert|!is_focus(alert));
                if self.notice.as_ref().is_some_and(is_focus) {
                    self.notice=None;
                }
            }
        }
        let mut dismiss=None;
        for i in 0..self.pending_messengers.len() {
            let u=self.pending_messengers[i];
            let cy=2.0+slot*((i+focus) as f32+0.5)-self.messenger_scroll;
            if cy< -slot || cy>height+slot {continue;}
            let scale=u.source.adapter().icon_scale;
            crate::extras::messenger_icon(&inner.scaled(x,cy,scale),x,cy,u.source);
            inner.circle(x+10.0,cy-9.0,2.6,Color32::from_rgb(255,72,72));
            let tag=self.unread_tag(i).map(|tag|tag.to_string()).or_else(||(u.unidentified()).then(||"?".to_string()));
            if let Some(tag)=tag{
                inner.circle(x+10.0,cy+8.5,6.0,Color32::from_gray(238));
                inner.centered_text(x+10.0,cy+8.5,&tag,8.5,W::Bold,Color32::from_gray(28),H::Center);
            }
            let name=if u.unidentified(){crate::tr!("{} · 账号未确认", "{} · Account unconfirmed";u.source.name())}
                else{match self.unread_tag(i){Some(n)=>crate::tr!("{} · 账号 {n}", "{} · Account {n}";u.source.name()),None=>u.source.name().to_string()}};
            let button=inner.hit(0.0,cy-slot/2.0,UNREAD_W,slot,self.unread_id(i)).on_hover_text(unread_hint(u,&name));
            if button.clicked(){cmds.push(Cmd::ViewMessenger(u));}
            if u.source.adapter().dismiss_unread && button.secondary_clicked(){dismiss=Some(u);}
        }
        let health=self.health_badges();
        let health_offset=focus+self.pending_messengers.len();
        #[cfg(windows)]
        self.draw_plugin_notice_capsule(&inner, health_offset+health.len(), slot, height, self.messenger_scroll, UNREAD_W, cmds);
        for (i,kind) in health.into_iter().enumerate() {
            let cy=2.0+slot*((health_offset+i) as f32+0.5)-self.messenger_scroll;
            if cy< -slot || cy>height+slot {continue;}
            kind.icon(&inner,x,cy,0.8);
            inner.circle(x+10.0,cy-9.0,2.6,Color32::from_rgb(255,59,48));
            let button=crate::quota_ui::bar_tooltip(inner.hit(0.0,cy-slot/2.0,UNREAD_W,slot,kind.id().to_string()),crate::tr!("{} · 点击确认，重新计时", "{} · Click to acknowledge and reset";kind.label()));
            if button.clicked(){
                self.touch_consume_notice_click();
                self.confirm_health_reminder(kind);
            }
        }
        if let Some(u)=dismiss{self.discard_unread(u);}
        if max_scroll>0.0 {
            // 还有没露出的图标：上下边缘各一条淡淡的指示。
            let ink=paint::alpha(theme::WHITE,0.35);
            if self.messenger_scroll>0.5 {c.fill(x-6.0,4.0,12.0,2.0,1.0,ink);}
            if self.messenger_scroll<max_scroll-0.5 {c.fill(x-6.0,height-6.0,12.0,2.0,1.0,ink);}
        }
    }

    /// 收起时的未读入口：每个来源一个图标加小红点（同一来源多个账号合成一个）。只有一条时点它直接跳转，多条时展开面板挑选。
    fn draw_unread_stack(&mut self,c:&Card,horizontal:bool,cmds:&mut Vec<Cmd>){
        let sources=self.unread_sources();
        let health=self.health_badges();
        if horizontal && self.unread_merged() {
            if let Some(source)=sources.first() {crate::extras::messenger_icon(&c.scaled(16.0,14.0,source.adapter().collapsed_icon_scale),16.0,14.0,*source);}
            else if let Some(kind)=health.first() {kind.icon(c,16.0,14.0,0.7);}
            else {paint::bell(c,16.0,14.0,theme::WHITE,0.0);}
            let total=self.unread_count();
            let text=if total>9 {"9+".to_owned()}else{total.to_string()};
            c.circle(25.0,8.0,6.0,Color32::from_rgb(255,59,48));
            c.centered_text(25.0,8.0,&text,8.0,W::Bold,Color32::WHITE,H::Center);
            if c.hit(0.0,0.0,32.0,BAR_H,"unread-merged").on_hover_text(crate::tr!("{total} 条未读 · 展开查看", "Unread: {total} · Expand to view";)).clicked() {self.reveal_unread();}
            return;
        }
        let count=self.pending_messengers.len();
        let icons=sources.len()+health.len();
        #[cfg(windows)]
        let icons=icons+self.plugin_notice_ui.collapsed_count();
        let step=unread_step(horizontal);
        let at=|k:usize|if horizontal {(16.0+step*k as f32,14.0)}else{(16.0,14.0+step*k as f32)};
        for k in 0..sources.len() {
            let (x,y)=at(k);
            let scale=sources[k].adapter().collapsed_icon_scale;
            crate::extras::messenger_icon(&c.scaled(x,y,scale),x,y,sources[k]);
        }
        for (i,kind) in health.iter().enumerate(){let (x,y)=at(sources.len()+i);kind.icon(c,x,y,0.7);}
        // 每个来源图标右上角一个小红点，不显示数字。
        for k in 0..sources.len()+health.len() {let (x,y)=at(k);c.circle(x+8.0,y-7.0,2.6,Color32::from_rgb(255,59,48));}
        let length=self.unread_stack_len(horizontal);
        let messenger_length=if icons==sources.len(){length}else{sources.len() as f32*step+if horizontal{5.0}else{3.0}};
        let (w,h)=if horizontal {(messenger_length,BAR_H)}else{(32.0,messenger_length)};
        if count==1 {
            let u=self.pending_messengers[0];
            let button=c.hit(0.0,0.0,w,h,u.source.name()).on_hover_text(unread_hint(u,u.source.name()));
            if button.clicked(){cmds.push(Cmd::ViewMessenger(u));}
            if u.source.adapter().dismiss_unread && button.secondary_clicked(){self.discard_unread(u);}
        }else if count>1 {
            let button=c.hit(0.0,0.0,w,h,"messenger-stack").on_hover_text(crate::tr!("{count} 条未读 · 展开挑选", "Unread: {count} · Expand to choose";));
            if button.clicked(){self.reveal_unread();}
        }
        #[cfg(windows)]
        self.draw_plugin_notice_stack(c,horizontal,sources.len()+health.len(),step,length,cmds);
        for (i,kind) in health.into_iter().enumerate() {
            let k=sources.len()+i;
            let (x,y)=at(k);
            let start=if k==0{0.0}else{(if horizontal{x}else{y})-step/2.0};
            let end=if k+1==icons{length}else{(if horizontal{x}else{y})+step/2.0};
            let button=if horizontal{c.hit(start,0.0,end-start,BAR_H,kind.id().to_string())}else{c.hit(0.0,start,32.0,end-start,kind.id().to_string())};
            if crate::quota_ui::bar_tooltip(button,crate::tr!("{} · 点击确认，重新计时", "{} · Click to acknowledge and reset";kind.label())).clicked(){
                self.touch_consume_notice_click();
                self.confirm_health_reminder(kind);
            }
        }
    }
    /// 展开面板，让旁边的未读胶囊露出来。
    pub(crate) fn reveal_unread(&mut self){
        self.notice=None;
        self.expand_page();
        self.forced_open_until=self.t+4.0;
    }
    fn notice_rect(&self,panel:Rect)->Option<Rect>{
        if !self.compact_notices(){return None;}
        let width=self.notice_width.pos-8.0;
        (width>0.5).then(||Rect::from_min_size(Pos2::new(panel.right()+8.0,panel.top()),Vec2::new(width,BAR_H)))
    }
    fn notice_details_rect(&self,badge:Option<Rect>)->Option<Rect>{
        let a=self.hud_notice.as_ref().filter(|_|self.notice_details&&self.notice.is_some())?;
        let badge=badge?;let (width,height)=self.notice_size(a);
        let mut x=badge.left();
        // 岛体靠近屏幕右缘时，详情卡片向左展开，始终完整留在屏幕内。
        if let Some(screen)=self.screen {x=x.min(screen.right()-width-8.0).max(screen.left()+8.0);}
        Some(Rect::from_min_size(Pos2::new(x,if self.dock()==model::Dock::Bottom {badge.top()-height-6.0}else{badge.bottom()+6.0}),Vec2::new(width,height)))
    }

    pub(crate) fn glassy(&self) -> bool {
        #[cfg(all(windows, feature = "sdk-material"))]
        { self.material_appearance.glass_foreground }
        #[cfg(not(all(windows, feature = "sdk-material")))]
        { false }
    }

    pub(crate) fn glass_controls_ready(&self) -> bool {
        #[cfg(all(windows, feature = "sdk-material"))]
        { self.glassy() && self.material_appearance.controls && self.material_appearance.ready && self.open && self.reveal >= 0.6 && self.progress() >= 0.985 }
        #[cfg(not(all(windows, feature = "sdk-material")))]
        { false }
    }

    pub(crate) fn glass_control_scale(&self, _response: &egui::Response, press: f32) -> f32 {
        #[cfg(all(windows, feature = "sdk-material"))]
        if self.glass_controls_ready() {
            if let Some(scale) = crate::material::control_scale(&_response.ctx, _response.id) { return scale; }
        }
        1.0 + 0.14 * press
    }

    #[cfg(all(windows, feature = "sdk-material"))]
    fn material_glass_fill(&self, alpha: u8) -> Color32 {
        let (r, g, b) = if self.material_appearance.light { (248, 248, 250) } else { (24, 27, 33) };
        Color32::from_rgba_unmultiplied(r, g, b, alpha)
    }

    fn island_overlay_fill(&self) -> Color32 {
        #[cfg(all(windows, feature = "sdk-material"))]
        if self.glassy() { return self.material_glass_fill(215); }
        self.glass_fill()
    }

    pub(crate) fn island_palette(&self)->Option<crate::skin_paint::Palette> {
        // 没有岛体底色时，文字按任务栏的深浅取色。
        if self.taskbar_embed()>0.5 {
            return Some(if self.taskbar_slot.is_some_and(|slot|slot.light) {crate::skin_paint::TASKBAR_LIGHT}else{crate::skin_paint::GLASS_DARK});
        }
        #[cfg(all(windows, feature = "sdk-material"))]
        if self.glassy() {
            return Some(if self.material_appearance.light { crate::skin_paint::GLASS_LIGHT_READABLE } else { crate::skin_paint::GLASS_DARK });
        }
        self.skin_palette()
    }

    /// 岛体绘制使用的内置皮肤，插件选中时由它提供基础外观。
    pub fn effective_skin(&self)->model::Skin {
        #[cfg(feature="sdk-js")]
        if let Some(skin)=self.plugins.active_skin() {return skin.base;}
        self.settings.skin
    }

    /// 基础皮肤的换色调色板，也用于独立设置窗口的预览。
    pub(crate) fn skin_palette(&self)->Option<crate::skin_paint::Palette> {
        #[cfg(feature="sdk-js")]
        if let Some(skin)=self.plugins.active_skin() {return Some(skin.palette);}
        match self.settings.skin {model::Skin::Cream=>Some(crate::skin_paint::CREAM),model::Skin::GlassLight=>Some(crate::skin_paint::GLASS_LIGHT),model::Skin::GlassDark=>Some(crate::skin_paint::GLASS_DARK),model::Skin::Classic|model::Skin::Fluid|model::Skin::StarRain|model::Skin::GlassLens|model::Skin::DeepSea|model::Skin::Snow|model::Skin::Rain=>None}
    }

    /// 设置页预览用的岛体底色：没有真实模糊，毛玻璃按较实的玻璃表现。
    pub(crate) fn preview_fill(&self)->Color32 {
        match self.effective_skin() {
            model::Skin::GlassDark=>{let (r,g,b)=glass::GROUND_DARK;Color32::from_rgba_unmultiplied(r,g,b,215)}
            model::Skin::GlassLight=>{let [r,g,b]=glass::LIGHT_GROUND.map(|v|(v*255.0).round() as u8);Color32::from_rgba_unmultiplied(r,g,b,225)}
            _=>self.glass_fill(),
        }
    }

    /// 岛体底色：经典为纯黑；奶油为暖白；毛玻璃按当前着色量叠加深色或浅色玻璃。
    fn glass_fill(&self)->Color32 {
        #[cfg(feature="sdk-js")]
        if let Some(skin)=self.plugins.active_skin().filter(|skin|matches!(skin.base,model::Skin::Classic|model::Skin::Cream)) {
            let [r,g,b]=skin.palette.paper;
            return Color32::from_rgb(r,g,b);
        }
        let alpha=(self.glass_tint.clamp(0.0,1.0)*255.0).round() as u8;
        match self.effective_skin() {
            model::Skin::GlassDark=>{let (r,g,b)=glass::GROUND_DARK;Color32::from_rgba_unmultiplied(r,g,b,alpha)}
            model::Skin::GlassLight=>{let [r,g,b]=glass::LIGHT_GROUND.map(|v|(v*255.0).round() as u8);Color32::from_rgba_unmultiplied(r,g,b,alpha)}
            model::Skin::Cream=>{let [r,g,b]=crate::skin_paint::CREAM.paper;Color32::from_rgb(r,g,b)}
            model::Skin::Classic=>Color32::BLACK,
            model::Skin::StarRain|model::Skin::DeepSea|model::Skin::Rain=>crate::animated_skin::BASE,
            model::Skin::GlassLens|model::Skin::Snow=>Color32::from_rgba_unmultiplied(16,17,22,174),
            model::Skin::Fluid=>self.fluid.compose(0.5,0.5,1.0,1.0,0.0),
        }
    }

    /// 毛玻璃边缘高光：浅色玻璃更亮，像苹果的玻璃边缘。
    fn glass_rim(&self)->Color32 {
        let strength=if self.effective_skin()==model::Skin::GlassLight {0.55} else {glass::rim_alpha()*0.7};
        Color32::from_white_alpha((255.0*strength).round() as u8)
    }

    /// 绘制岛体（或通知胶囊）的本体：经典皮肤为纯黑；毛玻璃为着色底 + 顶部柔光 + 边缘高光。
    fn paint_body(&self,painter:&egui::Painter,rect:Rect,flare:f32,flare_h:f32,radius:f32,feather:f32) -> egui::layers::ShapeIdx {
        let skin=self.effective_skin();
        if skin==model::Skin::Fluid {
            let pill=self.pill();
            let (map,frame)=shape::EdgeMap::of(rect,if pill {model::Dock::Top}else{self.dock()});
            let mut rows=shape::sections(frame,flare,flare_h,radius);
            if pill {
                let mid=frame.center().y;
                rows.retain(|row|row.0>mid && row.0>=frame.bottom()-radius);
                let top=rows.iter().rev().map(|&(y,l,r)|(2.0*mid-y,l,r)).collect::<Vec<_>>();
                rows.splice(0..0,top);
            }
            let expand=self.progress().clamp(0.0,1.0);
            let mut mesh=shape::shade_mesh(frame,rows,feather,&|x,y|{
                let p=map.apply(Pos2::new(x,y))-rect.min;
                self.fluid.compose(p.x,p.y,rect.width(),rect.height(),expand)
            });
            if self.dock()!=model::Dock::Top && !pill {
                for vertex in &mut mesh.vertices {vertex.pos=map.apply(vertex.pos);}
            }
            return painter.add(egui::Shape::mesh(mesh));
        }
        if self.pill() {
            let radius=radius.min(rect.height().min(rect.width())*0.5);
            let fill = painter.rect_filled(rect,radius,self.glass_fill());
            if skin.is_glass() && rect.height()>=10.0 {
                painter.rect_stroke(rect,radius,egui::Stroke::new(1.0_f32,self.glass_rim()),egui::StrokeKind::Inside);
            }
            return fill;
        }
        let dock=self.dock();
        if dock!=model::Dock::Top {
            let fill = shape::fill_docked(painter,rect,dock,flare,flare_h,radius,self.glass_fill(),feather);
            if !skin.is_glass() {return fill;}
            if skin==model::Skin::GlassLight {
                let sheen=Color32::from_white_alpha(15);
                shape::fill_gradient_docked(painter,rect,dock,flare,flare_h,radius,sheen,Color32::TRANSPARENT,(rect.width()*0.6).min(64.0),feather);
            }
            if rect.height()>=20.0 && rect.width()>=10.0 {
                let edge=if dock==model::Dock::Bottom {Rect::from_min_max(rect.min+Vec2::splat(0.5),rect.max-Vec2::new(0.5,0.0))}
                    else if dock==model::Dock::Left {Rect::from_min_max(rect.min+Vec2::new(0.0,0.5),rect.max-Vec2::new(0.5,0.5))}
                    else {Rect::from_min_max(rect.min+Vec2::new(0.5,0.5),rect.max-Vec2::new(0.0,0.5))};
                painter.add(egui::Shape::line(shape::outline_docked(edge,dock,flare,flare_h,(radius-0.5).max(0.0)),egui::Stroke::new(1.0_f32,self.glass_rim())));
            }
            return fill;
        }
        let fill = shape::fill(painter,rect,flare,flare_h,radius,self.glass_fill(),feather);
        if !skin.is_glass() {return fill;}
        // 玻璃厚度带来的上亮下暗：顶部白光在前 60% 高度（最多 64 点）内淡出；浅色玻璃更亮。
        if skin==model::Skin::GlassLight {
            let sheen=Color32::from_white_alpha(15);
            shape::fill_gradient(painter,rect,flare,flare_h,radius,sheen,Color32::TRANSPARENT,(rect.height()*0.6).min(64.0),feather);
        }
        if rect.height()>=10.0 && rect.width()>=20.0 {
            let edge=Rect::from_min_max(rect.min+Vec2::new(0.5,0.0),rect.max-Vec2::new(0.5,0.5));
            painter.add(egui::Shape::line(shape::outline(edge,flare,flare_h,(radius-0.5).max(0.0)),egui::Stroke::new(1.0_f32,self.glass_rim())));
        }
        fill
    }

    /// 拿起时沿岛体轮廓的一圈柔光：外圈宽而淡，内圈细而亮。
    fn paint_lift_halo(&self,painter:&egui::Painter,rect:Rect,flare:f32,flare_h:f32,radius:f32,amount:f32) {
        if rect.width()<10.0 || rect.height()<10.0 {return;}
        let pill=self.pill();
        let dock=self.dock();
        for (grow,width,alpha) in [(2.0f32,4.0f32,22.0f32),(0.5,1.2,90.0)] {
            let stroke=egui::Stroke::new(width,Color32::from_white_alpha((alpha*amount) as u8));
            let edge=rect.expand(grow);
            if pill {
                let r=radius.min(rect.height().min(rect.width())*0.5)+grow;
                painter.rect_stroke(edge,r,stroke,egui::StrokeKind::Middle);
            } else if dock!=model::Dock::Top {
                painter.add(egui::Shape::line(shape::outline_docked(edge,dock,flare,flare_h,radius+grow),stroke));
            } else {
                painter.add(egui::Shape::line(shape::outline(edge,flare,flare_h,radius+grow),stroke));
            }
        }
    }

    fn update_position_drag(&mut self,ctx:&egui::Context,env:&Env,dt:f32) {
        let limit=model::ISLAND_OFFSET_MAX as f32;
        let mut seam_strength=0.0;
        if self.position_drag.is_none() {self.grab_cursor=env.desktop_cursor;}
        if let Some(mut drag)=self.position_drag.take() {
            let current_id=self.island_display_id().to_owned();
            let monitor=if current_id==drag.original_display {drag.original_monitor.as_ref()}else{Some(&current_id)};
            let disconnected=monitor.is_some_and(|id|!self.displays.iter().any(|d|d.id==*id));
            if disconnected || env.fullscreen_hidden || env.cancel_position_drag || ctx.input(|i|i.key_pressed(egui::Key::Escape)) {
                self.set_island_display(drag.original_display);
                (self.settings.dock,self.settings.island_offset)=drag.original;
                (self.settings.taskbar,self.settings.taskbar_spot)=drag.taskbar;
                self.drag_glide=None;
                self.drag_stretch.target=0.0;
                self.hover_lock=true;
                self.center_locked=false;
                self.center_guide=0.0;
                self.crossed_at=f64::NEG_INFINITY;
                self.seam_guide=0.0;
                return;
            }
            let mut speed=0.0;
            let mut geometry=env.cursor.zip(env.screen).map(|(p,r)|(p-r.min,r.size()));
            let mut crossed=false;
            let mut seam=None;
            let mut bottom_inset=0.0;
            let mut crossed_to=None;
            if let (Some(point),Some(active))=(env.desktop_cursor,crate::display_layout::selected(&self.displays,&current_id)) {
                let zoom=self.settings.island_scale()*ctx.zoom_factor();
                let target=crate::display_layout::drag_target(&self.displays,active,point,zoom);
                crossed=target.id!=active.id;
                let scale=target.scale(self.island_scale_on(target,ctx.zoom_factor())*ctx.zoom_factor());
                let b=target.dock_bounds(self.dock(),self.settings.avoids_top_bar());
                if self.dock()!=model::Dock::Bottom {bottom_inset=(b.bottom-target.bottom_edge()) as f32/scale;}
                geometry=Some((Vec2::new((point.0-b.left) as f32,(point.1-b.top) as f32)/scale,
                    Vec2::new((b.right-b.left) as f32,(b.bottom-b.top) as f32)/scale));
                seam=self.displays.iter().filter(|d|d.id!=target.id)
                    .filter_map(|d|crate::display_layout::shared_edge(target.bounds,d.bounds,point))
                    .map(|(depth,dock)|(depth as f32/scale,dock))
                    .min_by(|a,b|a.0.abs().total_cmp(&b.0.abs()));
                if crossed {
                    crossed_to=Some(if Some(&target.id)==drag.original_monitor.as_ref() {drag.original_display.clone()}else{target.id.clone()});
                    self.crossed_at=self.t;
                    self.center_locked=false;
                }
            }
            if let Some(id)=crossed_to {self.set_island_display(id);}
            let was_docked=self.settings.in_taskbar();
            let docked=self.drag_into_taskbar(&mut drag,env.desktop_cursor);
            if let Some((cursor,size))=geometry.filter(|_|!docked) {
                let edges=[(model::Dock::Top,cursor.y.max(0.0)),(model::Dock::Left,cursor.x.max(0.0)),(model::Dock::Right,(size.x-cursor.x).max(0.0)),(model::Dock::Bottom,(size.y-bottom_inset-cursor.y).max(0.0))];
                let &(nearest,distance)=edges.iter().min_by(|a,b|a.1.total_cmp(&b.1)).unwrap();
                let current=edges.iter().find(|(dock,_)|*dock==self.dock()).unwrap().1;
                // 靠近新边缘才换边；角落保留缓冲，防止横竖形态来回跳变。
                let mut target=Some(nearest).filter(|dock|*dock!=self.dock() && distance<=64.0 && distance+24.0<current);
                // 左右对侧：过了中线、明显更靠近另一侧就换过去，不必甩到屏幕尽头；中线附近留缓冲不来回跳。
                if target.is_none() && self.side() {
                    let (opposite,far)=if self.dock()==model::Dock::Left {(model::Dock::Right,edges[2].1)}else{(model::Dock::Left,edges[1].1)};
                    if far+size.x*0.07<current {target=Some(opposite);}
                }
                if crossed {target=Some(seam.filter(|(depth,_)|depth.abs()<=64.0).map_or(nearest,|(_,dock)|dock));}
                let switch=target.is_some() || was_docked;
                if let Some(dock)=target {self.settings.dock=dock;}
                if let Some((depth,_))=seam.filter(|(_,dock)|*dock==self.dock()) {
                    seam_strength=(1.0-smoothstep(16.0,72.0,depth))*smoothstep(-16.0,0.0,depth);
                }
                let (position,length,extent,start)=if self.side() {(cursor.y,size.y,crate::side_dock::SIDE_HALF_EXTENT,drag.start.y)}
                    else {(cursor.x,size.x,self.strip_half_extent(),drag.start.x)};
                let travel=(length/2.0-extent).max(0.0);
                let raw=if travel<=0.0 {0.0}else if switch {(position-length/2.0)/travel*limit}
                    else {drag.offset+(position-start)/travel*limit};
                let raw=raw.clamp(-limit,limit);
                let original=Some(drag.original.1 as f32).filter(|_|!drag.taskbar.0 && self.dock()==drag.original.0 && self.island_display_id()==drag.original_display);
                // 起点吸附最多 12 个逻辑点，避免宽屏上短拖被吞掉。靠近中线的起点也不能一按就跳到居中。
                let start_range=DRAG_MAGNET.min(12.0*limit/travel.max(1.0));
                let center_range=if self.center_locked {CENTER_RELEASE}else{DRAG_MAGNET};
                let centered=raw.abs()<=match original {
                    Some(0.0)=>start_range,
                    Some(pos)=>center_range.min(pos.abs()/2.0),
                    None=>center_range,
                };
                if centered && !self.center_locked {
                    self.center_lock_at=self.t;
                    self.drag_lift.vel-=2.8;
                }
                self.center_locked=centered;
                let target=if centered {0.0}else{original.filter(|p|(raw-p).abs()<=start_range).unwrap_or(raw)};
                self.settings.island_offset=target.round() as i32;
                let glide=self.drag_glide.get_or_insert_with(||anim::Spring::new(drag.offset,GLIDE_FOLLOW.0,GLIDE_FOLLOW.1));
                glide.target=target;
                if switch {
                    // 换边时画布横竖互换，位置和外形直接到位，避免从旧边缘滑过去。
                    glide.snap(target);
                    drag.start=cursor;drag.offset=raw;
                    let (bw,bh)=self.base_size();
                    self.w.snap(bw);self.h.snap(bh);
                    self.drag_stretch.snap(0.0);
                }
                if travel>0.0 {speed=self.drag_glide.map_or(0.0,|g|g.vel.abs()/limit*travel);}
            }
            self.drag_stretch.target=(speed/STRETCH_SPEED).min(1.0)*STRETCH_MAX;
            if !env.primary_down.unwrap_or_else(||ctx.input(|i|i.pointer.primary_down())) {
                self.position_drag=None;
                self.hover_lock=true;
                self.drag_stretch.target=0.0;
                // 有空位却没放进去：任务栏停在高层，暂时挂不上。
                if docked && was_docked && self.taskbar_drop.is_some() && self.taskbar_slot.is_none() {
                    self.say(crate::tr!("任务栏暂时被系统占用，恢复后自动放进去", "The taskbar is busy. The island will move in when it is ready"));
                    self.toast_below=true;
                }
                if let Some(glide)=&mut self.drag_glide {
                    glide.tune(GLIDE_SETTLE.0,GLIDE_SETTLE.1);
                    glide.target=self.settings.island_offset as f32;
                }
                if self.island_display_id()!=drag.original_display || (self.dock(),self.settings.island_offset)!=drag.original
                    || (self.settings.taskbar,self.settings.taskbar_spot)!=drag.taskbar {self.settings.save();}
            }else{
                self.position_drag=Some(drag);
            }
        }
        self.seam_guide=anim::approach(self.seam_guide,seam_strength,24.0,dt);
        self.drag_lift.target=if self.position_drag.is_some() {1.0}else{0.0};
        self.drag_lift.step(dt);
        self.drag_stretch.step(dt);
        if let Some(glide)=&mut self.drag_glide {
            glide.step(dt);
            if self.position_drag.is_none() && glide.settled(limit) {self.drag_glide=None;}
        }
        // 描边：拖动中按离居中的距离渐显；松手后稍作停留再淡出，让人确认落在了中间。
        let dragging=self.position_drag.is_some();
        let distance=self.drag_glide.map_or(f32::INFINITY,|g|g.pos.abs());
        let want=if dragging {1.0-smoothstep(1.5,CENTER_GUIDE_RANGE,distance)}else{0.0};
        self.center_guide=anim::approach(self.center_guide,want,if dragging {18.0}else{5.0},dt);
        let lit=self.center_locked && (dragging || self.center_guide>0.05);
        self.center_lock_a=anim::approach(self.center_lock_a,if lit {1.0}else{0.0},16.0,dt);
        if !dragging && self.center_guide<0.002 {self.center_locked=false;}
    }

    /// 拖动接近居中时由岛体轮廓和一根中轴细线提示，不用文字：
    /// 越靠近居中，轮廓浮出越清晰的淡白描边，屏幕中轴细线与岛体中心刻度逐渐重合；
    /// 吸住瞬间描边和细线一起转为绿色、一道亮光从中心沿轮廓向两端扫开，停在中间期间绿边缓慢呼吸。
    /// 返回需要留在窗口区域内的范围。
    fn paint_center_rim(&self,painter:&egui::Painter,body:Rect,panel:Rect,flare:f32,flare_h:f32,radius:f32,screen:Option<Rect>)->Option<Rect> {
        let sweep=((self.t-self.center_lock_at)/CENTER_SWEEP) as f32;
        let sweeping=(0.0..1.0).contains(&sweep);
        let vis=self.center_guide;
        if (vis<0.004 && !sweeping) || body.width()<10.0 || body.height()<10.0 {return None;}
        let dock=self.dock();
        let side=dock.is_side();
        let along=if side {Vec2::Y}else{Vec2::X};
        let pill=self.pill();
        let outline=|grow:f32| if pill {round_rect_points(body.expand(grow),radius+grow)}
            else if dock!=model::Dock::Top {shape::outline_docked(body.expand(grow),dock,flare,flare_h,radius+grow)}
            else {shape::outline(body.expand(grow),flare,flare_h,radius+grow)};
        // 颜色即状态：接近时中性白，吸住后过渡为绿色。
        let tint=|mix:f32,alpha:f32| {
            let c=|w:f32,a:f32|(lerp(w,a,mix)) as u8;
            Color32::from_rgba_unmultiplied(c(255.0,CENTER_TINT.0),c(255.0,CENTER_TINT.1),c(255.0,CENTER_TINT.2),(alpha.clamp(0.0,1.0)*255.0) as u8)
        };
        let lock=self.center_lock_a;
        let points=outline(0.5);
        if vis>0.004 {
            // 停在中间时绿边以 1.6 秒为周期缓慢呼吸，持续表明「就在中间」。
            let breathe=0.5+0.5*((self.t*std::f64::consts::TAU/1.6).sin() as f32);
            let strength=vis*lerp(0.32,lerp(0.78,1.0,breathe),lock);
            if lock>0.01 {painter.add(egui::Shape::line(outline(2.0),egui::Stroke::new(5.0,tint(1.0,0.22*strength*lock))));}
            painter.add(egui::Shape::line(points.clone(),egui::Stroke::new(lerp(1.0,1.6,lock),tint(lock,0.95*strength))));
        }
        let mut bounds=body.expand(8.0);
        // 中轴细线：屏幕中轴一条向外渐隐的细线，岛体中心一截短刻度，两者重合即居中；吸住后细线同样转绿。
        // 细线画在桌面上，底色未知：彩芯加淡黑描边，深浅壁纸都看得清。
        if let Some(screen)=screen.filter(|_|vis>0.004) {
            let travel=if side {screen.height()/2.0-crate::side_dock::SIDE_HALF_EXTENT}else{screen.width()/2.0-self.strip_half_extent()}.max(0.0);
            // 屏幕中轴相对岛体中心的位置（与窗口跟随同源，不会差一帧）。
            let off=self.placement_offset()*travel;
            let (out,edge)=match dock {
                model::Dock::Bottom=>(-Vec2::Y,panel.center_top()),
                model::Dock::Top=>(Vec2::Y,Pos2::new(panel.center().x,panel.bottom())),
                model::Dock::Left=>(Vec2::X,Pos2::new(panel.right(),panel.center().y)),
                model::Dock::Right=>(-Vec2::X,Pos2::new(panel.left(),panel.center().y)),
            };
            let start=edge+out*6.0;
            let axis=start-along*off;
            let length=lerp(24.0,32.0,lock);
            let line=|from:Pos2,len:f32,strength:f32,width:f32,mix:f32| {
                const N:usize=12;
                for i in 0..N {
                    let (a,b)=(i as f32/N as f32,(i+1) as f32/N as f32);
                    let fade=(1.0-(a+b)*0.5).powf(1.3)*strength;
                    if fade<0.004 {continue;}
                    let (p,q)=(from+out*len*a,from+out*len*b);
                    painter.line_segment([p,q],egui::Stroke::new(width+2.0,Color32::from_black_alpha((40.0*fade) as u8)));
                    if mix>0.01 {painter.line_segment([p,q],egui::Stroke::new(width+3.0,tint(1.0,0.10*fade*mix)));}
                    painter.line_segment([p,q],egui::Stroke::new(width,tint(mix,0.80*fade)));
                }
            };
            // 细线只做辅助：比描边更短更淡，吸住后也只转成偏浅的绿。
            line(axis,length,vis*lerp(0.40,0.70,lock),lerp(1.0,1.3,lock),lock*0.7);
            if off.abs()>0.5 {line(start,8.0,vis*0.65*(1.0-lock),1.0,0.0);}
            bounds=bounds.union(Rect::from_two_pos(start,axis+out*length).expand(6.0));
        }
        // 扫光：吸住瞬间从岛体中心沿轮廓向两端对称扫开，扫到两端时淡尽。
        if sweeping {
            let half=if side {body.height()}else{body.width()}*0.5;
            let front=anim::ease_out_cubic(sweep)*(half+12.0);
            let fade=(1.0-sweep).powf(1.2);
            let mid=body.center();
            for pair in points.windows(2) {
                let m=pair[0]+(pair[1]-pair[0])*0.5;
                let d=(m-mid).dot(along).abs();
                let g=(-((d-front)/18.0).powi(2)).exp()*fade;
                if g<0.01 {continue;}
                painter.line_segment([pair[0],pair[1]],egui::Stroke::new(6.0,tint(1.0,0.30*g)));
                painter.line_segment([pair[0],pair[1]],egui::Stroke::new(1.8,tint(0.45,0.95*g)));
            }
        }
        Some(bounds)
    }

    pub fn dragging_position(&self)->bool {self.position_drag.is_some()}

    /// 岛体不抢键盘焦点，拖动期间仍需接收系统的 Esc 和松手状态。
    pub fn needs_drag_input(&self)->bool {self.dragging_position() || self.shelf_reorder.is_some() || self.office.dragging()}

    /// 拖动中和落位期间窗口使用的位置（-1 … 1，不取整）；其余时候就是保存的位置。
    pub fn placement_offset(&self)->f32 {
        let limit=model::ISLAND_OFFSET_MAX as f32;
        self.drag_glide.map_or(self.settings.island_offset_ratio(),|g|(g.pos/limit).clamp(-1.0,1.0))
    }

    /// 拿起与速度拉伸带来的外形缩放：(宽, 高)。
    fn drag_scale(&self)->(f32,f32) {
        let lift=self.drag_lift.pos.max(0.0);let stretch=self.drag_stretch.pos.max(0.0);
        let along=1.0+LIFT_SCALE.0*lift+stretch;
        let arrival=1.0-smoothstep(0.0,0.12,(self.t-self.crossed_at) as f32);
        let across=(1.0+LIFT_SCALE.1*lift-stretch*0.5)*(1.0-0.22*arrival);
        if self.side() {(across,along)}else{(along,across)}
    }

    /// 拖动中的光标进入任务栏就放进空位，离开就取出来。返回这一帧是否在任务栏里。
    fn drag_into_taskbar(&mut self,drag:&mut PositionDrag,cursor:Option<(i32,i32)>)->bool {
        let was=self.settings.in_taskbar();
        let Some(point)=cursor else {return was;};
        let from=*drag.from.get_or_insert(point);
        let scale=crate::display_layout::selected(&self.displays,self.island_display_id()).map_or(1.0,|d|d.scale(1.0));
        drag.moved|=((point.0-from.0) as f32).hypot((point.1-from.1) as f32)>24.0*scale;
        if was && !drag.moved {return true;}
        let inside=self.taskbar_drop.filter(|slot|{
            // 离开时多留半个任务栏的缓冲，停在上沿不会来回跳。
            let top=slot.bar.top-if was {slot.height()/2}else{0};
            (slot.bar.left..slot.bar.right).contains(&point.0) && (top..=slot.bar.bottom).contains(&point.1)
        });
        let Some(slot)=inside else {self.settings.taskbar=false;return false;};
        // 放回自动选中的空位时保持自动。
        if self.settings.taskbar_spot!=model::TaskbarSpot::Auto || !(slot.left..=slot.right).contains(&point.0) {
            self.settings.taskbar_spot=if point.0<slot.split {model::TaskbarSpot::Left}else{model::TaskbarSpot::Tray};
        }
        self.settings.dock=model::Dock::Bottom;
        self.settings.taskbar=true;
        self.settings.island_offset=0;
        self.drag_glide=None;
        self.center_locked=false;
        if !was {
            let (bw,bh)=self.base_size();
            self.w.snap(bw);self.h.snap(bh);
            self.drag_stretch.snap(0.0);
        }
        true
    }

    fn start_position_drag(&mut self,start:Pos2,screen:Rect) {
        let offset=self.settings.island_offset;
        let original_monitor=crate::display_layout::selected(&self.displays,self.island_display_id()).map(|d|d.id.clone());
        self.position_drag=Some(PositionDrag{original_display:self.island_display_id().to_owned(),original_monitor,start:start-screen.min,offset:offset as f32,original:(self.dock(),offset),
            taskbar:(self.settings.taskbar,self.settings.taskbar_spot),from:self.grab_cursor,moved:!self.settings.in_taskbar()});
        let mut glide=anim::Spring::new(offset as f32,GLIDE_FOLLOW.0,GLIDE_FOLLOW.1);
        if let Some(g)=self.drag_glide {glide.pos=g.pos;glide.vel=g.vel;}
        self.drag_glide=Some(glide);
        // 本来就在中间：直接显示已居中，不重复扫光。
        self.center_locked=offset==0;
        // 拿起时给一点初速度，按下后立刻有反馈。
        self.drag_lift.vel=self.drag_lift.vel.max(4.0);
    }

    fn tune_opening(&mut self) {
        let rate = self.settings.expand_speed.motion_rate();
        // 保持阻尼比，等比例调整刚度和阻尼带来的展开速度。
        self.w.tune(OPEN_W.0 * rate * rate, OPEN_W.1);
        self.h.tune(OPEN_H.0 * rate * rate, OPEN_H.1);
    }

    /// 悬停状态机：意图缓冲 → 弹簧展开 → 离开延迟 → 临界阻尼收起；全程可打断。
    fn morph(&mut self, want: bool, close_now: bool, hover_delay: f64, t: f64, dt: f32, preview: bool) {
        let (bw, bh) = if preview && !want {
            if self.side() {(CLICK_BAR.1,CLICK_BAR.0)} else {CLICK_BAR}
        } else {self.base_size()};
        if self.fullscreen_hidden || self.position_drag.is_some() {
            // 全屏期间清掉悬停意图，鼠标离开原区域后才重新接受悬停。
            self.open=false;
            self.hover_lock=true;
            self.hover_since=None;
            self.leave_since=None;
            self.forced_open_until=0.0;
            self.music_volume_open=false;
            self.w.tune(CLOSE.0, CLOSE.1);
            self.h.tune(CLOSE.0, CLOSE.1);
            self.w.target=bw;
            self.h.target=bh;
            if self.fullscreen_hidden {
                self.w.snap(bw);
                self.h.snap(bh);
            }
        } else if want {
            self.leave_since = None;
            let since = *self.hover_since.get_or_insert(t);
            if !self.open && (self.drag_hot || t - since >= hover_delay) {
                self.expand_page();
                if self.drag_hot {
                    // 拖入不等缓冲，直接给一点初速度，30 ms 内就能看到形变
                    self.w.vel = self.w.vel.max(600.0);
                    self.h.vel = self.h.vel.max(260.0);
                }
            } else if !self.open {
                self.w.tune(SWELL_K.0, SWELL_K.1);
                self.h.tune(SWELL_K.0, SWELL_K.1);
                // 悬停时轻微胀大：厚度方向胀得多一点（侧边停靠时厚度是宽度）。
                let (sw,sh)=if self.side(){(SWELL.1,SWELL.0)}else{SWELL};
                self.w.target = bw * sw;
                // 给未读图标和相邻任务栏按钮留出位置，上弹的横幅不受空位限制。
                if self.taskbar_lane.is_some() && self.notice.is_none() {self.w.target=self.w.target.min(self.resident_limit());}
                self.h.target = bh * sh;
            }
        } else {
            self.hover_since = None;
            if self.open {
                let since = *self.leave_since.get_or_insert(t);
                if close_now || t - since >= LEAVE_DELAY {
                    self.open = false;
                    self.music_volume_open=false;
                    self.leave_since = None;
                    self.w.tune(CLOSE.0, CLOSE.1);
                    self.h.tune(CLOSE.0, CLOSE.1);
                    self.w.target = bw;
                    self.h.target = bh;
                    self.cancel_edit();
                    self.confirm_clear = None;
                }
            } else {
                let (k, zeta) = self.close_tune();
                self.w.tune(k, zeta);
                self.h.tune(k, zeta);
                self.w.target = bw;
                self.h.target = bh;
            }
        }
        self.page_height.target=self.expanded_height();
        self.page_width.target=self.panel_width();
        if self.open {self.h.target=self.page_height.target;self.w.target=self.page_width.target;}
        self.page_height.step(dt);
        // 岛体宽度已经和版面对齐时，两者一起变；收起时直接换好，下次展开不会再挪位置。
        let follow_width=self.open && !self.page_width.settled(self.page_width.target) && (self.w.pos-self.page_width.pos).abs()<0.5;
        if !self.open && self.progress()<0.03 {self.page_width.snap(self.page_width.target);} else if !follow_width {self.page_width.step(dt);}
        self.taskbar_lift.target=if self.taskbar_raised() {1.0}else{0.0};
        if self.open {
            let rate=self.settings.expand_speed.motion_rate();
            self.taskbar_lift.tune(OPEN_H.0*rate*rate,1.0);
        } else {self.taskbar_lift.tune(CLOSE.0,1.0);}
        if self.fullscreen_hidden {self.taskbar_lift.snap(0.0);} else {self.taskbar_lift.step(dt);}
        let (prev_w,prev_h)=(self.w.pos,self.h.pos);
        self.w.step(dt);
        self.h.step(dt);
        // 侧边长胶囊展开到短页面时，回弹不能越过页面底边，否则整行快捷键会被裁掉一帧。
        if self.open && prev_h>=self.h.target && self.h.pos<self.h.target && self.side() && self.page_shortcuts_enabled() {
            self.h.snap(self.h.target);
        }
        if follow_width {self.page_width.pos=self.w.pos;self.page_width.vel=self.w.vel;}
        // 常驻条比展开面板还宽时（比如开了综合监测），展开是「由宽变窄」。宽高各走各的弹簧会出现又宽又高的空黑框。
        // 这时宽度不再单独弹，直接跟着高度的进度走：同一个动作里一边往下长一边收窄，收起时反过来，和短岛一样一气呵成。
        if !self.side() && self.position_drag.is_none() && bw > self.panel_width() + 1.0 && !(self.open && follow_width) {
            let panel = self.panel_width();
            let full = self.expanded_height();
            // 从悬停微胀的形态起步；收起时回到微胀高度就交还给弹簧，悬停微胀照旧。
            let start = bh * SWELL.1;
            let from = if self.open {bw * SWELL.0} else {bw};
            if self.open || self.h.pos > start + 0.5 {
                let k = ((self.h.pos - start) / (full - start).max(1.0)).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - k) * (1.0 - k);
                let width = lerp(from, panel, ease);
                // 展开时切到更高的页面，不能把已经收窄的宽度重新拉向常驻条。
                self.w.pos = if self.open { width.min(prev_w.max(panel)) } else { width };
                self.w.vel = 0.0;
                self.w.target = if self.open {panel} else {bw};
            }
        }
        // 仅在从外侧越过目标时收住，扩展提示条时不强制跳到目标宽度。
        if !self.open {
            if prev_w>=bw && self.w.pos<bw {self.w.snap(bw);}
            if prev_h>=bh && self.h.pos<bh {self.h.snap(bh);}
        }
        for d in &mut self.dots {
            d.step(dt);
        }
    }

    pub(crate) fn music_cover_button(&mut self,c:&Card,x:f32,y:f32,size:f32,compact:bool,cmds:&mut Vec<Cmd>){
        if !c.live || c.painter.opacity()<0.95 || self.media.browser_source()
            || !crate::music_launcher::can_open(&self.media.source){return;}
        // 来源参与按钮标识，按下后换了播放器就不把松手交给新窗口。
        let hit=c.hit(x,y,size,size,("music-cover",compact,&self.media.source));
        // 提示贴着岛的边缘显示，不遮住进度条。实际命中区仍是封面本身。
        let anchor=Rect::from_x_y_ranges(hit.rect.x_range(),c.painter.clip_rect().y_range());
        let hit=hit.with_new_rect(anchor)
            .on_hover_text(crate::tr!("打开当前播放器", "Open current player"))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if compact {self.lyric_control_rects.push((self.dock(),hit.interact_rect));}
        if hit.clicked() || hit.enabled() && self.touch_tap.is_some_and(|at|hit.interact_rect.contains(at)) {
            if compact {self.touch_consume_notice_click();}
            cmds.push(Cmd::OpenMusicPlayer(self.media.source.clone()));
        }
    }

    // ---------------------------------------------------------------
    // 顶栏：电池 + 日期 + 时钟。药丸里的电池与时钟会「飞」到顶栏位置（共享元素过渡）。
    // ---------------------------------------------------------------
    fn shared_header(&mut self, base: &Card, cx: f32, p: f32, reveal: f32, env: &Env, resident_day: Option<&ResidentDay>, cmds: &mut Vec<Cmd>) {
        let local_cx = cx - base.origin.x;
        let fit = self.resident_fit();
        let fitted=base.scaled(local_cx,15.0,lerp(fit,1.0,p));
        let base=&fitted;
        let lyric=self.island_lyric().map(|(index,_)|index);
        let lyric_alpha=if self.island_lyrics_active() {1.0-smoothstep(0.0,0.35,p)}else{0.0};
        if let Some(galley)=self.island_lyric_layout.clone().filter(|_|lyric_alpha>0.003) {
            let c=base.faded(lyric_alpha);
            let content_width=self.lyric_bar_width()-self.lyric_focus_space();
            let width=self.w.pos.max(content_width);
            let left=local_cx-width/2.0;
            let center_y=BAR_H/2.0;
            if let Some((image,texture))=&self.music_artwork {
                let [width,height]=image.size;
                let uv_size=if width>height {egui::vec2(height as f32/width as f32,1.0)}else{egui::vec2(1.0,width as f32/height as f32)};
                let uv=Rect::from_center_size(Pos2::new(0.5,0.5),uv_size);
                c.painter.add(egui::epaint::RectShape::filled(c.rect(left+12.0,center_y-10.0,20.0,20.0),5.0*c.s,Color32::WHITE).with_texture(texture.id(),uv));
            } else {
                c.fill(left+12.0,center_y-10.0,20.0,20.0,5.0,theme::CARD);
                paint::note(&c,left+22.0,center_y,13.0,theme::WHITE);
            }
            if !self.open && lyric_alpha>=0.997 && (self.notice.is_none() || self.compact_notices()) {
                self.music_cover_button(&c,left+12.0,center_y-10.0,20.0,true,cmds);
            }
            let index=lyric.unwrap_or(0);
            let id=egui::Id::new("island-lyric-line");
            if !self.ly.island_animation_started {
                c.ui.ctx().animate_value_with_time(id,index as f32,0.0);
                self.ly.island_animation_started=true;
            }
            let shown=c.ui.ctx().animate_value_with_time(id,index as f32,0.18);
            let fade=1.0-(index as f32-shown).abs().min(1.0);
            let (music_bar_extra,hover_inset)=self.music_bar_spacing();
            let position=c.pos(left+content_width-music_bar_extra-(self.lyric_base_width()+hover_inset)/2.0,center_y-galley.size().y/2.0+(1.0-fade)*3.0);
            let ink=if lyric.is_some(){theme::WHITE}else{theme::GRAY};
            #[cfg(feature="sdk-js")]
            let styled=if let Some((i,lyrics,surface))=lyric.zip(self.ly.lyrics.as_ref()).zip(self.plugins.lyrics_surface(true))
                .map(|((i,lyrics),surface)|(i,lyrics,surface)).filter(|_|self.settings.island_lyric_style && !self.island_lyric_style_map.is_empty()) {
                crate::lyrics_style::draw(&c,position,galley.clone(),&self.island_lyric_style_map,
                    &lyrics.lines[i],self.lyric_position(),lyrics.line_end(i,self.media.duration as f32),
                    surface,ink,self.media.playing, true);
                true
            } else {false};
            #[cfg(not(feature="sdk-js"))]
            let styled=false;
            if !styled {c.painter.galley(position,galley,ink);}
            #[cfg(feature="sdk-js")]
            let music_bar = self.plugins.active_music_bar().map(|(_, cfg)| cfg);
            #[cfg(not(feature="sdk-js"))]
            let music_bar: Option<()> = None;
            #[cfg(feature="sdk-js")]
            if let Some(cfg) = music_bar {
                use crate::music_bar::{ControlsVisibility, MusicBarAction, QuickControls};
                let ctx = c.ui.ctx();
                let playing_t = ctx.animate_bool_with_time(egui::Id::new("lyric-bar-playing"), self.media.playing, 0.16);
                let glassy = self.glassy();
                let glass_gpu = c.live && self.glass_controls_ready();
                let artwork_tint = self.music_artwork.as_ref().map(|_| self.fluid.tint_color(0.95));
                let spec_w = cfg.spectrum_width();
                let right_edge = left + content_width - 10.0;
                let spec_cx = right_edge - spec_w / 2.0;
                let mut action: Option<MusicBarAction> = None;
                let dock = self.dock();
                let hover = cfg.visibility == ControlsVisibility::Hover;
                // 双键模式下频谱本身负责播停，悬停时切歌键必须在它旁边出现。
                let replace_spectrum = hover && cfg.controls == QuickControls::PrevPlayNext;
                let ctrl_w = cfg.controls_width();
                let ctrl_left = right_edge - ctrl_w - if replace_spectrum { 0.0 } else { spec_w + 6.0 };
                let show_t = match (cfg.controls, cfg.visibility) {
                    (QuickControls::Off, _) => 0.0,
                    (_, ControlsVisibility::Always) => 1.0,
                    (_, ControlsVisibility::Hover) => {
                        let trigger = c.rect(ctrl_left - 4.0, center_y - 13.0, right_edge - ctrl_left + 8.0, 26.0);
                        if c.live {
                            self.lyric_control_rects.push((dock, trigger));
                        }
                        let hovered = env.cursor.is_some_and(|pt| trigger.contains(pt));
                        ctx.animate_bool_with_time(egui::Id::new("lyric-bar-hover-ctrls"), hovered, 0.14)
                    }
                };
                if !replace_spectrum || show_t < 0.99 {
                    let spectrum = if replace_spectrum { c.faded(1.0 - show_t) } else { c.clone() };
                    crate::music_bar::draw_spectrum(&spectrum, spec_cx, center_y, self.t, self.media.playing, cfg, artwork_tint);
                }
                if show_t > 0.01 {
                    let overlay = c.faded(show_t);
                    let overlay = if show_t < 0.5 { overlay.ghost() } else { overlay };
                    if hover && !glassy {
                        overlay.fill(ctrl_left - 4.0, center_y - 11.0, ctrl_w + 8.0, 22.0, 11.0, Color32::from_rgba_unmultiplied(20, 20, 22, 232));
                    }
                    let (act, zone) = crate::music_bar::draw_quick_controls(
                        &overlay, ctrl_left, center_y, cfg.controls, self.media.playing, playing_t, glassy, glass_gpu,
                        |resp, pressed| self.glass_control_scale(resp, pressed),
                    );
                    action = act;
                    if c.live && !hover {
                        self.lyric_control_rects.push((dock, zone));
                    }
                }
                if cfg.controls == QuickControls::PrevNext {
                    let tip = if self.media.playing { crate::tr!("暂停", "Pause") } else { crate::tr!("播放", "Play") };
                    let hit = c.hit(right_edge - spec_w - 2.0, center_y - 11.0, spec_w + 4.0, 22.0, "lyric-bar-spec-toggle");
                    let spec_hit = crate::quota_ui::bar_tooltip(hit, tip.into())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if c.live && !hover {
                        self.lyric_control_rects.push((dock, spec_hit.rect));
                    }
                    if spec_hit.clicked() {
                        action = Some(MusicBarAction::Toggle);
                    }
                }
                if let Some(act) = action {
                    match act {
                        MusicBarAction::Prev => {
                            self.music_restart_at = Some(self.t);
                            self.music_seek_ui = None;
                            cmds.push(Cmd::Media(Transport::Prev));
                        }
                        MusicBarAction::Toggle => {
                            cmds.push(Cmd::Media(Transport::Toggle));
                        }
                        MusicBarAction::Next => {
                            self.music_restart_at = Some(self.t);
                            self.music_seek_ui = None;
                            cmds.push(Cmd::Media(Transport::Next));
                        }
                    }
                }
            } else {
                paint::playback_bars(&c,left+content_width-21.0,center_y,self.t,self.media.playing,theme::WHITE);
            }
            #[cfg(not(feature="sdk-js"))]
            {
                let _ = music_bar;
                paint::playback_bars(&c,left+content_width-21.0,center_y,self.t,self.media.playing,theme::WHITE);
            }
            if self.pomo.running {
                let alpha=smoothstep(0.88,1.0,(width-content_width)/self.lyric_focus_space());
                crate::focus_bar::draw(&c.faded(alpha),left+width-14.0-crate::focus_bar::LYRIC_WIDTH/2.0,center_y,self.t,&self.pomo,self.phase_secs(self.pomo.phase),true);
            }
        }
        if lyric_alpha>=0.997 {return;}
        let header=base.faded(1.0-lyric_alpha);
        let base=&header;
        let m = anim::ease_in_out(smoothstep(0.0, 0.85, p));
        let (shown_clock, _, shown_date) = shown_time(env);
        let clock = self.settings.clock_text(shown_clock);
        let show_battery=self.settings.show_battery && env.battery.is_some();

        // 顶栏终点布局：[电池][日期][时钟] 作为一组整体居中
        let date_w = base.text_w(shown_date, size::DATE, W::Regular);
        let clock_w = paint::clock_width(base,&clock,size::CLOCK);
        let battery_space=if show_battery {24.0}else{0.0};
        let group = battery_space + date_w + 8.0 + clock_w;
        // 顶栏共用日程「新增」和天气「刷新」之间的空间，切页时日期和时钟保持原位。
        let wide=(self.page_width.pos-PW)/2.0*smoothstep(0.5,1.0,p);
        let (left,right)=(155.0+wide,300.0+wide-self.right_header_shift());
        // 直接过渡时钟实际需要移动的距离，避免先等边界追上，再在最后几帧挤动文字。
        let ctx=base.ui.ctx();
        let target_fit=((right-left)/group).min(1.0);
        let target_x=(local_cx-group*target_fit/2.0+if show_battery {6.0}else{0.0}).min(right-group*target_fit).max(left);
        let fit=ctx.animate_value_with_time(egui::Id::new("header-clock-fit"),target_fit,0.18);
        let gx=ctx.animate_value_with_time(egui::Id::new("header-clock-x"),target_x,0.18);
        let hb = (gx + 8.5*fit, 18.6);
        let hd = gx + battery_space*fit;
        let hc = hd + (date_w + 8.0)*fit;
        // 药丸起点布局
        let has_music=self.media.is_music();
        let layout=self.resident.current();
        let pb=(local_cx+layout.x[bar::BATTERY].unwrap_or(0.0),15.0);
        let pcx=layout.x[bar::CLOCK].map_or(hc,|x|{
            let width=if resident_day.is_some(){layout.widths[bar::CLOCK]}else{
                paint::clock_width(base,&clock,size::PILL_CLOCK)
            };
            local_cx+x-width/2.0
        });
        let clock_clearance=if resident_day.is_some(){layout.date_group_clearance()}else{layout.clearance(bar::CLOCK)};

        if self.effective_minimal() && self.notification_bell().is_none() && p < 0.02 { return; }
        // 电池：位置/大小连续插值
        let bk = lerp(1.0, 0.8*fit, m);
        let bpos = (lerp(pb.0, hb.0, m), lerp(pb.1, hb.1, m));
        if show_battery {paint::battery(&base.faded(lerp(layout.clearance(bar::BATTERY),1.0,m)), bpos.0, bpos.1, env.battery, env.charging, bk);}

        // 时钟：两个字号沿同一路径交叉淡化，避免逐帧换字号
        let cpos = (lerp(pcx, hc, m), lerp(21.0, 23.0, m));
        let a_pill = (1.0 - smoothstep(0.25, 0.6, m)) * clock_clearance;
        let a_head = smoothstep(0.35, 0.75, m);
        if self.settings.show_clock && a_pill > 0.0 {
            paint::clock(&base.faded(a_pill),cpos.0,cpos.1,&clock,size::PILL_CLOCK);
        }
        if a_head > 0.0 {
            paint::clock(&base.faded(a_head),cpos.0,cpos.1-0.5,&clock,size::CLOCK*fit);
        }
        // 日期随内容淡入，从药丸方向轻轻滑出
        if reveal > 0.0 {
            base.faded(reveal).text(hd + (1.0 - reveal) * 10.0, 22.5, shown_date, size::DATE*fit, W::Regular, Color32::from_rgb(210, 210, 214), H::Left);
        }
        // 收起状态点击顶部时间/日期区域：打开时光岛；若时光岛模块未开启，仍打开页面管理中的第一个可用页面。
        if !self.open && p < 0.05 && clock_clearance > 0.5 && layout.x[bar::CLOCK].is_some()
            && (self.settings.show_clock || resident_day.is_some()) {
            let width=if resident_day.is_some(){layout.widths[bar::CLOCK]}else{
                paint::clock_width(base,&clock,size::PILL_CLOCK)
            };
            let hit=base.hit(pcx-6.0,3.0,width+12.0,24.0,"header-time")
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            self.last_time_rect=hit.interact_rect;
            if hit.clicked() {
                if self.touch_open_time_pending || self.touch_open_tap_pending {
                    // 触摸轻点统一由帧末按触摸停留期展开，保持和普通轻点一致。
                    if self.module_on(TIME_ISLAND_PAGE) {
                        self.touch_open_time_pending=true;
                        self.touch_open_tap_pending=false;
                    }
                } else {
                    self.open_time_area();
                }
            }
        }
        if self.open && reveal>0.95 && p>0.98 && !self.is_editing() && !self.drag_hot {
            if let Some(screen)=env.screen {
                // 中间的日期时间区不占用两侧的新增、刷新和设置按钮。
                let left=(hd-12.0).max(140.0+wide).max(left);let right=(hc+clock_w*fit+12.0).min(303.0+wide).min(right);
                if right>left {
                    // Windows 没有「抓手」光标，Grab 会变成四向箭头；保持普通箭头，改用岛体内的把手提示。
                    let response=base.hit_drag(left,4.0,right-left,26.0,"island-position").on_hover_text(crate::tr!("按住拖动位置", "Drag to move"));
                    let (_,press)=base.hover_t(&response);
                    // 展开时保留淡把手；悬停后加亮，按下立即反馈。
                    let dwell=(if response.hovered() {self.t-*self.grip_hover_since.get_or_insert(self.t)}else{self.grip_hover_since=None;0.0}) as f32;
                    if response.hovered() && dwell<1.2 {base.ui.ctx().request_repaint();}
                    let ctx=base.ui.ctx();
                    let grip_in=ctx.animate_value_with_time(response.id.with("grip"),smoothstep(0.30,0.65,dwell),0.12);
                    let fill_in=ctx.animate_value_with_time(response.id.with("grip-fill"),smoothstep(0.50,1.00,dwell),0.12);
                    let (grip_in,fill_in)=(grip_in.max(press).max(0.40),fill_in.max(press));
                    if grip_in>0.003 {
                        let pad=6.0;
                        let (x,w)=(left-pad,right-left+pad*2.0);
                        if fill_in>0.003 {base.fill(x,5.0,w,26.0,13.0,Color32::from_white_alpha((fill_in*7.0+press*12.0) as u8));}
                        let grip=lerp(14.0,22.0,press)*lerp(0.5,1.0,grip_in);
                        // 圆角由绘制器按实际像素高度截到半高，避免小数缩放时两端的抗锯齿边缘重叠。
                        let height=2.6;
                        base.fill(local_cx-grip/2.0,7.5,grip,height,height,Color32::from_white_alpha((grip_in*60.0+press*60.0) as u8));
                    }
                    // 开始移动立即拿起；原地按住片刻也会拿起，先给反馈再移动。
                    let down=response.is_pointer_button_down_on();
                    if down {ctx.request_repaint();}
                    // 按下和移出可能在同一帧，egui 此时按帧末位置命中。补判这种情况时才需要核对起点图层。
                    let (origin,held,fast)=ctx.input(|i|{
                        let pointer=&i.pointer;
                        let held=down && pointer.press_start_time().is_some_and(|at|i.time-at>=LIFT_HOLD);
                        let fast=pointer.primary_pressed() && !pointer.could_any_button_be_click();
                        (pointer.press_origin().filter(|_|pointer.primary_down()),held,fast)
                    });
                    if let Some(start)=origin.filter(|pos|response.interact_rect.contains(*pos)) {
                        if held || response.drag_started() || fast && ctx.layer_id_at(start)==Some(response.layer_id) {
                            self.start_position_drag(start,screen);
                        }
                    }
                }
            }
        }
        if has_music && (p>0.1 || layout.x[bar::MUSIC].is_some()) {
            let x=lerp(local_cx+layout.x[bar::MUSIC].unwrap_or(0.0),367.0+self.page_width.pos-PW-self.right_header_shift(),m);
            let y=lerp(15.0,18.0,m);
            paint::playback_bars(base,x,y,self.t,self.media.playing,theme::WHITE);
            if self.open && reveal>0.6 && base.hit(x-13.0,y-14.0,26.0,28.0,"header-music")
                .on_hover_text(crate::tr!("返回音乐播放页", "Back to Music"))
                .on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){self.show_page(0);}
        }
        let compact_alpha=1.0-smoothstep(0.0,0.22,p);
        let date_alpha=compact_alpha*clock_clearance;
        if date_alpha>0.004 {
            if let Some(day)=resident_day {
                day.draw_after_clock(&base.faded(date_alpha),pcx,self.settings.show_clock.then_some(clock.as_str()));
            }
        }
        if !self.compact_notices()&&p<0.1 {
            if let (Some(at),Some(x))=(self.notification_bell(),layout.x[bar::BELL]){
                let x=local_cx+x;paint::bell(&base.scaled(x,14.0,1.2),x,14.0,theme::WHITE,paint::bell_swing(self.t-at));
                base.circle(x+4.0,9.5,2.0,Color32::from_rgb(255,72,72));
                if self.module_on(MAIL_PAGE)&&base.hit(x-14.0,3.0,28.0,25.0,"bell-mail").clicked(){self.show_page(MAIL_PAGE);}
            }
        }
        if compact_alpha>0.004 {
            let c=base.faded(compact_alpha);let c=if compact_alpha<0.8{c.ghost()}else{c};
            self.draw_quota_bar(&c,local_cx,&layout);
            if let Some(x)=layout.x[bar::PERFORMANCE] {self.performance_bar(&c,local_cx+x);}
            self.draw_wireless_bar(&c,local_cx,&layout);
            if let Some(x)=layout.x[bar::WEATHER] { self.draw_pill_weather(&c,local_cx+x,&layout); }
            #[cfg(feature="sdk-js")]
            {
                let theme = self.pinned_canvas_theme();
                let mut clicked = None;
                for (index, (slot, display)) in layout.pinned_slots().zip(&self.pinned_displays).enumerate() {
                    if let Some(x) = layout.x[slot] {
                        let x = local_cx + x;
                        let width = layout.widths[slot];
                        let height = display.content_height(false);
                        if c.live && c.rect(x - width / 2.0, (BAR_H - height) / 2.0, width, height).intersect(c.painter.clip_rect()).is_positive() {
                            self.visible_plugin_pins.push(index);
                        }
                        if self.settings.hover_switch_pages && !self.open && self.pinned_has_hover_page(&display.plugin) {
                            if let Some(rect)=display.page_hover_rect(&c,x,15.0,width,false) {
                                self.hover_page_rects.push((self.dock(),false,rect,HoverTarget::Plugin(display.plugin.clone())));
                            }
                        }
                        if let Some(rect) = display.entry_rect(&c, x, 15.0, width, false) {
                            self.pinned_entry_rects.push((self.dock(),rect));
                        }
                        let (click, repaint_after, animating) =
                            display.draw(&c, x, 15.0, width, false, theme);
                        self.pinned_frame.include(repaint_after, animating);
                        if let Some(primary) = click {
                            clicked = Some((display.plugin.clone(),primary));
                        }
                    }
                }
                if let Some((id,primary)) = clicked {
                    self.click_pinned(base.ui.ctx(),&id,primary);
                }
            }
        }
        if self.pomo.running && compact_alpha>0.004 {
            if let Some(x)=layout.x[bar::FOCUS] {crate::focus_bar::draw(&base.faded(compact_alpha),local_cx+x,15.0,self.t,&self.pomo,self.phase_secs(self.pomo.phase),false);}
        }
    }

    #[cfg(feature="sdk-js")]
    fn plugin_pins_suppressed(&self, env: &Env) -> bool {
        #[cfg(windows)]
        if self.plugin_notice_detail_open() { return true; }
        self.effective_minimal() || self.notice.is_some() || self.hud_alpha > 0.003
            || self.island_lyrics_active() || env.fullscreen_hidden || env.screen_locked
    }

    #[cfg(feature="sdk-js")]
    pub(crate) fn pinned_canvas_theme(&self) -> crate::plugin_canvas_ui::CanvasTheme {
        crate::plugin_canvas_ui::CanvasTheme {
            palette: self.island_palette(),
            accent: None,
            background: self.island_overlay_fill(),
        }
    }

    /// 常驻内容：顶部停靠走共享元素过渡（药丸里的电池、时钟飞到顶栏）；
    /// 左右停靠时竖排内容随展开淡出，顶栏随面板内容淡入。
    fn resident_header(&mut self, base: &Card, panel: Rect, cx: f32, p: f32, reveal: f32, env: &Env, resident_day: Option<&ResidentDay>, cmds: &mut Vec<Cmd>) {
        if !self.side() {self.shared_header(base,cx,p,reveal,env,resident_day,cmds);return;}
        let bar_alpha=1.0-smoothstep(0.0,0.3,p);
        let minimal=self.effective_minimal()&&self.notification_bell().is_none();
        if bar_alpha>0.004 && !minimal {
            let c=base.shifted(panel.min.x-base.origin.x,panel.min.y-base.origin.y).faded(bar_alpha);
            let c=if bar_alpha<0.8 {c.ghost()} else {c};
            self.side_bar(&c,panel.width(),panel.height(),env,resident_day);
        }
        if reveal>0.004 {self.shared_header(&base.faded(reveal),base.origin.x+self.page_width.pos/2.0,1.0,reveal,env,None,cmds);}
    }

    fn update_pet(&mut self, env: &Env, cx: f32, top:f32) {
        let idle = self.idle_for();
        if self.pet.last_idle >= self.opts.pet_idle && idle < 1.0
            && matches!(self.pet.state, PetState::Dozing | PetState::Sleeping) {
            self.pet.waking_until = self.t + 2.2;
        }
        self.pet.last_idle = idle;
        self.pet.hovered = env.cursor.is_some_and(|p| (p.x-cx).abs() <= BAR_W/2.0+24.0 && (top..top+70.0).contains(&p.y));
        let low_battery=self.settings.show_battery && env.battery.is_some_and(|v|v<=20) && !env.charging;
        self.pet.worried = low_battery || env.network == Some(false);
        let allowed = self.pet_enabled();
        if !allowed { self.pet.reaction = None; self.pet.waking_until = 0.0; self.pet.expressions.clear(); }
        let available = allowed && !self.open && !self.drag_hot;
        let shown = available;
        self.pet_a = anim::approach(self.pet_a, if shown {1.0}else{0.0}, 9.0, self.dt);
        let visible = available && self.pet_a > 0.7 && self.progress() < 0.1;
        self.pet.advance(self.dt, visible);
        let state = self.pet_state();
        let temperatures=if allowed && self.settings.performance_temperature && self.module_on(PERFORMANCE_PAGE) {
            [self.performance.latest.cpu_temp,self.performance.latest.gpu_temp]
        }else{[None,None]};
        self.pet.environment(low_battery,temperatures,self.current_hour);
        let speed=self.drag_glide.filter(|_|available && bar::animations_enabled())
            .map_or(0.0,|glide|glide.vel/model::ISLAND_OFFSET_MAX as f32);
        self.pet.follow_drag(speed,self.dt);
        let gaze = env.cursor.map(|p| crate::pet::pointer_gaze(p.x-cx,p.y-top-15.0))
            .unwrap_or([(self.t as f32 * 0.35).sin()*0.8, 0.0]);
        self.pet.step(state, self.t, self.dt, gaze, visible);
    }

    // ---------------------------------------------------------------
    // 面板主体：页标题 + 页面（带切页过渡）+ 翻页箭头 + 页码豆
    // ---------------------------------------------------------------
    fn shows_hold_open(&self)->bool {
        #[cfg(all(windows, feature="sdk-js"))]
        if self.launcher_page().is_some() { return true; }
        self.hold_open || self.page==SHELF_PAGE && self.calendar.draft.is_none() && self.task_dialog.is_none()
    }

    pub(crate) fn right_header_shift(&self)->f32 {
        if cfg!(windows) && self.settings.show_tray_shortcut {
            // 托盘固定在图钉左侧，播放时把声波留在托盘左侧。
            return if self.media.is_music() {56.0} else {28.0};
        }
        if self.media.is_music() {28.0*smoothstep(0.0,0.65,self.hold_slot)}else{0.0}
    }

    #[cfg(windows)]
    fn draw_tray_shortcut(&self,c:&Card) {
        use crate::settings_window::{HiddenIconsAction, HiddenIconsEntry};
        if !self.settings.show_tray_shortcut || !self.open || self.reveal<0.85 {return;}
        let Some(button)=c.edge_control(326.0,4.0,26.0,28.0) else{return;};
        let entry=HiddenIconsEntry::Island;
        let busy=matches!(entry.current(c.ui.ctx()),HiddenIconsAction::Opening);
        let button=if busy {button.ghost().faded(0.55)} else {button};
        let label=crate::tr!("显示隐藏的图标", "Show hidden icons");
        let response=button.hit(326.0,4.0,26.0,28.0,"system-tray")
            .on_hover_text(label).on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,button.live,label));
        let (hover,press)=button.hover_t(&response);
        button.circle(339.0,18.0,12.0,Color32::from_white_alpha((hover*28.0+press*20.0) as u8));
        button.scaled(339.0,18.0,1.0-press*0.08).path(&[(334.5,20.0),(339.0,15.5),(343.5,20.0)],
            1.7,paint::mix(theme::GRAY,theme::WHITE,0.45+0.55*hover));
        if response.clicked() {entry.start(c.ui.ctx());}
    }

    fn draw_hold_open(&mut self,c:&Card) {
        // 声波先让出位置，再显示图钉；收回时按相反顺序。
        let alpha=smoothstep(if self.media.is_music(){0.65}else{0.0},1.0,self.hold_slot);
        if alpha<=0.001 {return;}
        let Some(button)=c.edge_control(354.0,5.0,25.0,26.0) else{return;};
        let visible=self.shows_hold_open();
        let button=button.faded(alpha);
        let button=if visible && alpha>0.8 {button}else{button.ghost()};
        let response=button.hit(354.0,5.0,25.0,26.0,"hold-open")
            .on_hover_text(if self.hold_open {crate::tr!("取消保持展开", "Unpin open")}else{crate::tr!("保持展开", "Keep open")})
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            self.hold_open=!self.hold_open;
            self.hover_lock=false;
            self.leave_since=None;
            self.forced_open_until=0.0;
        }
        let (hover,press)=button.hover_t(&response);
        let active=button.ui.ctx().animate_bool_with_time(egui::Id::new("hold-open-active"),self.hold_open,0.12);
        let bg=paint::mix(Color32::from_white_alpha((hover*30.0) as u8),Color32::from_rgb(35,77,65),active);
        let fg=paint::mix(paint::mix(theme::GRAY,theme::WHITE,hover),Color32::from_rgb(181,244,220),active);
        button.circle(367.0,18.0,10.5,bg);
        paint::hold_pin(&button.scaled(367.0,18.0,1.0-press*0.1),367.0,18.0,active,fg);
    }

    fn panel_body(&mut self, c: &Card, env: &Env, cmds: &mut Vec<Cmd>) -> bool {
        // 右上角的按钮跟着岛体右边走。
        let chrome=&c.shifted(self.page_width.pos-PW,0.0);
        #[cfg(windows)]
        self.draw_tray_shortcut(chrome);
        let settings_card=if self.side() {chrome.edge_control(380.0,4.0,28.0,28.0)} else {Some(chrome.clone())};
        if let Some(c)=settings_card {
            let settings=c.hit(380.0,4.0,28.0,28.0,"page-settings").on_hover_text(crate::tr!("打开{}设置窗口", "Open {} settings";self.navigation_page_name(self.page)));
            let (hover,press)=c.hover_t(&settings);
            #[cfg(all(windows, feature = "sdk-material"))]
            if !self.glassy() || self.glass_controls_ready() {
                c.material_circle_with_role(&settings,394.0,18.0,13.0,crate::material::ControlRole::Gear);
            }
            if self.glassy() {
                let scale=self.glass_control_scale(&settings,press);
                if !self.glass_controls_ready() {
                    paint::glass_disc(&c.scaled(394.0,18.0,scale),394.0,18.0,13.0,0.12+hover*0.72);
                }
                paint::gear(&c.scaled(394.0,18.0,0.8*scale),394.0,18.0,theme::WHITE);
            } else {
                c.circle(394.0,18.0,13.0,Color32::from_white_alpha((hover*24.0) as u8));
                paint::gear(&c.scaled(394.0,18.0,0.8*(1.0-press*0.08)),394.0,18.0,paint::mix(theme::GRAY,theme::WHITE,hover));
            }
            if settings.clicked(){self.open_page_settings(self.page);}
        }
        if self.subpage==Some(self.page) {
            c.text(15.0,25.0,"‹",19.0,W::Bold,theme::WHITE,H::Left);
            // 健康提醒设置沿用主页的标题 + 喝水/久坐切换，切到哪边就设置哪边。
            if self.page==2 && self.health_time {c.text(31.0,25.0,crate::tr!("提醒时段", "Reminder hours"),size::TITLE,W::Bold,theme::WHITE,H::Left);}
            else if self.page==2 {let sv=self.sit_view_t.pos.clamp(0.0,1.0);self.health_tabs(c,31.0,sv);}
            else {c.text(37.0,25.0,crate::tr!("专注设置", "Focus settings"),size::TITLE,W::Bold,theme::WHITE,H::Left);}
            // 「提醒时段」二级页的返回先回到健康提醒设置，再退出设置。
            if c.hit(9.0,7.0,28.0,23.0,"subpage-back").clicked(){
                if self.page==2 && self.health_time {self.health_time=false;} else {self.subpage=None;self.settings_editing=false;}
            }
            self.page_settings(c);self.nav(c);return false;
        }
        #[cfg(feature="sdk-js")]
        self.draw_plugin_keyboard(chrome, env, cmds);
        let e = self.page_e();
        let in_tx = e < PAGE_TURN_DURATION && self.page_from != self.page;
        if in_tx {
            // 两页共用一条淡入淡出曲线，避免正文同时过暗。
            let old_a = self.page_outgoing_opacity(e);
            let new_a = 1.0 - old_a;
            if old_a > 0.0 {
                let oc = c.faded(old_a).ghost();
                let old_header=c.faded(self.page_outgoing_title_opacity(e)).ghost();
                self.page_title(self.page_from, &old_header);
                self.render_page(self.page_from, &oc.shifted(self.page_from_offset+self.page_shift(self.page_from), 0.0), &old_header.shifted(self.page_shift(self.page_from), 0.0), env, &mut Vec::new());
            }
            let nc = c.faded(new_a);
            let nc = if e < 0.12 { nc.ghost() } else { nc };
            // 同一位置的标题先退后进，避免两个页面的汉字在中间帧叠成重影。
            let header=c.faded(Self::page_header_alpha(e));
            let header=if e<0.12 {header.ghost()}else{header};
            self.page_title(self.page, &header);
            self.render_page(self.page, &nc.shifted(self.page_slide_offset(e)+self.page_shift(self.page), 0.0), &header.shifted(self.page_shift(self.page), 0.0), env, cmds);
        } else {
            self.page_title(self.page, c);
            let c=&c.shifted(self.page_shift(self.page),0.0);
            self.render_page(self.page, c, c, env, cmds);
        }
        self.nav(c);
        if self.page==0 && c.live {self.draw_music_volume(c,cmds);}
        in_tx
    }

    #[cfg(feature="sdk-js")]
    fn draw_plugin_keyboard(&mut self, c: &Card, env: &Env, cmds: &mut Vec<Cmd>) {
        use crate::sdk_spike::local::plugin_keyboard::Session;
        if !self.open || env.screen_locked || env.fullscreen_hidden || self.is_editing() {
            return;
        }
        let Some((id, _)) = self.page.checked_sub(PAGE_NAMES.len()).and_then(|index| self.status_pages.get(index)) else { return; };
        let Some(keys) = self.plugins.keyboard_keys(id) else { return; };
        let Some(button) = c.edge_control(302.0, 5.0, 46.0, 25.0) else { return; };
        let active = self.plugin_keyboard.as_ref().is_some_and(|session| session.plugin == *id);
        let label = if active { "退出按键" } else { "键盘切页" };
        let response = button.hit(302.0, 5.0, 46.0, 25.0, "plugin-keyboard")
            .on_hover_text(if active { "按 Esc 或点击退出".into() } else { format!("启用后可按 {} 切页", keys.join("、")) })
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if active || response.hovered() {
            button.fill(302.0, 6.0, 46.0, 23.0, 5.0, Color32::from_white_alpha(27));
        }
        button.text(325.0, 21.0, label, 10.0, W::Semibold, theme::WHITE, H::Center);
        if response.clicked() {
            if active {
                self.plugin_keyboard = None;
            } else {
                self.plugin_keyboard = Some(Session::new(id.clone()));
                cmds.push(Cmd::Focus);
                c.ui.ctx().request_repaint();
            }
        }
    }

    #[cfg(feature="sdk-js")]
    fn keyboard_page_key(&self, page: usize) -> String {
        if let Some(key) = PAGE_SHORTCUT_KEYS.get(page) {
            (*key).into()
        } else {
            format!("plugin:{}", self.status_pages[page - PAGE_NAMES.len()].0)
        }
    }

    #[cfg(feature="sdk-js")]
    fn handle_plugin_keyboard(&mut self, ctx: &egui::Context, env: &Env, notice_detail: bool) {
        let jump = self.plugins.take_keyboard_jump();
        if !self.open || env.screen_locked || env.fullscreen_hidden || notice_detail || self.is_editing()
            || ctx.viewport(|viewport| viewport.ime_owns_keys)
        {
            self.plugin_keyboard = None;
            return;
        }
        let Some(mut session) = self.plugin_keyboard.take() else { return; };
        let focused = ctx.input(|input| input.focused);
        if !session.valid(focused) || self.plugins.keyboard_keys(&session.plugin).is_none()
            || focused && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            return;
        }
        if focused {
            let key = ctx.input(|input| input.events.iter().rev()
                .find_map(crate::sdk_spike::local::plugin_keyboard::digit));
            if let Some(key) = key {
                let pages = self.navigation_pages().map(|page| serde_json::json!({
                    "id": self.keyboard_page_key(page),
                    "name": self.navigation_page_name(page),
                })).collect();
                session.send(&mut self.plugins, key, pages);
            }
        }
        let page = jump.and_then(|(token, page)| (focused && session.accept(&token)).then_some(page));
        if session.pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        self.plugin_keyboard = Some(session);
        let target = page.and_then(|id| self.navigation_pages().find(|&page| self.keyboard_page_key(page) == id));
        if let Some(page) = target {
            self.show_page(page);
        }
    }

    fn page_title(&self, page: usize, c: &Card) {
        let base = 25.0;
        #[cfg(feature="sdk-js")]
        if page>=PAGE_NAMES.len() {
            let accent=self.status_pages.get(page-PAGE_NAMES.len())
                .and_then(|(id,_)|self.plugins.status_title_accent(id));
            crate::plugin_status_ui::draw_title(
                c,self.navigation_page_name(page),accent,self.island_overlay_fill(),
            );
            return;
        }
        let (a, b, col) = match page {
            0 | CALENDAR_PAGE => return,
            1 => (crate::tr!("番茄", "Pomodoro"), crate::tr!("专注", ""), theme::RED_TOP),
            // 健康页的标题由页面自己画（「健康提醒」+ 喝水/久坐分段切换）。
            2 => return,
            // 置物架的标题就是「置物架 | 剪贴板」分栏，由页面自己画。
            3 => return,
            4 => (crate::tr!("待办", "Tasks"), crate::tr!("清单", ""), theme::GREEN),
            5 => (crate::tr!("邮箱", "Mail"), "", theme::CYAN),
            6 => (crate::tr!("AI", "AI "), crate::tr!("额度", "Usage"), theme::SOFT_GREEN),
            TWOFA_PAGE => (crate::tr!("两步", "2FA"), crate::tr!("验证", " Codes"), theme::CYAN),
            8 if self.weather.solar_open => (crate::tr!("日出", "Sunrise "), crate::tr!("日落", "& Sunset"), theme::YELLOW),
            PERFORMANCE_PAGE => (crate::tr!("系统", "Performance"), crate::tr!("性能", ""), crate::performance_ui::CPU_COLOR),
            8 => (crate::tr!("当地", "Local "), crate::tr!("天气", "Weather"), theme::CYAN),
            // 详情页的标题带返回箭头，由页面自己画。
            BLUETOOTH_PAGE if self.wireless_focus.is_some() && self.wireless_devices.len()>1 => return,
            OFFICE_PAGE => (crate::tr!("工作", "Work"), crate::tr!("台", "bench"), theme::LINK_SOFT),
            BLUETOOTH_PAGE => (crate::tr!("无线", "Wireless "), crate::tr!("设备", "Devices"), theme::CYAN),
            TIME_ISLAND_PAGE => (crate::tr!("时光", "Time "), crate::tr!("岛", "Isle"), theme::CYAN),
            _ => (crate::tr!("岛仔", "Daozai "), crate::tr!("设置", "Settings"), theme::WHITE),
        };
        let wa = c.text(15.0, base, a, size::TITLE, W::Bold, theme::WHITE, H::Left);
        if !b.is_empty() {
            c.text(15.0 + wa + 1.5, base, b, size::TITLE, W::Bold, col, H::Left);
        }
    }

    fn nav(&mut self, c: &Card) {
        let all_pages:Vec<_>=self.navigation_pages().collect();
        if all_pages.len()<2 { return; }
        let shortcuts = self.page_shortcuts_enabled();
        if !shortcuts || !self.settings.hide_page_arrows {
            // 停靠方式决定箭头的锚点，切页改变面板高度时仍可原地点击。
            let anchor_y=68.0;
            let arrow_y=match self.dock() {
                model::Dock::Top=>anchor_y,
                model::Dock::Bottom=>c.to_local(c.painter.clip_rect().center_bottom()).y-(PH-anchor_y),
                model::Dock::Left|model::Dock::Right=>anchor_y+(self.page_height.pos-PH)/2.0,
            };
            let radius = NAV_ARROW_HIT_RADIUS;
            // 工作台把箭头收到底部两角，整个正文都留给内容；岛体变宽时箭头跟着滑过去。
            let wide=anim::clamp01((self.page_width.pos-PW)/(self.settings.office_size.width()-PW));
            let arrow_y=lerp(arrow_y,self.page_height.pos-16.0,wide);
            let edge=lerp(NAV_ARROW_X,30.0,wide);
            if c.live {
                let pointer=c.ui.input(|input|input.pointer.latest_pos());
                self.nav_hold=self.nav_hold.filter(|(_,at)|pointer.is_some_and(|pointer|pointer.distance(*at)<=(radius+4.0)*c.s));
            }
            // 面板变窄后，固定的箭头可能在岛体外面，绘制和点击都不受面板裁剪。
            let screen=c.ui.ctx().screen_rect();
            let free=egui::Ui::new(c.ui.ctx().clone(),egui::Id::new("nav-hold"),egui::UiBuilder::new().layer_id(c.ui.layer_id()).max_rect(screen));
            for (x, direction, id) in [(edge,-1.0,"nav-l"),(self.page_width.pos-edge,1.0,"nav-r")] {
                let held=self.nav_hold.filter(|(next,_)|c.live && *next==(direction>0.0));
                let away=held.is_some_and(|(_,at)|c.to_local(at).distance(Pos2::new(x,arrow_y))>0.5);
                let (x,arrow_y)=held.map_or((x,arrow_y),|(_,at)|{let at=c.to_local(at);(at.x,at.y)});
                let arrow_card=if held.is_some() {
                    let mut card=Card {ui:&free,..c.clone()};
                    card.painter.set_clip_rect(screen);
                    if away {card.circle(x,arrow_y,radius,Color32::from_black_alpha(235));}
                    Some(card)
                } else if self.side() {c.edge_control(x-radius,arrow_y-radius,radius*2.0,radius*2.0)} else {Some(c.clone())};
                let Some(arrow_card)=arrow_card else {continue};
                let button=arrow_card.hit(x-radius,arrow_y-radius,radius*2.0,radius*2.0,id);
                let (hover,press)=arrow_card.hover_t(&button);
                #[cfg(all(windows, feature = "sdk-material"))]
                if !self.glassy() || self.glass_controls_ready() {
                    let role=if direction>0.0 {crate::material::ControlRole::NavR} else {crate::material::ControlRole::NavL};
                    let radius=if self.glassy() {12.0} else {9.0*(1.0-0.08*press)};
                    arrow_card.material_circle_with_role(&button,x,arrow_y,radius,role);
                }
                if self.glassy() {
                    paint::chevron_glass(&arrow_card,x,arrow_y,direction,hover,self.glass_control_scale(&button,press),self.glass_controls_ready());
                } else {
                    paint::chevron(&arrow_card,x,arrow_y,direction,hover,press);
                }
                if button.clicked() {
                    if self.office_on() {self.nav_hold=Some((direction>0.0,arrow_card.pos(x,arrow_y)));}
                    self.navigate_page(direction>0.0);
                }
            }
        }
        // 页数较多时，底栏随当前页移动，滚轮仍可切到每一页。
        let max_slots=if shortcuts {PAGE_NAMES.len()}else{40};
        let current=all_pages.iter().position(|&page|page==self.page).unwrap_or_default();
        let start=current.saturating_sub(max_slots/2).min(all_pages.len().saturating_sub(max_slots));
        let pages=&all_pages[start..(start+max_slots).min(all_pages.len())];
        let dot_width=|page:usize|self.dots.get(page).map_or(if page==self.page {16.0}else{4.0},|dot|dot.pos);
        let gap = if shortcuts { if pages.len()>=13 { 1.5 } else { 3.0 } } else { 4.0 };
        let dot_scale = if shortcuts { if pages.len()>=13 { 0.6 } else { 0.75 } } else { 1.0 };
        let dot_size = 4.0 * dot_scale;
        let dot_y = if shortcuts {
            self.page_height.pos - PAGE_SHORTCUT_ROW_H / 2.0
        } else {
            self.page_height.pos - 7.2
        };
        // 图标和页码点共用底部一行，按可见页面的数量整体居中。
        let dots_width = pages.iter().copied().map(dot_width).sum::<f32>() * dot_scale
            + gap * (pages.len() - 1) as f32;
let group_gap = if pages.len()>=12 {10.0}else{14.0};
        // 页面全开时略微收窄图标间距，整行不碰到岛边。
        let shortcut_slot = ((self.page_width.pos - 24.0 - group_gap - dots_width) / pages.len() as f32).min(if pages.len()>=12 {25.0}else{26.0});
        let shortcut_width = if shortcuts { shortcut_slot * pages.len() as f32 + group_gap } else { 0.0 };
        let mut x = (self.page_width.pos - dots_width - shortcut_width) / 2.0;
        let mut clicked = None;
        let track_hover=self.settings.hover_switch_pages && c.live;
        if shortcuts {
            let row_width = dots_width + shortcut_width;
            // 只在整行已经露出时显示，避免展开过程点击穿到正文控件。
            let Some(row) = c.edge_control(x - 2.0, dot_y - 11.0, row_width + 4.0, 22.0) else { return; };
            for &page in pages {
                let center = x + shortcut_slot / 2.0;
                let button = row.hit(x, dot_y - 11.0, shortcut_slot, 22.0, ("page-shortcut", page))
                    .on_hover_text(self.navigation_page_name(page))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let (hover, press) = row.hover_t(&button);
                let (ink, bg) = if page == self.page {
                    let accent = self.active_page_shortcut_colors()
                        .and_then(|colors| PAGE_SHORTCUT_KEYS.get(page).and_then(|key|colors.get(*key)))
                        .map_or(theme::GRAY, |&[r, g, b]| Color32::from_rgb(r, g, b));
                    (paint::mix(accent, theme::WHITE, 0.45), paint::alpha(accent, 0.30))
                } else {
                    (paint::mix(Color32::from_gray(174), theme::WHITE, hover),
                        Color32::from_white_alpha((hover * 25.0) as u8))
                };
                row.fill(center - 10.5, dot_y - 9.0, 21.0, 18.0, 5.0, bg);
                let icon=row.scaled(center, dot_y, 1.0 - 0.08 * press);
                if page<PAGE_NAMES.len() {
                    paint::page_shortcut_icon(&icon, page, center, dot_y, ink);
                } else {
                    #[cfg(feature="sdk-js")]
                    let custom_icon = self.status_pages.get(page-PAGE_NAMES.len())
                        .and_then(|(id, _)| self.plugins.navigation_icon(id));
                    #[cfg(feature="sdk-js")]
                    let use_default_icon = if let Some(custom_icon) = custom_icon {
                        crate::plugin_canvas_ui::draw_navigation_icon(
                            &icon.painter, icon.rect(center-9.0,dot_y-9.0,18.0,18.0),
                            custom_icon.commands(), ink,
                        );
                        false
                    } else {
                        true
                    };
                    #[cfg(not(feature="sdk-js"))]
                    let use_default_icon = true;
                    if use_default_icon {
                        icon.seg((center-5.0,dot_y+4.0),(center-5.0,dot_y+1.0),1.7,ink);
                        icon.seg((center,dot_y+4.0),(center,dot_y-4.0),1.7,ink);
                        icon.seg((center+5.0,dot_y+4.0),(center+5.0,dot_y-1.0),1.7,ink);
                    }
                }
                if track_hover && row.live && button.interact_rect.is_positive() {
                    self.hover_page_rects.push((self.settings.dock,self.open,button.interact_rect,HoverTarget::Page(page)));
                }
                if button.clicked() { clicked = Some(page); }
                x += shortcut_slot;
            }
            row.seg((x + group_gap / 2.0, dot_y - 6.0), (x + group_gap / 2.0, dot_y + 6.0), 1.0, Color32::from_gray(55));
            x += group_gap;
        }
        for &i in pages {
            let w = dot_width(i).max(3.0) * dot_scale;
            let on = anim::remap(w, 4.0 * dot_scale, 16.0 * dot_scale);
            let col = paint::mix(Color32::from_rgb(92, 92, 96), theme::WHITE, on);
            c.fill(x, dot_y - dot_size / 2.0, w, dot_size, dot_size / 2.0, col);
            let extra = gap / 2.0;
            let hr = c.hit(x - extra, dot_y - 6.0, w + gap, 12.0, ("dot", i));
            hr.clone().on_hover_text(self.navigation_page_name(i));
            if track_hover && hr.interact_rect.is_positive() {
                self.hover_page_rects.push((self.settings.dock,self.open,hr.interact_rect,HoverTarget::Page(i)));
            }
            if hr.hovered() && i != self.page {
                c.fill(x - 1.0, dot_y - dot_size / 2.0 - 1.0, w + 2.0, dot_size + 2.0, 3.0, Color32::from_white_alpha(28));
            }
            if hr.clicked() {
                clicked = Some(i);
            }
            x += w + gap;
        }
        if let Some(i) = clicked {
            let dir = if all_pages.iter().position(|&page|page==i).is_some_and(|index|index>current) {1.0}else{-1.0};
            self.go(i, dir);
        }
    }

    #[cfg(feature="sdk-js")]
    fn status_values_blocked(&self, env: &Env) -> bool {
        #[cfg(all(windows,feature="sdk-material"))]
        if self.material_capture_forced || self.office_protecting() {return true;}
        let exclude=self.settings.exclude_from_capture || self.capture_exclusion_request==Some(true);
        crate::plugin_status_ui::sensitive_values_blocked(exclude,env)
    }

    #[cfg(all(test, windows, feature="sdk-js"))]
    pub(crate) fn use_codex_live_test_connection(&mut self, url: String, token: &str) {
        self.codex_live = crate::sdk_spike::codex_live::Client::for_test(url, token);
    }

    #[cfg(all(windows, feature="sdk-js"))]
    fn tick_codex_live(&mut self, ctx: &egui::Context, env: &Env) {
        let authorized = self.plugins.codex_live_granted(crate::codex_live_ui::SAMPLE_ID);
        self.codex_live.poll(authorized && !env.screen_locked, ctx);
        let on_page = self.page.checked_sub(PAGE_NAMES.len()).and_then(|index| self.status_pages.get(index))
            .is_some_and(|(id, _)| id == crate::codex_live_ui::SAMPLE_ID);
        if !authorized || !on_page || !self.open || env.screen_locked || env.fullscreen_hidden {
            self.codex_panel.reset();
        }
    }

    fn render_page(&mut self, page: usize, c: &Card, header: &Card, env: &Env, cmds: &mut Vec<Cmd>) {
        #[cfg(all(windows, feature = "sdk-js"))]
        if page.checked_sub(PAGE_NAMES.len()).and_then(|index| self.status_pages.get(index))
            .is_some_and(|(id, _)| id == crate::christmas_desktop::PLUGIN_ID)
        {
            let visible = self.open && !env.fullscreen_hidden && !env.screen_locked;
            if c.live { self.plugin_form_focused = false; }
            self.christmas_page(c, header, visible);
            return;
        }
        #[cfg(all(windows, feature="sdk-js"))]
        if page == self.page && self.codex_live.is_configured()
            && page.checked_sub(PAGE_NAMES.len()).and_then(|index| self.status_pages.get(index))
                .is_some_and(|(id, _)| id == crate::codex_live_ui::SAMPLE_ID && self.plugins.codex_live_granted(id))
        {
            let visible = self.open && !env.fullscreen_hidden && !env.screen_locked;
            if visible {
                self.codex_panel.heading(c, self.codex_live.pending().len());
            }
            if self.codex_panel.opened {
                let show_details = visible && !self.status_values_blocked(env);
                let response = self.codex_panel.draw(c, &mut self.codex_live, show_details);
                if c.live {
                    self.plugin_form_focused = response.focused;
                    if response.request_focus { cmds.push(Cmd::Focus); }
                    self.plugin_canvas_frame = Some((page, crate::plugin_status_ui::InteractionResponse {
                        canvas_scroll: response.scroll_area,
                        ..Default::default()
                    }));
                }
                return;
            }
        }
        #[cfg(feature="sdk-js")]
        if let Some((id,_))=page.checked_sub(PAGE_NAMES.len()).and_then(|index|self.status_pages.get(index)) {
            let backdrop=crate::plugin_status_ui::StatusBackdrop{
                palette:self.island_palette(),island:self.island_overlay_fill(),
            };
            let hide_sensitive = !self.open || self.status_values_blocked(env);
            let block_actions = !self.open || crate::plugin_status_ui::plugin_actions_blocked(env);
            let visible=self.open && !env.fullscreen_hidden && !env.screen_locked;
            if !visible && c.live {self.plugins.clear_island_prompts();}
            let mut page_card=if visible {c.clone()} else {c.ghost()};
            // 标题卡停在原地，切页内容平移时也不能侵入两侧的翻页热区。
            let mut clip = page_card.painter.clip_rect();
            clip.min.x = clip.min.x.max(header.pos(STATUS_BODY_MARGIN, 0.0).x);
            clip.max.x = clip.max.x.min(header.pos(PW - STATUS_BODY_MARGIN, 0.0).x);
            page_card.painter.set_clip_rect(clip);
            #[cfg(windows)]
            if self.plugins.draw_submission(&page_card, id, block_actions || hide_sensitive) {
                if c.live { self.plugin_form_focused=false; }
                return;
            }
            if self.plugins.lyrics_preview_pending() {
                if page_card.live {
                    let position = self.lyric_position();
                    let sample = self.ly.lyrics.as_ref().filter(|l| !hide_sensitive && !self.music_lyrics_limited()
                        && l.synced && lyric_key_matches(&self.ly.key,&self.media)).and_then(|l| {
                        let i = l.index_at(position)?;
                        Some((l.lines.get(i)?, position, l.line_end(i, self.media.duration as f32)))
                    });
                    let player_lyrics=self.settings.lyrics_enabled;
                    self.plugins.draw_lyrics_preview(&page_card,id,block_actions,sample,&mut self.settings);
                    if self.settings.lyrics_enabled!=player_lyrics { self.show_lyrics=self.settings.lyrics_enabled; }
                    self.plugin_form_focused=false;
                }
                return;
            }
            let prompt_pending=self.plugins.island_prompt_pending();
            let interaction=self.plugins.draw_status_controls(&page_card,id,backdrop,hide_sensitive,block_actions,env.interaction_interval);
            if prompt_pending {
                if c.live { self.plugin_form_focused=false; }
                return;
            }
            #[cfg(windows)]
            if let Some((label,url,time))=self.plugins.source_attribution(id) {
                let top=self.plugins.status_height(id, self.plugin_page_has_native_dots());
                crate::plugin_status_ui::draw_attribution(&page_card,id,top,label,url,time);
            }
            #[cfg(windows)]
            if self.plugins.file_drop_spec(id).is_some() {
                let mut top = self.plugins.status_height(id, self.plugin_page_has_native_dots());
                if self.plugins.source_attribution(id).is_some() { top += crate::plugin_status_ui::ATTRIBUTION_HEIGHT; }
                let hovering = self.active_file_drop(env) == Some(id.as_str())
                    && env.cursor.is_some_and(|cursor| c.painter.clip_rect().contains(cursor))
                    && c.ui.input(|input| !input.raw.hovered_files.is_empty());
                let nav_space = if self.page_shortcuts_enabled() { PAGE_SHORTCUT_ROW_H + 24.0 } else { 31.0 };
                let footer = c.to_local(c.painter.clip_rect().max).y - nav_space;
                self.plugin_file_drop.draw(&page_card, &self.plugins, id, (top - 4.0).min(footer), hovering);
            }
            if c.live {
                self.plugin_form_focused=interaction.focused;
                if interaction.gained_focus {cmds.push(Cmd::Focus);}
                self.plugin_canvas_frame=Some((page,interaction));
            }
            return;
        }
        // 页面内容横向滑动，右侧操作只随切页淡入淡出，避免滑过图钉。
        let actions=header.shifted(-self.right_header_shift(),0.0);
        #[cfg(any(feature="sdk-js",feature="sdk-wasm"))]
        if page==4 && crate::sdk_spike::live_card(c){return;}
        match page {
            0 => self.page_music(c, env, cmds),
            1 => self.page_focus(c, header, env),
            2 => self.page_water(c, header, env),
            3 => self.page_shelf(c, header, env, cmds),
            4 => {self.page_todo(c, env, cmds);
                #[cfg(feature="sdk-js")]
                if self.plugins.card(c) {
                    self.settings_tab=PAGE_SETTINGS_TABS[TODO_PAGE];
                    self.open_settings();
                }
            }
            5 => self.page_mail(c, env, cmds),
            6 => self.page_quota(c,&actions),
            PERFORMANCE_PAGE => self.page_performance(c),
            8 => self.page_weather(c,&actions,env,cmds),
            TIME_ISLAND_PAGE => self.page_time_island(c,&actions,env,cmds),
            BLUETOOTH_PAGE => self.page_wireless(c,env),
OFFICE_PAGE => self.page_office(c,env,cmds),
            CALENDAR_PAGE => self.page_calendar(c,header,env,0),
            TWOFA_PAGE => self.page_twofa(c,env,cmds),
            _ => self.page_settings(c),
        }
    }

    fn toast_layer(&mut self, c: &Card, base_y:f32)->Option<Rect> {
        let Some((msg, at)) = self.toast.clone() else { return None };
        let e = (self.t - at) as f32;
        if e > 2.4 {
            self.toast = None;
            return None;
        }
        let a = smoothstep(0.0, 0.16, e) * (1.0 - smoothstep(2.1, 2.4, e));
        let rise = (1.0 - anim::ease_out_cubic(e / 0.3)) * 6.0;
        let msg=c.fit(&msg,size::BODY,W::Regular,310.0);
        let w = c.text_w(&msg, size::BODY, W::Regular) + 26.0;
        let tc = c.faded(a);
        let y = base_y + rise;
        let center = self.page_width.pos / 2.0;
        tc.fill(center - w / 2.0, y, w, 22.0, 11.0, Color32::from_rgb(44, 44, 48));
        tc.text(center, y + 15.0, &msg, size::BODY, W::Regular, theme::WHITE, H::Center);
        Some(tc.rect(center-w/2.0,y,w,22.0))
    }

    // ---------------------------------------------------------------
    // 每帧推进：番茄钟、饮水提醒、跨天
    // ---------------------------------------------------------------
    fn tick(&mut self, env: &Env, dt: f32, elapsed: f32) {
        self.tick_office(env);
        if self.toast.as_ref().is_some_and(|(_,at)|self.t-at>2.4){self.toast=None;}
        // 跳转后先用本地目标位置显示；播放器回报追上了、换歌了或超时就交还真实位置。
        let seek_done=self.music_seek_ui.as_ref().is_some_and(|(target,title)|{
            (self.media.duration>0.0 && (self.media.position-*target).abs()<1.5)
                || self.t>=self.music_seek_quiet_until || &self.media.title!=title
        });
        if seek_done {self.music_seek_ui=None;}
        if self.music_restart_at.is_some_and(|at|self.t>=at+1.5){self.music_restart_at=None;}
        if env.today != self.today {
            self.today = env.today.clone();
            self.water = model::Water::load(&env.today);
            self.last_drink=None;
            self.water_ml = self.water.drunk_ml as f32;
            self.water_ring.snap(self.water.percent() / 100.0);
        }
        #[cfg(feature="sdk-js")]
        let mut focus_finished=None;
        if self.pomo.running && !self.module_on(FOCUS_PAGE) {self.pomo.running=false;}
        if self.pomo.running {
            self.pomo.remaining -= elapsed;
            if self.pomo.remaining <= 0.0 {
                let next = match self.pomo.phase {
                    Phase::Focus => {
                        #[cfg(feature="sdk-js")]
                        {focus_finished=Some(self.pomo.configured_minutes);}
                        self.pet.react(PetState::Happy);
                        Phase::Rest
                    }
                    Phase::Rest => Phase::Focus,
                };
                self.pomo.phase = next;
                self.pomo.reset_remaining(self.phase_secs(next));
                self.pomo.running = false;
                self.pomo.completion_pending=self.settings.notifications;
                let reminder = match next {
                    Phase::Focus => crate::tr!("该专注时间了", "Time to focus"),
                    Phase::Rest => crate::tr!("该休息了", "Time for a break"),
                };
                self.alert("专注计时", reminder, 1, true);
            }
        }
        self.ring_shown.target = (self.pomo.remaining / self.phase_secs(self.pomo.phase)).clamp(0.0, 1.0);
        self.ring_shown.step(dt);
        self.reset_spin.step(dt);
        self.todo_pop.step(dt);

        if !self.settings.notifications && self.health_pending.iter().any(|pending| *pending) {
            // 清理关闭提醒时留下的待处理状态，保留计时，恢复提醒后可以正常触发。
            self.health_pending = [false, false];
            model::save_health_pending(self.health_pending);
            self.clear_module_reminders(WATER_PAGE);
        }
        let health_reminders_active = self.settings.notifications && self.module_on(WATER_PAGE) && self.remind_window(env);
        if health_reminders_active && self.water.remind && !self.health_pending[HealthReminder::Water as usize] && self.water.percent() < 100.0 && self.t - self.last_reminder >= self.settings.water_minutes as f64 * 60.0 {
            self.alert("喝水时间到了", crate::tr!("休息一下，喝 {} ml 水吧", "Take a break and drink {} mL of water"; self.settings.serving_ml), 2, true);
        }
        // 专注阶段不打断，等专注结束（通常正好进入休息）再提醒。
        let focusing = self.pomo.running && self.pomo.phase == Phase::Focus;
        if health_reminders_active && self.settings.sit_remind && !self.health_pending[HealthReminder::Sit as usize] && !focusing && self.t >= self.sit_due() {
            self.alert(SIT_TITLE, crate::tr!("起来走走，休息一下", "Get up and take a short walk"), 2, true);
        }
        let now = format!("{} {}", env.today, env.clock.get(..5).unwrap_or("00:00"));
        let todo_on=self.module_on(TODO_PAGE);
        #[cfg(feature="sdk-js")]
        {
            let plugin_start=std::time::Instant::now();
            let calendar_on=self.module_on(CALENDAR_PAGE);
            let quota_on=self.quota_active();
            self.plugins.set_wireless_enabled(self.module_on(BLUETOOTH_PAGE));
            self.plugins.update_quota_shares(&self.quota, quota_on);
            let island_visible = !env.fullscreen_hidden && !env.screen_locked;
            let shown_page = self.plugin_canvas_frame.as_ref()
                .filter(|(page, _)| island_visible && self.open && *page == self.page)
                .and_then(|(page, _)| self.status_pages.get(page - PAGE_NAMES.len()));
            let pins_visible = !self.open && !self.plugin_pins_suppressed(env);
            let pins = &self.pinned_displays;
            let visible_pin_slots = &self.visible_plugin_pins;
            self.plugins.tick_features_with_visible_status(todo_on, calendar_on, quota_on, &env.today, |id| {
                shown_page.is_some_and(|(shown, _)| shown == id)
                    || pins_visible && visible_pin_slots.iter().any(|&slot| pins[slot].plugin == id)
            });
            #[cfg(windows)]
            if self.plugins.plugin_upgrade_prompt(
                island_visible && !env.recording && !self.settings_open
                    && !self.open && !self.plugins.island_prompt_pending(),
            ) {
                self.settings_tab = crate::extras::SETTINGS_TAB_PLUGINS;
                self.open_settings();
            }
            if let Some(succeeded) = self.plugins.take_pinned_action_result() {
                self.say(if succeeded { crate::tr!("操作已完成", "Action complete") }
                    else { crate::tr!("操作失败", "Action failed") });
                self.toast_below = true;
            }
            if let Some(minutes)=focus_finished {
                self.plugins.focus_finished(chrono::Utc::now().timestamp(),minutes,todo_on,calendar_on,quota_on);
            }
            #[cfg(windows)]
            for notice in self.plugins.take_script_notices(self.settings.notifications,chrono::Utc::now().timestamp_millis()) {
                self.receive_plugin_notice(notice);
            }
            self.sync_status_pages();
            crate::resources::PLUGIN_FRAME_US.store(plugin_start.elapsed().as_micros() as usize,std::sync::atomic::Ordering::Relaxed);
        }
        let due: Vec<_> = self.todos.items.iter().enumerate().filter(|(_, item)| todo_on && item.reminder_due(&now)).map(|(i,item)| (i,item.text.clone())).collect();
        for (i,text) in due { self.todos.items[i].mark_reminded(&now); self.todos.save(); self.alert("待办到时间了", text, 4, true); }
        // v0.5.5 会议提醒：.ics 里的开始时间，默认提前 15 分钟（可设 5/15/30）。
        // v0.5.6 起日历（CalDAV）事件走同一套：同一场会（UID + DTSTART）只提醒一次，
        // 邮件和日历两条来源撞上了也只弹一次。
        let lead = self.settings.mail_ics as i64 * 60;
        let now_ts = chrono::Local::now().timestamp();
        let mut picks = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        // 会议提醒点开后进入日程页；日程模块关闭时不再提醒（含邮件邀请）。
        let calendar_on=self.module_on(CALENDAR_PAGE);
        for entry in self.calendar.local.iter().filter(|_|calendar_on) {
            let Some(at)=entry.reminder_at() else{continue;};
            let key=calendar::dedupe_key(&entry.event);
            let cutoff=if entry.event.all_day{at+60}else{entry.event.start+60};
            if now_ts>=at && now_ts<cutoff && !self.mail.fired.contains(&key) && seen.insert(key.clone()) {
                picks.push((key,entry.event.clone(),"本机日程".into(),CALENDAR_PAGE));
            }
        }
        for (m,provider) in self.calendar_work_events(None).into_iter().filter(|_|calendar_on) {
            let left = m.start - now_ts;
            let key = calendar::dedupe_key(m);
            if !m.all_day && left <= lead && left > -60 && !self.mail.fired.contains(&key) && seen.insert(key.clone()) {
                let source=provider.map(calendar::Provider::chinese_label).unwrap_or("日历");
                picks.push((key, m.clone(), source.to_string(), CALENDAR_PAGE));
            }
        }
        if calendar_on && self.mail_active() {
            for m in self.mail.recent.iter().filter_map(|m| m.meeting.as_ref()).filter(|m|!self.mail_event_ignored(m)) {
                let left = m.start - now_ts;
                let key = calendar::dedupe_key(m);
                if !m.all_day && left <= lead && left > -60 && !self.mail.fired.contains(&key) && seen.insert(key.clone()) {
                    picks.push((key, m.clone(), "邮件邀请".to_string(), CALENDAR_PAGE));
                }
            }
        }
        for (key, meeting, source, page) in picks {
            self.mail.fired.insert(key);
            self.meeting_alert(meeting, source, page);
        }
        self.water_ring.target = self.water.percent() / 100.0;
        self.water_ring.step(dt);
        self.water_ml = anim::approach(self.water_ml, self.water.drunk_ml as f32, 9.0, dt);
        self.water_view_t.target = self.water_view as f32;
        self.water_view_t.step(dt);
        self.sit_view_t.target = if self.sit_mode { 1.0 } else { 0.0 };
        self.sit_view_t.step(dt);
        self.remind_t.target = if self.water.remind { 1.0 } else { 0.0 };
        self.remind_t.step(dt);
        self.sit_t.target = if self.settings.sit_remind { 1.0 } else { 0.0 };
        self.sit_t.step(dt);
        // 剪贴板记录同时受置物架模块和记录开关控制。
        if self.clipboard.is_enabled() != self.clipboard_active() {
            self.clipboard.set_enabled(self.clipboard_active());
        }
        self.shelf_scroll.target = self.shelf_first as f32;
        #[cfg(windows)]
        self.poll_shelf_tools();
        self.shelf_scroll.step(dt);
        if let Some(at) = self.confirm_clear {
            if self.t - at > 3.0 {
                self.confirm_clear = None;
            }
        }
    }

    /// 媒体进度在两次 SMTC 刷新之间按时间外推，进度条才会连续走动。
    fn update_media(&mut self, env: &Env, ctx: &egui::Context) {
        let m = &env.media;
        if !self.module_on(MUSIC_PAGE) || !(m.is_music() || self.settings.browser_audio && m.browser_audio()) {
            self.music_seek_ui=None;
            self.music_restart_at=None;
            self.music_volume_ui=None;
            self.music_volume_quiet_until=0.0;
            self.music_volume_open=false;
            self.media=NowPlaying::default();
            self.media_anchor=(String::new(),0.0,0.0,false);
            self.music_artwork=None;
            self.ly=LyricsState::default();
            return;
        }
        let a = &self.media_anchor;
        if a.0 != m.title || (a.1 - m.position).abs() > 0.01 || a.3 != m.playing {
            self.media_anchor = (m.title.clone(), m.position, env.t, m.playing);
        }
        let mut np = m.clone();
        if self.media.source!=m.source || m.volume.is_none(){self.music_volume_open=false;}
        if self.media.source!=m.source || self.t>=self.music_volume_quiet_until || m.volume.is_none() {
            self.music_volume_ui=m.volume;
        }
        if m.playing {
            let (_, pos, _, _) = &self.media_anchor;
            np.position = if let Some(sampled)=m.sampled_at {m.position+sampled.elapsed().as_secs_f64()}
                else {*pos};
            if m.duration>0.0 {np.position=np.position.min(m.duration);}
        }
        // 网易云的 song_id 只来自本机日志，SMTC 那一路没有；None 与 Some 之间来回不是换歌，不能每次都清空歌词重查。
        let other_song=matches!((self.media.song_id,np.song_id),(Some(old),Some(new)) if old!=new);
        if self.media.source != np.source || other_song { self.ly=LyricsState::default(); }
        self.media = np;
        // 播放器版本比已适配的旧、歌词无法同步：岛下浮出一句提示（与网易云不支持跳转的提示同一样式），同一播放器版本只提醒一次。
        #[cfg(windows)]
        if let Some(message)=crate::smtc::music_compat::take_update_notice() {self.say(message);self.toast_below=true;}
        if let Some(image)=&self.media.artwork {
            if !self.music_artwork.as_ref().is_some_and(|(old,_)|std::sync::Arc::ptr_eq(old,image)) {
                self.music_artwork=Some((image.clone(),ctx.load_texture("music-artwork",image.clone(),egui::TextureOptions::LINEAR)));
            }
        } else {self.music_artwork=None;}
    }

    fn poll_lyrics(&mut self) {
        if !self.media.is_music(){self.ly=LyricsState::default();return;}
        if !self.show_lyrics && !self.settings.island_lyrics {self.ly=LyricsState::default();return;}
        let np = &self.media;
        if np.title.is_empty(){self.ly=LyricsState::default();return;}
        let key = format!("{}|{}|{:.0}", np.title, np.artist, np.duration);
        let id_arrived=key==self.ly.key && !self.ly.loading && self.ly.song_id.is_none() && np.song_id.is_some()
            && (np.source.eq_ignore_ascii_case("bodian_pc.exe") || !self.ly.lyrics.as_ref().is_some_and(|lyrics|lyrics.synced));
        if key != self.ly.key {
            let change=self.ly.song.as_ref().map_or(SongChange::Different,|song|song_change(song,np));
            let synced=self.ly.lyrics.as_ref().is_some_and(|lyrics|lyrics.synced);
            match change {
                // 时长、写法补全：已有同步歌词就沿用，不清空、不重查。
                SongChange::Same if synced=>{self.ly.key=key;self.ly.song=Some(LyricSong::of(np));}
                // 换歌：立即切换显示状态，旧歌词和迟到的旧结果都不再显示。
                SongChange::Different=>self.start_lyrics(key,None,false),
                // 同一首的补全：重新查询，期间继续显示已有歌词。
                _=>{let keep=self.ly.lyrics.take();self.start_lyrics(key,keep,false);}
            }
        } else if id_arrived || self.ly.retry_at.is_some_and(|at|self.t>=at) {
            self.start_lyrics(key,None,true);
        }
        self.spawn_lyrics_job();
        if let Some(rx)=&self.ly.native_rx {
            let mut found=None;
            while let Ok(result)=rx.try_recv(){if result.is_some(){found=result;}}
            if let Some(lyrics)=found {
                self.ly.lyrics=Some(lyrics);self.ly.loading=false;self.ly.error=None;
                // 本机歌词已到：排队中的在线查询不再需要，进行中的结果也丢弃。
                self.ly.retry_at=None;self.ly.rx=None;self.ly.native_rx=None;self.ly.pending=None;
            }
        }
        if let Some(rx) = &self.ly.rx {
            if let Ok(r) = rx.try_recv() {
                self.ly.loading = false;
                match r {
                    Ok((l,waiting_native)) => {
                        self.ly.error=None;
                        self.ly.retry_at=None;
                        if (waiting_native || lyrics::is_soda(&self.media.source) && !l.synced) && self.ly.attempts<NATIVE_RETRIES {self.ly.retry_at=Some(self.t+5.0);}
                        self.ly.lyrics = Some(l);
                    },
                    Err(error) => {
                        let np=&self.media;
                        let native=lyrics::is_soda(&np.source) || error==lyrics::FetchError::NotFound
                            && lyrics::PlayerCache::for_song(&np.source,&np.artist,np.song_id).is_some();
                        if native {if self.ly.attempts<NATIVE_RETRIES{self.ly.retry_at=Some(self.t+5.0);}}
                        else if matches!(error,lyrics::FetchError::Unavailable(_)|lyrics::FetchError::InvalidResponse(_)) && self.ly.attempts<NETWORK_RETRIES {self.ly.retry_at=Some(self.t+30.0);}
                        self.ly.error = Some(error);
                    },
                }
                self.ly.rx = None;
            }
        }
    }

    /// 为当前歌曲建立新的歌词状态：本机歌词轮询立即开始，在线查询交给 `spawn_lyrics_job`。
    /// `keep`：同一首歌信息补全时继续显示的歌词；`retry`：同一首歌的定时重试或补到歌曲 ID。
    fn start_lyrics(&mut self,key:String,keep:Option<lyrics::Lyrics>,retry:bool) {
        let np=&self.media;
        let cache=lyrics::PlayerCache::for_song(&np.source,&np.artist,np.song_id);
        let cached=if retry && cache.is_some() {self.ly.lyrics.take()}else{None};
        let native_only=cache.filter(|_|retry && self.ly.error==Some(lyrics::FetchError::NotFound));
        let attempts=if retry {self.ly.attempts.saturating_add(1)}else{0};
        let manual=self.ly.manual_retry;
        let shown=cached.clone().or(keep);
        self.ly = LyricsState { key, loading: shown.is_none() && native_only.is_none(), lyrics:shown,
            error:native_only.as_ref().map(|_|lyrics::FetchError::NotFound), song_id:np.song_id, attempts,
            song:Some(LyricSong::of(np)), ..Default::default() };
        let (source, title, artist, dur) = (np.source.clone(), np.title.clone(), np.artist.clone(), np.duration);
        let song_id=np.song_id;
        if source.to_ascii_lowercase().contains("kugou") || lyrics::is_soda(&source) {
            let (tx,rx)=std::sync::mpsc::sync_channel(1);self.ly.native_rx=Some(rx);
            let (source,title,artist)=(source.clone(),title.clone(),artist.clone());
            let native=crate::resources::NATIVE_LYRICS.spawn(move ||{
                // 客户端通常在开播几秒内写好歌词：先密后疏（0.5s 起，最长 5s 一次），最多等 90 秒。
                // 汽水的缓存文件可达 32MB，修改时间和大小都没变时不重复整份读取，但每 15 秒仍完整核对一次。
                let started=std::time::Instant::now();
                let mut wait=std::time::Duration::from_millis(500);
                let mut last:Option<((std::time::SystemTime,u64),std::time::Instant)>=None;
                let mut miss="未读取";
                loop {
                    let print=lyrics::native_fingerprint(&source);
                    let unchanged=print.is_some_and(|print|last.is_some_and(|(seen,at)|seen==print && at.elapsed()<std::time::Duration::from_secs(15)));
                    let found=if unchanged {None}else{
                        if let Some(print)=print {last=Some((print,std::time::Instant::now()));}
                        lyrics::read_native_detail(&source,&title,&artist,dur).map_err(|reason|miss=reason).ok()
                    };
                    // 找到歌词时等界面取走再结束（换歌或关闭歌词后通道断开会立即返回），不因通道暂满丢掉结果。
                    if found.is_some() {
                        if tx.send(found).is_ok(){lyrics::log_native(&source,&title,&artist,"命中",started.elapsed());}
                        break;
                    }
                    if let Err(std::sync::mpsc::TrySendError::Disconnected(_))=tx.try_send(None){break;}
                    if started.elapsed()>=std::time::Duration::from_secs(90){lyrics::log_native(&source,&title,&artist,&format!("放弃:{miss}"),started.elapsed());break;}
                    std::thread::sleep(wait);
                    wait=(wait*2).min(std::time::Duration::from_secs(5));
                }
            });
            // 快速切歌时本机轮询线程已满：不留空通道，之后的定时重试会再次启动。
            if native.is_none(){self.ly.native_rx=None;}
        }
        self.ly.pending=Some(LyricsJob{source,title,artist,duration:dur,song_id,cached,native_only,manual});
    }

    /// 旧请求结束后再发起排队的在线查询：歌曲信息抖动或快速切歌时不会叠加网络线程，
    /// 也只会查询最新的那首；旧请求的结果因通道已更换而直接丢弃。
    fn spawn_lyrics_job(&mut self) {
        if self.ly.pending.is_none() || self.ly_worker.as_ref().is_some_and(|worker|!worker.is_finished()) {return;}
        let Some(lease)=crate::resources::LYRICS.acquire() else {return;};
        let Some(job)=self.ly.pending.take() else {return;};
        let (tx, rx) = std::sync::mpsc::channel();
        self.ly.rx = Some(rx);
        self.ly_worker=lease.spawn(move || {
            let LyricsJob{source,title,artist,duration,song_id,cached,native_only,manual}=job;
            let result=if let Some(cache)=native_only {
                cache.read(&title,&artist,duration).map(|lyrics|(lyrics,false)).ok_or(lyrics::FetchError::NotFound)
            }else{lyrics::fetch_for_display_with(&source, &title, &artist, duration, song_id, cached, manual)};
            let _ = tx.send(result);
        });
        if self.ly_worker.is_none(){self.ly.rx=None;self.ly.loading=false;self.ly.key.clear();}
    }

    /// 外部直接提供歌词（录制演示用）。
    pub fn set_lyrics(&mut self, title: &str, artist: &str, duration: f64, l: lyrics::Lyrics) {
        self.ly = LyricsState { key: format!("{title}|{artist}|{duration:.0}"), lyrics: Some(l), ..Default::default() };
    }

    pub fn on_drop(&mut self, files: Vec<PathBuf>) {
        if !self.settings.visible_pages[3] || files.is_empty() { return; }
        self.cancel_shelf_reorder();
        self.shelf_tab = 0;
        #[cfg(windows)]
        {
            self.shelf_tools.selection = None;
            self.smart_shelf = Default::default();
        }
        self.drag_hot = false;
        self.drag_departing = false;
        self.drag_saved = None;
        if self.page != 3 {
            self.go(3, 1.0);
        }
        let (mut added,mut duplicate,mut failed) = (0,0,0);
        for p in files {
            if !p.exists() {failed+=1;continue;}
            if self.shelf.items.contains(&p) {
                duplicate+=1;
                continue;
            }
            self.shelf_born.insert(p.clone(), self.t);
            self.shelf.items.push(p);
            added += 1;
        }
        let message=if added==0 && failed==0 {
            if duplicate==1{crate::tr!("该文件已在置物架中", "This file is already on the shelf").into()}else{crate::tr!("这些文件已在置物架中", "These files are already on the shelf").into()}
        }else if added==0 && duplicate==0 {crate::tr!("文件不存在或无法访问", "File missing or inaccessible").into()}
        else {
            let mut parts=Vec::new();
            if added>0{parts.push(crate::tr!("已添加 {added} 个文件", "Files added: {added}";));}
            if duplicate>0{parts.push(crate::tr!("{duplicate} 个已存在", "Already on shelf: {duplicate}";));}
            if failed>0{parts.push(crate::tr!("{failed} 个无法添加", "Could not add: {failed}";));}
            parts.join("，")
        };
        self.say(message);
        if added>0 {
            // 同一批拖入只写一次清单。
            self.shelf.save();
            self.pet.react(PetState::Happy);
            self.shelf_first = self.shelf.items.len().saturating_sub(5);
        }
    }

    /// 新建时在顶部输入，修改时使用该事项所在的行。
    fn input_field(&mut self, ui: &mut egui::Ui, rect: Rect, cmds: &mut Vec<Cmd>) {
        let mut buf = std::mem::take(&mut self.buf);
        let te = egui::TextEdit::singleline(&mut buf)
            .id(egui::Id::new("todo-input"))
            .frame(false)
            .margin(egui::Margin::ZERO)
            .text_color(theme::WHITE)
            .font(theme::font(size::BODY, W::Regular))
            .hint_text(egui::RichText::new(crate::tr!("回车保存", "Press Enter to save")).color(Color32::from_gray(200)).font(theme::font(size::BODY, W::Regular)))
            .desired_width(rect.width());
        let resp = ui.put(rect, te);
        let first_focus=!self.todo_input_focused;
        self.buf=buf;
        let lost_window=ui.input(|i|i.events.iter().any(|event|matches!(event,egui::Event::WindowFocused(false))));
        if !first_focus && !ui.ctx().viewport(|viewport|viewport.ime_owns_keys) && self.adding && self.buf.trim().is_empty() && (resp.clicked_elsewhere() || lost_window) {
            resp.surrender_focus();
            self.cancel_edit();
            return;
        }
        if first_focus {
            self.todo_input_focused=true;
            resp.request_focus();
            cmds.push(Cmd::Focus);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.save_todo_input();
            if self.adding { resp.request_focus(); }
        }
    }

    pub(crate) fn save_todo_input(&mut self) {
        let text = self.buf.trim();
        if let Some(index) = self.editing {
            if let Some(item) = self.todos.items.get_mut(index).filter(|item| !text.is_empty() && item.text != text) {
                item.text = text.to_owned();
                self.todos.save();
            }
            self.cancel_edit();
        } else if self.adding && !text.is_empty() {
            self.todos.items.insert(0, model::TodoItem::new(text));
            self.todos.save();
            self.todo_first = 0;
            self.todo_pop.vel += 6.0;
            self.buf.clear();
        }
    }
}

//! 工作台：把日程、待办、文件、剪贴板和消息放在一个功能页里，另有快捷输入、演示保护和下班收尾。
//! 页面没有开启时，这里的提醒、快捷键和保护都不工作。
pub mod call;
mod drag;
pub(crate) mod input;
mod tabs;

use crate::app::{App, Cmd, Env, CALENDAR_PAGE, MAIL_PAGE, OFFICE_PAGE, SHELF_PAGE, TODO_PAGE};
use crate::calendar_ui::{calendar_now, calendar_today, has_ended, JOIN_BLUE, JOIN_BLUE_HOVER};
use crate::extras::{Alert, AlertSource};
use crate::mail::Meeting;
use crate::model::TodoItem;
use crate::paint::{self, Card, H};
use crate::theme::{self, W};
use chrono::{Datelike, Duration, NaiveDate, Timelike};
use eframe::egui::{self, Color32, Rect, Vec2};
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc};

pub(crate) const RECAP_TITLE: &str = "演示保护已结束";
pub(crate) const WRAP_TITLE: &str = "准备下班了";
pub(crate) const ENDING_TITLE: &str = "会议快结束了";
pub(crate) const DEFAULT_HOTKEY: &str = "Ctrl+Shift+Space";
const MAX_MISSED: usize = 50;
/// 左侧导航栏。
const RAIL_X: f32 = 14.0;
const RAIL_W: f32 = 100.0;
const RAIL_ROW: f32 = 34.0;
/// 正文从导航栏右边开始，顶上是输入框。
const BODY_X: f32 = RAIL_X + RAIL_W + 10.0;
const BAR_Y: f32 = 40.0;
const BAR_H: f32 = 30.0;
const BODY_Y: f32 = BAR_Y + BAR_H + 9.0;
/// 右边和底部留白，底部是页码和翻页箭头。
const EDGE: f32 = 16.0;
const FOOT: f32 = 31.0;
/// 卡片内容离边框的距离，标题行和列表行的高度。
const PAD: f32 = 14.0;
const HEAD: f32 = 34.0;
const ROW: f32 = 31.0;

/// 工作台页面的大小。比其他页面宽，切页时岛体平滑变宽。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size { #[default] Standard, Full }

impl Size {
    pub const ALL: [Self; 2] = [Self::Standard, Self::Full];
    pub fn key(self) -> &'static str { match self { Self::Standard => "standard", Self::Full => "full" } }
    pub fn parse(key: &str) -> Self { Self::ALL.into_iter().find(|size| size.key() == key).unwrap_or_default() }
    pub(crate) fn width(self) -> f32 { match self { Self::Standard => 640.0, Self::Full => 740.0 } }
    pub(crate) fn height(self) -> f32 { match self { Self::Standard => 402.0, Self::Full => 456.0 } }
    /// 导航栏右边、输入框下面的正文。
    pub(crate) fn body(self) -> Rect { Rect::from_min_max(egui::pos2(BODY_X, BODY_Y), egui::pos2(self.width() - EDGE, self.height() - FOOT)) }
}

/// 盖住整页的二级内容，都带返回。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View { Wrap, Recap }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Tab { #[default] Today, Tasks, Calendar, Shelf, Clips }

#[derive(Clone, Debug)]
pub(crate) struct Missed { pub title: String, pub body: String, pub at: String, external_preview: bool }

#[derive(Clone, Debug, PartialEq)]
enum Action { New, Todo(usize), Event(Meeting), Clip(String), Mail(String, u32) }
struct Found { action: Action, kind: &'static str, text: String, note: String }

struct EventRow { event: Meeting, join: Option<String> }

#[derive(Default)]
pub(crate) struct State {
    pub view: Option<View>,
    pub tab: Tab,
    /// 输入框是否正在接收文字；放开后岛仔按平时的规则收起。
    pub typing: bool,
    focused: bool,
    pub query: String,
    selected: usize,
    first: usize,
    scroll_max: usize,
    /// 剪贴板分栏右侧正在预览的一条，以及鼠标停在哪一条、从什么时候开始。
    pub clip: Option<String>,
    clip_over: Option<(String, f64)>,
    pub manual: bool,
    /// 用户在通话中手动关掉了保护，本次通话内不再自动打开。
    dismissed: bool,
    pub call: Arc<AtomicBool>,
    watch: Option<Arc<AtomicBool>>,
    was_protecting: bool,
    pub missed: Vec<Missed>,
    pub capture_applied: bool,
    /// 正在进行的会议的起止时间，用于收起时的细进度线。
    pub meeting: Option<(i64, i64)>,
    ending: std::collections::HashSet<String>,
    checked: Option<f64>,
    /// 已交给系统注册的快捷键，变化时才重新注册。
    hotkey: Option<String>,
    pub hotkey_error: bool,
    /// 正拿在手上、准备放到时间轴的内容，以及松手会落到的时间。
    pub drag: Option<drag::Drag>,
    aim: Option<drag::Aim>,
    /// 聊天未读和演示回顾没有固定编号，只在本批消息还在时复用待办。
    message_tasks: std::collections::HashMap<drag::Message, u128>,
}

fn private_message(alert: &Alert) -> bool {
    alert.meeting.is_none() && (alert.source != AlertSource::Internal || alert.title == "新邮件")
}

impl State {
    fn hold(&mut self, alert: &Alert) -> bool {
        if !private_message(alert) { return false; }
        let body = if matches!(alert.source, AlertSource::MailCode(..)) {
            crate::tr!("收到验证码邮件，请前往邮箱查看", "Verification email received. Check your inbox.").into()
        } else { alert.display_body().into_owned() };
        self.missed.insert(0, Missed {
            title: alert.display_title().to_owned(), body, at: chrono::Local::now().format("%H:%M").to_string(),
            external_preview: matches!(alert.source, AlertSource::External(_)),
        });
        self.missed.truncate(MAX_MISSED);
        true
    }
}

fn due_by(item: &TodoItem, today: &str) -> bool {
    item.due.as_deref().and_then(|due| due.get(..10)).is_some_and(|day| day <= today)
}

/// 一次性且未完成、日期是今天或更早的待办，时间不变挪到明天。返回挪动的数量。
pub(crate) fn postpone(items: &mut [TodoItem], today: NaiveDate) -> usize {
    let (now, next) = (today.format("%Y-%m-%d").to_string(), (today + Duration::days(1)).format("%Y-%m-%d").to_string());
    let mut moved = 0;
    for item in items.iter_mut().filter(|item| !item.is_repeating() && item.done_on.is_none() && due_by(item, &now)) {
        let Some(due) = item.due.as_mut() else { continue; };
        due.replace_range(..10, &next);
        item.reminded = false;
        moved += 1;
    }
    moved
}

fn clock_text(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or(String::new(), |at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
}

/// 日期相对今天的说法：今天只写时间，其他写月日。
fn due_text(due: &str, today: &str) -> String {
    let (day, time) = (due.get(..10).unwrap_or(""), due.get(11..16).unwrap_or(""));
    if day == today { time.into() } else { format!("{} {time}", due.get(5..10).unwrap_or("").replace('-', "/")) }
}

impl App {
    // ---------- 状态 ----------
    pub fn office_on(&self) -> bool { self.module_on(OFFICE_PAGE) }

    pub fn office_protecting(&self) -> bool {
        self.office_on() && (self.office.manual
            || self.settings.office_auto_protect && self.office.call.load(Relaxed) && !self.office.dismissed)
    }

    pub(crate) fn office_toggle_protection(&mut self) {
        let on = self.office_protecting();
        self.office.manual = !on;
        self.office.dismissed = on;
        self.say(if on { crate::tr!("演示保护已关闭", "Presentation guard off") }
            else { crate::tr!("演示保护已开启", "Presentation guard on") });
    }

    pub(crate) fn focus_office_settings(&mut self) {
        use crate::settings_search_focus::{Focus, Phase, Target};
        self.settings_search_focus = Some(Focus { page: 0, tab: 0, target: Target::OfficeMode, phase: Phase::Find });
    }

    fn office_tab(&mut self, tab: Tab) {
        self.office.view = None;
        if self.office.tab != tab { self.office.tab = tab; self.office.first = 0; self.office.clip = None; }
        if tab == Tab::Calendar { self.request_calendar_month(false); }
    }

    /// 页面已并入工作台时，改为打开工作台里对应的分栏。
    pub(crate) fn office_route(&mut self, page: usize) -> usize {
        if !self.settings.merged_into_office(page) { return page; }
        self.office_tab(match page { TODO_PAGE => Tab::Tasks, CALENDAR_PAGE => Tab::Calendar, _ if self.shelf_tab == 1 => Tab::Clips, _ => Tab::Shelf });
        OFFICE_PAGE
    }

    /// 拖着文件进来时切到置物架分栏。
    pub(crate) fn office_catch_files(&mut self) {
        self.office_stop_typing();
        self.office_tab(Tab::Shelf);
    }

    pub(crate) fn office_show_shelf(&mut self) {
        self.office_tab(Tab::Shelf);
        self.show_page(OFFICE_PAGE);
    }

    pub(crate) fn office_open(&mut self, view: View) {
        self.office.view = Some(view);
        self.office.first = 0;
        self.hover_lock = false;
        self.leave_since = None;
        self.show_page(OFFICE_PAGE);
    }

    /// 快捷键：打开工作台并直接开始输入，再按一次收起。
    pub(crate) fn office_quick(&mut self) {
        if self.open && self.page == OFFICE_PAGE && self.office.typing {
            self.office_stop_typing();
            self.hover_lock = true;
            return;
        }
        self.cancel_edit();
        self.office.view = None;
        self.hover_lock = false;
        self.leave_since = None;
        self.show_page(OFFICE_PAGE);
        self.forced_open_until = 0.0;
        self.office_start_typing();
    }

    fn office_start_typing(&mut self) {
        self.office.typing = true;
        self.office.focused = false;
        self.office.selected = 0;
    }

    pub(crate) fn office_stop_typing(&mut self) {
        self.office.typing = false;
        self.office.query.clear();
        self.office.selected = 0;
    }

    /// 滚轮落在正文上时滚动当前分栏。
    pub(crate) fn office_scroll(&mut self, cursor: egui::Pos2, env: &Env) -> Option<(&mut usize, usize)> {
        let plain = self.office.view.is_none() && self.office.query.trim().is_empty();
        if plain && self.office.tab == Tab::Calendar { return self.office_calendar_scroll(cursor, env); }
        // 结果面板占着正文时没有列表可滚。
        #[cfg(windows)]
        if plain && matches!(self.office.tab, Tab::Shelf | Tab::Clips) && !matches!(self.smart_shelf, crate::shelf_smart::SmartShelf::Idle) { return None; }
        (self.office.view != Some(View::Wrap) && self.settings.office_size.body().contains(cursor)).then_some((&mut self.office.first, self.office.scroll_max))
    }

    // ---------- 每帧任务 ----------
    pub(crate) fn tick_office(&mut self, env: &Env) {
        if self.page != OFFICE_PAGE || !self.open && self.progress() < 0.03 { self.office.view = None; }
        if !self.open && self.office.typing { self.office_stop_typing(); }
        self.office.message_tasks.retain(|source, _| match source {
            drag::Message::Chat(unread) => self.pending_messengers.contains(unread),
            drag::Message::Recap(count) => self.office.missed.len() == *count,
            drag::Message::Mail(..) => false,
        });
        if !self.office_on() {
            self.office.manual = false;
            self.office.missed.clear();
            self.office.was_protecting = false;
            self.office.meeting = None;
            return;
        }
        if !self.office.call.load(Relaxed) { self.office.dismissed = false; }
        let protecting = self.office_protecting();
        if protecting {
            if let Some(alert) = self.notice.take_if(|a| private_message(a)) { self.office.hold(&alert); }
            // 淡出的浮层是同一条提醒的副本，不重复计入回顾。
            self.hud_notice.take_if(|a| private_message(a));
            self.alerts.retain(|a| !self.office.hold(a));
        }
        if !self.settings.notification_preview || !self.settings.read_notifications {
            // 同时清掉回顾行和悬停提示共用的正文，重新开启预览也不还原旧消息。
            for missed in self.office.missed.iter_mut().filter(|m| m.external_preview) {
                missed.body = crate::tr!("收到新通知 · 内容已隐藏", "New notification · Preview hidden").into();
                missed.external_preview = false;
            }
        }
        if protecting != self.office.was_protecting {
            self.office.was_protecting = protecting;
            let count = self.office.missed.len();
            if !protecting && count > 0 {
                self.alert(RECAP_TITLE, crate::tr!("期间有 {count} 条消息，都替你留着", "{count} notifications were held for you"; count = count), 5, false);
            }
        }
        // 会议和收尾按秒检查即可。
        if self.office.checked.is_some_and(|at| (0.0..1.0).contains(&(self.t - at))) { return; }
        self.office.checked = Some(self.t);
        let (now, today) = (calendar_now(env), calendar_today(env));
        self.office.meeting = None;
        let mut nudge = None;
        if self.module_on(CALENDAR_PAGE) {
            let events: Vec<_> = self.calendar_entries(today).into_iter().filter(|entry| !entry.event.all_day).map(|entry| entry.event.clone()).collect();
            let running = events.iter().filter_map(|event| Some((event, event.end.filter(|end| event.start <= now && now < *end)?))).min_by_key(|(_, end)| *end);
            if let Some((event, end)) = running {
                self.office.meeting = Some((event.start, end));
                let key = format!("{}|{end}", crate::calendar::dedupe_key(event));
                if end - now <= 300 && end - event.start > 600 && !self.office.ending.contains(&key) {
                    let next = events.iter().filter(|next| next.start >= end - 60 && next.start <= end + 600).min_by_key(|next| next.start);
                    let left = (end - now + 59) / 60;
                    nudge = Some((key, next.map_or_else(
                        || crate::tr!("还有 {left} 分钟", "{left} min left"; left = left),
                        |next| crate::tr!("还有 {left} 分钟，接着是 {title}", "{left} min left, then {title}"; left = left, title = next.title))));
                }
            }
        }
        if let Some((key, body)) = nudge {
            self.office.ending.insert(key);
            self.alert(ENDING_TITLE, body, 5, false);
        }
        let minute = env.clock.get(..5).and_then(|clock| { let (h, m) = clock.split_once(':')?; Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?) });
        let due = minute.is_some_and(|minute| (self.settings.office_off_work..self.settings.office_off_work + 120).contains(&minute));
        if self.settings.office_wrap && due && today.weekday().num_days_from_monday() < 5 && self.settings.office_wrap_day != env.today
            && !protecting && !self.fullscreen_hidden && !env.screen_locked && self.office.meeting.is_none() {
            self.settings.office_wrap_day = env.today.clone();
            self.settings.save();
            let left = self.wrap_tasks(&env.today).count();
            let body = if left == 0 {
                crate::tr!("花半分钟回顾今天，看看明天的安排", "Review today and check tomorrow’s schedule").to_owned()
            } else {
                crate::tr!("还有 {left} 项没做完，花半分钟收个尾", "{left} open tasks. Take a moment to wrap up"; left = left)
            };
            self.alert(WRAP_TITLE, body, 5, false);
        }
    }

    /// 演示保护期间把会露出内容的消息收进清单。会议、系统状态和健康提醒照常。
    pub(crate) fn office_hold_alert(&mut self, alert: &Alert) -> bool {
        self.office_protecting() && self.office.hold(alert)
    }

    pub fn office_capture_changed(&mut self, protecting: bool) -> bool {
        std::mem::replace(&mut self.office.capture_applied, protecting) != protecting
    }

    /// 需要重新注册时返回目标快捷键，内层 `None` 表示注销。
    pub fn office_hotkey_change(&mut self) -> Option<Option<String>> {
        let wanted = self.office_on().then(|| self.settings.office_hotkey.clone());
        if wanted == self.office.hotkey { return None; }
        self.office.hotkey = wanted.clone();
        Some(wanted)
    }

    pub fn office_hotkey_result(&mut self, applied: bool) { self.office.hotkey_error = !applied; }

    #[cfg(windows)]
    pub fn sync_office_watch(&mut self, ctx: &egui::Context) {
        let wanted = self.office_on() && self.settings.office_auto_protect;
        if wanted && self.office.watch.is_none() {
            let enabled = Arc::new(AtomicBool::new(true));
            let ctx = ctx.clone();
            call::watch(enabled.clone(), self.office.call.clone(), move || ctx.request_repaint_of(egui::ViewportId::ROOT));
            self.office.watch = Some(enabled);
        } else if !wanted {
            if let Some(enabled) = self.office.watch.take() {
                enabled.store(false, Relaxed);
                // 旧线程可能还在查询系统。新一轮使用独立状态，迟到的结果无法切换保护。
                self.office.call = Arc::default();
                self.office.dismissed = false;
            }
        }
    }

    // ---------- 绘制 ----------
    /// 收起时贴着岛体下沿的会议进度。
    pub(crate) fn draw_meeting_line(&self, painter: &egui::Painter, panel: Rect, radius: f32, alpha: f32, now: i64) {
        let Some((start, end)) = self.office.meeting.filter(|(start, end)| end > start) else { return; };
        let share = ((now - start) as f32 / (end - start) as f32).clamp(0.0, 1.0);
        let inset = radius.min(panel.height() / 2.0) + 2.0;
        let line = if self.side() {
            Rect::from_min_max(egui::pos2(panel.center().x - 1.0, panel.bottom() - 5.0), egui::pos2(panel.center().x + 1.0, panel.bottom() - 3.0)).expand2(egui::vec2((panel.width() / 2.0 - 10.0).max(3.0), 0.0))
        } else {
            Rect::from_min_max(egui::pos2(panel.left() + inset, panel.bottom() - 4.0), egui::pos2(panel.right() - inset, panel.bottom() - 2.0))
        };
        if line.width() < 8.0 { return; }
        // 下沿有积雪或水面时抬高一点，进度仍然看得清。
        let line = if matches!(self.effective_skin(), crate::model::Skin::Snow | crate::model::Skin::Rain) { line.translate(egui::vec2(0.0, -2.5)) } else { line };
        let color = if end - now <= 300 { Color32::from_rgb(255, 176, 64) } else { theme::LINK_SOFT };
        painter.rect_filled(line, 1.0, Color32::from_white_alpha(34).gamma_multiply(alpha));
        painter.rect_filled(Rect::from_min_size(line.min, egui::vec2(line.width() * share, line.height())), 1.0, color.gamma_multiply(alpha));
    }

    fn chip(&self, c: &Card, x: f32, y: f32, w: f32, label: &str, id: &str, active: bool) -> egui::Response {
        let (base, hover) = if active { (Color32::from_rgb(35, 77, 65), Color32::from_rgb(44, 94, 80)) } else { (theme::BTN, theme::BTN_HOVER) };
        let (response, inner) = paint::capsule(c, x, y, w, 24.0, id, base, hover);
        inner.centered_text(x + w / 2.0, y + 12.0, &inner.fit(label, 11.0, W::Semibold, w - 10.0), 11.0, W::Semibold, if active { Color32::from_rgb(181, 244, 220) } else { theme::WHITE }, H::Center);
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn text(&self, c: &Card, x: f32, y: f32, text: &str, size: f32, color: Color32, align: H) { c.centered_text(x, y, text, size, W::Regular, color, align); }

    fn office_tabs(&self) -> Vec<(Tab, &'static str)> {
        let shelf = self.module_on(SHELF_PAGE);
        [
            (Tab::Today, crate::tr!("今天", "Today"), true), (Tab::Tasks, crate::tr!("待办", "Tasks"), self.module_on(TODO_PAGE)),
            (Tab::Calendar, crate::tr!("日程", "Events"), self.module_on(CALENDAR_PAGE)), (Tab::Shelf, crate::tr!("置物架", "Shelf"), shelf),
            (Tab::Clips, crate::tr!("剪贴板", "Clips"), shelf),
        ].into_iter().filter(|(.., on)| *on).map(|(tab, label, _)| (tab, label)).collect()
    }

    pub(crate) fn page_office(&mut self, c: &Card, env: &Env, cmds: &mut Vec<Cmd>) {
        let tabs = self.office_tabs();
        if !tabs.iter().any(|(tab, _)| *tab == self.office.tab) { self.office_tab(Tab::Today); }
        let searching = !self.office.query.trim().is_empty();
        self.office_rail(c, env, &tabs, searching);
        if self.office.view == Some(View::Recap) && self.office_protecting() { self.office.view = None; }
        self.office_bar(c);
        let body = self.settings.office_size.body();
        self.office.scroll_max = 0;
        match self.office.view {
            Some(View::Wrap) => return self.draw_wrap(c, env, body, cmds),
            Some(View::Recap) => return self.draw_recap(c, body),
            None => {}
        }
        if self.office.tab == Tab::Today { self.office.first = 0; }
        if searching { return self.draw_results(c, env, body, cmds); }
        match self.office.tab {
            Tab::Today => self.draw_today(c, env, body, cmds),
            Tab::Tasks => self.draw_tasks(c, env, body, cmds),
            Tab::Calendar => self.draw_events(c, env, body),
            Tab::Shelf => self.draw_shelf(c, env, body, cmds),
            Tab::Clips => self.draw_clips(c, body, cmds),
        }
    }

    /// 岛体透出桌面的皮肤，输入框要自己垫一层底。
    fn office_clear(&self) -> bool { self.glassy() || self.effective_skin().is_lens() || self.effective_skin().is_glass() }

    /// 左侧导航：上面切分栏，下面是演示保护和下班收尾。
    fn office_rail(&mut self, c: &Card, env: &Env, tabs: &[(Tab, &'static str)], searching: bool) {
        let row = |y: f32, id: &str, accent: Color32, on: bool| {
            let hit = c.hit(RAIL_X, y, RAIL_W, RAIL_ROW - 2.0, ("office-rail", id)).on_hover_cursor(egui::CursorIcon::PointingHand);
            let (hover, _) = c.hover_t(&hit);
            c.fill(RAIL_X, y, RAIL_W, RAIL_ROW - 2.0, 10.0, if on { paint::alpha(accent, 0.20) } else { Color32::from_white_alpha((hover * 16.0) as u8) });
            (hit, hover, y + RAIL_ROW / 2.0 - 1.0)
        };
        let mut chosen = None;
        for (index, &(tab, label)) in tabs.iter().enumerate() {
            let on = self.office.tab == tab && !searching && self.office.view.is_none();
            let (hit, hover, mid) = row(BAR_Y + index as f32 * RAIL_ROW, label, tab.accent(), on);
            tab.icon(&c.scaled(RAIL_X + 17.0, mid, 1.12), RAIL_X + 17.0, mid, if on { tab.accent() } else { paint::mix(theme::GRAY, tab.accent(), 0.35 + hover * 0.65) });
            c.centered_text(RAIL_X + 32.0, mid, label, 13.0, W::Semibold, if on { theme::WHITE } else { paint::mix(Color32::from_gray(178), theme::WHITE, hover) }, H::Left);
            // 今天还剩几项，靠右对齐，一眼扫下来就知道。
            let count = match tab {
                Tab::Tasks => self.open_todos(&env.today).len(), Tab::Calendar => self.day_events(calendar_today(env), calendar_now(env)).len(),
                Tab::Shelf => self.shelf.items.len(), _ => 0,
            };
            if count > 0 { c.centered_text(RAIL_X + RAIL_W - 11.0, mid, &count.min(99).to_string(), 11.0, W::Semibold, if on { tab.accent() } else { theme::GRAY }, H::Right); }
            if hit.clicked() { chosen = Some(tab); }
        }
        if let Some(tab) = chosen { self.office_stop_typing(); self.office_tab(tab); }

        let protecting = self.office_protecting();
        let green = Color32::from_rgb(120, 230, 180);
        let base = self.settings.office_size.height() - FOOT - RAIL_ROW * 2.0 + 2.0;
        for (index, (id, label, tip)) in [
            ("office-guard", if protecting { crate::tr!("保护中", "Guarded") } else { crate::tr!("保护", "Guard") }, crate::tr!("截图和共享屏幕里隐藏岛仔，并暂存消息", "Hide Daozai from screen sharing and hold messages")),
            ("office-wrap", crate::tr!("收尾", "Wrap up"), crate::tr!("整理今天、顺延待办、生成日报", "Review the day and write a report")),
        ].into_iter().enumerate() {
            let guard = index == 0;
            let on = if guard { protecting } else { self.office.view == Some(View::Wrap) };
            let accent = if guard { green } else { Tab::Today.accent() };
            let (hit, hover, mid) = row(base + index as f32 * RAIL_ROW, id, accent, on);
            let (x, ink) = (RAIL_X + 17.0, if on { accent } else { paint::mix(theme::GRAY, theme::WHITE, hover) });
            if guard {
                c.path(&[(x, mid - 6.5), (x + 5.4, mid - 4.4), (x + 5.0, mid + 1.2), (x + 2.6, mid + 4.6), (x, mid + 6.4), (x - 2.6, mid + 4.6), (x - 5.0, mid + 1.2), (x - 5.4, mid - 4.4), (x, mid - 6.5)], 1.25, ink);
                if on { paint::check(c, x, mid, 5.0, 1.0, 1.3, ink); }
            } else {
                // 月牙：外圈的长弧接内圈的短弧。
                let turn = -0.602_f32;
                c.arc(x, mid, 6.0, turn + 0.977, turn - 0.977 + std::f32::consts::TAU, 1.3, ink);
                c.arc(x + 3.2, mid - 2.2, 5.0, turn + std::f32::consts::PI - 1.466, turn + std::f32::consts::PI + 1.466, 1.3, ink);
            }
            c.centered_text(RAIL_X + 32.0, mid, label, 13.0, W::Regular, if on { theme::WHITE } else { paint::mix(Color32::from_gray(178), theme::WHITE, hover) }, H::Left);
            if hit.on_hover_text(tip).clicked() {
                self.office_stop_typing();
                if guard { self.office_toggle_protection(); } else { self.office.view = if on { None } else { Some(View::Wrap) }; }
            }
        }
    }

    /// 输入框：平时是一条提示，点开或按快捷键后直接输入，结果就在它下面。
    fn office_bar(&mut self, c: &Card) {
        let body = self.settings.office_size.body();
        let (x, y, w, mid) = (body.left(), BAR_Y, body.width(), BAR_Y + BAR_H / 2.0);
        let bar = Rect::from_min_size(egui::pos2(x, y), Vec2::new(w, BAR_H));
        if self.office.typing {
            paint::input_plate(c, bar, 10.0, self.office_clear(), 0.0);
            c.stroke(x, y, w, BAR_H, 10.0, 1.2, paint::alpha(theme::BLUE, 0.75));
            // 清空并回到原来的分栏。
            let close = c.hit(body.right() - 30.0, y, 30.0, BAR_H, "office-clear").on_hover_text(crate::tr!("清空并返回（Esc）", "Clear and go back (Esc)")).on_hover_cursor(egui::CursorIcon::PointingHand);
            let (hover, _) = c.hover_t(&close);
            c.circle(body.right() - 16.0, mid, 8.0, paint::mix(Color32::from_gray(62), Color32::from_gray(74), hover));
            paint::close(c, body.right() - 16.0, mid, 2.7, theme::WHITE);
            if close.clicked() { self.office_stop_typing(); }
        } else {
            let field = c.hit(x, y, w, BAR_H, "office-add").on_hover_cursor(egui::CursorIcon::Text);
            let (hover, _) = c.hover_t(&field);
            paint::input_plate(c, bar, 10.0, self.office_clear(), hover);
            let ink = paint::hint_ink(hover);
            // 快捷键写在右边，像键帽一样。
            let mut right = body.right() - 8.0;
            if !self.settings.office_hotkey.is_empty() && !self.office.hotkey_error {
                for name in self.settings.office_hotkey.split('+').rev() {
                    let name = if name == "Space" { crate::tr!("空格", "Space") } else { name };
                    let key = c.text_w(name, 10.5, W::Semibold) + 11.0;
                    right -= key;
                    c.fill(right, mid - 8.5, key, 17.0, 5.0, Color32::from_gray(50));
                    c.stroke(right, mid - 8.5, key, 17.0, 5.0, 0.8, Color32::from_gray(104));
                    c.centered_text(right + key / 2.0, mid, name, 10.5, W::Semibold, theme::WHITE, H::Center);
                    right -= 4.0;
                }
            }
            self.text(c, x + 32.0, mid, &c.fit(crate::tr!("记一条待办，或搜索全部内容", "Add a task, or search everything"), 13.0, W::Regular, right - x - 44.0), 13.0, ink, H::Left);
            if field.clicked() { self.office_start_typing(); }
        }
        paint::plus(c, x + 16.0, mid, 6.0, theme::LINK_SOFT, Color32::BLACK);
    }

    /// 编辑表单的底板。
    pub(crate) fn office_sheet(&self, c: &Card) {
        let h = self.form_height();
        // 待办表单的标题比日程表单靠左。
        let (x, w) = if self.calendar.draft.is_some() { (27.0, 360.0) } else { (0.0, 383.0) };
        c.fill(x - 2.0, -7.0, w + 4.0, h + 16.0, 18.0, Color32::from_black_alpha(90));
        c.fill(x, -5.0, w, h + 10.0, 16.0, Color32::from_rgb(20, 20, 23));
        c.stroke(x, -5.0, w, h + 10.0, 16.0, 1.0, Color32::from_white_alpha(30));
    }

    /// 列表里的一行，悬停时整行变亮。
    fn row_hover(&self, c: &Card, area: Rect, id: impl std::hash::Hash, base: u8) -> egui::Response {
        let (x, y, w, h) = (area.left() - 8.0, area.top(), area.width() + 16.0, area.height());
        let hit = c.hit(x, y, w, h, id);
        let (hover, _) = c.hover_t(&hit);
        c.fill(x, y + 1.0, w, h - 2.0, 9.0, paint::veil(base + (hover * 20.0) as u8));
        hit
    }

    /// 右侧细滚动条，只在内容放不下时出现。
    fn office_scrollbar(&mut self, c: &Card, list: Rect, total: usize, visible: usize) {
        self.office.scroll_max = total.saturating_sub(visible);
        self.office.first = self.office.first.min(self.office.scroll_max);
        if self.office.scroll_max == 0 { return; }
        let track = list.height() - 6.0;
        let thumb = (track * visible as f32 / total as f32).max(18.0);
        let y = list.top() + 2.0 + (track - thumb) * self.office.first as f32 / self.office.scroll_max as f32;
        c.fill(list.right() + 9.0, list.top() + 2.0, 2.5, track, 1.25, Color32::from_white_alpha(14));
        c.fill(list.right() + 9.0, y, 2.5, thumb, 1.25, Color32::from_white_alpha(70));
    }

    fn office_empty(&self, c: &Card, area: Rect, title: &str, hint: &str) {
        let at = area.center();
        c.centered_text(at.x, at.y - 11.0, title, 14.0, W::Semibold, theme::WHITE, H::Center);
        self.text(c, at.x, at.y + 11.0, &c.fit(hint, 12.0, W::Regular, area.width() - 20.0), 12.0, theme::GRAY, H::Center);
    }

    fn day_events(&self, day: NaiveDate, now: i64) -> Vec<EventRow> {
        let mut events: Vec<_> = self.calendar_entries(day).into_iter().filter(|entry| !has_ended(entry.event, now))
            .map(|entry| EventRow { event: entry.event.clone(), join: entry.join.map(str::to_owned) }).collect();
        events.sort_by_key(|row| (!row.event.all_day, row.event.start));
        events
    }

    fn open_todos(&self, today: &str) -> Vec<usize> {
        if !self.module_on(TODO_PAGE) { return Vec::new(); }
        self.todo_order(today).into_iter().filter(|&i| { let item = &self.todos.items[i]; item.scheduled_on(today) && !item.done_for(today) }).collect()
    }

    fn office_results(&self, env: &Env, limit: usize) -> Vec<Found> {
        let query = self.office.query.trim();
        let mut found = Vec::new();
        let clips = |filter: &str| -> Vec<Found> {
            if !self.clipboard_active() { return Vec::new(); }
            self.clipboard.lock().items.iter().filter(|clip| clip.text.to_lowercase().contains(filter)).take(3)
                .map(|clip| Found { action: Action::Clip(clip.text.clone()), kind: crate::tr!("剪贴板", "Clipboard"), text: crate::clipboard::preview(&clip.text.chars().take(200).collect::<String>()), note: clip.at.clone() }).collect()
        };
        let now = calendar_now(env);
        let base = calendar_today(env).and_time(chrono::DateTime::from_timestamp(now, 0).map_or_else(Default::default, |at| at.with_timezone(&chrono::Local).time()));
        let draft = input::parse(query, base);
        if !draft.title.is_empty() && self.module_on(TODO_PAGE) {
            let note = draft.due.map_or_else(|| crate::tr!("不设时间", "No due time").to_owned(), |due| {
                let days = (due.date() - base.date()).num_days();
                let day = match days { 0 => crate::tr!("今天", "Today").to_owned(), 1 => crate::tr!("明天", "Tomorrow").to_owned(), 2 => crate::tr!("后天", "In 2 days").to_owned(),
                    _ => format!("{}/{} {}{}", due.month(), due.day(), crate::tr!("周", ""), crate::model::weekday_names()[due.weekday().num_days_from_monday() as usize]) };
                format!("{day} {:02}:{:02}", due.hour(), due.minute())
            });
            found.push(Found { action: Action::New, kind: crate::tr!("新待办", "New task"), text: draft.title, note });
        }
        let needle = query.to_lowercase();
        if self.module_on(TODO_PAGE) {
            found.extend(self.todos.items.iter().enumerate().filter(|(_, item)| !item.done_for(&self.today) && item.text.to_lowercase().contains(&needle)).take(2)
                .map(|(index, item)| Found { action: Action::Todo(index), kind: crate::tr!("待办", "Task"), text: item.text.clone(), note: item.due.as_deref().map_or(String::new(), |due| due_text(due, &env.today)) }));
        }
        if self.module_on(CALENDAR_PAGE) {
            let events = (0..14).flat_map(|shift| self.calendar_entries(calendar_today(env) + Duration::days(shift))).map(|entry| entry.event)
                .filter(|event| !has_ended(event, now) && event.title.to_lowercase().contains(&needle)).take(2);
            found.extend(events.map(|event| Found { action: Action::Event(event.clone()), kind: crate::tr!("日程", "Event"), text: event.title.clone(), note: event.at.clone() }));
        }
        if self.mail_active() && !self.office_protecting() {
            found.extend(self.mail.recent.iter().map(|mail| self.display_mail(mail)).filter(|mail| mail.subject.to_lowercase().contains(&needle) || mail.from.to_lowercase().contains(&needle)).take(2)
                .map(|mail| Found { action: Action::Mail(mail.account, mail.uid), kind: crate::tr!("邮件", "Mail"), text: mail.subject, note: mail.from }));
        }
        found.extend(clips(&needle));
        found.truncate(limit);
        found
    }

    fn draw_results(&mut self, c: &Card, env: &Env, body: Rect, cmds: &mut Vec<Cmd>) {
        self.office_card(c, body);
        let list = tabs::list_area(body);
        self.text(c, list.left(), body.top() + HEAD / 2.0 + 1.0, crate::tr!("回车确认，上下键选择", "Enter to confirm, arrows to choose"), 11.5, theme::GRAY, H::Left);
        let results = self.office_results(env, (list.height() / ROW) as usize);
        self.office.selected = self.office.selected.min(results.len().saturating_sub(1));
        let mut run = (self.office.typing && c.live && c.ui.input(|input| input.key_pressed(egui::Key::Enter)) && !c.ui.ctx().viewport(|viewport| viewport.ime_owns_keys)).then_some(self.office.selected);
        if results.is_empty() { self.office_empty(c, list, crate::tr!("没有找到", "Nothing found"), crate::tr!("换个关键词试试，按 Esc 返回", "Try another keyword, or press Esc to go back")); }
        for (index, row) in results.iter().enumerate() {
            let area = tabs::list_row(list, index);
            let mid = area.center().y;
            let new = matches!(row.action, Action::New);
            let hit = self.row_hover(c, area, ("office-result", index), if index == self.office.selected { 28 } else { 0 }).on_hover_cursor(egui::CursorIcon::PointingHand);
            c.centered_text(list.left(), mid, row.kind, 11.5, W::Semibold, if new { theme::LINK_SOFT } else { theme::GRAY }, H::Left);
            let note = c.fit(&row.note, 11.5, W::Regular, 150.0);
            let note = if new { crate::tr!("{note} · 回车添加", "{note} · Enter"; note = note) } else { note.to_string() };
            self.text(c, list.right(), mid, &note, 11.5, if new { theme::LINK_SOFT } else { theme::GRAY }, H::Right);
            let x = list.left() + 58.0;
            self.text(c, x, mid, &c.fit(&row.text, 13.0, W::Regular, list.right() - 10.0 - c.text_w(&note, 11.5, W::Regular) - x), 13.0, theme::WHITE, H::Left);
            if hit.clicked() { run = Some(index); }
        }
        let Some(row) = run.and_then(|index| results.into_iter().nth(index)) else { return; };
        let draft_text = std::mem::take(&mut self.office.query);
        self.office_stop_typing();
        match row.action {
            Action::New => {
                let now = chrono::DateTime::from_timestamp(calendar_now(env), 0).map(|at| at.with_timezone(&chrono::Local).naive_local()).unwrap_or_default();
                let draft = input::parse(&draft_text, now);
                let mut item = TodoItem::new(&draft.title);
                item.due = draft.due.map(|due| due.format("%Y-%m-%d %H:%M").to_string());
                self.todos.items.insert(0, item);
                self.todos.save();
                self.todo_first = 0;
                self.say(crate::tr!("已添加：{note}", "Added: {note}"; note = row.note));
            }
            Action::Todo(index) => {
                self.office_tab(Tab::Tasks);
                self.office.first = self.todo_order(&env.today).iter().position(|&at| at == index).unwrap_or(0);
            }
            Action::Event(event) => self.office_event(&event),
            Action::Mail(account, uid) => { self.show_page(MAIL_PAGE); self.mail.open_uid = Some((account, uid)); }
            Action::Clip(text) => self.office_copy_clip(&text, cmds),
        }
    }

    /// 输入框在面板画完后单独放置，和待办输入框一致。
    pub(crate) fn office_input(&mut self, ui: &mut egui::Ui, origin: egui::Pos2, cmds: &mut Vec<Cmd>) {
        if self.office.view.is_some() || self.calendar.draft.is_some() || self.task_dialog.is_some() { return; }
        if !ui.ctx().viewport(|viewport| viewport.ime_owns_keys) {
            let (up, down) = ui.input_mut(|input| (input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)));
            if up { self.office.selected = self.office.selected.saturating_sub(1); }
            if down { self.office.selected += 1; }
        }
        let rect = Rect::from_min_size(origin + Vec2::new(BODY_X + 32.0, BAR_Y), Vec2::new(self.settings.office_size.body().width() - 68.0, BAR_H));
        let before = self.office.query.clone();
        let edit = egui::TextEdit::singleline(&mut self.office.query).id(egui::Id::new("office-quick-input")).frame(false).margin(egui::Margin::ZERO)
            .vertical_align(egui::Align::Center).text_color(theme::WHITE).font(theme::font(13.5, W::Regular)).desired_width(rect.width())
            .hint_text(egui::RichText::new(crate::tr!("明天下午三点 交周报，或输入关键词搜索", "Submit report tomorrow 3pm, or search")).color(Color32::from_gray(200)).font(theme::font(13.5, W::Regular)));
        let response = ui.put(rect, edit);
        if self.office.query != before { self.office.selected = 0; }
        if !self.office.focused {
            self.office.focused = true;
            response.request_focus();
            cmds.push(Cmd::Focus);
        } else if !response.has_focus() && ui.input(|input| input.viewport().focused != Some(false) && !input.pointer.any_down()) {
            // 单行输入框按回车会失去焦点，没有离开时继续输入。
            response.request_focus();
        }
    }

    fn wrap_tasks<'a>(&'a self, today: &'a str) -> impl Iterator<Item = &'a TodoItem> {
        let enabled = self.module_on(TODO_PAGE);
        self.todos.items.iter().filter(move |item| enabled && item.scheduled_on(today) && !item.done_for(today)
            && (item.is_repeating() || item.due.is_none() || due_by(item, today)))
    }

    fn movable_tasks(&self, today: &str) -> usize {
        self.wrap_tasks(today).filter(|item| !item.is_repeating() && item.due.is_some()).count()
    }

    /// 今天的完成情况：待办、会议、未完成、明天第一场。
    fn office_day(&self, env: &Env) -> (Vec<String>, Vec<crate::mail::Meeting>, Vec<String>, Option<crate::mail::Meeting>) {
        let (now, today) = (calendar_now(env), calendar_today(env));
        let todos_on = self.module_on(TODO_PAGE);
        let done = self.todos.items.iter().filter(|item| todos_on && item.done_on.as_deref().is_some_and(|day| day.starts_with(&env.today))).map(|item| item.text.clone()).collect();
        let open = self.wrap_tasks(&env.today).map(|item| item.text.clone()).collect();
        let day = |day| -> Vec<_> { if self.module_on(CALENDAR_PAGE) { self.calendar_entries(day).into_iter().map(|entry| entry.event.clone()).filter(|event| !event.all_day).collect() } else { Vec::new() } };
        let held = day(today).into_iter().filter(|event| has_ended(event, now)).collect();
        (done, held, open, day(today + Duration::days(1)).into_iter().min_by_key(|event| event.start))
    }

    pub(crate) fn office_report(&self, env: &Env) -> String {
        let (done, held, open, next) = self.office_day(env);
        let mut lines = vec![crate::tr!("{date} 日报", "Daily report {date}"; date = env.today)];
        let mut section = |title: &str, rows: Vec<String>| if !rows.is_empty() { lines.push(String::new()); lines.push(title.to_owned()); lines.extend(rows.into_iter().enumerate().map(|(i, row)| format!("{}. {row}", i + 1))); };
        section(crate::tr!("今天完成", "Done"), done);
        section(crate::tr!("参加会议", "Meetings"), held.iter().map(|event| format!("{} {}", clock_text(event.start), event.title)).collect());
        section(crate::tr!("待跟进", "Follow up"), open);
        section(crate::tr!("明天安排", "Tomorrow"), next.iter().map(|event| format!("{} {}", clock_text(event.start), event.title)).collect());
        lines.join("\n")
    }

    /// 二级内容的第一行：返回和标题。
    fn office_heading(&mut self, c: &Card, body: Rect, title: &str) {
        let back = crate::tr!("‹ 返回", "‹ Back");
        let w = c.text_w(back, 11.0, W::Semibold) + 20.0;
        if self.chip(c, body.left() + PAD, body.top() + 10.0, w, back, "office-back", false).clicked() { self.office.view = None; }
        c.centered_text(body.left() + PAD + w + 12.0, body.top() + 22.0, title, 15.0, W::Semibold, theme::WHITE, H::Left);
    }

    fn draw_wrap(&mut self, c: &Card, env: &Env, body: Rect, cmds: &mut Vec<Cmd>) {
        self.office_card(c, body);
        self.office_heading(c, body, crate::tr!("下班收尾", "Wrap up"));
        let (done, held, open, next) = self.office_day(env);
        let (left, right, width) = (body.left() + PAD, body.right() - PAD, body.width() - PAD * 2.0);
        // 三个数字横排，今天做了多少一眼看完。
        let tile = (width - 16.0) / 3.0;
        for (index, (value, label, accent)) in [(done.len(), crate::tr!("项待办完成", "tasks done"), Tab::Tasks.accent()), (held.len(), crate::tr!("场会议结束", "meetings held"), Tab::Calendar.accent()),
            (open.len(), crate::tr!("项还没做完", "still open"), Tab::Shelf.accent())].into_iter().enumerate() {
            let (x, y) = (left + index as f32 * (tile + 8.0), body.top() + 44.0);
            c.fill(x, y, tile, 58.0, 12.0, paint::alpha(accent, 0.12));
            c.centered_text(x + 14.0, y + 22.0, &value.to_string(), 24.0, W::Semibold, accent, H::Left);
            self.text(c, x + 14.0, y + 44.0, label, 11.5, Color32::from_gray(200), H::Left);
        }
        let top = body.top() + 114.0;
        c.centered_text(left, top + 8.0, if !self.module_on(TODO_PAGE) { crate::tr!("待办页面已关闭", "Tasks are off") } else if open.is_empty() { crate::tr!("今天的待办都做完了", "Everything for today is done") } else { crate::tr!("还没做完", "Still open") }, 12.0, W::Semibold, theme::GRAY, H::Left);
        let foot = body.bottom() - 62.0;
        let rows = ((foot - top - 20.0) / 24.0) as usize;
        let shown = if open.len() > rows { rows - 1 } else { rows };
        for (index, text) in open.iter().take(shown).enumerate() {
            let y = top + 32.0 + index as f32 * 24.0;
            c.ring_centered(left + 7.0, y, 5.5, 1.3, Color32::from_gray(120));
            self.text(c, left + 22.0, y, &c.fit(text, 13.0, W::Regular, width - 22.0), 13.0, theme::WHITE, H::Left);
        }
        if open.len() > shown { self.text(c, left + 22.0, top + 32.0 + shown as f32 * 24.0, &crate::tr!("另有 {n} 项", "{n} more"; n = open.len() - shown), 12.0, theme::GRAY, H::Left); }
        c.seg((left, foot), (right, foot), 0.8, Color32::from_white_alpha(20));
        let tomorrow = next.map_or_else(|| crate::tr!("明天还没有安排", "Nothing scheduled tomorrow").to_owned(), |event| crate::tr!("明天第一场 {time} {title}", "First tomorrow: {time} {title}"; time = clock_text(event.start), title = event.title));
        self.text(c, left, foot + 13.0, &c.fit(&tomorrow, 12.0, W::Regular, width), 12.0, theme::GRAY, H::Left);
        let movable = self.movable_tasks(&env.today);
        let mut x = left;
        for (label, id) in [(crate::tr!("复制日报", "Copy report"), "office-report"), (crate::tr!("到期的顺延到明天", "Move due tasks to tomorrow"), "office-postpone")] {
            if id == "office-postpone" && movable == 0 { continue; }
            let w = c.text_w(label, 11.0, W::Semibold) + 28.0;
            if self.chip(c, x, foot + 27.0, w, label, id, id == "office-report").clicked() {
                if id == "office-report" { cmds.push(Cmd::Copy(self.office_report(env))); self.say(crate::tr!("日报已复制", "Report copied")); }
                else { self.office_postpone(env); }
            }
            x += w + 8.0;
        }
    }

    fn office_postpone(&mut self, env: &Env) {
        if !self.module_on(TODO_PAGE) { return; }
        let moved = postpone(&mut self.todos.items, calendar_today(env));
        if moved == 0 { return; }
        self.todos.save();
        self.say(crate::tr!("已把 {moved} 项挪到明天", "Moved {moved} to tomorrow"; moved = moved));
    }

    fn draw_recap(&mut self, c: &Card, body: Rect) {
        self.office_card(c, body);
        self.office_heading(c, body, crate::tr!("演示期间的消息", "While you presented"));
        let label = crate::tr!("都看过了", "Got it");
        let w = c.text_w(label, 11.0, W::Semibold) + 28.0;
        if self.chip(c, body.right() - PAD - w, body.top() + 10.0, w, label, "office-seen", false).clicked() { self.office.missed.clear(); self.office.view = None; return; }
        let list = Rect::from_min_max(egui::pos2(body.left() + PAD, body.top() + 46.0), egui::pos2(body.right() - PAD, body.bottom() - 6.0));
        let visible = (list.height() / ROW) as usize;
        self.office_scrollbar(c, list, self.office.missed.len(), visible);
        for (index, missed) in self.office.missed.iter().skip(self.office.first).take(visible).enumerate() {
            let area = tabs::list_row(list, index);
            let mid = area.center().y;
            self.row_hover(c, area, ("office-held", index), 0).on_hover_text(format!("{}\n{}", missed.title, missed.body));
            let title = c.fit(&missed.title, 13.0, W::Semibold, 130.0);
            c.centered_text(list.left(), mid, &title, 13.0, W::Semibold, theme::WHITE, H::Left);
            self.text(c, list.right(), mid, &missed.at, 11.5, theme::GRAY, H::Right);
            let x = list.left() + 12.0 + c.text_w(&title, 13.0, W::Semibold);
            self.text(c, x, mid, &c.fit(&missed.body, 13.0, W::Regular, list.right() - 46.0 - x), 13.0, theme::GRAY, H::Left);
        }
    }
}

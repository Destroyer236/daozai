//! 工作台的五个分栏。每个分栏都带上原功能页的全部操作，日程直接使用原页面。
use super::drag::{Cargo, Message};
use super::*;

const GAP: f32 = 8.0;
/// 原日程页面内容的范围，按正文大小整体放大。
const CALENDAR_AREA: Rect = Rect { min: egui::Pos2 { x: 32.0, y: 7.0 }, max: egui::Pos2 { x: 380.0, y: 209.0 } };
/// 原置物架里处理面板的位置，同样整体放大后放进正文。
const TOOL_AREA: Rect = Rect { min: egui::Pos2 { x: 42.0, y: 31.0 }, max: egui::Pos2 { x: 377.0, y: 124.0 } };
/// 时间轴里空档加日程时的默认长度。
pub(super) const SLOT: i64 = 30 * 60;
/// 时间轴里待办那一行的高度。
const CHIP: f32 = 15.0;

/// 卡片里标题行以下的列表区域。
pub(super) fn list_area(card: Rect) -> Rect {
    Rect::from_min_max(egui::pos2(card.left() + PAD, card.top() + HEAD), egui::pos2(card.right() - PAD, card.bottom() - 5.0))
}
pub(super) fn list_row(list: Rect, index: usize) -> Rect {
    Rect::from_min_size(egui::pos2(list.left(), list.top() + index as f32 * ROW), Vec2::new(list.width(), ROW))
}

/// 把一块原有内容等比放大到正文中间：返回原点和倍数。
fn place(source: Rect, target: Rect) -> (Vec2, f32) {
    let k = (target.width() / source.width()).min(target.height() / source.height());
    (target.center().to_vec2() - source.center().to_vec2() * k, k)
}
fn calendar_place(body: Rect) -> (Vec2, f32) { place(CALENDAR_AREA, body.shrink2(Vec2::new(6.0, 3.0))) }

/// 置物架的网格：位置、列数、行数和每格大小。
#[derive(Clone, Copy)]
struct Grid { area: Rect, columns: usize, rows: usize, tile: Vec2 }

impl Grid {
    fn new(area: Rect) -> Self {
        let columns = (area.width() / 78.0) as usize;
        let rows = ((area.height() / 74.0) as usize).max(1);
        Self { area, columns, rows, tile: Vec2::new(area.width() / columns as f32, (area.height() / rows as f32).min(84.0)) }
    }
}

pub(super) const WARN: Color32 = Color32::from_rgb(255, 122, 110);
const MESSAGE: Color32 = Color32::from_rgb(199, 168, 255);

impl Tab {
    /// 每类内容一个颜色，分栏、卡片标题和图标用同一个。
    pub(super) fn accent(self) -> Color32 {
        match self {
            Self::Today => Color32::from_rgb(255, 196, 92), Self::Tasks => Color32::from_rgb(104, 211, 145), Self::Calendar => theme::LINK_SOFT,
            Self::Shelf => Color32::from_rgb(255, 156, 96), Self::Clips => Color32::from_rgb(184, 156, 255),
        }
    }

    pub(super) fn icon(self, c: &Card, x: f32, y: f32, color: Color32) {
        match self {
            Self::Today => paint::page_shortcut_icon(c, crate::app::WEATHER_PAGE, x, y, color),
            Self::Tasks => paint::page_shortcut_icon(c, TODO_PAGE, x, y, color),
            Self::Calendar => paint::page_shortcut_icon(c, CALENDAR_PAGE, x, y, color),
            Self::Shelf => paint::page_shortcut_icon(c, SHELF_PAGE, x, y, color),
            Self::Clips => {
                c.stroke(x - 4.6, y - 4.4, 9.2, 10.0, 2.0, 1.15, color);
                c.fill(x - 2.4, y - 5.8, 4.8, 2.8, 1.2, color);
            }
        }
    }
}

impl App {
    pub(super) fn office_card(&self, c: &Card, area: Rect) {
        let (x, y, w, h) = (area.left(), area.top(), area.width(), area.height());
        if self.glassy() { paint::glass_chip(c, x, y, w, h, 14.0, 0.05); return; }
        // 玻璃皮肤下卡片也透一点，背后的光和雪还看得见。
        c.fill(x, y, w, h, 14.0, if self.effective_skin().is_lens() { Color32::from_black_alpha(84) } else { theme::CARD });
        c.stroke(x, y, w, h, 14.0, 0.8, Color32::from_white_alpha(14));
    }

    /// 卡片标题：图标、名称和数量。返回标题右端的位置。
    fn office_head(&self, c: &Card, tab: Tab, card: Rect, title: &str, count: &str) -> f32 {
        let (x, mid) = (card.left() + PAD, card.top() + HEAD / 2.0 + 1.0);
        tab.icon(c, x + 6.0, mid, tab.accent());
        c.centered_text(x + 20.0, mid, title, 13.0, W::Semibold, theme::WHITE, H::Left);
        let end = x + 27.0 + c.text_w(title, 13.0, W::Semibold);
        self.text(c, end, mid + 0.5, count, 11.5, theme::GRAY, H::Left);
        end + c.text_w(count, 11.5, W::Regular)
    }

    /// 标题行右侧的小按钮，从右往左排。
    fn office_head_button(&self, c: &Card, right: &mut f32, card: Rect, label: &str, tip: &str, id: &str, warn: bool) -> bool {
        let (w, y) = (c.text_w(label, 11.0, W::Semibold) + 20.0, card.top() + 7.0);
        *right -= w;
        let (base, hover) = if warn { (Color32::from_rgb(120, 28, 36), Color32::from_rgb(150, 34, 44)) } else { (theme::BTN, theme::BTN_HOVER) };
        let (hit, inner) = paint::capsule(c, *right, y, w, 21.0, id, base, hover);
        inner.centered_text(*right + w / 2.0, y + 10.5, label, 11.0, W::Semibold, theme::WHITE, H::Center);
        *right -= 6.0;
        hit.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked()
    }

    /// 点标题进入对应分栏。
    fn office_more(&mut self, c: &Card, tab: Tab, card: Rect) {
        let hit = c.hit(card.left(), card.top(), card.width(), HEAD - 2.0, ("office-more", tab)).on_hover_cursor(egui::CursorIcon::PointingHand);
        let (hover, _) = c.hover_t(&hit);
        self.text(c, card.right() - PAD, card.top() + HEAD / 2.0, "›", 15.0, paint::mix(theme::DIM, theme::WHITE, hover), H::Right);
        if hit.clicked() { self.office_tab(tab); }
    }

    // ================= 今天 =================
    /// 上面是最要紧的一件事和一整天的时间轴，下面三栏是待办、稍后和消息。
    pub(super) fn draw_today(&mut self, c: &Card, env: &Env, body: Rect, cmds: &mut Vec<Cmd>) {
        let calendar = self.module_on(CALENDAR_PAGE);
        let events = if calendar { self.day_events(calendar_today(env), calendar_now(env)) } else { Vec::new() };
        // 有具体时间的排在全天安排前面。
        let lead = events.iter().position(|row| !row.event.all_day).unwrap_or(0);
        let hero = Rect::from_min_size(body.min, Vec2::new(body.width(), 130.0));
        let pointer = self.office_drag_pointer(c, env);
        self.office.aim = None;
        self.draw_lead(c, env, hero, events.get(lead), calendar, pointer.map(|(at, _)| at), cmds);

        let (top, side) = (hero.bottom() + GAP, ((body.width() - GAP * 2.0) * 0.285).round());
        let tasks = Rect::from_min_max(egui::pos2(body.left(), top), egui::pos2(body.right() - (side + GAP) * 2.0, body.bottom()));
        let later = Rect::from_min_size(egui::pos2(tasks.right() + GAP, top), Vec2::new(side, tasks.height()));
        let messages = later.translate(Vec2::new(side + GAP, 0.0));

        self.office_card(c, tasks);
        let todos = self.open_todos(&env.today);
        self.office_head(c, Tab::Tasks, tasks, crate::tr!("待办", "Tasks"), "");
        self.office_more(c, Tab::Tasks, tasks);
        let list = list_area(tasks);
        if todos.is_empty() {
            let text = if self.module_on(TODO_PAGE) { crate::tr!("今天的都做完了", "All done for today") } else { crate::tr!("待办页面已关闭", "Tasks are off") };
            self.text(c, list.center().x, list.center().y - 4.0, text, 12.5, theme::GRAY, H::Center);
        }
        let rows = (list.height() / 28.0) as usize;
        for (row, &index) in todos.iter().take(rows).enumerate() {
            let area = Rect::from_min_size(egui::pos2(list.left(), list.top() + row as f32 * 28.0), Vec2::new(list.width(), 28.0));
            if self.todo_row(c, env, area, index, false, cmds) { return; }
        }

        self.office_card(c, later);
        self.office_head(c, Tab::Calendar, later, crate::tr!("稍后", "Later"), "");
        self.office_more(c, Tab::Calendar, later);
        let list = list_area(later);
        let rest: Vec<_> = events.iter().enumerate().filter(|(index, _)| *index != lead).map(|(_, row)| row).collect();
        if rest.is_empty() { self.text(c, list.left(), list.top() + 10.0, crate::tr!("没有更多安排", "Nothing else"), 12.0, theme::GRAY, H::Left); }
        for (index, row) in rest.iter().take((list.height() / 36.0) as usize).enumerate() {
            let time = if row.event.all_day { crate::tr!("全天", "All day").to_owned() } else { clock_text(row.event.start) };
            if self.short_row(c, list, index, Tab::Calendar.accent(), &row.event.title, &time, crate::tr!("拖到时间轴可以改时间", "Drag to the timeline to reschedule"), Some(Cargo::Event(row.event.clone())), ("office-later", index)) {
                self.office_event(&row.event);
                return;
            }
        }
        self.draw_messages(c, messages, cmds);
        self.office_drag_end(c, body, tasks, pointer);
    }

    /// 两行摘要：上面是内容，下面是时间或来源，左边一道颜色。
    #[allow(clippy::too_many_arguments)]
    fn short_row(&mut self, c: &Card, list: Rect, index: usize, accent: Color32, title: &str, note: &str, hint: &str, cargo: Option<Cargo>, id: impl std::hash::Hash) -> bool {
        let (x, y, w) = (list.left() - 6.0, list.top() + index as f32 * 36.0, list.width() + 12.0);
        let hint = if cargo.is_some() && self.module_on(CALENDAR_PAGE) { format!("\n{hint}") } else { String::new() };
        let hit = c.hit_drag(x, y, w, 35.0, id).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{title}\n{note}{hint}"));
        if let Some(cargo) = cargo { self.office_grab(c, &hit, cargo, None); }
        let (hover, _) = c.hover_t(&hit);
        c.fill(x, y, w, 34.0, 8.0, Color32::from_white_alpha((hover * 18.0) as u8));
        c.fill(list.left(), y + 5.0, 3.0, 24.0, 1.5, paint::alpha(accent, 0.85));
        self.text(c, list.left() + 11.0, y + 10.5, &c.fit(title, 12.5, W::Regular, list.width() - 11.0), 12.5, theme::WHITE, H::Left);
        self.text(c, list.left() + 11.0, y + 25.0, &c.fit(note, 10.5, W::Regular, list.width() - 11.0), 10.5, theme::GRAY, H::Left);
        hit.clicked()
    }

    /// 最要紧的一件事：正在开的会，或接下来的安排。下面接着今天的时间轴。
    #[allow(clippy::too_many_arguments)]
    fn draw_lead(&mut self, c: &Card, env: &Env, card: Rect, row: Option<&EventRow>, calendar: bool, held: Option<egui::Pos2>, cmds: &mut Vec<Cmd>) {
        let accent = Tab::Calendar.accent();
        self.office_card(c, card);
        let (left, mut right, y) = (card.left() + PAD + 2.0, card.right() - PAD, card.top());
        let track = Rect::from_min_max(egui::pos2(left, y + 66.0), egui::pos2(right, card.bottom() - 6.0));
        let now = calendar_now(env);
        let Some(row) = row else {
            c.centered_text(left, y + 24.0, if calendar { crate::tr!("今天没有其他安排了", "Nothing else today") } else { crate::tr!("日程页面已关闭", "Calendar is off") }, 18.0, W::Semibold, theme::WHITE, H::Left);
            self.text(c, left, y + 48.0, if calendar { crate::tr!("点下面的时间可以直接加日程", "Click a time below to add an event") } else { crate::tr!("在设置里打开后，这里显示一天的安排", "Turn it on in settings to see your day") }, 12.0, theme::GRAY, H::Left);
            if calendar { self.draw_timeline(c, env, track, held); }
            return;
        };
        let event = &row.event;
        let running = !event.all_day && event.start <= now;
        let soon = running || !event.all_day && event.start - now <= 900;
        if soon { c.fill(card.left(), y, card.width(), card.height(), 14.0, paint::alpha(accent, if running { 0.13 } else { 0.09 })); }
        let hit = c.hit(card.left(), y, card.width(), 60.0, "office-lead").on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&event.title);
        let state = if event.all_day { crate::tr!("全天", "All day").to_owned() }
            else if running { event.end.map_or_else(|| crate::tr!("进行中", "Now").to_owned(), |end| crate::tr!("进行中 · 还剩 {n} 分钟", "Now · {n} min left"; n = (end - now + 59) / 60)) }
            else if event.start - now < 3600 { crate::tr!("接下来 · {n} 分钟后", "Next · in {n} min"; n = (event.start - now + 59) / 60) }
            else { crate::tr!("接下来", "Next").to_owned() };
        c.centered_text(left, y + 20.0, &state, 12.0, W::Semibold, if soon { accent } else { theme::GRAY }, H::Left);
        if !event.all_day {
            let span = event.end.map_or_else(|| clock_text(event.start), |end| format!("{} – {}", clock_text(event.start), clock_text(end)));
            self.text(c, left + c.text_w(&state, 12.0, W::Semibold) + 12.0, y + 20.0, &span, 12.0, Color32::from_gray(200), H::Left);
        }
        if let Some((link, label)) = row.join.as_deref().filter(|_| soon).and_then(|link| Some((link, crate::meeting_link::service(link)?.join_label()))) {
            let w = c.text_w(&label, 13.0, W::Semibold) + 32.0;
            right -= w;
            let (button, inner) = paint::capsule(c, right, y + 19.0, w, 32.0, "office-join", JOIN_BLUE, JOIN_BLUE_HOVER);
            inner.centered_text(right + w / 2.0, y + 35.0, &label, 13.0, W::Semibold, theme::WHITE, H::Center);
            right -= 14.0;
            if button.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { cmds.push(Cmd::OpenUrl(link.to_owned())); return; }
        }
        c.centered_text(left, y + 46.0, &c.fit(&event.title, 20.0, W::Semibold, right - left), 20.0, W::Semibold, theme::WHITE, H::Left);
        if hit.clicked() { let event = event.clone(); self.office_event(&event); return; }
        self.draw_timeline(c, env, track, held);
    }

    /// 一整天的时间轴：每场安排按时间摆开，当前时间一条竖线。点安排查看，点空档加日程。
    /// 有时间的待办排在最下面一行。`held` 是拿着东西时指针的位置，移到这里就能放下。
    fn draw_timeline(&mut self, c: &Card, env: &Env, area: Rect, held: Option<egui::Pos2>) {
        let (now, today) = (calendar_now(env), calendar_today(env));
        let Some(midnight) = today.and_hms_opt(0, 0, 0).and_then(|at| at.and_local_timezone(chrono::Local).earliest()).map(|at| at.timestamp()) else { return; };
        let mut events: Vec<_> = self.calendar_entries(today).into_iter().filter(|entry| !entry.event.all_day).map(|entry| entry.event.clone()).collect();
        events.sort_by_key(|event| (event.start, event.end));
        let todos = self.timed_todos(&env.today, midnight);
        let hour = |at: i64| (at - midnight) as f32 / 3600.0;
        let finish = |event: &Meeting| event.end.unwrap_or(event.start + SLOT);
        // 平时显示 9 点到 18 点，有更早更晚的安排或时间不早时跟着放宽，现在之后至少留两小时。
        let first = events.iter().map(|event| hour(event.start)).chain(todos.iter().map(|&(at, _)| hour(at))).fold(hour(now).min(9.0), f32::min).clamp(0.0, 23.0).floor();
        let last = events.iter().map(|event| hour(finish(event))).chain(todos.iter().map(|&(at, _)| hour(at + SLOT))).fold((hour(now) + 2.0).max(18.0), f32::max).clamp(first + 1.0, 24.0).ceil();
        let x_of = |at: i64| area.left() + (hour(at).clamp(first, last) - first) / (last - first) * area.width();
        let lane = Rect::from_min_max(area.min, egui::pos2(area.right(), area.bottom() - 17.0));
        c.fill(lane.left(), lane.top(), lane.width(), lane.height(), 8.0, Color32::from_white_alpha(9));
        let past = x_of(now) - lane.left();
        if past > 1.0 { c.fill(lane.left(), lane.top(), past, lane.height(), 8.0, Color32::from_black_alpha(46)); }
        let step = if last - first > 14.0 { 2 } else { 1 };
        let at_now = x_of(now);
        for value in (first as i32..=last as i32).step_by(step) {
            let x = area.left() + (value as f32 - first) / (last - first) * area.width();
            if value as f32 > first && (value as f32) < last { c.seg((x, lane.top() + 5.0), (x, lane.bottom() - 5.0), 0.7, Color32::from_white_alpha(16)); }
            let align = if value as f32 == first { H::Left } else if value as f32 == last { H::Right } else { H::Center };
            // 当前时间的标签优先，挨着的整点让开。
            if (x - at_now).abs() > 26.0 { self.text(c, x, area.bottom() - 6.0, &value.to_string(), 10.0, Color32::from_gray(118), align); }
        }
        let band = lane.height() - if todos.is_empty() { 0.0 } else { CHIP + 2.0 };
        // 空档在最下面一层，安排盖在上面。
        let free = c.hit(lane.left(), lane.top(), lane.width(), lane.height(), "office-timeline").on_hover_cursor(egui::CursorIcon::PointingHand);
        let slot = c.ui.input(|input| input.pointer.hover_pos()).filter(|_| c.live && free.hovered()).map(|pos| {
            let share = ((c.to_local(pos).x - lane.left()) / lane.width()).clamp(0.0, 1.0);
            midnight + (((first + share * (last - first)) * 2.0).floor() as i64) * SLOT
        }).filter(|at| events.iter().all(|event| finish(event) <= *at || event.start >= at + SLOT));
        if let Some(at) = slot {
            let (from, to) = (x_of(at), x_of(at + SLOT));
            c.fill(from, lane.top(), to - from, band, 7.0, Color32::from_white_alpha(26));
            paint::plus(c, (from + to) / 2.0, lane.top() + band / 2.0, 5.0, theme::WHITE, Color32::BLACK);
        }
        let time_at = |x: f32| {
            let share = ((x - lane.left()) / lane.width()).clamp(0.0, 1.0);
            midnight + ((first + share * (last - first)) * 3600.0) as i64
        };
        let pressed = c.ui.input(|input| input.pointer.press_origin()).map(|pos| time_at(c.to_local(pos).x));
        // 拿着东西时整条亮起，对着的时间再亮一格。
        if let Some(p) = held {
            c.stroke(lane.left(), lane.top(), lane.width(), lane.height(), 8.0, 1.0, Color32::from_white_alpha(80));
            if area.expand2(Vec2::new(12.0, 7.0)).contains(p) {
                self.office.aim = self.office_take_aim(time_at(p.x), midnight, first, last, now);
            }
        }
        // 时间重叠的分成几排，最多三排。
        let (mut rows, mut until, mut group) = ([0_i64; 3], 0, 0);
        let mut placed: Vec<(usize, usize)> = Vec::new();
        for (index, event) in events.iter().enumerate() {
            if event.start >= until { (rows, group) = ([0; 3], index); }
            let row = rows.iter().position(|end| *end <= event.start).unwrap_or(2);
            rows[row] = rows[row].max(finish(event));
            until = until.max(finish(event));
            placed.push((row, 1));
            let lanes = placed[group..].iter().map(|(row, _)| row + 1).max().unwrap_or(1);
            for spot in &mut placed[group..] { spot.1 = lanes; }
        }
        let mut chosen = None;
        for (index, event) in events.iter().enumerate() {
            let (row, lanes) = placed[index];
            let gap = if lanes > 2 { 1.0 } else { 2.0 };
            let height = (band - gap * (lanes - 1) as f32) / lanes as f32;
            let y = lane.top() + row as f32 * (height + gap);
            let (x, w) = (x_of(event.start) + 0.75, (x_of(finish(event)) - x_of(event.start) - 1.5).max(5.0));
            let (ended, running) = (has_ended(event, now), event.start <= now && !has_ended(event, now));
            let hit = c.hit_drag(x, y, w, height, ("office-block", index)).on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{}\n{} – {}", event.title, clock_text(event.start), clock_text(finish(event))));
            if hit.drag_started() {
                self.office_grab(c, &hit, Cargo::Event(event.clone()), Some((event.start, pressed.unwrap_or(event.start))));
            }
            let c = &if self.office.drag.as_ref().is_some_and(|drag| drag.anchor.is_some() && matches!(&drag.cargo, Cargo::Event(held) if held == event)) { c.faded(0.35) } else { c.clone() };
            let (hover, _) = c.hover_t(&hit);
            let accent = Tab::Calendar.accent();
            let base = if ended { Color32::from_gray(70) } else if running { accent } else { paint::mix(Color32::from_rgb(28, 40, 58), accent, 0.38) };
            c.fill(x, y, w, height, (height / 2.0).min(7.0), paint::mix(base, theme::WHITE, hover * 0.14));
            // 放得下几个字才写名字，正在开的上面已经写着，完整内容在悬停提示里。
            if w > 46.0 && height > 10.0 && !running {
                let ink = if ended { Color32::from_gray(150) } else { theme::WHITE };
                self.text(c, x + 7.0, y + height / 2.0, &c.fit(&event.title, 11.0, W::Regular, w - 11.0), 11.0, ink, H::Left);
            }
            if hit.clicked() { chosen = Some(event.clone()); }
        }
        let opened = self.draw_timeline_todos(c, lane, &todos, &x_of, pressed);
        if let Some(aim) = self.office.aim {
            let (from, to) = (x_of(aim.at), x_of(aim.at + aim.length));
            let tone = if aim.past { WARN } else { theme::WHITE };
            c.fill(from, lane.top(), (to - from).max(8.0), lane.height(), 7.0, paint::alpha(tone, 0.26));
            c.stroke(from, lane.top(), (to - from).max(8.0), lane.height(), 7.0, 1.2, paint::alpha(tone, 0.9));
        }
        // 当前时间。
        let mark = Color32::from_rgb(255, 99, 88);
        c.fill(at_now - 0.9, lane.top() - 3.0, 1.8, lane.height() + 6.0, 0.9, mark);
        c.circle(at_now, lane.top() - 4.0, 3.2, mark);
        let label = clock_text(now);
        let half = c.text_w(&label, 10.0, W::Semibold) / 2.0;
        c.centered_text(at_now.clamp(area.left() + half, area.right() - half), area.bottom() - 6.0, &label, 10.0, W::Semibold, mark, H::Center);
        if let Some(todos) = opened { if let [index] = todos[..] { self.open_task_dialog(index); } else { self.office_tab(Tab::Tasks); } }
        else if let Some(event) = chosen { self.office_event(&event); }
        else if let Some(at) = slot.filter(|_| free.clicked()) { self.open_calendar_editor_at(at, at + SLOT); }
    }

    /// 时间轴最下面一行的待办：右边有空就写名字，挤在一起的合成一个数字。返回点中的待办。
    fn draw_timeline_todos(&mut self, c: &Card, lane: Rect, todos: &[(i64, usize)], x_of: &impl Fn(i64) -> f32, pressed: Option<i64>) -> Option<Vec<usize>> {
        const LEAST: f32 = 22.0;
        let mut chips: Vec<(f32, Vec<(i64, usize)>)> = Vec::new();
        for &(at, index) in todos {
            let x = (x_of(at) + 0.75).min(lane.right() - LEAST);
            match chips.last_mut() {
                Some((left, list)) if x - *left < LEAST + 1.0 => list.push((at, index)),
                _ => chips.push((x, vec![(at, index)])),
            }
        }
        let (y, mid) = (lane.bottom() - CHIP, lane.bottom() - CHIP / 2.0);
        let green = Tab::Tasks.accent();
        let mut opened = None;
        for (place, (x, list)) in chips.iter().enumerate() {
            let room = chips.get(place + 1).map_or(lane.right(), |next| next.0 - 2.0) - x;
            let name = &self.todos.items[list[0].1].text;
            let label = if list.len() > 1 { list.len().to_string() } else { c.fit(name, 10.5, W::Regular, (room - 21.0).clamp(0.0, 84.0)) };
            // 只放得下一个字加省略号时，不如不写。
            let text = list.len() > 1 || room >= 48.0;
            let w = if text { (c.text_w(&label, 10.5, W::Regular) + 21.0).max(LEAST).min(room.max(LEAST)) } else { LEAST };
            let tip: Vec<_> = list.iter().map(|&(at, index)| format!("{} {}", clock_text(at), self.todos.items[index].text)).collect();
            let start = list[0].0;
            let hint = if list.iter().any(|&(at, index)| at != start || self.todos.items[index].is_repeating()) {
                crate::tr!("可以拖着改时间", "Drag to change the time")
            } else { crate::tr!("可以拖着改时间，拖回待办栏取消时间", "Drag to change the time, or back to Tasks to remove it") };
            let hit = c.hit_drag(*x, y, w, CHIP, ("office-timed-todo", place)).on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{}\n{hint}", tip.join("\n")));
            let cargo = Cargo::Todos(list.iter().map(|&(at, index)| (index, self.todos.items[index].text.clone(), at - start)).collect());
            let (hover, _) = c.hover_t(&hit);
            let c = &if self.office.drag.as_ref().is_some_and(|drag| drag.anchor.is_some() && drag.cargo == cargo) { c.faded(0.35) } else { c.clone() };
            c.fill(*x, y, w, CHIP, 5.0, paint::mix(paint::mix(Color32::from_rgb(24, 40, 32), green, 0.3), theme::WHITE, hover * 0.14));
            c.ring_centered(x + 8.5, mid, 3.4, 1.2, green);
            if text { self.text(c, x + 15.5, mid, &label, 10.5, theme::WHITE, H::Left); }
            self.office_grab(c, &hit, cargo, Some((start, pressed.unwrap_or(start))));
            if hit.clicked() { opened = Some(list.iter().map(|&(_, index)| index).collect()); }
        }
        opened
    }

    /// 在日程分栏里选中这一条。
    pub(super) fn office_event(&mut self, event: &Meeting) {
        self.office_tab(Tab::Calendar);
        self.calendar.agenda = false;
        self.open_calendar_at(event);
    }

    fn draw_messages(&mut self, c: &Card, card: Rect, cmds: &mut Vec<Cmd>) {
        self.office_card(c, card);
        let mid = card.top() + HEAD / 2.0 + 1.0;
        paint::page_shortcut_icon(c, MAIL_PAGE, card.left() + PAD + 6.0, mid, MESSAGE);
        c.centered_text(card.left() + PAD + 20.0, mid, crate::tr!("消息", "Messages"), 13.0, W::Semibold, theme::WHITE, H::Left);
        let list = list_area(card);
        let rows = (list.height() / 36.0) as usize;
        let held = self.office.missed.len();
        let note = |app: &Self, text: &str| for (index, line) in c.wrap(text, 12.0, W::Regular, list.width(), 3).iter().enumerate() {
            app.text(c, list.left(), list.top() + 10.0 + index as f32 * 17.0, line, 12.0, theme::GRAY, H::Left);
        };
        if self.office_protecting() {
            return note(self, &if held == 0 { crate::tr!("保护中，消息先收着", "Holding messages").to_owned() } else { crate::tr!("保护中，已收着 {held} 条", "Holding {held} messages"; held = held) });
        }
        let mut row = 0;
        let tasks = self.module_on(TODO_PAGE);
        let note_of = |source, text: String| tasks.then(|| Cargo::Note(source, text.split_whitespace().collect::<Vec<_>>().join(" ")));
        let hint = crate::tr!("拖到时间轴，到点提醒处理", "Drag to the timeline for a reminder");
        if held > 0 {
            if self.short_row(c, list, 0, MESSAGE, &crate::tr!("{held} 条消息", "{held} messages"; held = held), crate::tr!("演示期间收着的", "Held while presenting"), hint, note_of(Message::Recap(held), crate::tr!("查看收着的 {held} 条消息", "Review {held} held messages"; held = held)), "office-missed") { self.office_open(View::Recap); return; }
            row += 1;
        }
        let chats: Vec<_> = self.pending_messengers.iter().take(rows - row).cloned().collect();
        for unread in chats {
            if self.short_row(c, list, row, MESSAGE, unread.source.name(), crate::tr!("有新消息", "New messages"), hint, note_of(Message::Chat(unread), crate::tr!("回复{name}消息", "Reply on {name}"; name = unread.source.name())), ("office-chat", row)) { cmds.push(Cmd::ViewMessenger(unread)); return; }
            row += 1;
        }
        let mails: Vec<_> = if self.mail_active() { self.mail.recent.iter().take(rows - row).map(|mail| (self.display_mail(mail), mail.code.is_some())).collect() } else { Vec::new() };
        for (mail, has_code) in mails {
            // 临时显示的验证码也不能被拖动浮层或待办保存。
            let text = if has_code { crate::tr!("查看验证码邮件", "Review verification email").to_owned() }
                else { crate::tr!("回复邮件：{subject}（{from}）", "Reply to: {subject} ({from})"; subject = mail.subject, from = mail.from) };
            let cargo = note_of(Message::Mail(mail.account.clone(), mail.uid), text);
            if self.short_row(c, list, row, MESSAGE, &mail.subject, &mail.from, hint, cargo, ("office-mail", row)) { self.show_page(MAIL_PAGE); self.mail.open_uid = Some((mail.account, mail.uid)); return; }
            row += 1;
        }
        if row == 0 { note(self, crate::tr!("没有新消息", "No new messages")); }
    }

    // ================= 待办 =================
    /// 画一条待办，列表有增删或打开了编辑时返回 `true`。`full` 时直接显示提醒和删除按钮。
    fn todo_row(&mut self, c: &Card, env: &Env, area: Rect, index: usize, full: bool, cmds: &mut Vec<Cmd>) -> bool {
        let (x, y, h, mid) = (area.left(), area.top(), area.height(), area.center().y);
        let item = self.todos.items[index].clone();
        let (done, today) = (item.done_for(&env.today), item.scheduled_on(&env.today));
        let ink = if today { c.clone() } else { c.faded(0.5) };
        let row = c.hit_drag(x - 8.0, y, area.width() + 16.0, h, ("office-todo", index));
        if !full { self.office_grab(c, &row, Cargo::Todos(vec![(index, item.text.clone(), 0)]), None); }
        let (hover, _) = c.hover_t(&row);
        c.fill(x - 8.0, y + 1.0, area.width() + 16.0, h - 2.0, 9.0, Color32::from_white_alpha((hover * 16.0) as u8));
        let repeat = if item.is_repeating() { format!("\n{}{}", crate::model::repeat_label(item.repeat), if today { "" } else { crate::tr!(" · 今天不用做", " · Not due today") }) } else { String::new() };
        let row = row.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if full || !self.module_on(CALENDAR_PAGE) { crate::tr!("{text}{repeat}\n点击修改，右键更多", "{text}{repeat}\nClick to edit, right-click for more"; text = item.text, repeat = repeat) }
            else { crate::tr!("{text}{repeat}\n点击修改，右键更多，拖到时间轴定时间", "{text}{repeat}\nClick to edit, right-click for more, drag to the timeline to set a time"; text = item.text, repeat = repeat) });
        let check = c.hit(x - 8.0, y, 30.0, h, ("office-check", index)).on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if done { crate::tr!("取消完成", "Mark incomplete") } else { crate::tr!("标为完成", "Mark done") });
        let (hover, _) = c.hover_t(&check);
        let green = Tab::Tasks.accent();
        if done { c.circle(x + 8.0, mid, 7.0, green); paint::check(c, x + 8.0, mid, 7.0, 1.0, 1.4, Color32::BLACK); }
        else {
            ink.ring_centered(x + 8.0, mid, 7.0, 1.3, paint::mix(Color32::from_gray(120), green, hover));
            if hover > 0.02 && today { paint::check(&c.faded(hover * 0.8), x + 8.0, mid, 7.0, 1.0, 1.4, green); }
        }
        let mut right = area.right();
        let (mut delete, mut remind) = (false, false);
        if full {
            let cross = c.hit(right - 15.0, y + 3.0, 18.0, h - 6.0, ("office-todo-delete", index)).on_hover_text(crate::tr!("删除待办", "Delete task"));
            paint::close(c, right - 6.0, mid, 2.4, if cross.hovered() { theme::WHITE } else { theme::GRAY });
            delete = cross.clicked();
            let clock = c.hit(right - 35.0, y + 3.0, 19.0, h - 6.0, ("office-todo-reminder", index)).on_hover_text(item.reminder_text().map_or_else(
                || crate::tr!("设置提醒与每周重复", "Set a reminder and weekly repeat").to_owned(), |due| crate::tr!("提醒：{due} · 点击修改", "Reminder: {due} · Click to edit"; due = due)));
            let tone = if item.due.is_some() || clock.hovered() { theme::LINK_SOFT } else { theme::GRAY };
            c.ring(right - 25.5, mid, 4.7, 1.1, tone);
            c.path(&[(right - 25.5, mid - 2.5), (right - 25.5, mid), (right - 23.2, mid + 1.0)], 1.1, tone);
            remind = clock.clicked();
            right -= 41.0;
        }
        if let Some(due) = item.due.as_deref() {
            let stamp = format!("{} {}", env.today, env.clock.get(..5).unwrap_or(""));
            let (text, late) = if item.is_repeating() { (format!("{} {}", crate::model::repeat_label(item.repeat), due.get(11..16).unwrap_or("")), false) } else { (due_text(due, &env.today), !done && due < stamp.as_str()) };
            self.text(&ink, right, mid, &text, 11.5, if late { WARN } else { theme::GRAY }, H::Right);
            right -= c.text_w(&text, 11.5, W::Regular) + 8.0;
        }
        self.text(&ink, x + 24.0, mid, &c.fit(&item.text, 13.0, W::Regular, right - x - 24.0), 13.0, if done { theme::DIM } else { theme::WHITE }, H::Left);

        let (mut edit, mut swap) = (row.clicked(), None);
        row.context_menu(|ui| {
            if let Some(path) = &item.source_image {
                if ui.button(crate::tr!("定位原图", "Locate image")).clicked() { cmds.push(Cmd::Reveal(path.clone())); ui.close_menu(); }
            }
            if ui.button(crate::tr!("编辑与提醒…", "Edit task and reminder…")).clicked() { edit = true; ui.close_menu(); }
            if item.due.is_some() && ui.button(crate::tr!("取消提醒", "Remove reminder")).clicked() { self.todos.items[index].due = None; self.todos.save(); ui.close_menu(); }
            if !self.settings.todo_sort_by_due {
                let order = self.todo_order(&env.today);
                let at = order.iter().position(|&i| i == index);
                for (step, label) in [(-1_isize, crate::tr!("上移", "Move up")), (1, crate::tr!("下移", "Move down"))] {
                    let Some(&other) = at.and_then(|at| order.get(at.checked_add_signed(step)?)) else { continue; };
                    let next = &self.todos.items[other];
                    if next.done_for(&env.today) != done || next.scheduled_on(&env.today) != today { continue; }
                    if ui.button(label).clicked() { swap = Some(other); ui.close_menu(); }
                }
            }
            if ui.button(crate::tr!("删除", "Delete")).clicked() { delete = true; ui.close_menu(); }
            self.shelf_menu_rect = Some(egui::Frame::menu(ui.style()).widget_rect(ui.min_rect()));
        });
        if let Some(other) = swap {
            self.todos.items.swap(index, other);
            if self.todos.try_save().is_err() { self.todos.items.swap(index, other); self.say(crate::tr!("排序保存失败，请重试", "Could not save task order. Try again.")); }
            return true;
        }
        if delete { self.todos.items.remove(index); self.todos.save(); return true; }
        if remind { self.open_task_reminder(index); return true; }
        if check.clicked() {
            if !today { self.say(crate::tr!("{repeat}的待办，今天不用做", "Not due today ({repeat})"; repeat = crate::model::repeat_label(item.repeat))); return false; }
            self.todos.items[index].toggle(&env.today);
            self.todos.save();
            if !done { self.pet.react(crate::extras::PetState::Happy); }
            self.say(if done { crate::tr!("已恢复", "Restored") } else { crate::tr!("已完成", "Done") });
            return true;
        }
        if edit { self.open_task_dialog(index); }
        edit
    }

    /// 左边是完整列表，右边是今天的进度和常用操作。
    pub(super) fn draw_tasks(&mut self, c: &Card, env: &Env, body: Rect, cmds: &mut Vec<Cmd>) {
        let side = Rect::from_min_max(egui::pos2(body.right() - 150.0, body.top()), body.max);
        let card = Rect::from_min_max(body.min, egui::pos2(side.left() - GAP, body.bottom()));
        if self.draw_task_summary(c, env, side) { return; }
        self.office_card(c, card);
        // 未完成在前，已完成沉底。CalDAV 待办只读，接在最后。
        let order = self.todo_order(&env.today);
        let synced: Vec<_> = self.synced_tasks().map(|task| (task.title.clone(), task.due.as_ref().map(|due| due.to_string()))).collect();
        let list = list_area(card);
        let (total, visible) = (order.len() + synced.len(), (list.height() / ROW) as usize);
        self.office_head(c, Tab::Tasks, card, crate::tr!("待办", "Tasks"), &if total == 0 { String::new() } else { total.to_string() });
        let mut right = card.right() - PAD;
        if self.office_head_button(c, &mut right, card, crate::tr!("＋ 新建", "＋ New"), crate::tr!("在上方输入，可以带上时间", "Type above. Times are understood."), "office-new-task", false) { self.office_start_typing(); }
        let by_time = self.settings.todo_sort_by_due;
        let label = if by_time { crate::tr!("按提醒时间", "By due time") } else { crate::tr!("原始顺序", "Original order") };
        if self.office_head_button(c, &mut right, card, label, crate::tr!("切换待办排序，已完成的仍在最后", "Change the task order. Completed tasks stay last."), "office-todo-sort", false) {
            self.settings.todo_sort_by_due = !by_time;
            self.settings.save();
            self.office.first = 0;
        }
        self.office_scrollbar(c, list, total, visible);
        if total == 0 { return self.office_empty(c, list, crate::tr!("还没有待办", "No tasks yet"), crate::tr!("在上面写一句，比如「明天下午三点 交周报」", "Type one above, such as \"Submit report tomorrow 3pm\"")); }
        for row in 0..visible.min(total) {
            let (index, area) = (self.office.first + row, list_row(list, row));
            if let Some(&item) = order.get(index) {
                if self.todo_row(c, env, area, item, true, cmds) { return; }
                continue;
            }
            let (title, due) = &synced[index - order.len()];
            let due = due.as_ref().map(|date| crate::tr!("\n截止：{date}", "\nDue: {date}"; date = date)).unwrap_or_default();
            self.row_hover(c, area, ("office-synced", index), 0).on_hover_text(crate::tr!("{title}\nCalDAV · 只读{due}", "{title}\nCalDAV · Read only{due}"; title = title, due = due));
            let mid = area.center().y;
            c.circle(list.left() + 8.0, mid, 2.6, Color32::from_gray(110));
            self.text(c, list.left() + 24.0, mid, &c.fit(title, 13.0, W::Regular, list.width() - 100.0), 13.0, theme::WHITE, H::Left);
            self.text(c, list.right(), mid, crate::tr!("同步 · 只读", "Synced"), 11.0, theme::DIM, H::Right);
        }
    }

    /// 今天的完成情况。顺延了待办时返回 `true`。
    fn draw_task_summary(&mut self, c: &Card, env: &Env, card: Rect) -> bool {
        self.office_card(c, card);
        let (done, total) = self.todos.progress(&env.today);
        let (x, y, green) = (card.center().x, card.top() + 66.0, Tab::Tasks.accent());
        let share = c.ui.ctx().animate_value_with_time(egui::Id::new("office-task-ring"), if total == 0 { 0.0 } else { done as f32 / total as f32 }, 0.35);
        c.track(x, y, 40.0, 7.0, Color32::from_white_alpha(20));
        if share > 0.004 { c.arc(x, y, 40.0, -std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2 + share * std::f32::consts::TAU, 7.0, green); }
        c.centered_text(x, y, &if total == 0 { "–".to_owned() } else { format!("{}%", (done as f32 / total as f32 * 100.0).round()) }, 20.0, W::Semibold, theme::WHITE, H::Center);
        c.centered_text(x, card.top() + 126.0, &crate::tr!("今天完成 {done}/{total}", "{done}/{total} done today"; done = done, total = total), 12.5, W::Semibold, theme::WHITE, H::Center);
        let stamp = format!("{} {}", env.today, env.clock.get(..5).unwrap_or(""));
        let open: Vec<_> = self.todos.items.iter().filter(|item| !item.is_repeating() && item.done_on.is_none()).filter_map(|item| item.due.as_deref()).collect();
        let late = open.iter().filter(|due| **due < stamp.as_str()).count();
        let today = open.iter().filter(|due| due.starts_with(&env.today) && **due >= stamp.as_str()).count();
        let (left, right) = (card.left() + PAD, card.right() - PAD);
        for (index, (label, value, color)) in [(crate::tr!("已过时间", "Overdue"), late, WARN), (crate::tr!("今天稍后", "Later today"), today, theme::WHITE), (crate::tr!("以后", "Upcoming"), open.len() - late - today, theme::WHITE)].into_iter().enumerate() {
            let mid = card.top() + 156.0 + index as f32 * 22.0;
            self.text(c, left, mid, label, 12.0, theme::GRAY, H::Left);
            c.centered_text(right, mid, &value.to_string(), 12.5, W::Semibold, if value == 0 { theme::DIM } else { color }, H::Right);
        }
        let movable = self.movable_tasks(&env.today);
        if movable == 0 { return false; }
        let moved = self.chip(c, left, card.bottom() - 38.0, right - left, crate::tr!("到期的顺延", "Move due tasks"), "office-tasks-postpone", false)
            .on_hover_text(crate::tr!("把今天和更早到期、还没做完的 {n} 项挪到明天", "Move {n} due tasks to tomorrow"; n = movable)).clicked();
        if moved { self.office_postpone(env); }
        moved
    }

    // ================= 日程 =================
    /// 直接使用原来的日程页面：月历、列表、同步、入会和编辑都在。
    pub(super) fn draw_events(&mut self, c: &Card, env: &Env, body: Rect) {
        // 本月已经取过或正在取时，这里直接返回。
        if c.live { self.request_calendar_month(false); }
        self.office_card(c, body);
        let (at, k) = calendar_place(body);
        let page = c.shifted(at.x, at.y).scaled(0.0, 0.0, k);
        self.page_calendar(&page, &page, env, 0);
    }

    pub(super) fn office_calendar_scroll(&mut self, cursor: egui::Pos2, env: &Env) -> Option<(&mut usize, usize)> {
        let (at, k) = calendar_place(self.settings.office_size.body());
        self.calendar_scroll(((cursor.to_vec2() - at) / k).to_pos2(), env, 0)
    }

    // ================= 置物架 =================
    /// 置物架的文件列表正显示在当前页面上。
    pub(crate) fn shelf_files_shown(&self) -> bool {
        self.shelf_tab == 0 && (self.page == SHELF_PAGE || self.page == OFFICE_PAGE && self.office.view.is_none() && self.office.tab == Tab::Shelf && self.office.query.trim().is_empty())
    }

    /// 摘要、识别、翻译等结果占用整块正文，返回后回到列表。
    fn office_smart(&mut self, c: &Card, tab: Tab, body: Rect, cmds: &mut Vec<Cmd>) -> bool {
        self.shelf_tab = usize::from(tab == Tab::Clips);
        #[cfg(windows)]
        if !matches!(self.smart_shelf, crate::shelf_smart::SmartShelf::Idle) {
            self.office_card(c, body);
            let title = if tab == Tab::Clips { crate::tr!("文字处理", "Text tools") } else { crate::tr!("文件识别", "Read file") };
            self.office_head(c, tab, body, title, "");
            return self.smart_shelf_page(&self.office_tool_card(c), cmds);
        }
        let _ = (c, body, cmds);
        false
    }

    /// 原置物架的整块面板（拖入提示、处理结果）放大后居中的画布。
    fn office_tool_card<'a>(&self, c: &Card<'a>) -> Card<'a> {
        let (at, k) = place(TOOL_AREA, list_area(self.settings.office_size.body()).shrink2(Vec2::new(0.0, 12.0)));
        c.shifted(at.x, at.y).scaled(0.0, 0.0, k)
    }

    pub(crate) fn office_drop_overlay(&mut self, c: &Card) {
        let tool = self.office_tool_card(c);
        let cursor = self.cursor_local;
        self.cursor_local = cursor.map(|at| tool.to_local(c.pos(at.x, at.y)));
        self.drag_overlay(&tool);
        self.cursor_local = cursor;
    }

    pub(super) fn draw_shelf(&mut self, c: &Card, env: &Env, body: Rect, cmds: &mut Vec<Cmd>) {
        let drag = self.drag_a;
        if drag <= 0.002 && self.office_smart(c, Tab::Shelf, body, cmds) { return; }
        self.office_card(c, body);
        let n = self.shelf.items.len();
        self.office_head(c, Tab::Shelf, body, crate::tr!("置物架", "Shelf"), &if n == 0 { String::new() } else { crate::tr!("{n} 个文件", "{n} files"; n = n) });
        let mut right = body.right() - PAD;
        if self.office_head_button(c, &mut right, body, crate::tr!("＋ 添加", "＋ Add"), crate::tr!("从电脑选择文件", "Choose files from your computer"), "office-new-file", false) { cmds.push(Cmd::AddFiles); }
        if n > 0 {
            let confirming = self.confirm_clear.is_some();
            let tip = if confirming { crate::tr!("再点一次清空置物架（文件本身不动）", "Click again to clear the shelf and keep the files") } else { crate::tr!("清空置物架", "Clear the shelf") };
            if self.office_head_button(c, &mut right, body, if confirming { crate::tr!("确认", "Confirm") } else { crate::tr!("清空", "Clear") }, tip, "office-shelf-clear", confirming) {
                if confirming {
                    self.shelf.clear();
                    self.icons.clear();
                    self.shelf_born.clear();
                    self.shelf_x.clear();
                    self.shelf_first = 0;
                    self.confirm_clear = None;
                    self.say(crate::tr!("置物架已清空（文件本身没动）", "Shelf cleared. Files kept."));
                } else { self.confirm_clear = Some(self.t); }
                return;
            }
        }
        let list = list_area(body);
        if n == 0 {
            let ink = c.faded(1.0 - drag);
            ink.dashed(list.left(), list.top() + 2.0, list.width(), list.height() - 10.0, 14.0, 1.3, Color32::from_gray(70), 0.0);
            paint::tray(&ink, list.center().x, list.center().y - 44.0, 40.0, 0.0, Color32::from_gray(200), Color32::from_gray(80));
            self.office_empty(&ink, list.translate(Vec2::new(0.0, 16.0)), crate::tr!("把文件拖到这儿", "Drop files here"), crate::tr!("只记位置，不复制文件 · 点一下打开", "Stores file paths · Click to open"));
        } else {
            let grid = Grid::new(Rect::from_min_max(list.min, egui::pos2(list.right(), list.bottom() - 26.0)));
            self.office_scrollbar(c, grid.area, n.div_ceil(grid.columns), grid.rows);
            #[cfg(windows)]
            {
                let before = self.shelf_tools.selection.is_some();
                self.shelf_tools_bar(&c.shifted(list.left(), list.bottom() - 22.0).scaled(0.0, 0.0, 1.14).shifted(-42.0, -109.0));
                // 进入选择时先勾上眼前能看到的文件。
                if !before && self.shelf_tools.selection.is_some() {
                    self.shelf_tools.selection = Some(self.shelf.items.iter().skip(self.office.first * grid.columns).take(grid.rows * grid.columns).cloned().collect());
                }
            }
            self.shelf_grid(&c.faded(1.0 - 0.86 * drag), env, grid, cmds);
        }
        if drag > 0.002 { self.office_drop_overlay(&c.faded(drag)); }
    }

    /// 拖动手柄排序：返回正在移动的文件、落点和手上卡片的中心。
    fn shelf_grid_drag(&mut self, c: &Card, env: &Env, grid: Grid) -> Option<(usize, usize, egui::Pos2)> {
        let Grid { area, columns, rows, tile } = grid;
        let n = self.shelf.items.len();
        let drag = self.shelf_reorder.as_mut()?;
        let (pointer, released) = c.ui.input(|i| {
            for event in &i.events {
                if let egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } = event { return (Some(*pos), true); }
            }
            if env.primary_down == Some(false) { (env.cursor, true) } else { (i.pointer.interact_pos(), false) }
        });
        if released { c.ui.ctx().stop_dragging(); }
        let bottom = area.top() + rows as f32 * tile.y;
        let width = self.settings.office_size.width();
        let Some(p) = pointer.map(|p| c.to_local(p)).filter(|p| drag.from < n && (0.0..=width).contains(&p.x) && (0.0..=bottom + 80.0).contains(&p.y)) else {
            if released { self.shelf_reorder = None; }
            return None;
        };
        let cell = Vec2::new(((p.x - area.left()) / tile.x).clamp(0.0, columns as f32 - 0.01), ((p.y - area.top()) / tile.y).clamp(0.0, rows as f32 - 0.01));
        let to = ((self.office.first + cell.y as usize) * columns + cell.x as usize).min(n - 1);
        drag.to = to;
        if released {
            let from = drag.from;
            self.shelf_reorder = None;
            if from != to {
                let path = self.shelf.items.remove(from);
                self.shelf.items.insert(to, path);
                self.shelf.save();
            }
            return None;
        }
        // 拖到上下边缘时翻一行，排在后面的位置也够得着。
        let edge = if p.y < area.top() { -1 } else if p.y > bottom { 1 } else { 0 };
        if edge != drag.edge { drag.edge = edge; drag.step_at = self.t + 0.35; }
        if edge != 0 {
            if self.t >= drag.step_at {
                self.office.first = self.office.first.saturating_add_signed(edge as isize).min(self.office.scroll_max);
                drag.step_at = self.t + 0.3;
            }
            c.ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((drag.step_at - self.t).max(0.0)));
        }
        c.ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        Some((drag.from, to, egui::pos2(p.x - drag.grab_x, p.y + tile.y / 2.0 - 10.0)))
    }

    fn shelf_grid(&mut self, c: &Card, env: &Env, spec: Grid, cmds: &mut Vec<Cmd>) {
        let Grid { area, columns, rows, tile } = spec;
        let held = if c.live { self.shelf_grid_drag(c, env, spec) } else { None };
        let n = self.shelf.items.len();
        let (start, end) = (self.office.first * columns, ((self.office.first + rows) * columns).min(n));
        self.icons.retain(&self.shelf.items[start.saturating_sub(columns)..(end + columns).min(n)]);
        let from = held.map(|(from, ..)| from);
        #[cfg(windows)]
        let selecting = self.shelf_tools.selection.is_some();
        #[cfg(not(windows))]
        let selecting = false;
        let grid = c.clipped(area.left() - 4.0, area.top() - 2.0, area.width() + 8.0, rows as f32 * tile.y + 4.0);
        let cell = |slot: usize| egui::pos2(area.left() + (slot % columns) as f32 * tile.x, area.top() + (slot / columns) as f32 * tile.y);
        if let Some((_, to, _)) = held {
            let at = cell(to) - Vec2::new(0.0, self.office.first as f32 * tile.y);
            grid.dashed(at.x + 2.0, at.y + 1.0, tile.x - 4.0, tile.y - 4.0, 9.0, 1.0, theme::LINK_SOFT, 0.0);
        }
        // 正在移动的最后画，压在其他文件上面。
        let order: Vec<usize> = (start.saturating_sub(columns)..(end + columns).min(n)).filter(|i| Some(*i) != from).chain(from).collect();
        for i in order {
            let Some(path) = self.shelf.items.get(i).cloned() else { continue; };
            let slot = match held {
                Some((from, to, _)) if from < i && i <= to => i - 1,
                Some((from, to, _)) if to <= i && i < from => i + 1,
                _ => i,
            };
            let lifted = Some(i) == from;
            let ctx = c.ui.ctx();
            let slide = |axis: &str, value: f32| ctx.animate_value_with_time(egui::Id::new(("office-tile", axis, &path)), value, 0.14);
            let at = egui::pos2(slide("x", cell(slot).x), slide("y", cell(slot).y) - self.office.first as f32 * tile.y);
            let at = if lifted { held.map_or(at, |(.., p)| p - tile / 2.0) } else { at };
            if at.y > area.top() + rows as f32 * tile.y - 6.0 || at.y < area.top() - tile.y + 6.0 { continue; }
            if self.shelf_tile(if lifted { c } else { &grid }, i, &path, at, tile, lifted, selecting, cmds) { return; }
        }
    }

    /// 一个文件。点击打开，拖出复制，左上角手柄排序，右键有全部操作。移除后返回 `true`。
    #[allow(clippy::too_many_arguments)]
    fn shelf_tile(&mut self, c: &Card, index: usize, path: &std::path::PathBuf, at: egui::Pos2, tile: Vec2, lifted: bool, selecting: bool, cmds: &mut Vec<Cmd>) -> bool {
        let (x, y, w, h, cx) = (at.x + 3.0, at.y + 2.0, tile.x - 6.0, tile.y - 6.0, at.x + tile.x / 2.0);
        let hit = c.hit_drag(x, y, w, h, ("office-file", path));
        let quiet = self.shelf_reorder.is_some();
        let grip = (self.shelf.items.len() > 1 && !selecting && (!quiet || lifted)).then(|| c.hit_drag(x, y, 17.0, 20.0, ("office-file-grip", path)));
        let on_grip = grip.as_ref().is_some_and(|grip| grip.hovered() || grip.is_pointer_button_down_on());
        let (hover, press) = c.hover_t(&hit);
        let over = !quiet && c.live && c.ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| Rect::from_min_size(egui::pos2(x, y), Vec2::new(w, h)).contains(c.to_local(p)));
        let hint = !quiet && !on_grip && self.shelf_menu_rect.is_none() && !hit.context_menu_opened() && !hit.secondary_clicked();
        #[allow(unused_mut)]
        let mut picked = false;
        #[cfg(windows)]
        if let Some(selected) = &self.shelf_tools.selection { picked = selected.contains(path); }
        if lifted {
            c.fill(x, y, w, h, 9.0, Color32::from_rgb(31, 48, 67));
            c.stroke(x, y, w, h, 9.0, 1.0, theme::LINK_SOFT);
        } else if picked {
            c.fill(x, y, w, h, 9.0, paint::alpha(theme::LINK_SOFT, 0.16));
            c.stroke(x, y, w, h, 9.0, 1.0, theme::LINK_SOFT);
        } else { c.fill(x, y, w, h, 11.0, Color32::from_white_alpha(9 + (hover.max(f32::from(u8::from(over))) * 14.0) as u8)); }
        // 刚放进来的文件亮一下，找得到落在哪里。
        if let Some(age) = self.shelf_born.get(path).map(|at| (self.t - at) as f32).filter(|age| *age < 0.8) {
            c.faded(1.0 - age / 0.8).stroke(x, y, w, h, 9.0, 1.4, theme::CYAN);
            c.ui.ctx().request_repaint();
        }
        let inner = c.scaled(cx, y + h / 2.0, 1.0 - 0.04 * press);
        self.file_icon_at(&inner, path, cx, y + h * 0.34, 34.0);
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        inner.centered_text(cx, y + h - 20.0, &c.fit(&name, 11.0, W::Regular, w - 8.0), 11.0, W::Regular, theme::WHITE, H::Center);
        let meta = self.icons.get(c.ui.ctx(), path).map(|preview| preview.metadata).unwrap_or_default();
        self.text(&inner, cx, y + h - 8.0, &c.fit(&meta, 9.0, W::Regular, w - 6.0), 9.0, theme::GRAY, H::Center);
        #[cfg(windows)]
        if let Some(selected) = &mut self.shelf_tools.selection {
            if hit.clicked() && !selected.remove(path) { selected.insert(path.clone()); }
            if picked {
                c.circle(x + w - 10.0, y + 10.0, 6.5, theme::LINK);
                paint::check(c, x + w - 10.0, y + 10.0, 6.5, 1.0, 1.3, Color32::WHITE);
            } else { c.ring(x + w - 10.0, y + 10.0, 6.0, 1.2, theme::GRAY); }
            if picked && hit.drag_started() {
                let paths: Vec<_> = self.shelf.items.iter().filter(|path| selected.contains(*path)).cloned().collect();
                if paths.iter().any(|path| !path.exists()) { self.say(crate::tr!("部分文件已移动或删除，请重新选择", "Some files were moved or deleted. Select again.")); }
                else { cmds.push(Cmd::DragFiles(paths)); }
            } else if hint {
                let count = selected.len();
                hit.on_hover_text(if picked { crate::tr!("{path}\n拖动可一起复制所选的 {count} 项", "{path}\nDrag to copy all {count} selected items"; path = path.display(), count = count) } else { path.display().to_string() });
            }
            return false;
        }
        if let Some(grip) = grip {
            // 按下就记住起点，快速拖放也接得住。
            if grip.is_pointer_button_down_on() && c.ui.input(|i| i.pointer.primary_pressed()) {
                let grab_x = c.ui.input(|i| i.pointer.press_origin()).map_or(0.0, |p| c.to_local(p).x - cx);
                self.shelf_reorder = Some(crate::pages::ShelfReorder { from: index, to: index, first: self.shelf_first, grab_x, edge: 0, step_at: 0.0 });
                self.confirm_clear = None;
                c.ui.ctx().request_repaint();
            }
            if over || on_grip || lifted {
                let ink = if on_grip || lifted { theme::WHITE } else { theme::GRAY };
                for dx in [6.0, 10.0] { for dy in [6.0, 10.0, 14.0] { c.circle(x + dx, y + dy, 1.2, ink); } }
            }
            if !quiet { grip.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(crate::tr!("拖动调整顺序", "Drag to reorder")); }
        }
        if quiet { return false; }
        let cross = c.hit(x + w - 19.0, y, 19.0, 19.0, ("office-file-remove", path));
        if over {
            c.circle(x + w - 9.5, y + 9.5, 7.0, if cross.hovered() { Color32::from_rgb(96, 52, 60) } else { Color32::from_rgb(62, 48, 53) });
            paint::close(c, x + w - 9.5, y + 9.5, 2.3, theme::WHITE);
        }
        let mut remove = cross.clicked();
        if hint { cross.on_hover_text(crate::tr!("从置物架移除，保留原文件", "Remove from the shelf and keep the original file")); }
        hit.context_menu(|ui| {
            if ui.button(crate::tr!("打开", "Open")).clicked() { if path.exists() { cmds.push(Cmd::Open(path.clone())); } ui.close_menu(); }
            if ui.button(crate::tr!("在文件夹中显示", "Show in folder")).clicked() { cmds.push(Cmd::Reveal(path.clone())); ui.close_menu(); }
            if ui.button(crate::tr!("复制完整路径", "Copy full path")).clicked() { cmds.push(Cmd::Copy(path.display().to_string())); ui.close_menu(); }
            #[cfg(windows)]
            if let Some(label) = crate::shelf_tools::smart_label(path) {
                if ui.button(label).clicked() { self.smart_shelf_file(path.clone(), c.ui.ctx()); ui.close_menu(); }
            }
            if ui.button(crate::tr!("从置物架移除", "Remove from shelf")).clicked() { remove = true; ui.close_menu(); }
            self.shelf_menu_rect = Some(egui::Frame::menu(ui.style()).widget_rect(ui.min_rect()));
        });
        if remove {
            self.shelf.remove(path);
            self.icons.remove(path);
            self.shelf_born.remove(path);
            return true;
        }
        if hit.drag_started() && path.exists() { cmds.push(Cmd::DragFiles(vec![path.clone()])); }
        else if hit.clicked() {
            if path.exists() { cmds.push(Cmd::Open(path.clone())); } else { self.say(crate::tr!("文件已移动或删除，可从置物架移除", "File moved or deleted. You can remove it from the shelf.")); }
        }
        if hint { hit.on_hover_text(crate::tr!("{path}\n点击打开，拖出去可以复制，右键更多", "{path}\nClick to open, drag to copy, right-click for more"; path = path.display())); }
        false
    }

    // ================= 剪贴板 =================
    /// 左边是记录，右边是停留那一条的全文和操作。
    pub(super) fn draw_clips(&mut self, c: &Card, body: Rect, cmds: &mut Vec<Cmd>) {
        if self.office_smart(c, Tab::Clips, body, cmds) { return; }
        let title = crate::tr!("剪贴板", "Clipboard");
        if !self.settings.clipboard_history {
            self.office_card(c, body);
            self.office_head(c, Tab::Clips, body, title, "");
            self.office_empty(c, body.translate(Vec2::new(0.0, -14.0)), crate::tr!("剪贴板记录已关闭", "Clipboard history is off"), crate::tr!("开启后，最近复制的文字会出现在这里", "Turn it on to see recently copied text"));
            if self.chip(c, body.center().x - 36.0, body.center().y + 20.0, 72.0, crate::tr!("开启", "Turn on"), "office-clip-enable", false).clicked() {
                self.settings.clipboard_history = true;
                self.clipboard.set_enabled(true);
                self.settings.save();
            }
            return;
        }
        let items = self.clipboard.lock().display_items();
        if items.is_empty() {
            self.office_card(c, body);
            self.office_head(c, Tab::Clips, body, title, "");
            return self.office_empty(c, body, crate::tr!("复制的文字会出现在这里", "Copied text appears here"), crate::tr!("记录保存在本机，重新打开仍可查看", "History is saved on this device"));
        }
        let card = Rect::from_min_max(body.min, egui::pos2(body.left() + (body.width() * 0.52).round(), body.bottom()));
        let detail = Rect::from_min_max(egui::pos2(card.right() + GAP, body.top()), body.max);
        self.office_card(c, card);
        self.office_head(c, Tab::Clips, card, title, &crate::tr!("{n} 条", "{n} items"; n = items.len()));
        if items.iter().any(|clip| !clip.pinned) {
            let confirming = self.clip_confirm_clear.is_some_and(|at| self.t - at < 3.0);
            if !confirming { self.clip_confirm_clear = None; }
            let tip = if confirming { crate::tr!("再点一次清空未固定的记录", "Click again to clear unpinned items") } else { crate::tr!("清空未固定的记录", "Clear unpinned items") };
            let mut right = card.right() - PAD;
            if self.office_head_button(c, &mut right, card, if confirming { crate::tr!("确认", "Confirm") } else { crate::tr!("清空", "Clear") }, tip, "office-clip-clear", confirming) {
                if confirming {
                    self.clipboard.lock().clear_recent();
                    self.office.first = 0;
                    self.clip_confirm_clear = None;
                    self.say(crate::tr!("剪贴板记录已清空（固定的保留）", "Clipboard history cleared. Pinned items kept."));
                } else { self.clip_confirm_clear = Some(self.t); }
                return;
            }
        }
        let list = list_area(card);
        let visible = (list.height() / ROW) as usize;
        self.office_scrollbar(c, list, items.len(), visible);
        // 右边一直有内容：没有停留过时显示眼前第一条。
        let shown = items.iter().find(|clip| self.office.clip.as_ref() == Some(&clip.text)).or_else(|| items.get(self.office.first)).cloned();
        let mut over = None;
        for (row, clip) in items.iter().skip(self.office.first).take(visible).enumerate() {
            let (area, key) = (list_row(list, row), clip.text.as_str());
            let (mid, id) = (area.center().y, egui::Id::new(key));
            let on = shown.as_ref().is_some_and(|shown| shown.text == clip.text);
            let hit = self.row_hover(c, area, ("office-clip", id), if on { 18 } else { 0 });
            let hit = if c.live { hit.interact(egui::Sense::click_and_drag()) } else { hit };
            let hit = hit.on_hover_cursor(egui::CursorIcon::PointingHand);
            let inside = c.live && c.ui.input(|input| input.pointer.hover_pos()).is_some_and(|at| area.expand2(Vec2::new(8.0, 0.0)).contains(c.to_local(at)));
            if inside { over = Some(clip.text.clone()); }
            let mut right = list.right();
            let mut delete = false;
            if inside {
                let cross = c.hit(right - 16.0, area.top() + 3.0, 22.0, ROW - 6.0, ("office-clip-delete", id)).on_hover_text(crate::tr!("删除这条记录", "Delete item")).on_hover_cursor(egui::CursorIcon::PointingHand);
                paint::close(c, right - 5.0, mid, 2.8, if cross.hovered() { theme::WHITE } else { theme::GRAY });
                delete = cross.clicked();
                right -= 22.0;
            } else {
                self.text(c, right, mid, &clip.at, 11.0, theme::DIM, H::Right);
                right -= c.text_w(&clip.at, 11.0, W::Regular) + 8.0;
                if clip.pinned { paint::pin(c, right - 5.0, mid, 9.0, theme::LINK_SOFT); right -= 16.0; }
            }
            self.text(c, list.left(), mid, &c.fit(&crate::clipboard::preview(key), 13.0, W::Regular, right - list.left()), 13.0, theme::WHITE, H::Left);
            if delete {
                let mut history = self.clipboard.lock();
                if let Some(index) = history.position(key) { history.remove(index); }
            } else if hit.drag_started_by(egui::PointerButton::Primary) { cmds.push(Cmd::DragText(key.to_owned())); }
            else if hit.clicked() { self.office_copy_clip(key, cmds); }
        }
        // 停一小会儿才换，鼠标斜着移到右边时内容不会跟着跳。
        if c.live {
            match over {
                Some(text) if self.office.clip.as_ref() != Some(&text) => {
                    if self.office.clip_over.as_ref().is_none_or(|(last, _)| *last != text) { self.office.clip_over = Some((text.clone(), self.t)); }
                    let since = self.office.clip_over.as_ref().map_or(self.t, |(_, at)| *at);
                    if self.t - since >= 0.12 { self.office.clip = Some(text); } else { c.ui.ctx().request_repaint(); }
                }
                _ => self.office.clip_over = None,
            }
        }
        if let Some(clip) = shown { self.draw_clip_detail(c, detail, &clip, cmds); }
    }

    fn draw_clip_detail(&mut self, c: &Card, card: Rect, clip: &crate::clipboard::Clip, cmds: &mut Vec<Cmd>) {
        self.office_card(c, card);
        let (left, right, key) = (card.left() + PAD, card.right() - PAD, clip.text.as_str());
        let mid = card.top() + HEAD / 2.0 + 1.0;
        c.centered_text(left, mid, crate::tr!("内容", "Content"), 13.0, W::Semibold, theme::WHITE, H::Left);
        self.text(c, right, mid, &crate::tr!("{at} · {n} 字", "{at} · {n} chars"; at = clip.at, n = key.chars().count()), 11.0, theme::GRAY, H::Right);
        let text = Rect::from_min_max(egui::pos2(left, card.top() + HEAD + 2.0), egui::pos2(right, card.bottom() - 74.0));
        let mut job = egui::text::LayoutJob::simple(crate::rtl_text::display(&key.chars().take(1200).collect::<String>()).into_owned(), c.font(13.0, W::Regular), Color32::from_gray(226), text.width() * c.s);
        job.wrap.max_rows = (text.height() / 19.0) as usize;
        job.wrap.break_anywhere = true;
        let galley = c.painter.layout_job(job);
        c.clipped(text.left(), text.top(), text.width(), text.height()).painter.galley(c.pos(text.left(), text.top()), galley, theme::WHITE);

        let topped = clip.top_order.is_some();
        // 第一排是常用的复制和处理，第二排整理记录。
        let half = (right - left - 8.0) / 2.0;
        let copy = self.chip(c, left, card.bottom() - 66.0, half, crate::tr!("复制", "Copy"), "office-clip-copy", true);
        if copy.clicked() { return self.office_copy_clip(key, cmds); }
        #[cfg(windows)]
        if self.chip(c, left + half + 8.0, card.bottom() - 66.0, half, crate::tr!("处理", "Tools"), "office-clip-smart", false)
            .on_hover_text(crate::tr!("提取待办、翻译或润色", "Create task, translate or polish")).clicked() { return self.smart_shelf_text(key.to_owned(), c.ui.ctx()); }
        let third = (right - left - 16.0) / 3.0;
        let button = |slot: usize, label: &str, tip: &str, id: &str| self.chip(c, left + slot as f32 * (third + 8.0), card.bottom() - 36.0, third, label, id, false).on_hover_text(tip).clicked();
        let top = button(0, if topped { crate::tr!("取消置顶", "Unset top") } else { crate::tr!("置顶", "Top") }, crate::tr!("排在最前面", "Keep at the top of the list"), "office-clip-top");
        let pin = button(1, if clip.pinned { crate::tr!("取消固定", "Unpin") } else { crate::tr!("固定", "Pin") }, crate::tr!("固定后清空记录时保留", "Pinned items are kept when clearing"), "office-clip-pin");
        let delete = button(2, crate::tr!("删除", "Delete"), crate::tr!("删除这条记录", "Delete item"), "office-clip-remove");
        if top {
            if self.clipboard.lock().toggle_top(key) == Some(true) { self.office.first = 0; }
            c.ui.ctx().request_repaint();
        } else if pin {
            let mut history = self.clipboard.lock();
            let full = history.position(key).is_some_and(|index| !history.toggle_pin(index));
            drop(history);
            if full { self.say(crate::tr!("最多固定 {max} 条", "Up to {max} pinned items"; max = crate::clipboard::MAX_PINNED)); }
        } else if delete {
            let mut history = self.clipboard.lock();
            if let Some(index) = history.position(key) { history.remove(index); }
        }
    }

    /// 从记录里复制，保留原来的格式和排序。
    pub(super) fn office_copy_clip(&mut self, text: &str, cmds: &mut Vec<Cmd>) {
        #[cfg(all(windows, not(test)))]
        {
            let _ = &cmds;
            self.say(if crate::clipboard::copy_history(text) { crate::tr!("已复制", "Copied") } else { crate::tr!("复制失败，请重试", "Couldn't copy. Try again.") });
        }
        #[cfg(any(not(windows), test))]
        cmds.push(Cmd::Copy(text.to_owned()));
    }
}

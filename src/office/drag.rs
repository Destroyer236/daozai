//! 把待办、日程和消息拖到今天的时间轴上。
//! 待办改的是它自己的提醒时间，日程改的是开始时间，消息会新建一条待办，都不会多出重复的内容。
use super::tabs::{SLOT, WARN};
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Message {
    Mail(String, u32),
    Chat(crate::app::Unread),
    Recap(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cargo {
    /// 待办的位置、内容和相对首项的时间差。挤在同一块里不代表时间相同。
    Todos(Vec<(usize, String, i64)>),
    Event(Meeting),
    Note(Message, String),
}

#[derive(Clone, Debug)]
pub(crate) struct Drag {
    pub(super) cargo: Cargo,
    /// 从时间轴拿起时记录原始时间和按下位置对应的时间。
    pub anchor: Option<(i64, i64)>,
}

/// 松手会落到的时间。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Aim { pub at: i64, pub length: i64, pub past: bool }

impl State {
    pub(crate) fn dragging(&self) -> bool { self.drag.is_some() }
    pub(crate) fn cancel_drag(&mut self) { self.drag = None; self.aim = None; }
}

impl App {
    fn office_can_drag(&self, cargo: &Cargo) -> bool {
        if !self.office_on() || !self.module_on(CALENDAR_PAGE) { return false; }
        match cargo {
            Cargo::Event(_) => true,
            Cargo::Todos(_) => self.module_on(TODO_PAGE),
            Cargo::Note(source, _) => self.module_on(TODO_PAGE) && !self.office_protecting() && match source {
                Message::Mail(account, uid) => self.mail_active() && self.mail.recent.iter().any(|mail| mail.uid == *uid && mail.account == *account),
                Message::Chat(unread) => unread.source.enabled(&self.settings) && self.pending_messengers.contains(unread),
                Message::Recap(count) => self.office.missed.len() == *count,
            },
        }
    }

    /// 拖动只在「今天」里有效，页面换掉就放弃。
    pub(crate) fn office_drag_lost(&self) -> bool {
        self.office.drag.as_ref().is_some_and(|drag| !self.office_can_drag(&drag.cargo)
            || self.page != OFFICE_PAGE || self.office.tab != Tab::Today || self.office.view.is_some()
            || !self.office.query.trim().is_empty() || self.task_dialog.is_some() || self.calendar.draft.is_some())
    }

    pub(super) fn office_grab(&mut self, c: &Card, hit: &egui::Response, cargo: Cargo, anchor: Option<(i64, i64)>) {
        if !c.live || !hit.drag_started_by(egui::PointerButton::Primary) || !self.office_can_drag(&cargo) { return; }
        if let Cargo::Event(event) = &cargo {
            if !self.local_event(event) {
                self.say(crate::tr!("这条是同步来的，请在原日历里改时间", "Synced event. Change its time in the original calendar"));
                return;
            }
        }
        self.office.drag = Some(Drag { cargo, anchor });
    }

    /// 保存在本机的日程才能改时间，跨天的全天安排保持原样。
    fn local_event(&self, event: &Meeting) -> bool {
        self.calendar.local.iter().any(|entry| entry.event.uid == event.uid && entry.event.start == event.start)
            && (!event.all_day || event.end.is_none_or(|end| end - event.start <= 25 * 3600))
    }

    /// 指针在页面里的位置，以及这一帧是否松手。
    pub(super) fn office_drag_pointer(&self, c: &Card, env: &Env) -> Option<(egui::Pos2, bool)> {
        if !c.live || !self.office.dragging() { return None; }
        let (pointer, released) = c.ui.input(|i| {
            for event in &i.events {
                if let egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } = event { return (Some(*pos), true); }
            }
            if env.primary_down == Some(false) { (env.cursor, true) } else { (i.pointer.interact_pos().or(env.cursor), false) }
        });
        Some((pointer.map_or(egui::pos2(f32::MIN, f32::MIN), |p| c.to_local(p)), released))
    }

    /// `pointed` 是指针对着的时间，按半小时对齐。
    pub(super) fn office_take_aim(&self, pointed: i64, midnight: i64, first: f32, last: f32, now: i64) -> Option<Aim> {
        let drag = self.office.drag.as_ref()?;
        let length = match &drag.cargo {
            Cargo::Event(event) if event.all_day => 3600,
            Cargo::Event(event) => event.end.map_or(SLOT, |end| end - event.start),
            _ => SLOT,
        };
        let wanted = if let Some((origin, pressed)) = drag.anchor {
            let delta = pointed - pressed;
            if delta.abs() < SLOT / 2 { return Some(Aim { at: origin, length, past: false }); }
            origin + delta
        } else { pointed };
        let slot = (wanted - midnight + if drag.anchor.is_some() { SLOT / 2 } else { 0 }).div_euclid(SLOT);
        let mut at = midnight + slot.clamp((first * 2.0) as i64, (last * 2.0) as i64 - 1) * SLOT;
        if matches!(drag.cargo, Cargo::Event(_)) { return Some(Aim { at, length, past: at + SLOT <= now }); }
        // 当前格的起点已过，指向未来时预览和保存都用下一个可提醒的时刻。
        if at <= now && wanted > now { at += SLOT; }
        // 让整组都留在今天，不能把末项挤到第二天。
        let offset = if let Cargo::Todos(list) = &drag.cargo { list.last()?.2 } else { 0 };
        while at + offset >= midnight + 24 * 3600 { at -= SLOT; }
        Some(Aim { at, length, past: at <= now })
    }

    /// 今天有时间、还没做完的待办。
    pub(super) fn timed_todos(&self, today: &str, midnight: i64) -> Vec<(i64, usize)> {
        let mut timed: Vec<_> = self.open_todos(today).into_iter().filter_map(|index| {
            let item = &self.todos.items[index];
            let (day, clock) = item.due.as_deref()?.split_once(' ')?;
            if !item.is_repeating() && day != today { return None; }
            let clock = chrono::NaiveTime::parse_from_str(clock.get(..5)?, "%H:%M").ok()?;
            Some((midnight + i64::from(clock.num_seconds_from_midnight()), index))
        }).collect();
        timed.sort_by_key(|&(at, _)| at);
        timed
    }

    /// 手上拿着的标签，画在所有卡片上面；松手时放下。`tasks` 是待办栏的位置。
    pub(super) fn office_drag_end(&mut self, c: &Card, body: Rect, tasks: Rect, pointer: Option<(egui::Pos2, bool)>) {
        if self.office_drag_lost() {
            self.office.cancel_drag();
            c.ui.ctx().stop_dragging();
            return;
        }
        let (Some((p, released)), Some(drag)) = (pointer, self.office.drag.clone()) else { return; };
        let aim = self.office.aim.take();
        let clears = drag.anchor.is_some() && tasks.contains(p) && matches!(&drag.cargo, Cargo::Todos(list) if list.iter()
            .all(|&(index, _, offset)| offset == 0 && self.todos.items.get(index).is_some_and(|item| !item.is_repeating())));
        if released {
            self.office.cancel_drag();
            c.ui.ctx().stop_dragging();
            match aim {
                Some(aim) if aim.past => self.say(crate::tr!("这个时间已经过去了", "That time has passed")),
                Some(aim) if drag.anchor.is_some_and(|(origin, _)| origin == aim.at) => {}
                Some(aim) => self.office_drop(drag.cargo, aim),
                None if clears => self.office_retime(&drag.cargo, None),
                None => {}
            }
            return;
        }
        let (name, repeats) = match &drag.cargo {
            Cargo::Todos(list) if list.len() > 1 => (crate::tr!("{n} 件待办", "{n} tasks"; n = list.len()), false),
            Cargo::Todos(list) => (list[0].1.clone(), self.todos.items.get(list[0].0).is_some_and(|item| item.is_repeating())),
            Cargo::Event(event) => (event.title.clone(), false),
            Cargo::Note(_, text) => (text.clone(), false),
        };
        let (state, tone) = match aim {
            Some(aim) if aim.past => (crate::tr!("已经过去", "Passed").to_owned(), WARN),
            Some(aim) if repeats => (crate::tr!("每次 {at}", "Every time at {at}"; at = clock_text(aim.at)), theme::WHITE),
            Some(aim) => (clock_text(aim.at), theme::WHITE),
            None if clears => (crate::tr!("取消时间", "Remove time").to_owned(), theme::WHITE),
            None => (String::new(), theme::WHITE),
        };
        let lead = if state.is_empty() { 0.0 } else { c.text_w(&state, 12.0, W::Semibold) + 9.0 };
        let name = c.fit(&name, 12.0, W::Regular, 170.0);
        let (w, h) = (lead + c.text_w(&name, 12.0, W::Regular) + 24.0, 27.0);
        let x = (p.x + 10.0).min(body.right() - w).max(body.left());
        let y = (p.y + 15.0).clamp(body.top(), body.bottom() - h);
        c.fill(x - 1.0, y + 2.0, w + 2.0, h, 10.0, Color32::from_black_alpha(110));
        c.fill(x, y, w, h, 9.0, Color32::from_rgb(48, 48, 54));
        c.stroke(x, y, w, h, 9.0, 1.0, Color32::from_white_alpha(46));
        c.centered_text(x + 12.0, y + h / 2.0, &state, 12.0, W::Semibold, tone, H::Left);
        self.text(c, x + 12.0 + lead, y + h / 2.0, &name, 12.0, Color32::from_gray(if lead > 0.0 { 200 } else { 255 }), H::Left);
        c.ui.ctx().set_cursor_icon(if aim.is_some_and(|aim| aim.past) { egui::CursorIcon::NotAllowed } else { egui::CursorIcon::Grabbing });
    }

    fn office_drop(&mut self, cargo: Cargo, aim: Aim) {
        match cargo {
            Cargo::Todos(_) => self.office_retime(&cargo, Some(aim.at)),
            Cargo::Event(event) => self.office_move_event(&event, aim),
            Cargo::Note(source, text) => {
                // 按消息来源复用待办，手写同名待办和别的账号互不影响。
                let id = match source {
                    Message::Mail(account, uid) => {
                        let key = format!("{}\0{uid}", account.to_ascii_lowercase());
                        let hash = ring::digest::digest(&ring::digest::SHA256, key.as_bytes());
                        u128::from_be_bytes(hash.as_ref()[..16].try_into().unwrap())
                    }
                    _ => *self.office.message_tasks.entry(source).or_insert_with(|| {
                        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
                    }),
                };
                if let Some((index, item)) = self.todos.items.iter().enumerate().find(|(_, item)| item.message_id == Some(id) && !item.is_repeating() && item.done_on.is_none()) {
                    return self.office_retime(&Cargo::Todos(vec![(index, item.text.clone(), 0)]), Some(aim.at));
                }
                self.todos.items.insert(0, TodoItem { message_id: Some(id), due: Some(stamp(aim.at)), ..TodoItem::new(text) });
                if self.todos.try_save().is_err() {
                    self.todos.items.remove(0);
                    return self.say(crate::tr!("保存失败，请重试", "Could not save. Try again."));
                }
                self.say(crate::tr!("已加待办，{at} 提醒", "Task added for {at}"; at = clock_text(aim.at)));
            }
        }
    }

    /// 改待办的提醒时间，`None` 时取消。
    fn office_retime(&mut self, cargo: &Cargo, at: Option<i64>) {
        let Cargo::Todos(list) = cargo else { return; };
        if list.iter().any(|(index, text, _)| self.todos.items.get(*index).is_none_or(|item| item.text != *text)) {
            return self.say(crate::tr!("待办刚刚有变化，请再拖一次", "Tasks just changed. Drag again."));
        }
        let before = self.todos.items.clone();
        for &(index, _, offset) in list {
            let item = &mut self.todos.items[index];
            item.due = at.map(|at| stamp(at + offset));
            item.reminded = false;
            item.reminded_on = None;
        }
        if self.todos.try_save().is_err() {
            self.todos.items = before;
            return self.say(crate::tr!("保存失败，请重试", "Could not save. Try again."));
        }
        self.say(at.map_or_else(|| crate::tr!("已取消时间", "Time removed").to_owned(), |at| crate::tr!("已安排到 {at}", "Set for {at}"; at = clock_text(at))));
    }

    fn office_move_event(&mut self, event: &Meeting, aim: Aim) {
        if !event.all_day && event.start == aim.at { return; }
        if !self.calendar.local_error.is_empty() { return self.say(self.calendar.local_error.clone()); }
        let mut entries = self.calendar.local.clone();
        let Some(entry) = entries.iter_mut().find(|entry| entry.event.uid == event.uid && entry.event.start == event.start) else {
            return self.say(crate::tr!("日程刚刚有变化，请再拖一次", "This event just changed. Drag again."));
        };
        if entry.event.all_day { entry.event.all_day = false; }
        entry.event.start = aim.at;
        entry.event.end = Some(aim.at + aim.length);
        entry.event.at = stamp(aim.at)[5..].to_owned();
        let moved = entry.event.clone();
        if let Err(error) = crate::local_calendar::save(&entries) { return self.say(error); }
        self.alerts.retain(|alert| !alert.meeting.as_ref().is_some_and(|(old, _)| old.uid == event.uid && old.start == event.start));
        self.mail.fired.remove(&crate::calendar::dedupe_key(&moved));
        self.calendar.local = entries;
        self.say(crate::tr!("已改到 {at}", "Moved to {at}"; at = clock_text(aim.at)));
    }
}

fn stamp(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).unwrap_or_default().with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()
}

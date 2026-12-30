use super::*;
use crate::app::{Cmd, CALENDAR_PAGE, MUSIC_PAGE, OFFICE_PAGE, PW, SHELF_PAGE, TODO_PAGE};
use crate::model::{Dock, IslandShape, Skin, TodoItem};
use crate::office::{Size, Tab, View};

const TODAY: &str = "2026-10-28";

fn at(day: &str, clock: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(&format!("{day} {clock}"), "%Y-%m-%d %H:%M").unwrap().and_local_timezone(chrono::Local).unwrap().timestamp()
}
fn event(title: &str, day: &str, from: &str, to: &str, join: Option<&str>) -> crate::local_calendar::Entry {
    crate::local_calendar::Entry { reminder: None, event: crate::mail::Meeting { uid: title.into(), title: title.into(), at: format!("{} {from}", &day[5..]), start: at(day, from), end: Some(at(day, to)), all_day: false, join: join.map(str::to_owned) } }
}
fn todo(text: &str, due: Option<&str>) -> TodoItem { TodoItem { text: text.into(), due: due.map(str::to_owned), ..Default::default() } }

fn office() -> H {
    let mut h = H::new();
    h.app.settings.pet = false;
    h.app.settings.visible_pages[OFFICE_PAGE] = true;
    h.app.settings.office_auto_protect = false;
    h.app.settings.office_wrap = false;
    h.app.todos.items = vec![todo("交三季度预算表", Some("2026-10-28 11:30")), todo("回复陈珂的合同修改", Some("2026-10-27 17:00")), todo("预订周五会议室", None), todo("整理用户访谈记录", Some("2026-10-28 16:00")), todo("更新产品路线图", None), todo("报销差旅", None)];
    h.app.todos.items.push(TodoItem { done_on: Some(TODAY.into()), ..todo("核对供应商报价", None) });
    h.app.calendar.local = vec![
        event("早间站会", TODAY, "09:00", "09:15", None),
        event("产品方案评审", TODAY, "09:30", "10:15", Some("https://meeting.tencent.com/dm/AbC123")),
        event("排期对齐", TODAY, "10:20", "11:00", Some("https://zoom.us/j/123456789")),
        event("客户走访准备", TODAY, "14:00", "15:00", None),
        event("周报整理", TODAY, "17:00", "17:30", None),
        event("和设计确认图标", "2026-10-29", "10:00", "10:30", None),
    ];
    h.frame(vec![]);
    h
}
/// 工作台里的坐标换成画布坐标（顶部停靠）。
fn at_page(h: &H, x: f32, y: f32) -> Pos2 { Pos2::new((WIN_W - h.app.settings.office_size.width()) / 2.0 + x, y) }
fn settle(h: &mut H) { for _ in 0..90 { h.frame(vec![]); } }
fn open(h: &mut H) { h.app.show_page(OFFICE_PAGE); h.app.hold_open = true; settle(h); assert!(h.app.open && h.app.page == OFFICE_PAGE); }
fn shown(h: &H, text: &str) -> bool { h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(text))) }
fn key(key: egui::Key) -> egui::Event { egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() } }

/// 设置 `DAOZAI_OFFICE_PREVIEW_DIR` 时保存画面，供人工核对排版。
fn shot(h: &mut H, name: &str, clock: &str) {
    let Some(dest) = std::env::var_os("DAOZAI_OFFICE_PREVIEW_DIR") else { return; };
    let dest = std::path::PathBuf::from(dest);
    std::fs::create_dir_all(&dest).unwrap();
    let side = h.app.settings.dock.is_side();
    let canvas = h.app.canvas(h.app.canvas_width());
    let (w, height) = if side { canvas.side } else { (canvas.width + 320.0, canvas.height) };
    let win = Rect::from_min_size(Pos2::ZERO, Vec2::new(if side { w } else { canvas.width }, height));
    let mut raster = feature_raster_sized(w, height);
    for frame in 0..55 {
        h.t += 1.0 / 60.0;
        let env = Env { t: h.t, clock: format!("{clock}:00"), today: TODAY.into(), date: "10月28日 周三".into(), cursor: h.cursor, ..Default::default() };
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, height))), time: Some(h.t), focused: true,
            viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
        let output = h.ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| { h.app.frame(ui, win, &env); }); });
        raster.update_textures(&output.textures_delta);
        if frame < 54 { raster.free_textures(&output.textures_delta); continue; }
        raster.buf.fill([0.55, 0.62, 0.70, 1.0]);
        raster.draw(&h.ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
        raster.free_textures(&output.textures_delta);
    }
    let mut rgba = Vec::new();
    raster.to_rgba8(&mut rgba);
    let image = image::RgbaImage::from_raw((w * 2.0) as u32, (height * 2.0) as u32, rgba).unwrap();
    let (x, y, cw, ch) = if side { (0, 0, (w * 2.0) as u32, (height * 2.0) as u32) } else { (0, 0, (canvas.width * 2.0) as u32, (height * 2.0) as u32) };
    image::imageops::crop_imm(&image, x, y, cw, ch).to_image().save(dest.join(format!("{name}.png"))).unwrap();
}

#[test]
fn workbench_is_an_ordinary_page_that_stays_off_until_enabled() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert!(!crate::model::Settings::default().visible_pages[OFFICE_PAGE], "默认保持关闭");
    let mut h = office();
    // 开着工作台也能照常翻到原来的页面，再翻回来。
    h.app.show_page(MUSIC_PAGE);
    h.app.hold_open = true;
    settle(&mut h);
    assert_eq!(h.app.page, MUSIC_PAGE);
    let area = h.app.last_island.center();
    h.cursor = Some(area);
    h.wheel(40.0);
    settle(&mut h);
    assert_eq!(h.app.page, OFFICE_PAGE, "排在第一页，向前翻一页就到");
    h.app.set_page_visible(OFFICE_PAGE, false);
    h.office_hotkey_pressed = true;
    settle(&mut h);
    assert!(h.app.page != OFFICE_PAGE && !h.app.is_editing() && !h.app.office_protecting());
}

#[test]
fn workbench_keeps_one_size_in_every_dock() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for dock in Dock::ALL {
        for size in Size::ALL {
            let mut h = office();
            h.app.settings.dock = dock;
            h.app.settings.office_size = size;
            open(&mut h);
            let expected = Vec2::new(size.width(), h.app.expanded_height());
            let actual = |h: &H| Vec2::new(h.app.w.pos, h.app.h.pos);
            assert!((actual(&h) - expected).length() < 1.0, "{dock:?} {size:?}：{:?}", actual(&h));
            for text in ["产品方案评审", "加入腾讯会议", "交三季度预算表", "剪贴板", "09:41"] { assert!(shown(&h, text), "{dock:?} {size:?} 缺少 {text}"); }
            shot(&mut h, &format!("work-{dock:?}-{}", size.key()), "09:41");
            // 切分栏、开始输入、打开收尾，岛体大小都不变。
            for step in 0..4 {
                match step {
                    0 => h.app.office.tab = Tab::Calendar,
                    1 => h.app.office_quick(),
                    2 => { h.app.cancel_edit(); h.app.office_open(View::Wrap); }
                    _ => h.app.office.view = Some(View::Recap),
                }
                for _ in 0..30 { h.frame(vec![]); assert!((actual(&h) - expected).length() < 1.0, "{dock:?} {size:?} 第 {step} 步"); }
            }
        }
    }
}

#[test]
fn workbench_tabs_work_in_place() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.clipboard_history = true;
    h.app.shelf.items = ["季度预算.xlsx", "访谈记录.docx", "首页改版.png"].map(|name| std::path::PathBuf::from("C:/示例").join(name)).to_vec();
    for text in ["会议室 3F-08，投影转接头在前台", "https://example.com/roadmap", "验收标准：三个工作日内回复"] { h.app.clipboard.lock().push(text.into(), "09:20".into()); }
    open(&mut h);
    h.click_text("加入腾讯会议");
    assert!(h.cmds.iter().chain(&h.app.pending).any(|cmd| matches!(cmd, Cmd::OpenUrl(url) if url.contains("meeting.tencent.com"))));
    assert_eq!(h.app.page, OFFICE_PAGE, "点加入不离开工作台");

    h.click_text("待办");
    settle(&mut h);
    assert_eq!(h.app.office.tab, Tab::Tasks);
    shot(&mut h, "tab-tasks", "09:41");
    h.click_text("回复陈珂的合同修改");
    h.frame(vec![]);
    assert!(h.app.task_dialog.is_some() && h.app.page == OFFICE_PAGE, "就地修改，不跳走");
    shot(&mut h, "edit-task", "09:41");
    h.app.cancel_edit();
    settle(&mut h);
    let row = h.shapes.iter().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text() == "回复陈珂的合同修改" => Some(t.pos), _ => None }).unwrap();
    h.click(Pos2::new(row.x - 14.0, row.y + 7.0));
    assert!(h.app.todos.items.iter().any(|item| item.text == "回复陈珂的合同修改" && item.done_on.is_some()), "点圆圈标为完成");

    h.click_text("日程");
    h.app.calendar.view.day = chrono::NaiveDate::from_ymd_opt(2026, 10, 28).unwrap();
    h.app.calendar.view.month = chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
    settle(&mut h);
    // 日程分栏就是原来的日程页面，月历、列表、新增和编辑都在。
    for text in ["日历", "列表", "2026年10月", "＋ 新增", "编辑", "10月28日"] { assert!(shown(&h, text), "日程缺少 {text}"); }
    shot(&mut h, "tab-calendar", "09:41");
    h.click_text("列表");
    settle(&mut h);
    assert!(h.app.calendar.agenda && shown(&h, "和设计确认图标"));
    shot(&mut h, "tab-calendar-list", "09:41");
    h.click_text("日历");
    settle(&mut h);
    h.click_text("编辑");
    h.frame(vec![]);
    assert!(h.app.calendar.draft.is_some() && h.app.page == OFFICE_PAGE);
    shot(&mut h, "edit-event", "09:41");
    h.app.cancel_edit();
    settle(&mut h);

    h.click_text("置物架");
    settle(&mut h);
    assert!(shown(&h, "季度预算"));
    shot(&mut h, "tab-shelf", "09:41");
    h.click_text("剪贴板");
    settle(&mut h);
    shot(&mut h, "tab-clips", "09:41");
    h.click_text("https://example.com/roadmap");
    assert!(h.cmds.iter().any(|cmd| matches!(cmd, Cmd::Copy(text) if text == "https://example.com/roadmap")));

    h.click_text("收尾");
    settle(&mut h);
    assert!(h.app.open && h.app.office.view == Some(View::Wrap));
    h.click_text("‹ 返回");
    settle(&mut h);
    assert!(h.app.open && h.app.office.view.is_none() && h.app.page == OFFICE_PAGE);
}

#[test]
fn long_lists_scroll_and_short_ones_turn_the_page() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.todos.items = (0..20).map(|i| todo(&format!("事项 {i:02}"), None)).collect();
    h.app.office.tab = Tab::Tasks;
    open(&mut h);
    assert!(shown(&h, "事项 00") && !shown(&h, "事项 12"));
    h.cursor = Some(h.app.last_island.center() + Vec2::new(0.0, 40.0));
    for _ in 0..30 { h.wheel(-40.0); }
    settle(&mut h);
    assert!(shown(&h, "事项 19") && h.app.page == OFFICE_PAGE, "滚到底停住，不翻页");
    h.app.office.tab = Tab::Today;
    settle(&mut h);
    h.wheel(-40.0);
    settle(&mut h);
    assert_eq!(h.app.page, MUSIC_PAGE, "放得下时滚轮照常翻页");
}

#[test]
fn merged_pages_leave_the_dots_but_keep_working() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.office_merged = [true; 3];
    for (page, tab) in [(TODO_PAGE, Tab::Tasks), (CALENDAR_PAGE, Tab::Calendar), (SHELF_PAGE, Tab::Shelf)] {
        assert!(h.app.module_on(page), "提醒和同步照常");
        h.app.show_page(page);
        assert_eq!((h.app.page, h.app.office.tab), (OFFICE_PAGE, tab));
    }
    h.app.hold_open = true;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..14 {
        settle(&mut h);
        seen.insert(h.app.page);
        h.cursor = Some(h.app.last_island.center());
        h.app.office.tab = Tab::Today;
        h.frame(vec![key(egui::Key::ArrowRight)]);
    }
    assert!(seen.contains(&OFFICE_PAGE) && seen.contains(&MUSIC_PAGE) && ![TODO_PAGE, CALENDAR_PAGE, SHELF_PAGE].iter().any(|page| seen.contains(page)), "{seen:?}");
    // 关掉工作台后，原来的页面自动回来。
    h.app.set_page_visible(OFFICE_PAGE, false);
    h.app.show_page(TODO_PAGE);
    assert_eq!(h.app.page, TODO_PAGE);
}

#[test]
fn quick_input_adds_searches_and_leaves() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.office_hotkey_pressed = true;
    settle(&mut h);
    assert!(h.app.open && h.app.page == OFFICE_PAGE && h.app.is_editing());
    assert!(h.cmds.iter().any(|cmd| matches!(cmd, Cmd::Focus)), "快捷键唤出后要拿到键盘");
    h.frame(vec![egui::Event::Text("明天下午三点 交周报".into())]);
    h.frame(vec![]);
    assert!(shown(&h, "明天 15:00") && shown(&h, "交周报"));
    shot(&mut h, "quick-new", "09:41");
    h.frame(vec![key(egui::Key::Enter)]);
    h.frame(vec![]);
    let item = &h.app.todos.items[0];
    assert_eq!((item.text.as_str(), item.due.as_deref()), ("交周报", Some("2026-10-29 15:00")));
    for _ in 0..240 { h.frame(vec![]); }
    assert!(!h.app.open && !h.app.is_editing(), "记完自动收起");

    // 搜索：方向键选到日程，回车留在工作台的日程分栏。
    h.office_hotkey_pressed = true;
    settle(&mut h);
    h.frame(vec![egui::Event::Text("排期".into())]);
    h.frame(vec![]);
    shot(&mut h, "quick-search", "09:41");
    h.frame(vec![key(egui::Key::ArrowDown)]);
    h.frame(vec![key(egui::Key::Enter)]);
    h.frame(vec![]);
    assert_eq!((h.app.page, h.app.office.tab), (OFFICE_PAGE, Tab::Calendar));
    assert_eq!(h.app.todos.items.iter().filter(|item| item.text == "排期").count(), 0);

    // Esc 或点叉都清空并回到原来的分栏，岛仔不收起。
    open(&mut h);
    for leave in ["esc", "close"] {
        h.app.office_quick();
        settle(&mut h);
        h.frame(vec![egui::Event::Text("半句话".into())]);
        h.frame(vec![]);
        if leave == "esc" { h.frame(vec![key(egui::Key::Escape)]); } else { {
            let bar = h.app.settings.office_size.body().right();
            h.click(at_page(&h, bar - 16.0, 55.0));
        } }
        settle(&mut h);
        assert!(h.app.open && !h.app.is_editing() && h.app.office.query.is_empty(), "{leave}");
        assert_eq!((h.app.page, h.app.office.tab), (OFFICE_PAGE, Tab::Calendar), "{leave}");
    }
    assert!(!h.app.todos.items.iter().any(|item| item.text.contains("半句话")));
}

#[test]
fn workbench_masks_mail_before_display_and_search() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.visible_pages[crate::app::MAIL_PAGE] = true;
    h.app.settings.mail_enabled = true;
    let mut item = mail_code_banner_item(7);
    item.subject = "验证码 482731".into();
    item.from = "测试 482731".into();
    h.app.mail.recent = vec![item];
    open(&mut h);
    assert!(shown(&h, "验证码") && !shown(&h, "482731"));
    h.app.office_quick();
    h.app.office.query = "测试".into();
    settle(&mut h);
    assert!(shown(&h, "验证码") && !shown(&h, "482731"));
    h.app.office.query = "482731".into();
    h.frame(vec![]);
    assert!(!shown(&h, "验证码"), "不能用隐藏的验证码反查邮件");
}

#[cfg(windows)]
#[test]
fn workbench_restarting_protection_rejects_old_call_updates() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.office_auto_protect = true;
    h.app.sync_office_watch(&h.ctx);
    let old = h.app.office.call.clone();
    h.app.settings.office_auto_protect = false;
    h.app.sync_office_watch(&h.ctx);
    h.app.settings.office_auto_protect = true;
    h.app.sync_office_watch(&h.ctx);
    let current = h.app.office.call.clone();
    h.app.settings.office_auto_protect = false;
    h.app.sync_office_watch(&h.ctx);
    assert!(!std::sync::Arc::ptr_eq(&old, &current), "前一轮监听仍能回写当前通话状态");
}

#[test]
fn workbench_wrap_skips_disabled_and_future_tasks() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for enabled in [true, false] {
        let mut h = office();
        h.app.settings.visible_pages[TODO_PAGE] = enabled;
        h.app.todos.items = vec![todo("今天的任务", Some("2026-10-28 14:00")), todo("下周的任务", Some("2026-11-03 09:00"))];
        h.app.settings.office_wrap = true;
        h.app.settings.office_off_work = 18 * 60;
        h.t += 2.0;
        h.frame_at_clock(vec![], 60.0, "18:00:00");
        let notice = h.app.history.iter().find(|alert| alert.title == crate::office::WRAP_TITLE).unwrap();
        assert_eq!(notice.body.contains("还有 1 项"), enabled, "{}", notice.body);
        assert!(!notice.body.contains("还有 2 项"));
        h.app.office_open(View::Wrap);
        h.app.hold_open = true;
        settle(&mut h);
        assert_eq!(shown(&h, "到期的顺延到明天"), enabled);
        assert_eq!(shown(&h, "今天的任务"), enabled);
        assert!(!shown(&h, "下周的任务"));
    }
}

#[test]
fn guard_hides_active_queued_and_reopened_messages() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    // 清掉样例待办的到期提醒，确保第一封邮件确实已显示在浮层。
    h.app.alerts.clear();
    h.app.notice = None;
    h.app.hud_notice = None;
    h.app.new_mail_alert("已显示的私信".into());
    h.frame(vec![]);
    assert_eq!(h.app.notice.as_ref().unwrap().body, "已显示的私信");
    assert_eq!(h.app.hud_notice.as_ref().unwrap().body, "已显示的私信");
    h.app.new_mail_alert("排队的私信".into());
    h.app.meeting_alert(event("团队例会", TODAY, "10:20", "11:00", None).event, "本机日程".into(), CALENDAR_PAGE);
    h.app.office_toggle_protection();
    h.frame(vec![]);
    assert_eq!(h.app.office.missed.len(), 2);
    let visible: Vec<_> = h.app.notice.iter().chain(&h.app.hud_notice).chain(&h.app.alerts).collect();
    assert!(visible.iter().all(|a| !a.body.contains("私信") && a.title != "新邮件"), "{visible:?}");
    assert!(visible.iter().any(|a| a.meeting.is_some()), "{visible:?}");
    h.app.office_open(View::Recap);
    h.app.hold_open = true;
    settle(&mut h);
    assert!(!shown(&h, "私信"));
    h.app.office_toggle_protection();
    h.app.office_open(View::Recap);
    settle(&mut h);
    assert!(shown(&h, "已显示的私信") && shown(&h, "排队的私信"));
}

#[test]
fn guard_recap_hides_existing_notifications_when_preview_is_disabled() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.read_notifications = true;
    h.app.settings.notification_preview = true;
    h.app.office_toggle_protection();
    h.frame(vec![]);
    h.app.receive_notification("测试应用".into(), "external.test".into(), "报价草稿".into());
    assert!(h.app.office.missed.iter().any(|m| m.body.contains("报价草稿")));
    h.app.settings.notification_preview = false;
    h.app.office_toggle_protection();
    h.app.office_open(View::Recap);
    h.app.hold_open = true;
    settle(&mut h);
    assert!(shown(&h, "测试应用"));
    assert!(!shown(&h, "报价草稿") && shown(&h, "内容已隐藏"));
    assert!(h.app.office.missed.iter().all(|m| !m.body.contains("报价草稿")), "悬停提示也不能保留原文");
    h.app.settings.notification_preview = true;
    h.frame(vec![]);
    assert!(!shown(&h, "报价草稿"), "重新开启预览不能恢复旧通知");
}

#[test]
fn guard_holds_private_alerts_and_hands_them_back() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    let saved = h.app.settings.exclude_from_capture;
    h.app.office_toggle_protection();
    h.frame(vec![]);
    assert!(h.app.office_protecting() && h.app.office_capture_changed(true));
    h.app.new_mail_alert("陈珂：合同修改稿请确认".into());
    h.app.mail_code_alert("a@example.com".into(), 7, "验证码 482913".into());
    h.app.meeting_alert(event("排期对齐", TODAY, "10:20", "11:00", None).event, "本机日程".into(), crate::app::CALENDAR_PAGE);
    assert_eq!(h.app.office.missed.len(), 2);
    assert!(h.app.alerts.iter().all(|alert| alert.meeting.is_some()) && h.app.alerts.len() == 1, "会议提醒照常出现");
    assert!(!h.app.history.iter().any(|alert| alert.body.contains("482913")));
    assert!(!h.app.office.missed.iter().any(|m| m.body.contains("482913")), "回顾不能保留原始验证码");
    assert_eq!(h.app.settings.exclude_from_capture, saved, "不改动用户自己的截屏隐藏设置");
    h.app.alerts.clear();
    h.app.office_toggle_protection();
    h.frame(vec![]);
    assert!(h.app.office_capture_changed(false));
    assert!(h.app.alerts.iter().chain(h.app.notice.iter()).any(|alert| alert.title == crate::office::RECAP_TITLE));
    h.app.notice = None;
    h.app.alerts.clear();
    h.app.office_open(View::Recap);
    h.app.hold_open = true;
    settle(&mut h);
    assert!(shown(&h, "合同修改稿") && !shown(&h, "482913"));
    shot(&mut h, "recap", "09:41");
    h.click_text("都看过了");
    assert!(h.app.office.missed.is_empty() && h.app.office.view.is_none());

    // 会议软件占用麦克风时自动开启；手动关掉后，本次通话内不再打开。
    h.app.settings.office_auto_protect = true;
    h.app.office.call.store(true, std::sync::atomic::Ordering::Relaxed);
    h.frame(vec![]);
    assert!(h.app.office_protecting());
    h.app.office_toggle_protection();
    h.frame(vec![]);
    assert!(!h.app.office_protecting());
    h.app.office.call.store(false, std::sync::atomic::Ordering::Relaxed);
    h.frame(vec![]);
    h.app.office.call.store(true, std::sync::atomic::Ordering::Relaxed);
    h.frame(vec![]);
    assert!(h.app.office_protecting(), "下一次通话重新生效");
}

#[test]
fn wrap_up_postpones_only_due_one_off_tasks_and_writes_a_report() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.todos.items.push(TodoItem { repeat: crate::model::REPEAT_ALL, ..todo("写日志", Some("2026-10-01 18:00")) });
    h.app.todos.items.push(todo("下周体检", Some("2026-11-03 09:00")));
    h.app.settings.office_wrap = true;
    h.app.settings.office_off_work = 18 * 60;
    h.frame_at_clock(vec![], 60.0, "17:59:00");
    assert!(!h.app.history.iter().any(|alert| alert.title == crate::office::WRAP_TITLE));
    h.t += 2.0;
    h.frame_at_clock(vec![], 60.0, "18:00:00");
    let count = |h: &H| h.app.history.iter().filter(|alert| alert.title == crate::office::WRAP_TITLE).count();
    assert_eq!(count(&h), 1);
    h.t += 2.0;
    h.frame_at_clock(vec![], 60.0, "18:01:00");
    assert_eq!(count(&h), 1, "一天只提醒一次");
    h.app.office_open(View::Wrap);
    h.app.hold_open = true;
    settle(&mut h);
    shot(&mut h, "wrap", "18:05");
    let env = Env { t: h.t, clock: "18:05:00".into(), today: TODAY.into(), ..Default::default() };
    let report = h.app.office_report(&env);
    for text in ["2026-10-28 日报", "1. 核对供应商报价", "09:30 产品方案评审", "10:00 和设计确认图标"] { assert!(report.contains(text), "{report}"); }
    h.click_text("复制日报");
    assert!(h.cmds.iter().any(|cmd| matches!(cmd, Cmd::Copy(text) if text.contains("日报"))));
    h.click_text("到期的顺延到明天");
    let due = |text: &str| h.app.todos.items.iter().find(|item| item.text == text).unwrap().due.clone();
    assert_eq!(due("交三季度预算表").as_deref(), Some("2026-10-29 11:30"));
    assert_eq!(due("回复陈珂的合同修改").as_deref(), Some("2026-10-29 17:00"));
    assert_eq!(due("预订周五会议室"), None);
    assert_eq!(due("写日志").as_deref(), Some("2026-10-01 18:00"));
    assert_eq!(due("下周体检").as_deref(), Some("2026-11-03 09:00"));
}

#[test]
fn running_meeting_shows_progress_and_warns_before_it_ends() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    assert_eq!(h.app.office.meeting, Some((at(TODAY, "09:30"), at(TODAY, "10:15"))));
    shot(&mut h, "meeting-line", "09:55");
    h.t += 2.0;
    h.frame_at_clock(vec![], 60.0, "10:11:00");
    let ending: Vec<_> = h.app.history.iter().filter(|alert| alert.title == crate::office::ENDING_TITLE).map(|alert| alert.body.clone()).collect();
    assert_eq!(ending, ["还有 4 分钟，接着是 排期对齐"]);
    h.t += 2.0;
    h.frame_at_clock(vec![], 60.0, "10:12:00");
    assert_eq!(h.app.history.iter().filter(|alert| alert.title == crate::office::ENDING_TITLE).count(), 1);
}

#[test]
fn workbench_settings_round_trip_and_follow_the_old_switch() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.office_size = Size::Full;
    h.app.settings.office_off_work = 1110;
    h.app.settings.office_hotkey = "Ctrl+Alt+K".into();
    h.app.settings.office_merged = [true, false, true];
    h.app.settings.skin = Skin::Rain;
    h.app.settings.save();
    let loaded = crate::model::Settings::load();
    assert!(loaded.visible_pages[OFFICE_PAGE] && !loaded.office_auto_protect && !loaded.office_wrap);
    assert_eq!((loaded.office_size, loaded.office_off_work, loaded.office_hotkey.as_str()), (Size::Full, 1110, "Ctrl+Alt+K"));
    assert_eq!((loaded.office_merged, loaded.skin), ([true, false, true], Skin::Rain));
    // 上一个测试版里开过办公模式的，升级后工作台直接是开着的。
    let path = crate::model::config_dir().join("settings.txt");
    std::fs::write(&path, "office_mode=1\nskin=daylight\nvisible_pages=111111111011\npage_order=0,1,2,3,4,5,6,7,8,11,9,10\n").unwrap();
    let old = crate::model::Settings::load();
    assert!(old.visible_pages[OFFICE_PAGE] && old.page_order[0] == OFFICE_PAGE && old.skin == Skin::Snow);
    let _ = std::fs::remove_file(path);
}

#[test]
fn weather_skins_render_in_every_shape_and_dock() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let only = std::env::var("DAOZAI_WEATHER_SKIN").ok();
    for skin in [Skin::Snow, Skin::Rain] {
        if only.as_deref().is_some_and(|key| key != skin.key()) { continue; }
        for shape in IslandShape::ALL {
            for dock in Dock::ALL {
                let mut h = office();
                h.app.settings.skin = skin;
                h.app.settings.island_shape = shape;
                h.app.settings.dock = dock;
                let name = format!("{}-{shape:?}-{dock:?}", skin.key());
                h.app.notice = None;
                h.app.alerts.clear();
                shot(&mut h, &format!("{name}-bar"), "09:41");
                open(&mut h);
                assert!(shown(&h, "剪贴板"));
                shot(&mut h, &name, "09:41");
            }
        }
    }
}

/// 嵌在任务栏里：收起在任务栏内，展开在任务栏上方；展开时来的通知完整显示。
#[test]
fn workbench_opens_clear_of_the_taskbar_and_shows_notices_whole() {
    use crate::{display_layout::Bounds, extras::{Alert, AlertSource}, taskbar_lane::Slot};
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bounds = Bounds { left: 0, top: 0, right: 1920, bottom: 1200 };
    for skin in [Skin::Snow, Skin::Rain] {
        for (left, right, anchor_right) in [(15, 620, false), (1001, 1469, true)] {
            let mut h = office();
            h.app.settings.dock = Dock::Bottom;
            h.app.settings.taskbar = true;
            h.app.settings.taskbar_pill = true;
            h.app.settings.skin = skin;
            h.app.todos.items.iter_mut().for_each(|item| item.due = None);
            h.app.settings.read_notifications = true;
            h.app.notification_apps.observe("mail.app", "邮件");
            h.app.set_taskbar_slot(Some(Slot { window: 1, bar: Bounds { top: 1140, ..bounds }, left, right, anchor_right, light: false, split: 960 }));
            h.app.update_taskbar_lane(Some(bounds), 1.25);
            let away = Some(Pos2::new(900.0, 200.0));
            let name = format!("lane-{}-{left}", skin.key());
            shot(&mut h, &format!("{name}-bar"), "09:41");
            h.app.show_page(OFFICE_PAGE);
            h.app.hold_open = true;
            let mut screen = Rect::NOTHING;
            for _ in 0..120 { screen = island_drag_frame(&mut h, bounds, 1.25, away, None); }
            for notice in [false, true] {
                if notice {
                    h.app.notice = Some(Alert { source: AlertSource::External("mail.app".into()), title: "邮件".into(), body: "合同修改意见已经发出，请在今天下班前确认".into(), page: OFFICE_PAGE, at: h.t, duration: 60.0, bluetooth: None, meeting: None, unread: None });
                    for _ in 0..50 { island_drag_frame(&mut h, bounds, 1.25, away, None); }
                }
                let body = h.app.last_island.translate(-screen.min.to_vec2()) * 1.25;
                assert!(body.bottom() <= 1140.5 && body.top() >= 0.0 && body.left() >= 0.0 && body.right() <= 1920.0, "{body:?}");
                assert!((h.app.w.pos - h.app.settings.office_size.width()).abs() < 1.0 && (h.app.h.pos - h.app.expanded_height()).abs() < 1.0);
                assert!(h.region.expand(1.0).contains_rect(h.app.last_island), "没有被窗口裁掉");
            }
            shot(&mut h, &format!("{name}-notice"), "09:41");
        }
    }
    // 展开时未读消息停在岛旁边，位置和其他页面一致。
    for dock in Dock::ALL {
        let mut h = office();
        h.app.settings.dock = dock;
        h.app.settings.wechat_notifications = true;
        h.app.todos.items.clear();
        let mut beside = Vec::new();
        for page in [MUSIC_PAGE, OFFICE_PAGE] {
            h.app.show_page(page);
            h.app.hold_open = true;
            settle(&mut h);
            h.app.receive_messenger_reminder(crate::app::Unread::of(crate::app::Messenger::Wechat));
            settle(&mut h);
            let badge = h.app.messenger_badge_rect(h.window(), h.app.last_island).expect("未读入口");
            beside.push((badge.left() - h.app.last_island.right(), badge.right() - h.app.last_island.left(), badge.size()));
            shot(&mut h, &format!("notice-{dock:?}-{page}"), "09:41");
        }
        // 岛体宽度不同，比的是和相邻那条边的距离。
        let gap = |at: usize| if dock == Dock::Right { beside[at].1 } else { beside[at].0 };
        assert!((gap(0) - gap(1)).abs() < 1.0 && beside[0].2 == beside[1].2, "{dock:?} {beside:?}");
    }
}

fn files(h: &mut H, count: usize) -> Vec<std::path::PathBuf> {
    let paths: Vec<_> = ["季度预算.xlsx", "访谈记录.docx", "首页改版.png", "合同.pdf", "会议照片.jpg", "图标源文件.zip", "演示稿.pptx", "数据.csv", "说明.txt", "录音.mp3", "备份.zip", "封面.png"].iter().take(count).map(|name| std::path::PathBuf::from("C:/示例").join(name)).collect();
    h.app.shelf.items = paths.clone();
    paths
}
fn text_at(h: &H, text: &str) -> Pos2 {
    h.shapes.iter().rev().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text().starts_with(text) => Some(t.visual_bounding_rect().center()), _ => None }).unwrap_or_else(|| panic!("缺少 {text}"))
}

#[test]
fn workbench_shelf_keeps_every_file_action() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    let paths = files(&mut h, 12);
    h.app.office.tab = Tab::Shelf;
    open(&mut h);
    assert!(shown(&h, "12 个文件") && shown(&h, "录音.mp3") && shown(&h, "封面.png"), "十二个文件一屏放得下");
    shot(&mut h, "shelf-many", "09:41");

    // 手柄排序：第一个拖到第二行第二格。
    let (from, to) = (text_at(&h, "季度预算"), text_at(&h, "数据.csv"));
    let grip = from + Vec2::new(-28.0, -38.0);
    let press = |pressed, pos| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.cursor = Some(grip);
    h.frame(vec![egui::Event::PointerMoved(grip)]);
    h.frame(vec![press(true, grip)]);
    for step in 1..=12 {
        let at = grip + (to - from) * (step as f32 / 12.0);
        h.cursor = Some(at);
        h.frame(vec![egui::Event::PointerMoved(at)]);
    }
    assert!(h.app.shelf_reorder.is_some(), "拖动期间保持排序");
    shot(&mut h, "shelf-reorder", "09:41");
    h.frame(vec![press(false, grip + (to - from))]);
    settle(&mut h);
    assert_eq!((h.app.shelf.items[0].clone(), h.app.shelf.items[7].clone()), (paths[1].clone(), paths[0].clone()));

    #[cfg(windows)]
    {
        // 文件处理：进入时勾上看得到的文件，可以全选、打包和拼图。
        h.click_text("文件处理");
        settle(&mut h);
        assert_eq!(h.app.shelf_tools.selection.as_ref().map(|picked| picked.len()), Some(12));
        assert!(shown(&h, "打包 12") && shown(&h, "全不选"));
        h.click_text("全不选");
        settle(&mut h);
        for name in ["首页改版", "会议照片"] { let at = text_at(&h, name); h.click(at - Vec2::new(0.0, 24.0)); }
        settle(&mut h);
        for text in ["打包 2", "压缩", "拼长图"] { assert!(shown(&h, text), "缺少 {text}"); }
        shot(&mut h, "shelf-select", "09:41");
        h.click_text("返回");
        settle(&mut h);
        assert!(h.app.shelf_tools.selection.is_none());
    }
    // 清空要点两次。
    h.click_text("清空");
    h.frame(vec![]);
    assert!(!h.app.shelf.items.is_empty());
    h.click_text("确认");
    settle(&mut h);
    assert!(h.app.shelf.items.is_empty() && shown(&h, "把文件拖到这儿"));
    shot(&mut h, "shelf-empty", "09:41");
}

#[test]
fn workbench_clips_keep_every_action() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.clipboard_history = true;
    for text in ["第一条", "第二条", "明天下午三点 和客户开会"] { h.app.clipboard.lock().push(text.into(), "09:20".into()); }
    h.app.office.tab = Tab::Clips;
    open(&mut h);
    // 停在哪一条，右边就显示那条的全文和操作。
    let pick = |h: &mut H, text: &str, button: &str| {
        h.cursor = Some(text_at(h, text));
        let at = h.cursor.unwrap();
        for _ in 0..20 { h.frame(vec![egui::Event::PointerMoved(at)]); }
        assert_eq!(h.app.office.clip.as_deref(), Some(text));
        h.click_text(button);
    };
    pick(&mut h, "第一条", "置顶");
    settle(&mut h);
    assert_eq!(h.app.clipboard.lock().display_items()[0].text, "第一条", "置顶");
    pick(&mut h, "第一条", "固定");
    settle(&mut h);
    assert!(h.app.clipboard.lock().display_items().iter().any(|clip| clip.pinned && clip.text == "第一条"));
    #[cfg(windows)]
    {
        // 处理：提取待办、翻译和润色在原位打开，核对待办也不离开工作台。
        pick(&mut h, "明天下午三点 和客户开会", "处理");
        for _ in 0..40 { std::thread::sleep(std::time::Duration::from_millis(5)); h.frame(vec![]); }
        settle(&mut h);
        for text in ["译成中文", "英文润色", "核对待办"] { assert!(shown(&h, text), "缺少 {text}"); }
        shot(&mut h, "clips-smart", "09:41");
        h.click_text("核对待办");
        h.frame(vec![]);
        assert!(h.app.task_dialog.is_some() && h.app.page == OFFICE_PAGE);
        h.app.cancel_edit();
        settle(&mut h);
    }
    h.click_text("清空");
    h.frame(vec![]);
    h.click_text("确认");
    settle(&mut h);
    let left: Vec<_> = h.app.clipboard.lock().display_items().iter().map(|clip| clip.text.clone()).collect();
    assert_eq!(left, ["第一条"], "固定的保留");
}

/// 待办列表的右端。
fn task_edge(h: &H) -> f32 { at_page(h, h.app.settings.office_size.body().right() - 172.0, 0.0).x }

#[test]
fn workbench_tasks_keep_sorting_reminders_and_delete() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.office.tab = Tab::Tasks;
    open(&mut h);
    assert!(shown(&h, "今天完成 1/7"));
    let sorted = h.app.settings.todo_sort_by_due;
    h.click_text(if sorted { "按提醒时间" } else { "原始顺序" });
    settle(&mut h);
    assert_ne!(h.app.settings.todo_sort_by_due, sorted);
    let y = text_at(&h, "更新产品路线图").y;
    h.click(Pos2::new(task_edge(&h) - 25.5, y));
    h.frame(vec![]);
    assert!(h.app.task_dialog.as_ref().is_some_and(|draft| draft.picker.open) && h.app.page == OFFICE_PAGE);
    h.app.cancel_edit();
    settle(&mut h);
    let y = text_at(&h, "更新产品路线图").y;
    h.click(Pos2::new(task_edge(&h) - 6.0, y));
    settle(&mut h);
    assert!(!h.app.todos.items.iter().any(|item| item.text == "更新产品路线图"));
}

#[test]
fn collapsed_rain_follows_screen_pace_only_when_motion_is_enabled() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.skin = Skin::Rain;
    h.app.notice = None;
    h.app.alerts.clear();
    settle(&mut h);
    assert!(!h.app.open);
    for locked in [false, true] {
        h.screen_locked = locked;
        let after = h.frame_at_refresh(vec![], 60.0);
        let moving = crate::bar_layout::animations_enabled() && !locked;
        assert_eq!(h.interactive_transition, moving);
        let expected = if moving { std::time::Duration::from_secs_f64(1.0 / 60.0) } else { std::time::Duration::from_secs(1) };
        assert_eq!(after, expected);
    }
}

/// 工作台比其他页面宽：切过去时岛体连续变宽，内容不跳，鼠标停在变窄后的空处也不收起。
#[test]
fn paging_into_the_workbench_widens_smoothly() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for dock in Dock::ALL {
        let mut h = office();
        h.app.settings.dock = dock;
        h.app.show_page(MUSIC_PAGE);
        h.app.hold_open = true;
        settle(&mut h);
        assert!((h.app.w.pos - PW).abs() < 0.5, "{dock:?} 其他页面宽度不变");
        for page in [OFFICE_PAGE, MUSIC_PAGE, OFFICE_PAGE] {
            h.app.show_page(page);
            let mut last = h.app.w.pos;
            for frame in 0..90 {
                h.frame(vec![]);
                assert!((h.app.w.pos - last).abs() < 45.0, "{dock:?} 第 {frame} 帧从 {last} 跳到 {}", h.app.w.pos);
                assert!((h.app.w.pos - h.app.page_width.pos).abs() < 1.0, "{dock:?} 版面和岛体一起变宽");
                last = h.app.w.pos;
            }
            assert!((last - h.app.panel_width()).abs() < 1.0);
        }
    }
    let mut h = office();
    open(&mut h);
    h.app.hold_open = false;
    h.cursor = Some(at_page(&h, 20.0, 100.0));
    settle(&mut h);
    h.frame(vec![key(egui::Key::ArrowRight)]);
    for _ in 0..120 { h.frame(vec![]); }
    assert!(h.app.open && h.app.page == MUSIC_PAGE, "变窄后鼠标留在原位，岛仔不收起");
}

/// 点时间轴的空档新建日程，时间已经填好。
#[test]
fn timeline_gap_opens_a_prefilled_event() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    open(&mut h);
    let body = h.app.settings.office_size.body();
    let track = (body.left() + 16.0, body.right() - 14.0);
    // 9 点到 18 点，12:10 落在 12:00 这一格。
    let at = at_page(&h, track.0 + (track.1 - track.0) * (3.0 + 1.0 / 6.0) / 9.0, body.top() + 74.0);
    h.cursor = Some(at);
    for _ in 0..10 { h.frame(vec![egui::Event::PointerMoved(at)]); }
    shot(&mut h, "timeline-gap", "09:41");
    h.click(at);
    let draft = h.app.calendar.draft.as_ref().expect("新建日程");
    assert_eq!((draft.start_date.as_str(), draft.start_time.as_str(), draft.end_time.as_str()), (TODAY, "12:00", "12:30"));
    h.app.cancel_edit();
    settle(&mut h);
    // 点已有的安排，到日程分栏里看它。
    let at = at_page(&h, track.0 + (track.1 - track.0) * 5.5 / 9.0, body.top() + 74.0);
    h.click(at);
    settle(&mut h);
    assert_eq!(h.app.office.tab, Tab::Calendar);
}

fn press(pressed: bool, pos: Pos2) -> egui::Event { egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() } }
/// 今天时间轴上的一个钟点（9 点到 18 点），`lower` 时在待办那一行。
fn on_axis(h: &H, clock: f32, lower: bool) -> Pos2 {
    let body = h.app.settings.office_size.body();
    let (left, right) = (body.left() + 16.0, body.right() - 14.0);
    at_page(h, left + (right - left) * (clock - 9.0) / 9.0, body.top() + if lower { 99.0 } else { 74.0 })
}
fn hold(h: &mut H, from: Pos2, to: Pos2) {
    h.cursor = Some(from);
    h.frame(vec![egui::Event::PointerMoved(from)]);
    h.frame(vec![press(true, from)]);
    for step in 1..=12 {
        let at = from + (to - from) * (step as f32 / 12.0);
        h.cursor = Some(at);
        h.frame(vec![egui::Event::PointerMoved(at)]);
    }
}
fn drag(h: &mut H, from: Pos2, to: Pos2) { hold(h, from, to); h.frame(vec![press(false, to)]); settle(h); }
fn due(h: &H, text: &str) -> Option<String> { h.app.todos.items.iter().find(|item| item.text == text).unwrap().due.clone() }

/// 待办拖到时间轴只改自己的提醒时间，同一时间可以放好几件，拖回来取消。
#[test]
fn tasks_drag_onto_the_timeline_and_back() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    open(&mut h);
    let count = h.app.todos.items.len();
    let from = text_at(&h, "预订周五会议室");
    let to = on_axis(&h, 13.1, false);
    hold(&mut h, from, to);
    assert!(h.app.office.dragging() && shown(&h, "13:00"), "拿着时写明会放到几点");
    shot(&mut h, "drag-task", "09:41");
    h.frame(vec![press(false, to)]);
    settle(&mut h);
    assert_eq!(due(&h, "预订周五会议室").as_deref(), Some("2026-10-28 13:00"));
    assert!(h.app.open && !h.app.office.dragging() && h.app.task_dialog.is_none(), "松手不会顺带点开");

    // 再放两件到同一个时间，合成一个数字。
    for text in ["更新产品路线图", "报销差旅"] {
        h.app.todos.items.sort_by_key(|item| item.text != text);
        settle(&mut h);
        let from = text_at(&h, text);
        drag(&mut h, from, to);
        assert_eq!(due(&h, text).as_deref(), Some("2026-10-28 13:00"));
    }
    assert_eq!(h.app.todos.items.len(), count, "没有多出重复的待办");
    assert!(shown(&h, "3"));
    shot(&mut h, "drag-same-time", "09:41");

    // 整组挪到 15 点，再拖回待办栏取消时间。
    let (from, to) = (on_axis(&h, 13.2, true), on_axis(&h, 15.1, true));
    drag(&mut h, from, to);
    assert_eq!(due(&h, "报销差旅").as_deref(), Some("2026-10-28 15:00"));
    let back = at_page(&h, 200.0, 300.0);
    drag(&mut h, to, back);
    assert!(["预订周五会议室", "更新产品路线图", "报销差旅"].iter().all(|text| due(&h, text).is_none()));

    // 已经过去的时间放不下；松在别处或按 Esc 都不变。
    let from = text_at(&h, "报销差旅");
    let past = on_axis(&h, 9.1, false);
    drag(&mut h, from, past);
    let aside = at_page(&h, 560.0, 330.0);
    drag(&mut h, from, aside);
    hold(&mut h, from, to);
    h.frame(vec![key(egui::Key::Escape)]);
    assert!(!h.app.office.dragging() && h.app.open);
    h.frame(vec![press(false, to)]);
    settle(&mut h);
    assert_eq!(due(&h, "报销差旅"), None);
    // 每周重复的只换时间，日子不变。
    h.app.todos.items.sort_by_key(|item| item.text != "报销差旅");
    h.app.todos.items[0].repeat = crate::model::REPEAT_WORKDAYS;
    settle(&mut h);
    drag(&mut h, from, to);
    let item = h.app.todos.items.iter().find(|item| item.text == "报销差旅").unwrap();
    assert!(item.repeat == crate::model::REPEAT_WORKDAYS && item.reminder_text().unwrap().ends_with("15:00"), "{item:?}");
}

/// 稍后里的日程本来就在时间轴上，拖动是改期；账号同步来的不能改。
#[test]
fn later_events_drag_to_reschedule() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    open(&mut h);
    let count = h.app.calendar.local.len();
    let span = |h: &H, uid: &str| { let event = &h.app.calendar.local.iter().find(|entry| entry.event.uid == uid).unwrap().event; (event.start, event.end.unwrap()) };
    // 从「稍后」栏拖，时长不变。
    let from = h.shapes.iter().rev().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text().starts_with("排期对") && t.visual_bounding_rect().top() > 200.0 => Some(t.visual_bounding_rect().center()), _ => None }).expect("稍后里的排期对齐");
    let to = on_axis(&h, 14.1, false);
    hold(&mut h, from, to);
    shot(&mut h, "drag-later", "09:41");
    h.frame(vec![press(false, to)]);
    settle(&mut h);
    assert_eq!(span(&h, "排期对齐"), (at(TODAY, "14:00"), at(TODAY, "14:40")));
    assert_eq!(h.app.calendar.local.len(), count);
    // 14 点再叠一场，三场同时也分得开。
    let from = on_axis(&h, 17.2, false);
    drag(&mut h, from, to);
    assert_eq!(span(&h, "周报整理"), (at(TODAY, "14:00"), at(TODAY, "14:30")));
    shot(&mut h, "drag-three-events", "09:41");
    // 稍微抖一下不会改时间。
    let from = on_axis(&h, 9.9, false);
    drag(&mut h, from, from + Vec2::new(8.0, 0.0));
    assert_eq!(span(&h, "产品方案评审").0, at(TODAY, "09:30"));
    // 同步来的只说明原因，不改也不另存一份。
    h.app.calendar.events = vec![event("同步例会", TODAY, "12:00", "13:00", None).event];
    settle(&mut h);
    let from = on_axis(&h, 12.5, false);
    let to = on_axis(&h, 16.1, false);
    hold(&mut h, from, to);
    assert!(!h.app.office.dragging() && h.app.toast.as_ref().is_some_and(|(text, _)| text.contains("同步")));
    h.frame(vec![press(false, to)]);
    settle(&mut h);
    assert!(h.app.calendar.events[0].start == at(TODAY, "12:00") && h.app.calendar.local.len() == count);
}

/// 消息拖上去变成一条到点提醒的待办，再拖一次只挪时间。
#[test]
fn messages_drag_into_timed_tasks() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.wechat_notifications = true;
    h.app.pending_messengers = vec![crate::app::Unread::of(crate::app::Messenger::Wechat)];
    open(&mut h);
    let count = h.app.todos.items.len();
    for clock in [13.1, 15.6] {
        let from = text_at(&h, "有新消息");
        let to = on_axis(&h, clock, false);
        drag(&mut h, from, to);
    }
    assert_eq!(h.app.todos.items.len(), count + 1);
    assert_eq!(due(&h, "回复微信消息").as_deref(), Some("2026-10-28 15:30"));
    assert_eq!(h.app.pending_messengers.len(), 1, "原消息不动");
    shot(&mut h, "drag-message", "09:41");

    // 同一账号看完消息后，下一次未读不能挪走之前的提醒。
    let unread = h.app.pending_messengers.pop().unwrap();
    h.frame(vec![]);
    h.app.pending_messengers.push(unread);
    settle(&mut h);
    let (from, to) = (text_at(&h, "有新消息"), on_axis(&h, 16.1, false));
    drag(&mut h, from, to);
    assert_eq!(h.app.todos.items.len(), count + 2);
    assert_eq!(h.app.todos.items[1].due.as_deref(), Some("2026-10-28 15:30"));
}

fn office_with_mail(mail: crate::mail::Item) -> H {
    let mut h = office();
    h.app.settings.visible_pages[crate::app::MAIL_PAGE] = true;
    h.app.settings.mail_enabled = true;
    h.app.mail.privacy.observe(&mail, true, h.t, chrono::Utc::now().timestamp());
    h.app.mail.recent = vec![mail];
    open(&mut h);
    h
}

#[test]
fn verification_mail_drag_never_retains_the_code() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mail = mail_code_banner_item(7);
    let mut h = office_with_mail(mail.clone());
    assert!(!h.app.mail_code_hidden(&mail));
    let count = h.app.todos.items.len();
    // 分别在验证码可见、拖动中超时、已隐藏时放下同一封邮件。
    for (hour, expire) in [(13.1, false), (14.1, true), (15.1, false)] {
        let (from, to) = (text_at(&h, "登录验证码"), on_axis(&h, hour, false));
        hold(&mut h, from, to);
        assert!(h.app.office.dragging() && shown(&h, "查看验证码邮件"));
        if expire { h.t += 301.0; h.frame(vec![]); }
        if hour > 14.0 { assert!(h.app.mail_code_hidden(&mail) && !shown(&h, "482731")); }
        h.frame(vec![press(false, to)]);
        settle(&mut h);
        h.app.todos = crate::model::TodoList::load();
        assert_eq!(h.app.todos.items.len(), count + 1);
        let stored = h.app.todos.serialize();
        assert!(!stored.contains("482731") && !stored.contains(&mail.account));
    }
    assert_eq!(due(&h, "查看验证码邮件").as_deref(), Some("2026-10-28 15:00"));
}

#[test]
fn protected_or_disabled_messages_cancel_before_release() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for disabled in [None, Some(OFFICE_PAGE), Some(TODO_PAGE), Some(CALENDAR_PAGE), Some(crate::app::MAIL_PAGE)] {
        let mail = crate::mail::Item { code: None, subject: "保密合同".into(), from: "同事".into(), ..mail_code_banner_item(8) };
        let mut h = office_with_mail(mail);
        let original = h.app.todos.serialize();
        h.app.todos.try_save().unwrap();
        let (from, to) = (text_at(&h, "保密合同"), on_axis(&h, 13.1, false));
        hold(&mut h, from, to);
        assert!(h.app.office.dragging());
        if let Some(page) = disabled {
            h.app.settings.visible_pages[page] = false;
        } else {
            h.app.settings.office_auto_protect = true;
            h.app.office.call.store(true, std::sync::atomic::Ordering::Relaxed);
            h.frame(vec![]);
            assert!(h.app.office_protecting() && !shown(&h, "保密合同"));
        }
        h.frame(vec![press(false, to)]);
        assert!(!h.app.office.dragging());
        assert_eq!(h.app.todos.serialize(), original);
        assert_eq!(crate::model::TodoList::load().serialize(), original);
    }
}

#[test]
fn mail_tasks_match_the_account_and_uid_after_reload() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office_with_mail(crate::mail::Item { code: None, subject: "项目周报".into(), from: "项目组".into(), ..mail_code_banner_item(9) });
    for (account, uid, hour) in [("a", 9, 12.1), ("a", 9, 13.1), ("b", 9, 14.1), ("b", 10, 15.1)] {
        h.app.mail.recent[0].account = account.into();
        h.app.mail.recent[0].uid = uid;
        settle(&mut h);
        let (from, to) = (text_at(&h, "项目周报"), on_axis(&h, hour, false));
        drag(&mut h, from, to);
        h.app.todos = crate::model::TodoList::load();
    }
    let times: Vec<_> = h.app.todos.items.iter().filter(|t| t.text.contains("项目周报")).map(|t| t.due.as_deref().unwrap()).collect();
    assert_eq!(times, ["2026-10-28 15:00", "2026-10-28 14:00", "2026-10-28 13:00"]);
}

#[test]
fn dragging_in_the_current_slot_schedules_a_future_reminder() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.settings.wechat_notifications = true;
    h.app.pending_messengers.push(crate::app::Unread::of(crate::app::Messenger::Wechat));
    h.app.todos.items.push(todo("回复微信消息", Some("2026-11-06 10:05")));
    open(&mut h);
    for title in ["有新消息", "预订周五会议室"] {
        let (from, to) = (text_at(&h, title), on_axis(&h, 9.92, false));
        hold(&mut h, from, to);
        assert!(h.app.office.dragging() && shown(&h, "10:00"));
        h.frame(vec![press(false, to)]);
        settle(&mut h);
    }
    let saved = crate::model::TodoList::load();
    for name in ["回复微信消息", "预订周五会议室"] {
        let item = saved.items.iter().find(|i| i.text == name).unwrap();
        assert_eq!(item.due.as_deref(), Some("2026-10-28 10:00"));
        assert!(!item.reminder_due("2026-10-28 09:59") && item.reminder_due("2026-10-28 10:00"));
    }
    assert_eq!(saved.items.last().unwrap().due.as_deref(), Some("2026-11-06 10:05"), "同名手写待办不动");
}

#[test]
fn short_events_keep_their_exact_duration_link_and_reminder() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    let mut short = event("五分钟会", TODAY, "10:20", "10:25", Some("https://zoom.us/j/123456789"));
    short.reminder = Some(5);
    h.app.calendar.local[2] = short;
    open(&mut h);
    let (from, to) = (text_at(&h, "五分钟会"), on_axis(&h, 13.1, false));
    drag(&mut h, from, to);
    let moved = crate::local_calendar::load().unwrap().into_iter().find(|e| e.event.uid == "五分钟会").unwrap();
    assert_eq!(moved.event, event("五分钟会", TODAY, "13:00", "13:05", Some("https://zoom.us/j/123456789")).event);
    assert_eq!(moved.reminder, Some(5));
}

#[test]
fn timed_tasks_keep_their_grab_point_and_spacing() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = office();
    h.app.todos.items.push(todo("出门", Some("2026-10-28 13:00")));
    h.app.todos.items.push(todo("打卡", Some("2026-10-28 13:05")));
    open(&mut h);
    let from = on_axis(&h, 12.1, true);
    let to = from - Vec2::new(0.0, 16.0);
    hold(&mut h, from, to);
    assert!(h.app.office.dragging());
    h.frame(vec![press(false, to)]);
    settle(&mut h);
    assert_eq!(due(&h, "交三季度预算表").as_deref(), Some("2026-10-28 11:30"));
    let (from, to) = (on_axis(&h, 13.08, true), on_axis(&h, 14.08, true));
    drag(&mut h, from, to);
    h.app.todos = crate::model::TodoList::load();
    assert_eq!(due(&h, "出门").as_deref(), Some("2026-10-28 14:00"));
    assert_eq!(due(&h, "打卡").as_deref(), Some("2026-10-28 14:05"));
}

/// 岛体放在屏幕最边上时，工作台自己收回屏幕内。
#[test]
fn wide_workbench_stays_on_screen_at_the_edges() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bounds = crate::display_layout::Bounds { left: 0, top: 0, right: 1920, bottom: 1080 };
    for dock in Dock::ALL {
        for size in Size::ALL {
            for offset in [-1000, 0, 1000] {
                let mut h = office();
                h.app.settings.dock = dock;
                h.app.settings.office_size = size;
                h.app.settings.island_offset = offset;
                h.app.show_page(OFFICE_PAGE);
                h.app.hold_open = true;
                let mut screen = Rect::NOTHING;
                for _ in 0..90 { screen = island_drag_frame(&mut h, bounds, 1.25, Some(Pos2::new(700.0, 400.0)), None); }
                assert!(screen.expand(1.0).contains_rect(h.app.last_island), "{dock:?} {size:?} {offset} {:?} {screen:?}", h.app.last_island);
                assert!(h.region.expand(1.0).contains_rect(h.app.last_island), "没有被窗口裁掉");
            }
        }
    }
}

/// 输入框的提示、右边的按键和按钮，在每种皮肤、深浅桌面下，平时、悬停和输入时都要看得清。
/// 直接量画出来的像素：文字和它底下颜色的对比度不低于 4.5。
#[test]
fn input_hints_stay_readable_in_every_skin() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let only = std::env::var("DAOZAI_HINT_SKIN").ok();
    let dest = std::env::var_os("DAOZAI_OFFICE_PREVIEW_DIR").map(std::path::PathBuf::from);
    let mut failed = Vec::new();
    let mut cases: Vec<_> = Skin::ALL.iter().map(|skin| (*skin, false)).collect();
    // 玻璃外观包：控件换成玻璃片，桌面直接透上来。
    #[cfg(all(windows, feature = "sdk-material"))]
    cases.push((Skin::Classic, true));
    for (skin, glass) in cases {
        let name = if glass { "material" } else { skin.key() };
        if only.as_deref().is_some_and(|key| key != name) { continue; }
        for (page, state, words) in [
            (OFFICE_PAGE, "idle", vec!["记一条待办", "Ctrl", "空格"]), (OFFICE_PAGE, "hover", vec!["记一条待办", "Ctrl", "空格"]), (OFFICE_PAGE, "typing", vec!["明天下午三点"]),
            (TODO_PAGE, "idle", vec!["记一条待办", "添加"]), (TODO_PAGE, "hover", vec!["记一条待办"]), (TODO_PAGE, "button", vec!["添加"]), (TODO_PAGE, "typing", vec!["回车保存"]),
        ] {
            let mut h = office();
            h.app.settings.skin = skin;
            h.app.notice = None;
            h.app.alerts.clear();
            h.app.show_page(page);
            h.app.hold_open = true;
            if state == "typing" { if page == OFFICE_PAGE { h.app.office_quick(); } else { h.app.adding = true; } }
            let canvas = h.window();
            let (w, height) = (canvas.width().ceil(), canvas.height().ceil());
            let win = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, height));
            let mut raster = crate::preview_raster::Raster::new((w * 2.0) as usize, (height * 2.0) as usize);
            let mut output = None;
            let mut target: Option<Pos2> = None;
            for frame in 0..75 {
                h.t += 1.0 / 60.0;
                #[allow(unused_mut)]
                let mut env = Env { t: h.t, clock: "09:41:00".into(), today: TODAY.into(), date: "10月28日 周三".into(), cursor: target, ..Default::default() };
                #[cfg(all(windows, feature = "sdk-material"))]
                if glass { env.material_active = true; env.material_appearance = crate::material::Appearance { glass_foreground: true, ready: true, ..Default::default() }; }
                let raw = egui::RawInput { screen_rect: Some(win), time: Some(h.t), focused: true, events: target.map(egui::Event::PointerMoved).into_iter().collect(),
                    viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
                let out = h.ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| { h.app.frame(ui, win, &env); }); });
                raster.update_textures(&out.textures_delta);
                raster.free_textures(&out.textures_delta);
                h.shapes = out.shapes.clone();
                if frame == 50 && matches!(state, "hover" | "button") { target = Some(text_at(&h, words[0])); }
                output = Some(out);
            }
            let output = output.unwrap();
            let ppp = output.pixels_per_point;
            let prims = h.ctx.tessellate(output.shapes, ppp);
            for (desk, shade) in [("dark", [0.08, 0.09, 0.11, 1.0]), ("light", [0.86, 0.88, 0.9, 1.0])] {
                raster.buf.fill(shade);
                raster.draw(&prims, ppp);
                for word in &words {
                    let rect = h.shapes.iter().rev().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text().starts_with(word) => Some(t.visual_bounding_rect()), _ => None })
                        .unwrap_or_else(|| panic!("{name} {page} {state} 缺少 {word}"));
                    let mut seen = Vec::new();
                    for y in (rect.top() * ppp) as usize..(rect.bottom() * ppp) as usize { for x in (rect.left() * ppp) as usize..(rect.right() * ppp) as usize {
                        let p = raster.buf[y * (w * 2.0) as usize + x];
                        seen.push([p[0].min(1.0), p[1].min(1.0), p[2].min(1.0)]);
                    } }
                    // 文字只占一小半，中间那个亮度就是底色。
                    seen.sort_by(|a, b| crate::glass::rel_luminance(*a).total_cmp(&crate::glass::rel_luminance(*b)));
                    let ground = seen[seen.len() / 2];
                    let ratio = crate::glass::contrast(seen[seen.len() / 100], ground).max(crate::glass::contrast(seen[seen.len() * 99 / 100], ground));
                    println!("{name} {} {state} {desk} {word} {ratio:.1}", if page == OFFICE_PAGE { "工作台" } else { "待办" });
                    if ratio < 4.5 { failed.push(format!("{name} {page} {state} {desk} {word} {ratio:.1}")); }
                }
                if let Some(dest) = dest.as_ref().filter(|_| (state == "hover" || state == "button") && (desk == "light" || !skin.is_lens())) {
                    std::fs::create_dir_all(dest).unwrap();
                    let mut rgba = Vec::new();
                    raster.to_rgba8(&mut rgba);
                    image::RgbaImage::from_raw((w * 2.0) as u32, (height * 2.0) as u32, rgba).unwrap().save(dest.join(format!("hint-{name}-{page}-{state}.png"))).unwrap();
                }
            }
        }
    }
    assert!(failed.is_empty(), "看不清：{failed:#?}");
}

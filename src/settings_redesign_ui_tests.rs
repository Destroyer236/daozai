use super::*;

#[cfg(windows)]
#[test]
fn settings_hidden_icons_stays_available_when_the_island_passes_through_clicks() {
    use crate::wechat::HiddenIconsError;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    fn open() -> Result<(), HiddenIconsError> {
        OPENS.fetch_add(1, Ordering::SeqCst);
        Err(HiddenIconsError::ButtonUnavailable)
    }

    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = H::new();
    h.app.settings.minimal = true;
    for _ in 0..90 { side_frame_with(&mut h, None); }
    assert!(side_frame_with(&mut h, None).click_through);

    h.app.open_settings();
    h.ctx.set_embed_viewports(false);
    h.ctx.data_mut(|data| data.insert_temp(egui::Id::new("windows-hidden-icons-test-action"),
        open as fn() -> Result<(), HiddenIconsError>));
    let output = std::sync::Arc::new(Mutex::new(None));
    let input = std::sync::Arc::new(Mutex::new(Vec::new()));
    let captured = output.clone();
    let next_input = input.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let raw = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 450.0))),
            viewports: std::iter::once((id, egui::ViewportInfo::default())).collect(),
            events: std::mem::take(&mut *next_input.lock().unwrap()),
            ..Default::default()
        };
        *captured.lock().unwrap() = Some(ctx.run(raw, |ctx| (viewport.viewport_ui_cb)(ctx)));
    });
    let frame = |h: &mut H| {
        let _ = h.ctx.run(Default::default(), |ctx| h.app.settings_ui(ctx, false));
        output.lock().unwrap().take().unwrap()
    };
    let _ = frame(&mut h);
    let first = frame(&mut h);
    let title = crate::tr!("系统托盘", "System tray");
    assert!(first.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == title)));
    assert!(!h.app.settings.show_tray_shortcut);
    let toggle = crate::tr!("在岛上显示托盘按钮", "Show tray button on the island");
    let row_y = first.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(t) if t.galley.text() == toggle => Some(t.visual_bounding_rect().center().y),
        _ => None,
    }).expect("设置页应显示托盘入口的开关");
    let switch = first.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Rect(r) if (r.rect.size()-egui::vec2(34.0,20.0)).length()<0.1
            && (r.rect.center().y-row_y).abs()<8.0 => Some(r.rect.center()),
        _ => None,
    }).expect("托盘开关应与标题对齐");
    let label = crate::tr!("显示隐藏的图标", "Show hidden icons");
    let pos = first.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(t) if t.galley.text() == label
            && shape.clip_rect.contains_rect(t.visual_bounding_rect()) => Some(t.visual_bounding_rect().center()),
        _ => None,
    }).expect("设置首页应显示隐藏图标按钮");
    let click = |h: &mut H, pos| {
        for pressed in [true, false] {
            *input.lock().unwrap() = vec![egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }];
            let _ = frame(h);
        }
    };
    for expected in [true, false] {
        click(&mut h, switch);
        assert_eq!(h.app.settings.show_tray_shortcut, expected);
        assert_eq!(crate::model::Settings::load().show_tray_shortcut, expected);
    }
    click(&mut h, pos);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let hint = crate::tr!("找不到隐藏图标按钮。可能没有隐藏图标，或 Windows 已关闭此菜单。", "The hidden icons button could not be found. There may be no hidden icons, or Windows may have disabled the menu.");
    loop {
        let result = frame(&mut h);
        if result.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == hint)) { break; }
        assert!(std::time::Instant::now() < until, "设置窗口应显示原生入口返回的提示");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(OPENS.load(Ordering::SeqCst), 1);
    assert!(h.app.settings.minimal);
}

#[cfg(windows)]
#[test]
fn island_hidden_icons_keeps_clear_of_other_header_controls() {
    use crate::model::{Dock, IslandShape, Skin};
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rect = |h: &H, name| h.ctx.read_response(egui::Id::new(("card", true, name))).map(|r| r.interact_rect);
    for (dock, shape) in [(Dock::Top, IslandShape::Notch), (Dock::Left, IslandShape::Pill), (Dock::Right, IslandShape::Notch)] {
        let mut h = H::new();
        h.app.settings.dock = dock;
        h.app.settings.island_shape = shape;
        h.app.show_page(crate::app::SHELF_PAGE);
        for _ in 0..48 { frame_control_draw(&mut h, None, vec![]); }
        assert!(rect(&h, "page-settings").is_some());
        assert!(rect(&h, "system-tray").is_none());

        h.app.settings.show_tray_shortcut = true;
        for playing in [false, true] {
            if playing {
                h.media = crate::smtc::NowPlaying { title: "测试曲目".into(), artist: "测试歌手".into(),
                    playing: true, ..Default::default() };
            }
            for skin in [Skin::Classic, Skin::Cream, Skin::GlassLight, Skin::GlassDark, Skin::Fluid] {
                h.app.settings.skin = skin;
                for _ in 0..4 { frame_control_draw(&mut h, None, vec![]); }
                let tray = rect(&h, "system-tray").unwrap_or_else(|| panic!("{dock:?} {skin:?} 未显示托盘按钮"));
                assert!((tray.size()-egui::vec2(26.0,28.0)).length()<0.1);
                for name in ["page-settings", "hold-open", "shelf-add", "header-music"] {
                    if let Some(control) = rect(&h, name) {
                        assert!(!tray.intersects(control), "{dock:?} {skin:?} 托盘和 {name} 的点击区重叠");
                    }
                }
            }
        }
        h.app.settings.show_tray_shortcut = false;
        for _ in 0..3 { frame_control_draw(&mut h, None, vec![]); }
        assert!(rect(&h, "system-tray").is_none());
    }
}

#[cfg(windows)]
#[test]
fn island_hidden_icons_button_opens_through_the_shared_action_and_reports_failure() {
    use crate::wechat::HiddenIconsError;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    fn open() -> Result<(), HiddenIconsError> {
        OPENS.fetch_add(1, Ordering::SeqCst);
        Err(HiddenIconsError::TaskbarUnavailable)
    }

    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = H::new();
    h.app.settings.show_tray_shortcut = true;
    h.ctx.data_mut(|data| data.insert_temp(egui::Id::new("windows-hidden-icons-test-action"),
        open as fn() -> Result<(), HiddenIconsError>));
    let id = egui::Id::new(("card", true, "system-tray"));
    for _ in 0..6 { frame_control_draw(&mut h, None, vec![]); }
    assert!(h.ctx.read_response(id).is_none(), "收起时不显示入口");
    h.app.show_page(crate::app::MUSIC_PAGE);
    for _ in 0..48 { frame_control_draw(&mut h, None, vec![]); }
    let pos = h.ctx.read_response(id).expect("展开后应显示托盘按钮").interact_rect.center();
    for pressed in [true, false] {
        frame_control_draw(&mut h, Some(pos), vec![egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
    }

    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let hint = crate::tr!("暂时无法打开托盘，请重试", "Could not open the tray. Try again.");
    loop {
        frame_control_draw(&mut h, Some(pos), vec![]);
        if h.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == hint)) {break;}
        assert!(std::time::Instant::now() < until, "岛上应显示打开失败的提示");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(OPENS.load(Ordering::SeqCst), 1);
}

#[cfg(windows)]
#[test]
fn click_through_settings_restore_the_switch_and_key_after_restart() {
    use crate::model::Settings;

    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut h = H::new();
    let path = crate::model::config_dir().join("settings.txt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "pet=0\n").unwrap();
    assert_eq!(Settings::load().mouse_passthrough_key.name(), "Alt");
    std::fs::write(&path, "mouse_passthrough_key=unknown\n").unwrap();
    assert_eq!(Settings::load().mouse_passthrough_key.name(), "Alt");

    h.app.settings_tab = 0;
    h.app.open_settings();
    h.ctx.set_embed_viewports(false);
    let output = std::sync::Arc::new(Mutex::new(None));
    let capture = output.clone();
    let events = std::sync::Arc::new(Mutex::new(Vec::new()));
    let input = events.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let raw = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 450.0))),
            viewports: std::iter::once((id, egui::ViewportInfo::default())).collect(),
            events: std::mem::take(&mut *input.lock().unwrap()),
            ..Default::default()
        };
        *capture.lock().unwrap() = Some(ctx.run(raw, |ctx| (viewport.viewport_ui_cb)(ctx)));
    });
    let frame = |h: &mut H| {
        let _ = h.ctx.run(Default::default(), |ctx| h.app.settings_ui(ctx, false));
        output.lock().unwrap().take().unwrap()
    };
    let visible_label = |frame: &egui::FullOutput, text: &str| {
        frame.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == text
                && shape.clip_rect.contains_rect(t.visual_bounding_rect()) => Some(t.visual_bounding_rect().center()),
            _ => None,
        })
    };
    let label = |frame: &egui::FullOutput, text: &str| {
        visible_label(frame, text).unwrap_or_else(|| panic!("通用设置里找不到 {text}"))
    };
    let click = |h: &mut H, pos| {
        for pressed in [true, false] {
            *events.lock().unwrap() = vec![egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }];
            let _ = frame(h);
        }
        frame(h)
    };
    let toggle = |frame: &egui::FullOutput| {
        let title = label(frame, crate::tr!("鼠标穿透", "Mouse click-through"));
        frame.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if (r.rect.width() - crate::extras::SETTINGS_SWITCH_W).abs() < 0.5
                && (r.rect.height() - 20.0).abs() < 0.5
                && r.rect.center().x > title.x && (r.rect.center().y - title.y).abs() < 24.0
                && shape.clip_rect.contains_rect(r.rect) => Some(r.rect.center()),
            _ => None,
        }).expect("鼠标穿透开关应出现在通用设置")
    };
    let _ = frame(&mut h);
    let mut general = frame(&mut h);
    for _ in 0..16 {
        let title = crate::tr!("鼠标穿透", "Mouse click-through");
        if visible_label(&general, title).is_some_and(|pos| pos.y < 330.0) { break; }
        *events.lock().unwrap() = vec![
            egui::Event::PointerMoved(egui::pos2(480.0, 300.0)),
            egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -85.0), modifiers: egui::Modifiers::NONE },
        ];
        general = frame(&mut h);
    }
    general = frame(&mut h);
    let restart = || App::new(&egui::Context::default(), Options { fetch_lyrics: false, pet_idle: 1e9 });
    assert!(h.app.active_mouse_passthrough_key().is_none());
    let enabled = click(&mut h, toggle(&general));
    assert_eq!(h.app.active_mouse_passthrough_key().map(|key| key.name()), Some("Alt"));
    assert_eq!(restart().active_mouse_passthrough_key().map(|key| key.name()), Some("Alt"));
    let choices = click(&mut h, label(&enabled, "Alt"));
    let changed = click(&mut h, label(&choices, "Ctrl"));
    assert_eq!(h.app.active_mouse_passthrough_key().map(|key| key.name()), Some("Ctrl"));

    assert_eq!(restart().active_mouse_passthrough_key().map(|key| key.name()), Some("Ctrl"));

    let _ = click(&mut h, toggle(&changed));
    assert!(h.app.active_mouse_passthrough_key().is_none());
    let restarted = restart();
    assert!(restarted.active_mouse_passthrough_key().is_none());
    assert_eq!(restarted.settings.mouse_passthrough_key.name(), "Ctrl");
}

#[test]
fn interface_language_switches_and_survives_restart() {
    use crate::locale::Language;
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = H::new();
    let path = crate::model::config_dir().join("settings.txt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "pet=0\n").unwrap();
    assert_eq!(crate::model::Settings::load().language, Language::Chinese);
    std::fs::write(&path, "language=unknown\n").unwrap();
    assert_eq!(crate::model::Settings::load().language, Language::Chinese);

    h.app.alert("待办到时间了", "阅读邮件", crate::app::TODO_PAGE, false);
    let reminder = h.app.history.front().unwrap().clone();
    let external = crate::extras::Alert {
        source: crate::extras::AlertSource::External("test.app".into()),
        ..reminder.clone()
    };
    assert_eq!(reminder.display_title(), "待办到时间了");
    h.app.open_settings();
    h.ctx.set_embed_viewports(false);
    let output = std::sync::Arc::new(Mutex::new(None));
    let capture = output.clone();
    let events = std::sync::Arc::new(Mutex::new(Vec::new()));
    let input = events.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let raw = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 450.0))),
            viewports: std::iter::once((id, egui::ViewportInfo::default())).collect(),
            events: std::mem::take(&mut *input.lock().unwrap()),
            ..Default::default()
        };
        *capture.lock().unwrap() = Some(ctx.run(raw, |ctx| (viewport.viewport_ui_cb)(ctx)));
    });
    let frame = |h: &mut H| {
        let _ = h.ctx.run(Default::default(), |ctx| h.app.settings_ui(ctx, false));
        output.lock().unwrap().take().unwrap()
    };
    let label = |frame: &egui::FullOutput, text: &str| {
        frame.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == text
                && shape.clip_rect.contains_rect(t.visual_bounding_rect()) => Some(t.visual_bounding_rect().center()),
            _ => None,
        })
    };
    let _ = frame(&mut h);
    let chinese = frame(&mut h);
    assert!(label(&chinese, "界面语言").is_some());
    let click = |h: &mut H, pos| {
        for pressed in [true, false] {
            *events.lock().unwrap() = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ];
            let _ = frame(h);
        }
        frame(h)
    };
    let english = click(&mut h, label(&chinese, "English").unwrap());
    assert!(label(&english, "Language").is_some());
    assert!(label(&english, "General").is_some());
    assert_eq!(h.app.navigation_page_name(crate::app::MUSIC_PAGE), "Music");
    assert_eq!(reminder.display_title(), "Task Due");
    assert_eq!(reminder.display_body(), "阅读邮件");
    assert_eq!(external.display_title(), "待办到时间了");
    assert_eq!(external.display_body(), "阅读邮件");
    assert_eq!(crate::model::Settings::load().language, Language::English);
    let restarted = App::new(&egui::Context::default(), Options { fetch_lyrics: false, pet_idle: 1e9 });
    assert_eq!(restarted.navigation_page_name(crate::app::MUSIC_PAGE), "Music");

    let chinese = click(&mut h, label(&english, "简体中文").unwrap());
    assert!(label(&chinese, "界面语言").is_some());
    assert_eq!(reminder.display_title(), "待办到时间了");
    assert_eq!(crate::model::Settings::load().language, Language::Chinese);
}

/// 旧版「新邮件提醒」关着的用户：升级后邮箱模块关闭，内部开关恢复为开，不会突然开始收信。
#[test]
fn merged_mail_switch_migrates_old_off_to_module_off(){
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());let mut h=H::new();h.frame(vec![]);
    h.app.settings.visible_pages[crate::app::MAIL_PAGE]=true;h.app.settings.mail_enabled=false;
    assert!(!h.app.mail_active());
    h.app.migrate_merged_switches();
    assert!(!h.app.settings.visible_pages[crate::app::MAIL_PAGE],"旧的新邮件提醒关闭，迁移为邮箱模块关闭");
    assert!(h.app.settings.mail_enabled,"内部开关恢复为开，以后只由模块开关控制");
    assert!(!h.app.mail_active(),"迁移前后都不收信");
    assert!(crate::model::Settings::load().mail_enabled,"迁移结果要保存");
    h.app.set_page_visible(crate::app::MAIL_PAGE,true);
    assert!(h.app.mail_active(),"重新打开模块即恢复收信，不再需要第二个开关");
}

#[test]
fn merged_quota_switch_migrates_old_off_to_module_off(){
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());let mut h=H::new();h.frame(vec![]);
    h.app.settings.visible_pages[crate::app::QUOTA_PAGE]=true;h.app.quota.config.enabled=false;
    h.app.migrate_merged_switches();
    assert!(!h.app.settings.visible_pages[crate::app::QUOTA_PAGE]);
    assert!(h.app.quota.config.enabled);
    assert!(!h.app.quota_active());
}

/// 已经开着的用户不受影响。
#[test]
fn merged_switches_keep_enabled_users_unchanged(){
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());let mut h=H::new();h.frame(vec![]);
    let pages=h.app.settings.visible_pages;
    h.app.settings.mail_enabled=true;h.app.quota.config.enabled=true;
    h.app.migrate_merged_switches();
    assert_eq!(h.app.settings.visible_pages,pages);
    assert!(h.app.settings.mail_enabled && h.app.quota.config.enabled);
}

/// 只剩邮箱一个页面时模块关不掉：保持原来的“页面在、不收信”，不改变行为。
#[test]
fn merged_mail_switch_keeps_last_page_behavior(){
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());let mut h=H::new();h.frame(vec![]);
h.app.settings.visible_pages.fill(false);h.app.settings.visible_pages[crate::app::MAIL_PAGE]=true;
    h.app.settings.mail_enabled=false;
    h.app.migrate_merged_switches();
    assert!(h.app.settings.visible_pages[crate::app::MAIL_PAGE]);
    assert!(!h.app.settings.mail_enabled,"关不掉模块时保留旧的内部开关");
    assert!(!h.app.mail_active());
}

/// 旧的分页序号（岛上入口、更新提示等按序号跳转）仍能打开合并后的页面，每个序号只属于一个侧栏项。
#[test]
fn settings_old_tab_numbers_open_merged_pages(){
    use crate::extras::settings_tab_group_for_tests as group;
    assert_eq!(group(2),"专注与健康");assert_eq!(group(3),"专注与健康");
    assert_eq!(group(4),"待办与置物");assert_eq!(group(5),"待办与置物");
    assert_eq!(group(6),"消息提醒");assert_eq!(group(7),"邮箱");assert_eq!(group(8),"日程");
    assert_eq!(group(0),"通用");assert_eq!(group(13),"外观");assert_eq!(group(14),"位置");
    assert_eq!(group(10),"页面管理");assert_eq!(group(9),"关于");
    assert_eq!(group(19),"时光岛");
}

/// 每个分页都能正常绘制（含功能关闭时的提示），不会因为挪动布局而崩溃。
#[test]
fn settings_every_tab_renders_with_modules_on_and_off(){
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    for on in [true,false] {
        let mut h=H::new();h.app.open_settings();h.ctx.set_embed_viewports(true);
        if !on {for page in 0..crate::app::PAGE_NAMES.len() {if page!=crate::app::MUSIC_PAGE {h.app.settings.visible_pages[page]=false;}}}
        if on {h.app.set_page_visible(crate::app::PERFORMANCE_PAGE,true);}
        for tab in (0..=16).chain([crate::extras::SETTINGS_TAB_TIME_ISLAND,crate::extras::SETTINGS_TAB_TWOFA]) {
            h.app.settings_tab=tab;
            for _ in 0..2 {let _=h.ctx.run(egui::RawInput::default(),|ctx|h.app.settings_ui(ctx,false));}
            assert_eq!(h.app.settings_tab,tab,"绘制分页 {tab} 不应自行跳转");
        }
    }
}

/// 最小窗口保留清晰的行距，滚到底部可进入靠后的功能，页脚始终可见。
#[test]
fn settings_sidebar_keeps_about_visible_at_minimum_height() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    let about = ui.text("关于", true).unwrap();
    let general = ui.text("通用", true).unwrap();
    ui.frame(vec![egui::Event::PointerMoved(general)]);
    ui.frame(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -480.0), modifiers: egui::Modifiers::NONE,
    }]);
    for _ in 0..30 { ui.frame(vec![]); }
    ui.capture("sidebar-scrolled.png");
    assert_eq!(ui.text("关于", true), Some(about));
    #[cfg(feature="sdk-js")]
    assert!(ui.text("插件", true).unwrap().y < about.y);
    assert!(ui.text("天气", true).is_some());
    let time = ui.text("时光岛", true).unwrap();
    ui.click_at(time);
    assert_eq!(ui.h.app.settings_tab, crate::extras::SETTINGS_TAB_TIME_ISLAND);
}

#[test]
fn settings_sidebar_keeps_icons_separated_when_resized() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for size in [[929,750], [690,560], [600,450]] {
        let mut ui = SettingsSearchUi::at_size(crate::locale::Language::Chinese, crate::settings_theme::SettingsTheme::Dark, size);
        ui.capture(&format!("sidebar-{}.png", size[1]));
        let icons = ui.search_icons();
        let icon = |name| {
            let y = ui.text(name, true).unwrap().y;
            icons.iter().find(|r| r.top() <= y && y <= r.bottom()).unwrap_or_else(|| panic!("缺少 {name} 图标"))
        };
        for (first, second) in [("通用","外观"), ("音乐","专注与健康"), ("专注与健康","待办与置物")] {
            let gap = icon(second).top() - icon(first).bottom();
            assert!(gap >= 6.0, "{size:?} {first} 与 {second} 的图标间距只有 {gap}");
        }
        assert!(ui.text("关于", true).is_some());
    }
}

#[test]
fn settings_redraw_reuses_unchanged_lists_without_saving_external_updates() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    ui.h.app.settings.save();
    let original = crate::model::Settings::load().ignored_mail_events;
    ui.h.app.settings.ignored_mail_events = (0..128).map(|i| format!("测试日程-{i}")).collect();
    ui.frame(vec![]);
    let first = ui.h.app.settings_snapshot.as_deref().unwrap().ignored_mail_events.as_ptr();
    for _ in 0..8 {
        ui.frame(vec![]);
        let snapshot = ui.h.app.settings_snapshot.as_deref().unwrap();
        assert_eq!(snapshot.ignored_mail_events.as_ptr(), first);
        assert_eq!(snapshot.ignored_mail_events, ui.h.app.settings.ignored_mail_events);
    }
    assert_eq!(crate::model::Settings::load().ignored_mail_events, original);
    ui.h.app.settings_open = false;
    ui.frame(vec![]);
    assert!(ui.h.app.settings_snapshot.is_none());
}

struct SettingsSearchUi {
    h: H,
    size: [u32; 2],
    scale: f32,
    rendered_scale: f32,
    ime: Option<egui::output::IMEOutput>,
    preview: Option<(std::path::PathBuf, crate::preview_raster::Raster)>,
}

impl SettingsSearchUi {
    fn new(language: crate::locale::Language) -> Self {
        let theme = if language == crate::locale::Language::English {
            crate::settings_theme::SettingsTheme::Dark
        } else {
            crate::settings_theme::SettingsTheme::Light
        };
        Self::at_size(language, theme, [600, 450])
    }

    fn at_size(language: crate::locale::Language, theme: crate::settings_theme::SettingsTheme, size: [u32; 2]) -> Self {
        let mut h = H::new();
        crate::locale::set(language);
        h.app.settings.language = language;
        h.app.settings.settings_theme = theme;
        h.app.open_settings();
        h.ctx.set_embed_viewports(false);
        let preview = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW").map(|path| {
            (path.into(), crate::preview_raster::Raster::new(size[0] as usize, size[1] as usize))
        });
        let mut ui = Self { h, size, scale: 1.0, rendered_scale: 1.0, ime: None, preview };
        for _ in 0..3 { ui.frame(vec![]); }
        ui
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.h.t += 1.0 / 60.0;
        let time = self.h.t;
        let size = self.size;
        let scale = self.scale;
        let output = std::sync::Arc::new(Mutex::new(None));
        let capture = output.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let raw = egui::RawInput {
                time: Some(time), viewport_id: id, events: events.clone(),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32))),
                viewports: std::iter::once((id, egui::ViewportInfo {
                    native_pixels_per_point: Some(scale), ..Default::default()
                })).collect(),
                ..Default::default()
            };
            *capture.lock().unwrap() = Some(ctx.run(raw, |ctx| (viewport.viewport_ui_cb)(ctx)));
        });
        let root = self.h.ctx.run(egui::RawInput { time: Some(time), ..Default::default() },
            |ctx| self.h.app.settings_ui(ctx, false));
        let Some(child) = output.lock().unwrap().take() else {
            assert!(!self.h.app.settings_open, "设置打开时应绘制子视口");
            self.ime = None;
            self.h.shapes.clear();
            return;
        };
        if let Some((_, raster)) = &mut self.preview {
            raster.update_textures(&root.textures_delta);
            raster.update_textures(&child.textures_delta);
            raster.free_textures(&root.textures_delta);
            raster.free_textures(&child.textures_delta);
        }
        self.rendered_scale = child.pixels_per_point;
        self.ime = child.platform_output.ime;
        self.h.shapes = child.shapes;
    }

    fn text(&self, label: &str, sidebar: bool) -> Option<Pos2> {
        self.text_where(label, |pos| (pos.x < 180.0) == sidebar)
    }

    fn text_where(&self, label: &str, visible: impl Fn(Pos2) -> bool) -> Option<Pos2> {
        self.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                let rect = text.visual_bounding_rect();
                (visible(rect.center()) && shape.clip_rect.contains_rect(rect))
                    .then_some(rect.center())
            }
            _ => None,
        })
    }

    fn click(&mut self, label: &str) {
        let pos = self.text(label, true).unwrap_or_else(|| panic!("侧栏未显示 {label}"));
        self.click_at(pos);
    }

    fn click_result(&mut self, label: &str) {
        let pos = self.result(label)
            .unwrap_or_else(|| panic!("搜索 {:?} 时没有结果 {label}", self.h.app.settings_search));
        self.click_at(pos);
    }

    fn result(&self, label: &str) -> Option<Pos2> {
        let search_bottom = 42.0;
        // 搜完整页名时，搜索框和结果里的文字完全相同。
        self.text_where(label, |pos| pos.x < 180.0 && pos.y > search_bottom)
    }

    fn result_with_page(&self, title: &str, page: &str) -> Pos2 {
        let pos = self.result(title).unwrap_or_else(|| panic!("结果缺少 {title}"));
        assert!(self.text_where(page, |p| p.x < 180.0 && (18.0..25.0).contains(&(p.y - pos.y))).is_some(),
            "{title} 的副文本应是 {page}");
        pos
    }

    fn sidebar_icon_texture(&self, y: f32) -> Option<egui::TextureId> {
        self.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(shape) if shape.rect.left() > 10.0 && shape.rect.right() < 45.0
                && (shape.rect.center().y - y).abs() < 3.0 => shape.brush.as_ref().map(|brush| brush.fill_texture_id),
            _ => None,
        })
    }

    fn sidebar_highlight(&self, fill: egui::Color32) -> Option<(Rect, Rect)> {
        self.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == fill && rect.rect.left() == 10.0 && rect.rect.right() <= 180.0 => {
                assert_eq!(rect.corner_radius, egui::CornerRadius::same(7));
                Some((rect.rect, shape.clip_rect))
            }
            _ => None,
        })
    }

    fn search_icons(&self) -> Vec<Rect> {
        self.h.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.brush.is_some() && r.rect.left() == 19.5 && r.rect.width() == 23.0 => Some(r.rect),
            _ => None,
        }).collect()
    }

    fn click_at(&mut self, pos: Pos2) {
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
            }]);
        }
        self.frame(vec![]);
    }

    fn click_search_clear(&mut self) {
        self.click_at(Pos2::new(156.0, 28.0));
    }

    fn search_clear_strokes(&self) -> Vec<([Pos2; 2], egui::Stroke)> {
        let center = Pos2::new(156.0, 28.0);
        self.h.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points, stroke }
                if points[0].lerp(points[1], 0.5).distance(center) < 0.01 => Some((*points,*stroke)),
            _ => None,
        }).collect()
    }

    fn type_query(&mut self, query: &str) {
        if self.h.app.settings_search.is_empty() {
            self.click(crate::tr!("搜索设置", "Search settings"));
        } else {
            self.click_search_clear();
        }
        self.frame(vec![egui::Event::Text(query.into())]);
        self.frame(vec![]);
        assert_eq!(self.h.app.settings_search, query);
    }

    fn replace_query(&mut self, query: &str) {
        self.frame(vec![egui::Event::Key {
            key: egui::Key::A, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }, egui::Event::Text(query.into())]);
        self.frame(vec![]);
        assert_eq!(self.h.app.settings_search, query);
    }

    fn capture(&mut self, name: &str) {
        if let Some((path, raster)) = &mut self.preview {
            let primitives = self.h.ctx.tessellate(self.h.shapes.clone(), 1.0);
            raster.buf.fill([0.0, 0.0, 0.0, 1.0]);
            raster.draw(&primitives, 1.0);
            let mut rgba = Vec::new();
            raster.to_rgba8(&mut rgba);
            image::save_buffer(path.join(name), &rgba, self.size[0], self.size[1], image::ColorType::Rgba8).unwrap();
        }
    }
}

#[test]
fn settings_search_prioritizes_real_pages_and_lists_their_visible_controls() {
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let page = crate::tr!("音乐", "Music");
        let island = crate::tr!("岛上歌词", "Lyrics on the Island");
        let expanded = crate::tr!("展开时显示歌词", "Lyrics in Expanded View");
        let offset = crate::tr!("时间偏移", "Timing Offset");
        for query in [page, crate::tr!("音乐", "Mus")] {
            ui.type_query(query);
            let direct = ui.result(page).unwrap();
            let controls = [island, expanded, offset].map(|label| ui.result_with_page(label, page));
            assert!(direct.y < controls[0].y && controls[0].y < controls[1].y && controls[1].y < controls[2].y);
            ui.click_result(page);
            assert_eq!(ui.h.app.settings_tab, 1);
        }
        ui.type_query(crate::tr!("专注", "Focus"));
        let merged = crate::tr!("专注与健康", "Focus & Health");
        let focus = ui.result(merged).unwrap();
        assert!(focus.y < ui.result_with_page(crate::tr!("专注", "Focus"), merged).y);
        ui.result_with_page(crate::tr!("休息", "Break"), merged);
        assert!(ui.result(crate::tr!("喝水提醒", "Hydration Alerts")).is_none());

        ui.h.app.settings.hidden_settings_pages[crate::app::WATER_PAGE] = true;
        ui.type_query(merged);
        ui.click_result(merged);
        assert_eq!(ui.h.app.settings_tab, 2);
        ui.result_with_page(crate::tr!("休息", "Break"), merged);
        assert!(ui.result(crate::tr!("喝水提醒", "Hydration Alerts")).is_none());
        ui.type_query(crate::tr!("健康", "Health"));
        assert!(ui.result(crate::tr!("未找到匹配的设置", "No matching settings")).is_some());
    }
}

#[test]
fn settings_search_selected_rows_have_native_vertical_padding() {
    use crate::locale::Language::Chinese;
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    use serde_json::json;
    let _guard = ENV_LOCK.lock().unwrap();
    let rect_json = |r: Rect| [r.left(), r.top(), r.width(), r.height()];
    let size = [1246, 888];
    let mut measurements = Vec::new();
    let mut actual = Vec::new();

    for (theme, name, selected, hover) in [
        (Light, "light", egui::Color32::from_rgb(214,221,232), egui::Color32::from_rgb(225,230,238)),
        (Dark, "dark", egui::Color32::from_rgb(43,43,46), egui::Color32::from_rgb(30,30,33)),
    ] {
        let mut ui = SettingsSearchUi::at_size(Chinese, theme, size);
        ui.click("音乐");
        ui.frame(vec![egui::Event::PointerGone]);
        let (native, native_clip) = ui.sidebar_highlight(selected).expect("原生音乐行底板");
        assert_eq!(native.height(), 32.0);
        assert!(native_clip.contains_rect(native));
        assert!(ui.sidebar_highlight(hover).is_none());
        ui.capture(&format!("settings-1246-{name}-native-music-selected.png"));
        ui.type_query("音乐");
        for (index, label, kind, content_height) in [(0, "音乐", "single", 23.0), (1, "岛上歌词", "double", 40.0)] {
            ui.click_result(label);
            ui.frame(vec![egui::Event::PointerGone]);
            ui.frame(vec![]);
            assert_eq!(ui.h.app.settings_search, "音乐");
            assert_eq!(ui.h.app.settings_tab, 1);
            assert!(ui.sidebar_highlight(hover).is_none(), "截图只显示选中态");
            let (plate, clip) = ui.sidebar_highlight(selected).expect("搜索选中底板");
            assert!(clip.contains_rect(plate), "{name} {kind} 选中圆角须完整");
            let icons = ui.search_icons();
            assert_eq!(icons.len(), 5);
            let icon = icons[index];
            let content_top = icon.top();
            assert_eq!(content_top, [51.0, 86.0][index]);
            let gap_top = content_top - plate.top();
            let gap_bottom = plate.bottom() - (content_top + content_height);
            actual.push((rect_json(plate), [gap_top, gap_bottom]));
            measurements.push(json!({
                "theme":name, "viewport":size, "row":kind, "native_music_plate":rect_json(native),
                "plate":rect_json(plate), "clip":rect_json(clip), "icon":rect_json(icon),
                "content_height":content_height, "top_padding":gap_top,"bottom_padding":gap_bottom,"radius":7,
                "selected_rgba":selected.to_array()
            }));
            ui.capture(&format!("settings-1246-{name}-{kind}-selected.png"));
        }
    }
    if let Some(path) = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW") {
        std::fs::write(std::path::PathBuf::from(path).join("settings-selection-geometry.json"),
            serde_json::to_vec_pretty(&measurements).unwrap()).unwrap();
    }
    eprintln!("settings selection geometry: {}", json!(measurements));
    let expected = [([10.0,46.5,160.0,32.0], [4.5,4.5]), ([10.0,81.5,160.0,49.0], [4.5,4.5])];
    assert_eq!(actual, [expected[0], expected[1], expected[0], expected[1]]);
}

#[test]
fn settings_search_clear_icon_is_centered_at_native_scales() {
    let _guard = ENV_LOCK.lock().unwrap();
    for (theme, ink) in [
        (crate::settings_theme::SettingsTheme::Light, 64),
        (crate::settings_theme::SettingsTheme::Dark, 213),
    ] {
        for scale in [1.0, 1.25] {
            let mut ui = SettingsSearchUi::at_size(crate::locale::Language::Chinese, theme, [600,450]);
            ui.scale = scale;
            for _ in 0..3 { ui.frame(vec![]); }
            assert_eq!(ui.rendered_scale, scale);
            assert!(ui.search_clear_strokes().is_empty());
            ui.type_query("歌词");
            let strokes = ui.search_clear_strokes();
            assert_eq!(strokes.len(), 2);
            let center = Pos2::new(156.0, 28.0);
            let mut slopes = Vec::new();
            for (ends, stroke) in strokes {
                assert_eq!(ends[0].lerp(ends[1], 0.5), center);
                assert_eq!(stroke, egui::Stroke::new(1.0, egui::Color32::from_gray(ink)));
                let axis = ends[1] - ends[0];
                assert!((axis.x.abs() - axis.y.abs()).abs() < 0.001);
                assert!((8.0..=9.0).contains(&(axis.x.abs() + stroke.width)));
                slopes.push(axis.y.is_sign_positive());
            }
            assert_ne!(slopes[0], slopes[1]);
            ui.click_at(Pos2::new(145.0, 17.0));
            assert!(ui.search_clear_strokes().is_empty());
            assert!(ui.h.app.settings_search.is_empty() && ui.ime.is_some());
        }
    }
}

impl SettingsSearchUi {
    fn advance_focus_time(&mut self, elapsed: f64) {
        use crate::settings_search_focus::Phase;
        let Phase::Animate(start) = self.h.app.settings_search_focus.expect("已定位").phase else {
            panic!("定位动画尚未开始");
        };
        self.h.t = start + elapsed - 1.0 / 60.0;
        self.frame(vec![]);
    }

    fn body_highlight(&self, color: egui::Color32) -> Option<(Rect, egui::CornerRadius, Rect)> {
        self.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.left() > 180.0 && r.rect.width() > 270.0 && r.fill == color => {
                Some((r.rect, r.corner_radius, shape.clip_rect))
            }
            _ => None,
        })
    }

    fn body_dividers(&self) -> Vec<(f32, egui::Color32)> {
        self.h.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points: [a,b], stroke } if a.x > 190.0 && b.x - a.x > 270.0
                && (a.y - b.y).abs() < 0.01 => Some((a.y,stroke.color)),
            _ => None,
        }).collect()
    }
}

#[test]
fn settings_search_locates_music_rows_and_restores_dividers() {
    use crate::locale::Language::{Chinese, English};
    use crate::settings_search_focus::{Phase, Target};
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    let _guard = ENV_LOCK.lock().unwrap();
    let mut measurements = Vec::new();
    for (language, theme, name, size, color) in [
        (Chinese, Light, "light", [690,560], egui::Color32::from_rgb(214,221,232)),
        (English, Dark, "dark", [600,450], egui::Color32::from_rgb(43,43,46)),
        (Chinese, Light, "light-1246", [1246,888], egui::Color32::from_rgb(214,221,232)),
    ] {
        let mut ui = SettingsSearchUi::at_size(language, theme, size);
        ui.h.app.settings_tab = 1;
        ui.frame(vec![]);
        let original = ui.body_dividers();
        assert_eq!(original.len(), 2);
        let before = format!("{:?}", ui.h.app.settings);
        let settings_path = crate::model::config_dir().join("settings.txt");
        let settings_on_disk = std::fs::read(&settings_path).ok();
        ui.type_query(crate::tr!("歌词", "Lyrics"));
        for (target, label, position, muted, corners) in [
            (Target::IslandLyrics, crate::tr!("岛上歌词", "Lyrics on the Island"), "first", 1, [10,10,0,0]),
            (Target::ExpandedLyrics, crate::tr!("展开时显示歌词", "Lyrics in Expanded View"), "middle", 2, [0,0,0,0]),
            (Target::LyricsOffset, crate::tr!("时间偏移", "Timing Offset"), "last", 1, [0,0,10,10]),
        ] {
            let body_before = ui.h.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.pos.x > 180.0 && t.galley.text() == label => Some(t.pos),
                _ => None,
            });
            ui.click_result(label);
            ui.frame(vec![egui::Event::PointerGone]);
            let focus = ui.h.app.settings_search_focus.expect("正文应定位");
            assert_eq!(focus.target, target);
            assert!(matches!(focus.phase, Phase::Animate(_)));
            let body_after = ui.h.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.pos.x > 180.0 && t.galley.text() == label => Some(t.pos),
                _ => None,
            });
            assert!(body_before.is_some());
            assert_eq!(body_before, body_after, "可见时不应滚动");
            if position == "middle" {
                ui.advance_focus_time(0.060);
                assert!(ui.body_highlight(color.gamma_multiply(0.5)).is_some());
                ui.capture(&format!("locate-{name}-fade-in-060ms.png"));
            }
            ui.advance_focus_time(0.150);
            let (rect, radius, clip) = ui.body_highlight(color).expect("原生选中色填满正文行");
            assert!(clip.contains_rect(rect));
            assert_eq!([radius.nw,radius.ne,radius.sw,radius.se], corners);
            let peak = ui.body_dividers();
            assert_eq!(peak.iter().map(|p| p.0).collect::<Vec<_>>(), original.iter().map(|p| p.0).collect::<Vec<_>>());
            assert_eq!(peak.iter().filter(|(_, c)| c.a() == 0).count(), muted);
            if size == [1246,888] && position == "first" {
                assert_eq!(rect.top(), 152.0);
                assert!((original[0].0 - 213.0).abs() < 1.0);
                assert!(rect.bottom() >= original[0].0 + 0.5);
            }
            if position == "last" {
                assert!(ui.h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                    if (t.galley.text().starts_with("歌词和歌声") || t.galley.text().starts_with("Use positive values"))
                        && rect.contains_rect(t.visual_bounding_rect()))), "末项必须包含尾随说明");
            }
            measurements.push(serde_json::json!({
                "theme":name,"viewport":size,"row":position,"rect":[rect.left(),rect.top(),rect.width(),rect.height()],
                "radius":corners,"selected_rgba":color.to_array(),"dividers":peak.iter().map(|(y,c)| (*y,c.to_array())).collect::<Vec<_>>()
            }));
            ui.capture(&format!("locate-{name}-{position}-peak.png"));
            if position == "middle" {
                ui.advance_focus_time(1.070);
                assert!(ui.body_highlight(color.gamma_multiply(0.5)).is_some());
                ui.capture(&format!("locate-{name}-fade-out-1070ms.png"));
            }
            ui.advance_focus_time(1.590);
            assert!(ui.h.app.settings_search_focus.is_none());
            assert_eq!(ui.body_dividers(), original);
            assert!(ui.body_highlight(color).is_none());
            ui.capture(&format!("locate-{name}-{position}-restored.png"));
        }
        assert_eq!(before, format!("{:?}", ui.h.app.settings));
        assert_eq!(std::fs::read(&settings_path).ok(), settings_on_disk);
        if size == [1246,888] && ui.preview.is_some() {
            ui.capture("locate-motion-00.png");
            ui.click_result("岛上歌词");
            ui.frame(vec![egui::Event::PointerGone]);
            let mut timeline = vec![serde_json::json!({"frame":"locate-motion-00.png","phase":"before-click"})];
            for index in 1..=19 {
                let name = format!("locate-motion-{index:02}.png");
                let elapsed = index as f64 / 12.0;
                ui.advance_focus_time(elapsed);
                ui.capture(&name);
                timeline.push(serde_json::json!({"frame":name,"seconds_after_arrival":elapsed}));
            }
            assert!(ui.h.app.settings_search_focus.is_none());
            let (path, _) = ui.preview.as_ref().unwrap();
            std::fs::write(path.join("location-motion-timestamps.json"),
                serde_json::to_vec_pretty(&timeline).unwrap()).unwrap();
        }
    }
    if let Some(path) = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW") {
        std::fs::write(std::path::PathBuf::from(path).join("location-geometry.json"),
            serde_json::to_vec_pretty(&measurements).unwrap()).unwrap();
    }
}

#[test]
fn settings_search_scrolls_to_controls_and_replays_or_cancels_highlight() {
    use crate::settings_search_focus::{Phase, Target};
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    assert!(ui.text("展开速度", false).is_none());
    ui.type_query("展开速度");
    ui.click_result("展开速度");
    for _ in 0..3 { ui.frame(vec![]); }
    assert!(ui.text("展开速度", false).is_some());
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::ExpandSpeed);
    ui.advance_focus_time(0.150);
    let ink = egui::Color32::from_rgb(214,221,232);
    let (rect, radius, clip) = ui.body_highlight(ink).expect("展开速度整卡选中");
    assert!(clip.contains_rect(rect) && clip.bottom() - rect.bottom() >= 4.0);
    assert_eq!(radius, egui::CornerRadius::same(10));
    ui.capture("locate-light-long-page-peak.png");
    for _ in 0..6 {
        ui.frame(vec![egui::Event::PointerMoved(Pos2::new(400.0, 200.0)),
            egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 500.0), modifiers: egui::Modifiers::NONE }]);
    }
    for _ in 0..15 { ui.frame(vec![]); }
    assert!(ui.text("展开速度", false).is_none(), "手动滚动不能被抢回");

    ui.type_query("验证码隐藏");
    ui.click_result("验证码隐藏");
    for _ in 0..3 { ui.frame(vec![]); }
    assert_eq!(ui.h.app.settings_tab, 7);
    assert!(ui.text("验证码隐藏", false).is_some(), "自动展开高级区");
    let state = ui.h.app.settings_search_focus.unwrap();
    assert_eq!(state.target, Target::HideCodes);
    ui.advance_focus_time(0.150);
    let (rect, _, clip) = ui.body_highlight(ink).expect("验证码隐藏整行选中");
    assert!(clip.contains_rect(rect) && clip.bottom() - rect.bottom() >= 4.0);
    ui.capture("locate-light-mail-advanced-peak.png");
    ui.click_result("验证码隐藏");
    let replay = ui.h.app.settings_search_focus.unwrap();
    assert!(matches!((state.phase, replay.phase), (Phase::Animate(a), Phase::Animate(b)) if b > a));
    ui.type_query("歌词");
    ui.click_result("展开时显示歌词");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::ExpandedLyrics);
    ui.click_result("时间偏移");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::LyricsOffset);
    ui.type_query("音乐");
    ui.click_result("音乐");
    assert!(ui.h.app.settings_search_focus.is_none(), "页面直达不闪动控件");
    ui.type_query("主题");
    ui.click_result("皮肤");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::Skin);
    ui.click_result("主题");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::Theme);
    ui.h.app.settings_open = false;
    ui.frame(vec![]);
    assert!(ui.h.app.settings_search_focus.is_none());
}

#[test]
fn settings_search_english_words_match_starts_without_internal_fragments() {
    use crate::locale::Language::{Chinese, English};
    use serde_json::json;
    let _guard = ENV_LOCK.lock().unwrap();
    let mut samples = Vec::new();
    let mut failures = Vec::new();
    for (language, locale, cases) in [
        (English, "en", &[
            ("AI", &[("AI Usage", None)][..], &[][..]),
            ("Light", &[("Theme", Some("General"))][..], &[][..]),
            ("cal", &[("Calendar", None)][..], &["Vertical"][..]),
            ("key", &[("Click-through key", Some("General"))][..], &["Mouse click-through"][..]),
            ("Chat", &[("WeChat", Some("Notifications"))][..], &[][..]),
            ("WeChat", &[("WeChat", Some("Notifications"))][..], &[][..]),
            ("lyrics", &[("Lyrics on the Island", Some("Music")), ("Lyrics in Expanded View", Some("Music")),
                ("Timing Offset", Some("Music"))][..], &[][..]),
            ("auto sync", &[("Auto Sync", Some("Calendar")), ("Auto Sync Tasks", Some("Tasks & Shelf"))][..], &[][..]),
            ("A I Usage", &[("AI Usage", None)][..], &[][..]),
        ][..]),
        (Chinese, "zh-CN", &[
            ("音乐 歌词", &[("岛上歌词", Some("音乐")), ("展开时显示歌词", Some("音乐")), ("时间偏移", Some("音乐"))][..], &[][..]),
            ("暗色模式", &[("主题", Some("通用"))][..], &[][..]),
            ("时区", &[("时区", Some("通用"))][..], &[][..]),
            ("12 小时", &[("时间制式", Some("通用"))][..], &[][..]),
            ("24 小时", &[("时间制式", Some("通用"))][..], &[][..]),
            ("12小时制", &[("时间制式", Some("通用"))][..], &[][..]),
            ("24 小时制", &[("时间制式", Some("通用"))][..], &[][..]),
            ("二维", &[][..], &[][..]),
        ][..]),
    ] {
        let mut ui = SettingsSearchUi::new(language);
        for &(query, expected, absent) in cases {
            if query == "cal" {
                // Vertical is only available with a side dock.
                ui.h.app.settings.dock = crate::model::Dock::Left;
                assert!(ui.h.app.settings_search_result_order_for_test("Vertical")
                    .contains(&("Vertical".into(), Some("Position"))));
            }
            let rows = ui.h.app.settings_search_result_order_for_test(query);
            let seen: Vec<_> = rows.iter().map(|(name, page)| (name.as_str(), *page)).collect();
            let correct = if absent.is_empty() { seen == expected } else {
                seen.starts_with(expected) && !seen.iter().any(|(name, _)| absent.contains(name))
            };
            if !correct { failures.push(format!("{query}: {seen:?}")); }
            samples.push(json!({"locale":locale,"query":query,"candidates":rows}));
            if locale == "en" && matches!(query, "AI" | "Light" | "cal") {
                ui.type_query(query);
                ui.capture(&format!("settings-word-boundary-en-{}.png",query.to_ascii_lowercase()));
            }
        }
    }
    if let Some(path) = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW") {
        std::fs::write(std::path::PathBuf::from(path).join("word-boundary-candidate-order.json"),
            serde_json::to_vec_pretty(&samples).unwrap()).unwrap();
    }
    eprintln!("settings word-boundary candidates: {}", json!(samples));
    assert!(failures.is_empty(), "候选不符：{failures:?}");
}


#[cfg(windows)]
#[test]
fn settings_search_v077_keywords_and_module_visibility() {
    use crate::app::{SHELF_PAGE, TIME_ISLAND_PAGE};
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    let mut samples = Vec::new();
    let mut differences = Vec::new();

    for (language, locale, page, shortcut, cases) in [
        (Chinese, "zh-CN", "时光岛", "快捷入口", &[
            ("时光岛", &[("时光岛", None), ("快捷入口", Some("时光岛"))][..]),
            ("快捷入口", &[("快捷入口", Some("时光岛"))][..]),
            ("翻译", &[("服务地址", Some("待办与置物"))][..]),
            ("润色", &[("服务地址", Some("待办与置物"))][..]),
            ("自备 API", &[("服务地址", Some("待办与置物"))][..]),
            ("模型", &[("模型", Some("待办与置物"))][..]),
            ("API 密钥", &[("API 密钥", Some("待办与置物"))][..]),
            ("保存 API", &[][..]),
            ("清除配置", &[][..]),
            ("音乐 歌词", &[("岛上歌词", Some("音乐")), ("展开时显示歌词", Some("音乐")), ("时间偏移", Some("音乐"))][..]),
        ][..]),
        (English, "en", "Time Isle", "Shortcut", &[
            ("Time Isle", &[("Time Isle", None), ("Shortcut", Some("Time Isle"))][..]),
            ("Shortcut", &[("Shortcut", Some("Time Isle")), ("Open Daozai", Some("General"))][..]),
            ("Shortcuts", &[("Open Daozai", Some("General"))][..]),
            ("Translate", &[("API URL", Some("Tasks & Shelf"))][..]),
            ("Polish", &[("API URL", Some("Tasks & Shelf"))][..]),
            ("Your API", &[("API URL", Some("Tasks & Shelf"))][..]),
            ("API URL", &[("API URL", Some("Tasks & Shelf"))][..]),
            ("Model", &[("Model", Some("Tasks & Shelf"))][..]),
            ("API key", &[("API key", Some("Tasks & Shelf"))][..]),
            ("API", &[("API URL", Some("Tasks & Shelf")), ("API key", Some("Tasks & Shelf"))][..]),
            ("AI", &[("AI Usage", None)][..]),
            ("Save API", &[][..]),
            ("Clear API", &[][..]),
        ][..]),
    ] {
        let mut ui = SettingsSearchUi::new(language);
        let lookup = |ui: &SettingsSearchUi, query| ui.h.app.settings_search_result_order_for_test(query);
        for &(query, expected) in cases {
            let rows = lookup(&ui, query);
            let actual: Vec<_> = rows.iter().map(|(title, page)| (title.as_str(), *page)).collect();
            if actual != expected { differences.push(format!("{locale} {query}: {actual:?}")); }
            samples.push(serde_json::json!({"locale":locale, "query":query, "candidates":rows}));
        }
        for module in [TIME_ISLAND_PAGE, SHELF_PAGE] {
            ui.h.app.settings.visible_pages[module] = false;
        }
        assert_eq!(lookup(&ui, page).first().map(|row| row.0.as_str()), Some(page));
        let closed = lookup(&ui, shortcut);
        if closed.first().is_none_or(|row| row.0 != shortcut) {
            differences.push(format!("{locale} closed {shortcut}: {closed:?}"));
        }
        let api_title = crate::tr!("服务地址", "API URL");
        if lookup(&ui, api_title).first().is_none_or(|row| row.0 != api_title) {
            differences.push(format!("{locale} closed {api_title}"));
        }
        for module in [TIME_ISLAND_PAGE, SHELF_PAGE] {
            ui.h.app.settings.hidden_settings_pages[module] = true;
        }
        for query in [page, api_title, crate::tr!("翻译", "Translate"), crate::tr!("API 密钥", "API key")] {
            assert!(lookup(&ui, query).is_empty(), "{locale} hidden {query}");
        }
        let expected = if language == English { vec![("Open Daozai".to_owned(), Some("General"))] } else { vec![] };
        assert_eq!(lookup(&ui, shortcut), expected);
        let merged = crate::tr!("待办与置物", "Tasks & Shelf");
        assert!(lookup(&ui, merged).first().is_some_and(|row| row.0 == merged && row.1.is_none()));
        assert!(!lookup(&ui, merged).iter().any(|row| row.0 == api_title));
    }
    if let Some(path) = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW") {
        std::fs::write(std::path::PathBuf::from(path).join("v077-candidates.json"),
            serde_json::to_vec_pretty(&samples).unwrap()).unwrap();
    }
    eprintln!("v077 candidates: {}", serde_json::json!(samples));
    assert!(differences.is_empty(), "候选不符：{differences:?}");
}

#[test]
fn settings_search_time_isle_sidebar_is_reachable_at_each_size() {
    use crate::extras::SETTINGS_TAB_TIME_ISLAND;
    use crate::locale::Language::{Chinese, English};
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    let _guard = ENV_LOCK.lock().unwrap();
    for (language, theme, size, suffix) in [
        (Chinese, Light, [600, 450], "600-zh"),
        (English, Dark, [600, 450], "600-en"),
        (English, Dark, [690, 560], "690-en"),
        (Chinese, Light, [1246, 888], "1246-zh"),
    ] {
        let mut ui = SettingsSearchUi::at_size(language, theme, size);
        let page = crate::tr!("时光岛", "Time Isle");
        let painted = |ui: &SettingsSearchUi| ui.h.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == page && t.pos.x < 180.0 => {
                Some((t.visual_bounding_rect(), s.clip_rect))
            }
            _ => None,
        });
        let initial = painted(&ui);
        ui.capture(&format!("sidebar-{suffix}-initial.png"));
        if size == [600, 450] && ui.text(page, true).is_none() {
            let center = Pos2::new(100.0, 275.0);
            ui.frame(vec![egui::Event::PointerMoved(center), egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -240.0),
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..30 { ui.frame(vec![]); }
        }
        let (text, clip) = painted(&ui).expect("侧栏绘制时光岛");
        assert!(clip.contains_rect(text), "时光岛完整可见：{suffix} {text:?} {clip:?}");
        assert!(ui.text(crate::tr!("关于", "About"), true).is_some());
        ui.click_at(text.center());
        assert_eq!(ui.h.app.settings_tab, SETTINGS_TAB_TIME_ISLAND);
        assert!(ui.text(page, false).is_some());
        ui.frame(vec![egui::Event::PointerGone]);
        ui.capture(&format!("sidebar-{suffix}-selected.png"));
        let normal_icon = ui.sidebar_icon_texture(text.center().y).expect("侧栏时光岛图标");
        ui.type_query(page);
        let result = ui.result(page).expect("时光岛直达结果");
        assert_eq!(ui.sidebar_icon_texture(result.y), Some(normal_icon), "搜索沿用侧栏图标");
        eprintln!("{suffix}: initial={initial:?}, reachable=({text:?}, {clip:?})");
    }
}


#[test]
fn settings_search_time_isle_shortcut_focuses_the_row_without_changing_options() {
    use crate::app::{FOCUS_PAGE, TIME_ISLAND_PAGE};
    use crate::extras::SETTINGS_TAB_TIME_ISLAND;
    use crate::locale::Language::{Chinese, English};
    use crate::settings_search_focus::{Phase, Target};
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    let _guard = ENV_LOCK.lock().unwrap();

    for (language, theme, size, suffix, color) in [
        (Chinese, Light, [600, 450], "600-zh-light", egui::Color32::from_rgb(214,221,232)),
        (English, Dark, [690, 560], "690-en-dark", egui::Color32::from_rgb(43,43,46)),
    ] {
        let mut ui = SettingsSearchUi::at_size(language, theme, size);
        let page = crate::tr!("时光岛", "Time Isle");
        let label = crate::tr!("快捷入口", "Shortcut");
        let description = crate::tr!("选择时光岛底部的快捷入口。所选页面关闭后，入口自动隐藏。",
            "Choose a shortcut for the bottom of Time Isle. It hides when the selected page is off.");
        ui.h.app.settings.visible_pages[TIME_ISLAND_PAGE] = true;
        ui.h.app.settings.time_island_shortcut = Some(FOCUS_PAGE);
        let path = crate::model::config_dir().join("settings.txt");
        let pending = ui.h.app.pending.len();
        let snapshot = format!("{:?}", ui.h.app.settings);
        let stored = std::fs::read(&path).ok();
        let island_page = ui.h.app.page();
        ui.type_query(page);
        ui.result_with_page(label, page);
        ui.click_result(page);
        assert_eq!(ui.h.app.settings_tab, SETTINGS_TAB_TIME_ISLAND);
        assert!(ui.h.app.settings_search_focus.is_none(), "页名直达不触发行定位");
        ui.type_query(label);
        ui.result_with_page(label, page);
        ui.click_result(label);
        for _ in 0..3 { ui.frame(vec![]); }
        assert!(ui.h.app.settings_search_focus.is_some_and(|f|
            f.target == Target::TimeIsleShortcut && matches!(f.phase, Phase::Animate(_))));
        ui.advance_focus_time(0.150);
        let (plate, radius, clip) = ui.body_highlight(color).expect("快捷入口高亮");
        assert!(clip.contains_rect(plate) && radius.sw == 10 && radius.se == 10);
        for text in [label, description] {
            assert!(ui.text(text, false).is_some_and(|center| plate.contains(center)), "{text}");
        }
        assert!(ui.text_where(crate::tr!("设置 ›", "Settings ›"), |pos| plate.contains(pos)).is_none());
        assert_eq!(ui.h.app.settings_search, label);
        assert_eq!(format!("{:?}", ui.h.app.settings), snapshot);
        assert_eq!(std::fs::read(&path).ok(), stored);
        assert_eq!(ui.h.app.pending.len(), pending);
        assert_eq!(ui.h.app.page(), island_page);
        ui.frame(vec![egui::Event::PointerGone]);
        ui.capture(&format!("time-isle-shortcut-{suffix}.png"));
        eprintln!("{suffix}: Shortcut plate {plate:?}, clip {clip:?}");

        ui.h.app.settings.visible_pages[TIME_ISLAND_PAGE] = false;
        ui.type_query(label);
        ui.click_result(label);
        for _ in 0..3 { ui.frame(vec![]); }
        assert!(ui.h.app.settings_search_focus.is_some_and(|f|
            f.target == Target::TimeIsleShortcut && matches!(f.phase, Phase::Animate(_))));
        assert!(!ui.h.app.module_on(TIME_ISLAND_PAGE));
        assert_eq!(ui.h.app.settings.time_island_shortcut, Some(FOCUS_PAGE));
        assert_eq!(ui.h.app.pending.len(), pending);
    }
}

#[cfg(windows)]
#[test]
fn settings_search_shelf_api_targets_fields_without_using_private_values() {
    use crate::app::SHELF_PAGE;
    use crate::locale::Language::{Chinese, English};
    use crate::settings_search_focus::{Phase, Target};
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    let _guard = ENV_LOCK.lock().unwrap();
    let values = ["https://settings-fixture-endpoint-81534.invalid/v1", "settings-fixture-model-81534",
        "settings-fixture-key-81534"];
    for (language, theme, size, suffix, color) in [
        (Chinese, Light, [600, 450], "600-zh-light", egui::Color32::from_rgb(214,221,232)),
        (English, Dark, [690, 560], "690-en-dark", egui::Color32::from_rgb(43,43,46)),
    ] {
        let mut ui = SettingsSearchUi::at_size(language, theme, size);
        ui.h.app.settings.visible_pages[SHELF_PAGE] = true;
        ui.h.app.shelf_api.set_search_test_draft(values[0], values[1], values[2]);
        let path = crate::model::config_dir().join("settings.txt");
        let pending = ui.h.app.pending.len();
        let snapshot = format!("{:?}", ui.h.app.settings);
        let stored = std::fs::read(&path).ok();
        let page = crate::tr!("待办与置物", "Tasks & Shelf");
        let cases = [
            (crate::tr!("翻译", "Translate"), crate::tr!("服务地址", "API URL"), Target::ShelfApiUrl, "url"),
            (crate::tr!("模型", "Model"), crate::tr!("模型", "Model"), Target::ShelfApiModel, "model"),
            (crate::tr!("API 密钥", "API key"), crate::tr!("API 密钥", "API key"), Target::ShelfApiKey, "key"),
        ];
        for (query, label, target, field) in cases {
            ui.type_query(query);
            ui.result_with_page(label, page);
            ui.click_result(label);
            for _ in 0..3 { ui.frame(vec![]); }
            assert_eq!(ui.h.app.settings_tab, 4, "应打开待办与置物");
            assert!(ui.h.app.settings_search_focus.is_some_and(|f|
                f.tab == 5 && f.target == target && matches!(f.phase, Phase::Animate(_))), "{label}");
            ui.advance_focus_time(0.150);
            let (plate, _, clip) = ui.body_highlight(color).expect("API 设置行高亮");
            assert!(clip.contains_rect(plate));
            for (_, other, _, _) in cases {
                if let Some(center) = ui.text(other, false) {
                    assert_eq!(plate.contains(center), other == label, "{label} → {other}");
                } else {
                    assert_ne!(other, label, "目标控件须在可见区域");
                }
            }
            assert!(ui.ime.is_none(), "导航未激活输入框");
            assert_eq!(ui.h.app.shelf_api.search_test_draft(), (values, false, None));
            ui.frame(vec![egui::Event::PointerGone]);
            ui.capture(&format!("shelf-api-{field}-{suffix}.png"));
            eprintln!("{suffix}: {field} plate {plate:?}, clip {clip:?}");
        }
        for query in values {
            ui.type_query(query);
            assert!(ui.result(crate::tr!("未找到匹配的设置", "No matching settings")).is_some());
        }
        assert_eq!(format!("{:?}", ui.h.app.settings), snapshot);
        assert_eq!(std::fs::read(&path).ok(), stored);
        assert_eq!(ui.h.app.pending.len(), pending);
        assert_eq!(ui.h.app.shelf_api.search_test_draft(), (values, false, None));
    }
}

#[test]
fn settings_search_term_matrix_reports_real_candidate_order() {
    use crate::locale::Language::{Chinese, English};
    use serde_json::json;
    let _guard = ENV_LOCK.lock().unwrap();
    let mut actual = Vec::new();
    let mut failed = Vec::new();
    for (language, locale, cases) in [
        (Chinese, "zh-CN", &[
            ("开机自启", &[("开机启动", Some("通用"))][..]),
            ("自启", &[("开机启动", Some("通用"))]),
            ("深色模式", &[("主题", Some("通用"))]),
            ("暗色模式", &[("主题", Some("通用"))]),
            ("亮色模式", &[("主题", Some("通用"))]),
            ("深色", &[("主题", Some("通用"))]),
            ("浅色", &[("主题", Some("通用"))]),
            ("跟随系统", &[("主题", Some("通用"))]),
            ("歌词延迟", &[("时间偏移", Some("音乐"))]),
            ("剪贴板历史", &[("记录剪贴板", Some("待办与置物"))]),
            ("粘贴板历史", &[("记录剪贴板", Some("待办与置物"))]),
            ("喝水目标", &[("每日目标", Some("专注与健康"))]),
            ("天气预报", &[("天气", None)]),
            ("12 小时制", &[("时间制式", Some("通用"))]),
            ("时钟", &[("时间制式", Some("通用"))]),
            ("农历", &[("日期常驻", Some("通用"))]),
            ("截图隐藏", &[("在截图和录屏中隐藏岛仔", Some("通用"))]),
            ("隐藏截图", &[("在截图和录屏中隐藏岛仔", Some("通用"))]),
            ("隐藏录屏", &[("在截图和录屏中隐藏岛仔", Some("通用"))]),
            ("检查更新", &[("检查更新", Some("关于"))]),
            ("版本", &[("关于", None)]),
            ("微信", &[("微信", Some("消息提醒")), ("企业微信", Some("消息提醒"))]),
            ("企业微信", &[("企业微信", Some("消息提醒"))]),
            ("微信提醒", &[("微信", Some("消息提醒"))]),
            ("鼠标穿透", &[("鼠标穿透", Some("通用")), ("鼠标穿透快捷键", Some("通用"))]),
            ("蓝牙", &[("蓝牙设备连接", Some("消息提醒")), ("无线设备电量", Some("无线设备"))]),
            ("蓝牙电量", &[("无线设备电量", Some("无线设备"))]),
            ("通知", &[("提醒总开关", Some("消息提醒")), ("显示通知正文", Some("消息提醒"))]),
            ("提示音", &[("提醒方式", Some("消息提醒"))]),
            ("音量提示", &[("系统状态", Some("消息提醒"))]),
            ("AI额度", &[("AI 额度", None)]),
            ("CPU 温度", &[("温度监测", Some("系统性能"))]),
            ("GPU", &[("系统性能", None)]),
            ("处理器", &[("系统性能", None)]),
            ("显卡", &[("系统性能", None)]),
            ("自动 同步", &[("自动同步", Some("日程")), ("自动同步待办", Some("待办与置物"))]),
            ("音乐 歌词", &[("岛上歌词", Some("音乐")), ("展开时显示歌词", Some("音乐")), ("时间偏移", Some("音乐"))]),
            ("音乐 时间偏移", &[("时间偏移", Some("音乐"))]),
            ("音乐设置", &[("音乐", None)]),
            ("音乐 不存在", &[]),
            ("a 同步", &[]),
            ("全屏隐藏岛仔", &[]),
            ("深色皮肤", &[]),
            ("专注 喝水", &[]),
            ("专注与健康 喝水", &[("喝水提醒", Some("专注与健康"))]),
        ][..]),
        (English, "en", &[
            ("Auto start", &[("Start with Windows", Some("General"))][..]),
            ("Startup", &[("Start with Windows", Some("General"))]),
            ("Dark mode", &[("Theme", Some("General"))]),
            ("Dark", &[("Theme", Some("General"))]),
            ("Light", &[("Theme", Some("General"))]),
            ("Lyrics delay", &[("Timing Offset", Some("Music"))]),
            ("Music lyrics delay", &[("Timing Offset", Some("Music"))]),
            ("Music lyrics", &[("Lyrics on the Island", Some("Music")), ("Lyrics in Expanded View", Some("Music")), ("Timing Offset", Some("Music"))]),
            ("Music settings", &[("Music", None)]),
            ("AIUsage", &[("AI Usage", None)]),
            ("CPU temperature", &[("Temperature monitoring", Some("Performance"))]),
            ("CPU", &[("Performance", None)]),
            ("GPU", &[("Performance", None)]),
            ("Check for updates", &[("Check for updates", Some("About"))]),
            ("Mouse click-through", &[("Mouse click-through", Some("General"))]),
            ("Click-through key", &[("Click-through key", Some("General"))]),
            ("WeChat", &[("WeChat", Some("Notifications"))]),
            ("WeChat Work", &[("WeCom", Some("Notifications"))]),
            ("Music nonexistent", &[]),
            ("a sync", &[]),
            ("dark lyrics", &[]),
        ][..]),
    ] {
        let ui = SettingsSearchUi::new(language);
        for &(query, expected) in cases {
            let rows = ui.h.app.settings_search_result_order_for_test(query);
            let seen: Vec<_> = rows.iter().map(|(name, page)| (name.as_str(), *page)).collect();
            let exact_list = expected.is_empty()
                || matches!(query, "音乐 歌词" | "音乐 时间偏移" | "Music lyrics" | "Music lyrics delay"
                    | "企业微信" | "WeChat Work" | "蓝牙电量" | "检查更新" | "Check for updates"
                    | "专注与健康 喝水");
            let ok = if exact_list { seen == expected } else { seen.starts_with(expected) };
            if !ok { failed.push(format!("{query}: {seen:?}")); }
            actual.push(json!({"locale":locale,"query":query,"candidates":rows}));
        }
    }
    let mut hidden = SettingsSearchUi::new(Chinese);
    hidden.h.app.settings.visible_pages[crate::app::WATER_PAGE] = false;
    hidden.h.app.settings.hidden_settings_pages[crate::app::WATER_PAGE] = true;
    for query in ["健康 专注", "专注与健康"] {
        let rows = hidden.h.app.settings_search_result_order_for_test(query);
        if query == "健康 专注" && !rows.is_empty() || rows.iter().any(|(name, _)| name == "喝水提醒") {
            failed.push(format!("hidden {query}: {rows:?}"));
        }
        if query == "专注与健康" && !rows.first().is_some_and(|(name, page)| name == query && page.is_none()) {
            failed.push(format!("hidden direct {query}: {rows:?}"));
        }
        actual.push(json!({"locale":"zh-CN","query":query,"health_hidden":true,"candidates":rows}));
    }
    if let Some(dir) = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW") {
        std::fs::write(std::path::PathBuf::from(dir).join("candidate-order.json"),
            serde_json::to_vec_pretty(&actual).unwrap()).unwrap();
    }
    eprintln!("settings search candidate order: {}", json!(actual));
    assert!(failed.is_empty(), "候选顺序不符：{failed:?}");
}

#[test]
fn office_settings_expand_only_when_enabled() {
    use crate::{locale::Language::{Chinese, English}, settings_theme::SettingsTheme::{Dark, Light}};
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (language, theme, name) in [(Chinese, Light, "office-settings-zh.png"), (English, Dark, "office-settings-en.png")] {
        let mut ui = SettingsSearchUi::at_size(language, theme, [690, 1500]);
        ui.h.app.settings_tab = 0;
        for _ in 0..3 { ui.frame(vec![]); }
        let wrap = crate::tr!("下班前提醒收尾", "Remind me to wrap up");
        assert!(ui.text(wrap, false).is_none());
        ui.h.app.settings.visible_pages[crate::app::OFFICE_PAGE] = true;
        ui.type_query("");
        ui.h.app.settings_search_focus = Some(crate::settings_search_focus::Focus { page: 0, tab: 0, target: crate::settings_search_focus::Target::OfficeMode, phase: crate::settings_search_focus::Phase::Find });
        for _ in 0..60 { ui.frame(vec![]); }
        for _ in 0..3 { ui.frame(vec![]); }
        assert!(ui.text(wrap, false).is_some());
        ui.capture(name);
        // 关着的时候，搜索里面的功能也能找到总开关。
        ui.h.app.settings.visible_pages[crate::app::OFFICE_PAGE] = false;
        ui.type_query(crate::tr!("演示保护", "Presentation guard"));
        ui.click_result(crate::tr!("工作台", "Workbench"));
        for _ in 0..3 { ui.frame(vec![]); }
        assert_eq!(ui.h.app.settings_tab, 0);
    }
}

#[test]
fn settings_search_locates_new_rows_without_changing_settings_or_running_actions() {
    use crate::locale::Language::{Chinese, English};
    use crate::settings_search_focus::{Phase, Target};
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    let _guard = ENV_LOCK.lock().unwrap();
    for (language, theme, size) in [(Chinese, Light, [600,450]), (English, Dark, [690,560])] {
        let mut ui = SettingsSearchUi::at_size(language, theme, size);
        let before = format!("{:?}", ui.h.app.settings);
        let stored = crate::model::config_dir().join("settings.txt");
        let before_file = std::fs::read(&stored).ok();
        let pending = ui.h.app.pending.len();
        let synthetic = "fixture-notification-content-4892";
        ui.h.app.listener_status = synthetic.into();
        let cases = [
            (crate::tr!("日期常驻", "Show Date"), Target::ResidentDate, 0),
            (crate::tr!("鼠标穿透", "Mouse click-through"), Target::MouseThrough, 0),
            (crate::tr!("鼠标穿透快捷键", "Click-through key"), Target::ClickThroughKey, 0),
            (crate::tr!("输入法切换提示", "Input Language Alerts"), Target::InputLanguage, 6),
            (crate::tr!("显示通知正文", "Show Notification Text"), Target::NotificationText, 6),
            (crate::tr!("微信", "WeChat"), Target::WeChat, 6),
            (crate::tr!("企业微信", "WeCom"), Target::WeCom, 6),
            (crate::tr!("QQ 与其他应用", "QQ and Other Apps"), Target::QqApps, 6),
            (crate::tr!("检查间隔", "Check Interval"), Target::MailCheckInterval, 7),
            (crate::tr!("自动更新", "Automatic updates"), Target::AutomaticUpdates, 9),
            (crate::tr!("检查更新", "Check for updates"), Target::CheckUpdates, 9),
        ];
        for (label, target, tab) in cases {
            ui.type_query(label);
            if language == Chinese && target == Target::WeChat { ui.capture("settings-terms-wechat-zh.png"); }
            if language == Chinese && target == Target::MouseThrough { ui.capture("settings-terms-click-through-zh.png"); }
            ui.click_result(label);
            for _ in 0..3 { ui.frame(vec![]); }
            assert_eq!(ui.h.app.settings_tab, tab);
            assert!(ui.text(label, false).is_some(), "实际控件不可见：{label}");
            assert!(ui.h.app.settings_search_focus.is_some_and(|f| f.target == target
                && matches!(f.phase, Phase::Animate(_))), "{label}");
            if target == Target::QqApps {
                assert!(ui.text(synthetic, false).is_some());
                ui.type_query(synthetic);
                assert!(ui.result(crate::tr!("未找到匹配的设置", "No matching settings")).is_some());
            }
            if target == Target::CheckUpdates {
                assert!(ui.text(crate::tr!("正在检查…", "Checking…"), false).is_none());
                ui.advance_focus_time(0.150);
                ui.capture(crate::tr!("settings-terms-check-updates-zh.png", "settings-terms-check-updates-en.png"));
            }
            if matches!(target, Target::ResidentDate | Target::MailCheckInterval) {
                ui.advance_focus_time(0.150);
                ui.capture(match (language, target) {
                    (Chinese, Target::ResidentDate) => "settings-terms-date-600-zh.png",
                    (English, Target::ResidentDate) => "settings-terms-date-690-en.png",
                    (Chinese, _) => "settings-terms-mail-interval-zh.png",
                    _ => "settings-terms-mail-interval-en.png",
                });
            }
        }
        assert_eq!(format!("{:?}", ui.h.app.settings), before);
        assert_eq!(std::fs::read(&stored).ok(), before_file);
        assert_eq!(ui.h.app.pending.len(), pending);
    }
}

#[test]
fn settings_search_catalog_targets_all_reach_wired_rows() {
    use crate::settings_search_focus::Phase;
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    ui.h.app.settings.visible_pages.fill(true);
    ui.h.app.settings.hidden_settings_pages.fill(false);
    ui.h.app.settings.lunch_rest = true;
    ui.h.app.settings.avoid_top_bar = true;
    ui.h.app.settings.skin = crate::model::Skin::GlassDark;
    let mut missing = Vec::new();
    for (focus, label) in crate::extras::settings_search_catalog_for_tests() {
        ui.h.app.settings_tab = focus.page;
        ui.h.app.settings.dock = if focus.target == crate::settings_search_focus::Target::VerticalPosition {
            crate::model::Dock::Left
        } else { crate::model::Dock::Top };
        assert!(ui.h.app.settings_search_has_target_for_tests(label, focus), "{label} must link to requested row");
        ui.h.app.settings_search_focus = Some(focus);
        for _ in 0..3 { ui.frame(vec![]); }
        if !ui.h.app.settings_search_focus.is_some_and(|found| matches!(found.phase, Phase::Animate(_))) {
            missing.push((focus.page, label, focus.target));
        }
    }
    assert!(missing.is_empty(), "未定位的搜索登记项：{missing:?}");
}

#[test]
fn settings_search_scrolls_long_lists_and_resets_for_new_queries() {
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    let title_visible = |ui: &SettingsSearchUi, label| ui.h.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(t) if t.galley.text() == label && t.pos.x == 50.0
            && t.galley.job.sections[0].format.font_id.size == 13.0
            && shape.clip_rect.contains_rect(t.visual_bounding_rect())));
    ui.type_query("通用");
    assert!(title_visible(&ui, "通用"));
    // 时区等选项增加后，滚动距离要足以让末行完整露出。
    for _ in 0..8 {
        ui.frame(vec![
            egui::Event::PointerMoved(Pos2::new(100.0, 240.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -125.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    for _ in 0..60 { ui.frame(vec![]); }
    assert!(!title_visible(&ui, "通用"), "长列表必须能滚走第一项");
    assert!(title_visible(&ui, "自动避让"));
    let last = ui.result("自动避让").unwrap();
    let last_icon = ui.search_icons().into_iter().find(|r| (r.center().y - last.y).abs() < 3.0).unwrap();
    ui.click_at(Pos2::new(120.0, last_icon.top() + 42.5));
    ui.frame(vec![egui::Event::PointerGone]);
    assert!(ui.h.app.settings_search_selection.is_some(), "滚动末项的底部应可点击");
    let (plate, clip) = ui.sidebar_highlight(egui::Color32::from_rgb(214,221,232)).unwrap();
    assert_eq!(plate.height(), 49.0);
    assert!(clip.contains_rect(plate), "滚动到底的末项底色须完整");
    ui.capture("settings-600-light-last-scrolled-selected.png");
    ui.click_at(Pos2::new(100.0, 28.0));
    ui.replace_query("健康");
    assert!(title_visible(&ui, "专注与健康"), "同样长的新查询应返回第一项");
    ui.click_result("专注与健康");
    assert_eq!(ui.h.app.settings_tab, 2);
}

#[test]
fn settings_search_matches_visual_geometry_and_supports_native_editing() {
    use crate::locale::Language::{Chinese, English};
    use crate::settings_theme::SettingsTheme::{Dark, Light};
    use serde_json::json;
    let _guard = ENV_LOCK.lock().unwrap();
    let rect_json = |r: Rect| [r.left(), r.top(), r.width(), r.height()];
    let mut measurements = Vec::new();
    let rendered = |ui: &SettingsSearchUi, label: &str, x: f32| ui.h.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(t) if t.galley.text() == label && (t.pos.x - x).abs() < 0.01 => {
            let format = &t.galley.job.sections[0].format;
            Some((t.pos, t.galley.size().y, format.font_id.size, format.color, format.line_height))
        }
        _ => None,
    }).unwrap_or_else(|| panic!("缺少 x={x} 的 {label}"));
    let themes = [
        (Light, "light", [egui::Color32::from_rgb(248,249,252), egui::Color32::WHITE], 60, 50, 38, 125),
        (Dark, "dark", [egui::Color32::from_rgb(40,40,45), egui::Color32::from_rgb(52,52,58)], 218, 230, 225, 185),
    ];
    for (size, (theme, name, [idle, focused], ink, caret, primary, category)) in [([600,450], themes[0]),
        ([600,450], themes[1]), ([690,560], themes[0]), ([690,560], themes[1])]
    {
        let mut ui = SettingsSearchUi::at_size(Chinese, theme, size);
        let width = size[0];
        ui.h.app.settings_tab = 1;
        for _ in 0..3 { ui.frame(vec![]); }
        let field = |ui: &SettingsSearchUi| ui.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.left() == 10.0 && r.rect.top() < 42.0
                && r.rect.width() == 160.0 && r.fill == if ui.ime.is_some() { focused } else { idle } => {
                assert_eq!(r.corner_radius, egui::CornerRadius::same(7));
                assert!(r.stroke.is_empty(), "输入框不能画焦点描边");
                Some(r.rect)
            }
            _ => None,
        }).expect("搜索框实际底板");
        let initial = field(&ui);
        assert_eq!(rect_json(initial), [10.0, 14.0, 160.0, 28.0]);
        assert!(ui.search_clear_strokes().is_empty());
        assert!(ui.ime.is_none());
        let placeholder = rendered(&ui, "搜索设置", 38.0);
        assert_eq!((placeholder.1, placeholder.2, placeholder.4), (17.0, 12.0, Some(17.0)));
        assert_eq!(placeholder.0.y + placeholder.1 / 2.0, 28.0);
        ui.capture(&format!("settings-{width}-{name}-idle.png"));
        ui.click_at(Pos2::new(26.0, 28.0));
        assert!(ui.ime.is_some(), "点放大镜也要聚焦");
        ui.click_at(Pos2::new(165.0, 28.0));
        assert!(ui.ime.is_some(), "空白清除区也要聚焦");
        ui.capture(&format!("settings-{width}-{name}-focused.png"));
        assert_eq!(field(&ui), initial);
        let cursor = ui.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points, stroke } if points[0].x == points[1].x
                && initial.contains(points[0]) && initial.contains(points[1])
                && stroke.color == egui::Color32::from_gray(caret) => Some((*points, *stroke)),
            _ => None,
        }).expect("原生中性光标");
        assert_eq!(cursor.1.width, 1.0);
        let cursor_height = (cursor.0[1].y - cursor.0[0].y).abs();
        assert_eq!(cursor_height, 17.0);

        ui.frame(vec![egui::Event::Ime(egui::ImeEvent::Enabled)]);
        ui.frame(vec![egui::Event::Ime(egui::ImeEvent::Preedit("yinyue".into()))]);
        assert_eq!(ui.h.app.settings_search, "yinyue");
        ui.frame(vec![egui::Event::Ime(egui::ImeEvent::Commit("音乐".into()))]);
        assert_eq!(ui.h.app.settings_search, "音乐");
        assert!(ui.ime.is_some());
        let text = rendered(&ui, "音乐", 38.0);
        assert_eq!((text.1, text.2, text.3, text.4), (17.0, 12.0, egui::Color32::from_gray(ink), Some(17.0)));
        assert_eq!(text.0.y + text.1 / 2.0, 28.0);
        assert_eq!(ui.search_clear_strokes().len(), 2);
        assert!(ui.text("×", true).is_none());
        assert_eq!(field(&ui), initial);

        let icons = ui.search_icons();
        let tops = [51.0, 86.0, 138.0, 190.0, 242.0];
        assert_eq!(icons.len(), tops.len());
        assert!(ui.text("浏览器媒体", true).is_some());
        for (icon, top) in icons.iter().zip(tops) {
            assert_eq!(rect_json(*icon), [19.5, top, 23.0, 23.0]);
        }
        let dual_top = tops[1];
        let single = rendered(&ui, "音乐", 50.0);
        let title = rendered(&ui, "岛上歌词", 50.0);
        let subtitle = ui.h.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "音乐" && t.pos.x == 50.0
                && t.pos.y == dual_top + 25.0 => {
                let format = &t.galley.job.sections[0].format;
                Some((t.pos.y + t.galley.size().y / 2.0, format.font_id.size, format.color, format.line_height))
            }
            _ => None,
        }).unwrap();
        assert_eq!(single.0.y + single.1 / 2.0, icons[0].center().y);
        assert_eq!(title.0.y + title.1 / 2.0, icons[1].center().y);
        assert_eq!((title.1, title.2, title.3, title.4), (17.0, 13.0, egui::Color32::from_gray(primary), Some(17.0)));
        assert_eq!((subtitle.1, subtitle.2, subtitle.3), (11.0, egui::Color32::from_gray(category), Some(15.0)));
        ui.capture(&format!("settings-{width}-{name}-music.png"));
        let hover_fill = if theme == Light { egui::Color32::from_rgb(225, 230, 238) }
            else { egui::Color32::from_rgb(30, 30, 33) };
        let rows = tops.map(|top| {
            ui.frame(vec![egui::Event::PointerMoved(Pos2::new(165.0, top + 12.0))]);
            ui.frame(vec![]);
            let (painted, clip) = ui.sidebar_highlight(hover_fill).expect("悬停时实际画出的候选行");
            let height = if top == tops[0] { 32.0 } else { 49.0 };
            assert_eq!(rect_json(painted), [10.0, top - 4.5, 160.0, height]);
            assert!(clip.contains_rect(painted));
            assert_eq!(ui.search_icons(), icons, "悬停不应移动候选内容");
            rect_json(painted)
        });
        for pair in rows.windows(2) {
            assert_eq!(pair[1][1] - pair[0][1] - pair[0][3], 3.0);
        }
        for y in [79.0, 81.0, 131.0] {
            ui.click_at(Pos2::new(165.0, y));
            assert!(ui.h.app.settings_search_selection.is_none(), "点击候选间隙 {y} 不应选中");
            assert!(ui.sidebar_highlight(hover_fill).is_none(), "候选间隙不应出现悬停底色");
        }
        let selected_fill = if theme == Light { egui::Color32::from_rgb(214,221,232) }
            else { egui::Color32::from_rgb(43,43,46) };
        for (index, y, edge) in [(0, 47.0, "first"), (3, 233.0, "last")] {
            ui.click_at(Pos2::new(165.0, y));
            ui.frame(vec![egui::Event::PointerGone]);
            assert!(ui.h.app.settings_search_selection.is_some(), "候选内边距应可点击");
            assert_eq!(ui.h.app.settings_tab, 1);
            let (plate, clip) = ui.sidebar_highlight(selected_fill).unwrap();
            assert_eq!(rect_json(plate), rows[index]);
            assert!(clip.contains_rect(plate));
            assert!(ui.sidebar_highlight(hover_fill).is_none());
            assert_eq!(ui.search_icons(), icons, "选中及移走指针后内容不应移动");
            if width == 600 { ui.capture(&format!("settings-600-{name}-{edge}-selected.png")); }
        }
        ui.click_at(Pos2::new(100.0, 28.0));

        ui.replace_query("不存在的设置");
        let hint = rendered(&ui, "未找到匹配的设置", 19.5);
        assert_eq!(hint, (Pos2::new(19.5, 51.0), 17.0, 13.0, egui::Color32::from_gray(158), Some(17.0)));
        assert_eq!(field(&ui), initial);
        ui.capture(&format!("settings-{width}-{name}-no-results.png"));
        let long = "abcdefghijklmnopqrstuvwxyz".repeat(4);
        ui.replace_query(&long);
        assert!(ui.h.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(t) if t.galley.text() == long && t.pos.x < 38.0 && shape.clip_rect.left() >= 34.0 && shape.clip_rect.right() <= 144.0)));
        assert_eq!(field(&ui), initial);
        ui.click_at(Pos2::new(145.0, 17.0));
        assert_eq!(ui.h.app.settings_search, "");
        assert!(ui.ime.is_some(), "点击 × 区域边缘清空后仍保留焦点");
        assert!(ui.search_clear_strokes().is_empty());
        assert_eq!(field(&ui), initial);
        ui.frame(vec![egui::Event::Text("歌词".into())]);
        ui.result_with_page("时间偏移", "音乐");
        ui.capture(&format!("settings-{width}-{name}-lyrics.png"));
        measurements.push(json!({
            "theme": name, "viewport": ui.size, "input": rect_json(initial), "input_text_x": text.0.x,
            "query_font_size": text.2, "placeholder_font_size": placeholder.2, "query_line_height": text.4,
            "cursor_width": cursor.1.width, "cursor_height": cursor_height,
            "empty_message_x": hint.0.x, "empty_font_size": hint.2, "empty_line_height": hint.4, "empty_color": "#9E9E9E",
            "icons": icons.into_iter().map(rect_json).collect::<Vec<_>>(),
            "rows": rows, "title_y": title.0.y + title.1 / 2.0,
            "subtitle_y": subtitle.0
        }));
    }
    for (theme, name, ..) in themes {
        let mut english = SettingsSearchUi::at_size(English, theme, [600,450]);
        english.type_query("does not exist");
        let hint = rendered(&english, "No matching settings", 19.5);
        assert!(english.result("No matching settings").is_some());
        assert_eq!((hint.1,hint.2,hint.3,hint.4), (17.0,13.0,egui::Color32::from_gray(158),Some(17.0)));
        english.capture(&format!("settings-600-en-{name}-no-results.png"));
    }
    if let Some(path) = std::env::var_os("DAOZAI_SETTINGS_SEARCH_PREVIEW") {
        let path = std::path::PathBuf::from(path);
        std::fs::write(path.join("settings-search-geometry.json"), serde_json::to_vec_pretty(&measurements).unwrap()).unwrap();
    }
    eprintln!("settings-search geometry: {}", json!(measurements));
}

#[test]
fn settings_search_lyrics_rows_click_and_select_individually() {
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let query = crate::tr!("歌词", "Lyrics");
        let page = crate::tr!("音乐", "Music");
        let island = crate::tr!("岛上歌词", "Lyrics on the Island");
        let expanded = crate::tr!("展开时显示歌词", "Lyrics in Expanded View");
        let offset = crate::tr!("时间偏移", "Timing Offset");
        let before = format!("{:?}", ui.h.app.settings);
        ui.type_query(query);
        let rows = [island, expanded, offset].map(|title| ui.result_with_page(title, page));
        assert!(ui.result(query).is_none(), "检索用的分组名不单独生成候选");
        assert!(rows.windows(2).all(|pair| pair[1].y - pair[0].y > 35.0));
        let music_icon = ui.sidebar_icon_texture(rows[0].y).expect("搜索结果应绘制音乐图标");
        for row in &rows[1..] {
            assert_eq!(ui.sidebar_icon_texture(row.y), Some(music_icon));
        }
        // 点击最后一行没有文字的右端，再点击第一行的图标。
        let selected_fill = if language == Chinese { egui::Color32::from_rgb(214, 221, 232) }
            else { egui::Color32::from_rgb(43, 43, 46) };
        for (pos, row) in [(Pos2::new(165.0, rows[2].y), rows[2]), (Pos2::new(28.0, rows[0].y), rows[0])] {
            ui.click_at(pos);
            assert_eq!(ui.h.app.settings_tab, 1);
            assert!(ui.text(page, false).is_some());
            assert_eq!(ui.h.app.settings_search, query);
            let selected: Vec<_> = ui.h.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == selected_fill && rect.rect.right() < 181.0 => Some(rect.rect),
                _ => None,
            }).collect();
            assert_eq!(selected.len(), 1, "只标记点击的设置项");
            assert!(selected[0].contains(row));
        }
        assert_eq!(before, format!("{:?}", ui.h.app.settings));
        ui.capture(crate::tr!("settings-items-zh-lyrics.png", "settings-items-en-narrow.png"));
        if language == English {
            ui.type_query("Verification Codes");
            let long = "Only Alert for Verification Codes";
            let result = ui.result_with_page(long, "Mail");
            assert!(ui.h.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.pos.x < 180.0 && text.galley.text() == long && text.galley.elided)));
            ui.frame(vec![egui::Event::PointerMoved(result)]);
            for _ in 0..75 { ui.frame(vec![]); }
            assert!(ui.h.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "Only Alert for Verification Codes\nMail" && !text.galley.elided)),
                "悬停时应能看到未裁剪的原标题");
            ui.capture("settings-items-en-tooltip.png");
        }
    }
}

#[cfg(feature="sdk-js")]
fn install_search_appearance(ui: &mut SettingsSearchUi, id: &str, entry: &str, capability: &str, source: &str) {
    let dir = crate::model::config_dir().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("cover.png"), include_bytes!("../spike/examples/celadon-skin/cover.png")).unwrap();
    std::fs::write(dir.join(entry), source).unwrap();
    let manifest = dir.join("plugin.json");
    std::fs::write(&manifest, serde_json::json!({
        "id": id, "name": id, "author": "Test", "version": "1.0.0", "api": 1,
        "runtime": "assets", "entry": entry, "cover": "cover.png", "owner": "appearance",
        "capabilities": [capability], "dataVersion": 1, "permissions": {}, "settings": [],
    }).to_string()).unwrap();
    ui.h.app.plugins.install(&manifest).unwrap();
}

#[cfg(feature="sdk-js")]
#[test]
fn settings_search_lyrics_plugin_rows_follow_picker_and_surfaces() {
    use crate::sdk_spike::local::appearance_assets::Kind;
    use crate::settings_search_focus::Target;
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    let island = "test.search-island-style";
    let expanded = "test.search-expanded-style";
    let both = "test.search-both-styles";
    install_search_appearance(&mut ui, island, "lyrics.json", "appearance.lyrics",
        r##"{"version":2,"island":{"base":"#DDDDDD"}}"##);
    install_search_appearance(&mut ui, expanded, "lyrics.json", "appearance.lyrics",
        r##"{"version":2,"expanded":{"base":"#EEEEEE"}}"##);
    install_search_appearance(&mut ui, both, "lyrics.json", "appearance.lyrics",
        r##"{"version":2,"island":{"base":"#DDDDDD"},"expanded":{"base":"#EEEEEE"}}"##);
    ui.type_query("歌词");
    assert!(ui.result("歌词样式").is_none());
    ui.h.app.plugins.enable(island, true).unwrap();
    ui.h.app.plugins.enable(expanded, true).unwrap();
    ui.frame(vec![]);
    ui.result_with_page("歌词样式", "音乐");
    assert!(ui.result("岛上歌词样式").is_none() && ui.result("展开页歌词样式").is_none());
    ui.click_result("歌词样式");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::LyricsPicker);

    ui.h.app.plugins.select_appearance(Kind::Lyrics, Some(island)).unwrap();
    ui.frame(vec![]);
    ui.result_with_page("岛上歌词样式", "音乐");
    assert!(ui.result("展开页歌词样式").is_none());
    let before = format!("{:?}", ui.h.app.settings);
    ui.click_result("岛上歌词样式");
    assert_eq!(ui.h.app.settings_tab, 1);
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::IslandLyricStyle);
    assert_eq!(before, format!("{:?}", ui.h.app.settings));
    assert_eq!(ui.h.app.plugins.appearance_id(Kind::Lyrics), Some(island));

    ui.h.app.plugins.select_appearance(Kind::Lyrics, Some(expanded)).unwrap();
    ui.frame(vec![]);
    assert!(ui.result("岛上歌词样式").is_none());
    ui.result_with_page("展开页歌词样式", "音乐");
    ui.click_result("展开页歌词样式");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::ExpandedLyricStyle);
    ui.h.app.plugins.enable(island, false).unwrap();
    ui.h.app.plugins.enable(expanded, false).unwrap();
    ui.frame(vec![]);
    assert!(ui.result("歌词样式").is_none() && ui.result("展开页歌词样式").is_none());
    assert!(ui.h.app.settings_search_focus.is_none(), "控件失效后取消定位");

    ui.h.app.plugins.enable(both, true).unwrap();
    ui.h.app.plugins.select_appearance(Kind::Lyrics, Some(both)).unwrap();
    ui.frame(vec![]);
    ui.click_result("岛上歌词样式");
    ui.advance_focus_time(0.150);
    let (rect, _, _) = ui.body_highlight(egui::Color32::from_rgb(214,221,232)).unwrap();
    let neighbor = ui.h.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.pos.x > 180.0 && t.galley.text() == "展开页歌词样式" => Some(t.visual_bounding_rect()),
        _ => None,
    }).unwrap();
    assert!(rect.bottom() <= neighbor.top(), "无分隔线也不能染到相邻行");

    let skin = "example.celadon-skin";
    let skin_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples/celadon-skin/plugin.json");
    ui.h.app.plugins.install(&skin_path).unwrap();
    ui.h.app.plugins.enable(skin, true).unwrap();
    ui.type_query("皮肤");
    ui.click_result("皮肤");
    assert_eq!(ui.h.app.settings_search_focus.unwrap().target, Target::Skin);
    assert!(ui.h.app.plugins.appearance_id(Kind::Skin).is_none());
}

#[cfg(feature="sdk-js")]
#[test]
fn settings_search_reuses_the_sidebar_icon_override() {
    use crate::sdk_spike::local::appearance_assets::Kind;
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    let id = "test.search-icon";
    install_search_appearance(&mut ui, id, "icons.json", "appearance.icon", r##"{
        "icons":{"music":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><circle cx='12' cy='12' r='9' fill='#336699'/></svg>"}
    }"##);
    let y = ui.text("音乐", true).expect("音乐侧栏项").y;
    let original = ui.sidebar_icon_texture(y).expect("音乐原图标");
    ui.h.app.plugins.enable(id, true).unwrap();
    ui.h.app.plugins.select_appearance(Kind::Icon, Some(id)).unwrap();
    for _ in 0..3 { ui.frame(vec![]); }
    let custom = ui.sidebar_icon_texture(y).expect("音乐图标已覆盖");
    assert_ne!(original, custom);
    ui.type_query("时间偏移");
    let row = ui.result_with_page("时间偏移", "音乐");
    assert_eq!(ui.sidebar_icon_texture(row.y), Some(custom));
}

#[test]
fn settings_search_rows_show_each_pages_title_and_icon() {
    use crate::extras::{SETTINGS_TAB_APPEARANCE, SETTINGS_TAB_WIRELESS};
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    ui.type_query("主题");
    let general = ui.result_with_page("主题", "通用");
    let appearance = ui.result_with_page("皮肤", "外观");
    let general_icon = ui.sidebar_icon_texture(general.y).expect("通用图标");
    assert_ne!(ui.sidebar_icon_texture(appearance.y).expect("外观图标"), general_icon);
    ui.click_at(Pos2::new(28.0, appearance.y));
    assert_eq!(ui.h.app.settings_tab, SETTINGS_TAB_APPEARANCE);
    assert!(ui.text("外观", false).is_some());
    ui.capture("settings-items-zh-cross-page.png");
    ui.click_at(Pos2::new(165.0, general.y));
    assert_eq!(ui.h.app.settings_tab, 0);
    assert!(ui.text("通用", false).is_some());
    assert_eq!(ui.h.app.settings_search, "主题");

    ui.type_query("蓝牙");
    let wireless = ui.result_with_page("无线设备电量", "无线设备");
    assert!(ui.h.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(57, 118, 211) && rect.rect.contains(Pos2::new(28.0, wireless.y)))));
    ui.click_at(Pos2::new(28.0, wireless.y));
    assert_eq!(ui.h.app.settings_tab, SETTINGS_TAB_WIRELESS);
}

#[test]
fn settings_search_clicks_open_pages_and_clear_restores_sidebar() {
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let before = format!("{:?}", ui.h.app.settings);
        let query = crate::tr!("  喝水  ", "  HYDRATION  ");
        let focus = crate::tr!("专注与健康", "Focus & Health");
        ui.type_query(query);
        assert_eq!(ui.h.app.settings_tab, 0, "输入时保持当前页");
        ui.click_result(crate::tr!("喝水提醒", "Hydration Alerts"));
        assert_eq!(ui.h.app.settings_tab, 2);
        assert!(ui.text(focus, false).is_some(), "右侧标题应在一次点击后切换");
        assert_eq!(ui.h.app.settings_search, query);
        ui.capture(crate::tr!("settings-search-zh-water.png", "settings-search-en-hydration.png"));

        ui.type_query(crate::tr!("歌词", "Lyrics"));
        let music = crate::tr!("音乐", "Music");
        ui.click_result(crate::tr!("时间偏移", "Timing Offset"));
        assert_eq!(ui.h.app.settings_tab, 1);
        assert!(ui.text(music, false).is_some());
        assert_eq!(before, format!("{:?}", ui.h.app.settings), "搜索跳页不改变设置");

        ui.type_query("no-such-setting");
        assert!(ui.text(crate::tr!("未找到匹配的设置", "No matching settings"), true).is_some());
        assert_eq!(ui.h.app.settings_tab, 1);
        ui.capture(crate::tr!("settings-search-zh-empty.png", "settings-search-en-empty.png"));
        ui.type_query("   ");
        let appearance = crate::tr!("外观", "Appearance");
        assert!(ui.text(appearance, true).is_some(), "只输入空白也显示普通侧栏");
        ui.click_search_clear();
        assert!(ui.h.app.settings_search.is_empty());
        assert_eq!(ui.h.app.settings_tab, 1);
        ui.click(appearance);
        assert_eq!(ui.h.app.settings_tab, crate::extras::SETTINGS_TAB_APPEARANCE);
    }
}

#[cfg(windows)]
#[test]
fn settings_search_opens_pages_for_full_control_labels() {
    use crate::extras::SETTINGS_TAB_APPEARANCE;
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let general = crate::tr!("通用", "General");
        let music = crate::tr!("音乐", "Music");
        let appearance = crate::tr!("外观", "Appearance");
        let theme = crate::tr!("主题", "Theme");
        let cases = [
            (crate::tr!("喝水提醒", "Hydration Alerts"), crate::tr!("喝水提醒", "Hydration Alerts"), crate::tr!("专注与健康", "Focus & Health"), 2),
            (crate::tr!("界面语言", "Language"), crate::tr!("界面语言", "Language"), general, 0),
            (crate::tr!("岛上歌词", "Lyrics on the Island"), crate::tr!("岛上歌词", "Lyrics on the Island"), music, 1),
            (crate::tr!("快捷键", "Shortcuts"), crate::tr!("呼出岛仔", "Open Daozai"), general, 0),
            (crate::tr!("展开时显示歌词", "Lyrics in Expanded View"), crate::tr!("展开时显示歌词", "Lyrics in Expanded View"), music, 1),
            (crate::tr!("呼出岛仔", "Open Daozai"), crate::tr!("呼出岛仔", "Open Daozai"), general, 0),
            (theme, crate::tr!("皮肤", "Skin"), appearance, SETTINGS_TAB_APPEARANCE),
        ];
        for (query, title, page, tab) in cases {
            ui.type_query(query);
            assert_ne!(ui.h.app.settings_tab, tab, "点结果之前应停在上一页");
            ui.click_result(title);
            assert_eq!(ui.h.app.settings_tab, tab, "{query}");
            assert!(ui.text(page, false).is_some(), "{query} 应打开 {page}");
            assert_eq!(ui.h.app.settings_search, query);
        }
        // 设置窗口本身的「主题」控件在通用。外观也接受主题作为岛体皮肤的搜索词。
        ui.click_result(theme);
        assert_eq!(ui.h.app.settings_tab, 0);
        assert!(ui.text(general, false).is_some());
    }
}

#[test]
fn settings_search_opens_taskbar_dock_in_a_small_window() {
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let taskbar = crate::tr!("任务栏", "Taskbar");
        ui.type_query(taskbar);
        ui.click_result(crate::tr!("停靠", "Dock"));
        for _ in 0..12 { ui.frame(vec![]); }
        assert!(!ui.h.app.settings.in_taskbar(), "搜索定位不应修改停靠位置");
        ui.click_at(ui.text(taskbar, false).expect("任务栏选项应完整可见"));
        for _ in 0..6 { ui.frame(vec![]); }
        assert!(ui.h.app.settings.in_taskbar());
        ui.capture(crate::tr!("taskbar-zh.png", "taskbar-en.png"));
        ui.click_at(ui.text(crate::tr!("底部", "Bottom"), false).expect("保留普通底部停靠"));
        assert_eq!(ui.h.app.settings.dock, crate::model::Dock::Bottom);
        assert!(!ui.h.app.settings.in_taskbar());
    }
}

#[test]
fn settings_search_recalls_common_controls_in_both_languages() {
    use crate::extras::{SETTINGS_TAB_APPEARANCE, SETTINGS_TAB_POSITION};
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    let mut missing = Vec::new();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let general = crate::tr!("通用", "General");
        let position = crate::tr!("位置", "Position");
        let focus = crate::tr!("专注与健康", "Focus & Health");
        let cases = [
            (crate::tr!("全屏隐藏", "fullscreen"), crate::tr!("全屏时隐藏", "Hide in Full Screen"), general, 0),
            (crate::tr!("避让应用", "auto avoid"), crate::tr!("自动避让", "Auto-avoid apps"), general, 0),
            (crate::tr!("展开速度", "Expansion speed"), crate::tr!("展开速度", "Expansion speed"), general, 0),
            (crate::tr!("显示器", "monitor"), crate::tr!("显示屏", "Display"), position, SETTINGS_TAB_POSITION),
            (crate::tr!("跟随鼠标", "Follow mouse"), crate::tr!("显示屏", "Display"), position, SETTINGS_TAB_POSITION),
            (crate::tr!("任务栏", "Taskbar"), crate::tr!("停靠", "Dock"), position, SETTINGS_TAB_POSITION),
            (crate::tr!("任务栏位置", "Taskbar Spot"), crate::tr!("停靠", "Dock"), position, SETTINGS_TAB_POSITION),
            (crate::tr!("水平位置", "Horizontal"), crate::tr!("水平位置", "Horizontal"), position, SETTINGS_TAB_POSITION),
            (crate::tr!("极简模式", "Minimal Mode"), crate::tr!("极简刘海", "Minimal Mode"), crate::tr!("外观", "Appearance"), SETTINGS_TAB_APPEARANCE),
            (crate::tr!("喝水间隔", "hydration interval"), crate::tr!("提醒间隔", "Interval"), focus, 2),
            (crate::tr!("每日目标", "Daily Goal"), crate::tr!("每日目标", "Daily Goal"), focus, 2),
            (crate::tr!("天气来源", "Weather source"), crate::tr!("天气来源", "Weather source"), crate::tr!("天气", "Weather"), 12),
            (crate::tr!("温度监测", "Temperature monitoring"), crate::tr!("温度监测", "Temperature monitoring"), crate::tr!("系统性能", "Performance"), 15),
        ];
        for (query, label, page, tab) in cases {
            ui.type_query(query);
            if ui.result(label).is_none() {
                missing.push(format!("{query} → {label} ({page})"));
                continue;
            }
            ui.result_with_page(label, page);
            ui.click_result(label);
            assert_eq!(ui.h.app.settings_tab, tab, "{query}");
            assert_eq!(ui.h.app.settings_search, query);
            assert!(ui.text(page, false).is_some());
        }
    }
    assert!(missing.is_empty(), "缺少控件结果：{}", missing.join("；"));
}

#[test]
fn settings_search_ranks_exact_matches_across_pages_and_keeps_page_navigation() {
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let theme = crate::tr!("主题", "Theme");
        let appearance = crate::tr!("外观", "Appearance");
        ui.type_query(theme);
        let general = ui.result_with_page(theme, crate::tr!("通用", "General"));
        let skin = ui.result_with_page(crate::tr!("皮肤", "Skin"), appearance);
        assert!(general.y < skin.y);

        let query = crate::tr!("自动同步", "Auto Sync");
        let calendar = crate::tr!("日程", "Calendar");
        let tasks = crate::tr!("自动同步待办", "Auto Sync Tasks");
        ui.type_query(query);
        let exact = ui.result_with_page(query, calendar);
        let prefix = ui.result_with_page(tasks, crate::tr!("待办与置物", "Tasks & Shelf"));
        assert!(exact.y < prefix.y, "精确词命中日程，优先于更早页面的待办前缀");
        ui.click_result(query);
        assert_eq!(ui.h.app.settings_tab, 8);
        ui.click_result(tasks);
        assert_eq!(ui.h.app.settings_tab, 4);

        let weather = crate::tr!("天气", "Weather");
        ui.type_query(weather);
        assert!(ui.result(weather).unwrap().y < ui.result(crate::tr!("天气来源", "Weather source")).unwrap().y);
        ui.click_result(weather);
        assert_eq!(ui.h.app.settings_tab, 12);
        if language == Chinese {
            ui.type_query("显示");
            let display = ui.result_with_page("显示屏", "位置");
            let performance = ui.result_with_page("显示在岛上", "系统性能");
            let lyrics = ui.result_with_page("展开时显示歌词", "音乐");
            assert!(display.y < performance.y && performance.y < lyrics.y,
                "按前缀、子串排序，同档保持原来的页面顺序");
            ui.frame(vec![]);
            assert_eq!(ui.result("显示在岛上").unwrap().y, performance.y);
        }
    }
}

#[test]
fn settings_search_follows_control_visibility_without_indexing_private_values() {
    use crate::display_layout::{Bounds, Display};
    use crate::locale::Language::{Chinese, English};
    use crate::model::{Dock, Skin};
    use crate::weather_source_ui::Provider;
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let position = crate::tr!("位置", "Position");
        let horizontal = crate::tr!("水平位置", "Horizontal");
        let vertical = crate::tr!("上下位置", "Vertical");
        let placement = crate::tr!("显示方式", "Placement");
        let blur = crate::tr!("背景模糊", "Background Blur");
        let weather = crate::tr!("天气", "Weather");
        let auto = crate::tr!("自动定位", "Auto-detect");
        let no_results = crate::tr!("未找到匹配的设置", "No matching settings");
        ui.h.app.settings.dock = Dock::Top;
        ui.h.app.settings.avoid_top_bar = false;
        ui.h.app.settings.skin = Skin::Classic;
        for query in [vertical, placement, blur] {
            ui.type_query(query);
            assert!(ui.result(no_results).is_some(), "隐藏控件 {query} 不应出现");
        }
        ui.type_query(crate::tr!("位置偏移", "Position offset"));
        ui.result_with_page(horizontal, position);
        assert!(ui.result(vertical).is_none());
        ui.h.app.settings.dock = Dock::Left;
        ui.frame(vec![]);
        ui.result_with_page(vertical, position);
        assert!(ui.result(horizontal).is_none());
        ui.h.app.settings.avoid_top_bar = true;
        ui.h.app.settings.skin = Skin::GlassDark;
        ui.type_query(placement);
        ui.result_with_page(placement, position);
        ui.type_query(blur);
        ui.result_with_page(blur, crate::tr!("外观", "Appearance"));
        ui.type_query(auto);
        ui.result_with_page(auto, weather);
        ui.h.app.weather_source.selected = Provider::Qweather;
        ui.frame(vec![]);
        assert!(ui.result(no_results).is_some(), "和风天气没有自动定位控件");
        ui.h.app.weather_source.selected = Provider::OpenMeteo;
        ui.h.app.weather_source.displayed = Provider::Qweather;
        ui.frame(vec![]);
        assert!(ui.result(no_results).is_some(), "Open-Meteo 应用前尚无自动定位控件");

        let private_display = "synthetic-private-display-2041";
        let private_calendar = "synthetic-private-calendar-1974";
        let private_key = "synthetic-private-key-3608";
        let bounds = Bounds { left: 0, top: 0, right: 1920, bottom: 1080 };
        ui.h.app.displays = vec![Display {
            id: "display-fixture".into(), label: private_display.into(), bounds, work: bounds,
            auto_bottom: 0, primary: true, dpi: 96, refresh_millihertz: 60_000,
        }];
        ui.h.app.settings.display_id = "display-fixture".into();
        ui.h.app.calendar.config = Some(crate::calendar::Config {
            provider: crate::calendar::Provider::Custom, username: private_calendar.into(),
            href: None, server: None,
        });
        ui.h.app.weather_source.key = private_key.into();
        for query in [private_display, private_calendar, private_key, crate::tr!("悬停等待", "hover delay"),
            crate::tr!("屏", "e"), crate::tr!("全屏隐藏岛仔", "quiet health alerts")]
        {
            ui.type_query(query);
            assert!(ui.result(no_results).is_some(), "不应命中 {query}");
        }
    }
}

#[test]
fn settings_search_keeps_unique_canonical_rows_for_shared_controls() {
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let query = crate::tr!("会议提前", "Alert Lead");
        ui.type_query(query);
        let row = ui.result_with_page(query, crate::tr!("日程", "Calendar"));
        let top = 42.0;
        let titles: Vec<_> = ui.h.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.pos.x < 180.0 && t.pos.y > top => Some(t.galley.text()),
            _ => None,
        }).collect();
        assert_eq!(titles, [query, crate::tr!("日程", "Calendar")]);
        ui.click_at(row);
        assert_eq!(ui.h.app.settings_tab, 8);
    }
}

#[test]
fn settings_search_matches_full_group_names_when_partly_hidden() {
    use crate::app::{FOCUS_PAGE, SHELF_PAGE, TODO_PAGE, WATER_PAGE};
    use crate::locale::Language::{Chinese, English};
    let _guard = ENV_LOCK.lock().unwrap();
    for language in [Chinese, English] {
        let mut ui = SettingsSearchUi::new(language);
        let focus = crate::tr!("专注与健康", "Focus & Health");
        let tasks = crate::tr!("待办与置物", "Tasks & Shelf");
        let hidden = [
            crate::tr!("健康", "Health"), crate::tr!("喝水", "Hydration"),
            crate::tr!("喝水提醒", "Hydration Alerts"), crate::tr!("置物", "Shelf"),
            crate::tr!("记录剪贴板", "Clipboard History"),
        ];
        let no_results = crate::tr!("未找到匹配的设置", "No matching settings");
        for page in [WATER_PAGE, SHELF_PAGE] {
            ui.h.app.settings.visible_pages[page] = false;
            ui.h.app.settings.hidden_settings_pages[page] = true;
        }
        for (title, tab) in [(focus, 2), (tasks, 4)] {
            ui.type_query(title);
            ui.click_result(title);
            assert_eq!(ui.h.app.settings_tab, tab);
            assert!(ui.text(title, false).is_some());
            assert_eq!(ui.h.app.settings_search, title);
            if tab == 2 && language == English { ui.capture("settings-search-en-half-hidden.png"); }
        }
        for query in hidden {
            ui.type_query(query);
            assert!(ui.text(no_results, true).is_some(), "隐藏子页后不应命中 {query}");
        }

        for page in [FOCUS_PAGE, TODO_PAGE] {
            ui.h.app.settings.visible_pages[page] = false;
            ui.h.app.settings.hidden_settings_pages[page] = true;
        }
        for query in hidden.into_iter().chain([focus, tasks, crate::tr!("番茄钟", "Pomodoro"), crate::tr!("待办", "Tasks")]) {
            ui.type_query(query);
            assert!(ui.text(no_results, true).is_some(), "整组隐藏后不应命中 {query}");
        }
    }
}

#[test]
fn settings_search_respects_hidden_builtin_subpages() {
    use crate::app::{MUSIC_PAGE, SHELF_PAGE, WATER_PAGE};
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    ui.h.app.settings.visible_pages[MUSIC_PAGE] = false;
    ui.type_query("歌词");
    ui.click_result("岛上歌词");
    assert_eq!(ui.h.app.settings_tab, 1);
    assert!(!ui.h.app.module_on(MUSIC_PAGE), "关闭但可见的页面可以搜索，跳页不启用它");

    ui.type_query("置物");
    ui.click_result("待办与置物");
    assert_eq!(ui.h.app.settings_tab, 4);
    for page in [WATER_PAGE, SHELF_PAGE] {
        ui.h.app.settings.visible_pages[page] = false;
        ui.h.app.settings.hidden_settings_pages[page] = true;
    }
    for query in ["喝水", "健康", "剪贴板", "置物"] {
        ui.type_query(query);
        assert!(ui.text("未找到匹配的设置", true).is_some(), "隐藏后不应搜到 {query}");
    }
    ui.type_query("待办");
    assert!(ui.text("待办与置物", true).is_some());
    ui.type_query("番茄钟");
    ui.click_result("专注");
    assert_eq!(ui.h.app.settings_tab, 2);
}

#[cfg(feature="sdk-js")]
#[test]
fn settings_search_only_shows_visible_standalone_plugin_names() {
    let _guard = ENV_LOCK.lock().unwrap();
    let mut ui = SettingsSearchUi::new(crate::locale::Language::Chinese);
    let world_clock = "example.world-clock";
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples");
    for example in ["world-clock", "canvas-demo"] {
        ui.h.app.plugins.install(&examples.join(example).join("plugin.json")).unwrap();
    }
    ui.type_query("世界");
    assert!(ui.text("未找到匹配的设置", true).is_some());
    ui.h.app.plugins.enable(world_clock, true).unwrap();
    ui.h.app.plugins.enable("example.canvas-demo", true).unwrap();
    ui.h.app.plugins.set_status_page_display(world_clock, false, false).unwrap();
    ui.frame(vec![]);
    ui.frame(vec![]);
    let result = ui.result("世界时钟").expect("插件设置结果");
    let icon = ui.h.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgb(102,86,171)
            && r.rect.contains(Pos2::new(28.0, result.y)) => Some(r.rect),
        _ => None,
    }).expect("插件结果图标");
    ui.click_at(Pos2::new(145.0, icon.top() - 2.0));
    ui.frame(vec![egui::Event::PointerGone]);
    assert_eq!(ui.h.app.settings_tab, crate::extras::SETTINGS_TAB_PLUGIN_DETAIL);
    assert_eq!(ui.h.app.settings_plugin.as_deref(), Some(world_clock));
    assert!(ui.text("世界时钟", false).is_some());
    assert_eq!(ui.h.app.settings_search, "世界");
    let (plate, clip) = ui.sidebar_highlight(egui::Color32::from_rgb(214,221,232)).unwrap();
    assert_eq!(plate, Rect::from_min_size(Pos2::new(10.0, icon.top() - 4.5), egui::vec2(160.0,32.0)));
    assert!(clip.contains_rect(plate));
    ui.capture("settings-600-light-plugin-selected.png");

    ui.type_query("时钟");
    assert!(ui.result("世界时钟").is_some(), "中文插件名称支持内部匹配");
    ui.type_query("城市和时区");
    assert!(ui.text("未找到匹配的设置", true).is_some(), "插件只按独立页名称搜索");
    ui.h.app.plugins.set_status_page_display(world_clock, false, true).unwrap();
    for query in ["世界时钟", "画布图元"] {
        ui.type_query(query);
        assert!(ui.text("未找到匹配的设置", true).is_some(), "不应搜到 {query}");
    }
}

#[test]
fn hover_switch_general_settings_toggle() {
    use crate::locale::Language::{Chinese,English};
    let _guard=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    for (language,suffix) in [(Chinese,"zh"),(English,"en")] {
        let mut ui=SettingsSearchUi::new(language);
        let label=crate::tr!("悬停切换页面","Switch pages on hover");
        ui.type_query(label);
        ui.click_result(label);
        for _ in 0..3 {ui.frame(vec![]);}
        assert_eq!(ui.h.app.settings_tab,0,"应位于通用设置");
        let row_y=ui.text(label,false).expect("通用设置应显示悬停开关").y;
        ui.capture(&format!("hover-switch-{suffix}-off.png"));
        let switches:Vec<_>=ui.h.shapes.iter().filter_map(|shape|match &shape.shape {
            egui::Shape::Rect(r) if (r.rect.size()-Vec2::new(34.,20.)).length()<0.1
                && shape.clip_rect.contains_rect(r.rect) && r.rect.center().x>400.
                =>Some(r.rect.center()),_=>None,
        }).collect();
        let switch=*switches.iter().filter(|p|p.y>=row_y-4. && p.y-row_y<55.)
            .min_by(|a,b|(a.y-row_y).abs().total_cmp(&(b.y-row_y).abs()))
            .unwrap_or_else(||panic!("应绘制悬停切换开关：标题 y={row_y}, 开关={switches:?}"));
        assert!(!ui.h.app.settings.hover_switch_pages);
        ui.click_at(switch);
        assert!(ui.h.app.settings.hover_switch_pages);
        assert!(crate::model::Settings::load().hover_switch_pages);
        for _ in 0..15 {ui.frame(vec![]);}
        ui.capture(&format!("hover-switch-{suffix}-on.png"));
        ui.click_at(switch);
        assert!(!ui.h.app.settings.hover_switch_pages);
    }
}

//! 同时模拟窗口事件和 Windows 独立采样的鼠标状态，核对松手后的实际存盘顺序。
use daozai::app::{App, Cmd, Env, Options, CANVAS_W, PW, SHELF_PAGE, WIN_H, WIN_W};
use daozai::model::Shelf;
use eframe::egui::{self, Event, Pos2, Rect};
use std::{env, fs};

#[test]
fn shelf_reorder_follows_release_even_when_the_mouse_moves_away() {
    let dir = env::temp_dir().join(format!("daozai-shelf-drop-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    env::set_var("DAOZAI_DATA_DIR", &dir);
    let files: Vec<_> = (1..=3).map(|i| dir.join(format!("资料{i}.txt"))).collect();
    for file in &files { fs::write(file, "原件").unwrap(); }

    let at = |x, y| egui::pos2((WIN_W - PW) / 2.0 + x, y);
    let button = |pos, pressed| Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
    };
    let first = at(164., 67.);
    let second = at(204., 60.);
    let outside = at(200., 165.);
    // 三张卡片的中心分别在 141.5、209.5、277.5。抓住第三张左上角，目标按鼠标位置计算。
    for (preview, up, native, target) in [
        (Some(first), first, false, 0),
        (Some(first), at(177., 69.), false, 0), // 松手时轻微越过分界
        (Some(first), second, false, 1),
        (Some(first), at(142., 13.), false, 0),
        (Some(first), at(142., 125.), false, 0),
        (Some(first), at(12., 60.), false, 0),
        (Some(first), outside, false, 2),
        (Some(second), first, true, 0),
        (Some(first), outside, true, 2),
        (None, first, false, 0), // 移动和松手都在下一帧
    ] {
        Shelf { items: files.clone() }.save();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 1e9 });
        app.show_page(SHELF_PAGE);
        let mut env = Env { clock:"09:41:00".into(), today:"2026-10-28".into(), ..Default::default() };
        let mut frame = |cursor, events, down| {
            env.t += 1.0 / 60.0;
            env.cursor = Some(cursor);
            env.primary_down = down;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(CANVAS_W, WIN_H))),
                time: Some(env.t), events, focused: true, ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| {
                    let win = Rect::from_min_size(ui.max_rect().min, egui::vec2(WIN_W, WIN_H));
                    let out = app.frame(ui, win, &env);
                    assert!(!out.cmds.iter().any(|c| matches!(c, Cmd::DragFiles(_) | Cmd::Open(_))));
                });
            });
        };
        let grip = at(255., 39.);
        for _ in 0..36 { frame(grip, vec![Event::PointerMoved(grip)], None); }
        frame(grip, vec![button(grip, true)], None);
        if let Some(p) = preview { frame(p, vec![Event::PointerMoved(p)], Some(true)); }
        assert_eq!(Shelf::load().items, files);
        let mut expected = files.clone();
        expected[target..].rotate_right(1);
        if native {
            frame(up, vec![], Some(false));
            assert_eq!(Shelf::load().items, expected);
        }
        // 排队的松手事件后面还有一次移动。光标离开不应推翻松手时的落点。
        frame(outside, vec![Event::PointerMoved(up), button(up, false), Event::PointerMoved(outside)], Some(false));
        assert_eq!(Shelf::load().items, expected, "预览 {preview:?}，松手 {up:?}，系统先报松手 {native}");
        assert!(!app.needs_drag_input());
    }
    for file in files {
        assert_eq!(fs::read_to_string(&file).unwrap(), "原件");
        fs::remove_file(file).unwrap();
    }
    fs::remove_file(dir.join("shelf.txt")).unwrap();
    let _ = fs::remove_dir(dir);
}

use super::*;
use crate::app::{Cmd, CALENDAR_PAGE, FOCUS_PAGE, MAIL_PAGE, TODO_PAGE, WATER_PAGE};

fn meeting(uid:&str)->crate::mail::Meeting {
    crate::mail::Meeting{join:None,
        uid:uid.into(), title:uid.into(), at:"09:50".into(),
        start:chrono::Local::now().timestamp()+300, end:None, all_day:false,
    }
}

#[test]
fn closing_modules_clears_visible_and_queued_reminders() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    for (page,title,second) in [
        (FOCUS_PAGE,"专注计时","专注计时"),
        (WATER_PAGE,"喝水时间到了",crate::app::SIT_TITLE),
        (TODO_PAGE,"待办到时间了","待办到时间了"),
        (CALENDAR_PAGE,"会议提醒","会议提醒"),
        (MAIL_PAGE,"新邮件","会议提醒"),
    ] {
        let mut h=H::new();
        let emit=|app:&mut App,title:&str,body:&str| {
            if title=="会议提醒" {
                let source=if page==MAIL_PAGE {"邮件邀请"}else{"本机日程"};
                app.meeting_alert(meeting(body),source.into(),CALENDAR_PAGE);
            }else{app.alert(title,body,page,true);}
        };
        emit(&mut h.app,title,"当前提醒");
        h.app.tick_alerts();
        assert_eq!(h.app.notice.as_ref().unwrap().title,title);
        h.app.hud_notice=h.app.notice.clone();
        emit(&mut h.app,second,"排队提醒");
        if page==MAIL_PAGE {h.app.meeting_alert(meeting("另一个来源"),"本机日程".into(),CALENDAR_PAGE);}
        h.app.alert("系统音量","模拟系统提示",page,true);

        h.app.set_page_visible(page,false);
        assert!(h.app.notice.is_none() && h.app.hud_notice.is_none(),"{page} 的原提醒仍在显示");
        emit(&mut h.app,title,"关闭后进入的提醒");
        emit(&mut h.app,second,"关闭后进入的排队提醒");
        let expected=if page==MAIL_PAGE {vec!["会议提醒","系统音量"]}else{vec!["系统音量"]};
        assert_eq!(h.app.alerts.iter().map(|alert|alert.title.as_str()).collect::<Vec<_>>(),expected);
        assert_eq!(h.app.pending.iter().filter_map(|cmd|match cmd{
            Cmd::Notify(title,_,_)=>Some(title.as_str()),_=>None,
        }).collect::<Vec<_>>(),expected);
        assert!(!h.app.history.iter().any(|alert|alert.body.contains("关闭后进入")));
        assert!(h.app.health_badges().is_empty());

        h.app.set_page_visible(page,true);
        h.app.tick_alerts();
        assert_eq!(h.app.notice.as_ref().unwrap().title,expected[0]);
        if page==WATER_PAGE {
            assert_eq!(h.app.health_badges(),crate::extras::HealthReminder::ALL);
        }
    }
}

#[test]
fn reopening_reminder_modules_checks_due_items_again() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();h.frame(vec![]);
    for page in [FOCUS_PAGE,WATER_PAGE,TODO_PAGE,CALENDAR_PAGE] {h.app.set_page_visible(page,false);}
    h.app.settings.water_start=0;h.app.settings.water_end=0;h.app.settings.lunch_rest=false;
    h.app.water.remind=true;h.app.last_reminder=h.t-3600.0;
    h.app.todos.items.push(crate::model::TodoItem{text:"交周报".into(),due:Some("2026-10-28 09:40".into()),..Default::default()});
    h.app.calendar.local.push(crate::local_calendar::Entry{event:meeting("周会"),reminder:Some(15)});
    h.frame(vec![]);
    assert!(h.app.history.is_empty());
    assert!(!h.app.todos.items[0].reminded && h.app.mail.fired.is_empty());
    for page in [FOCUS_PAGE,WATER_PAGE,TODO_PAGE,CALENDAR_PAGE] {h.app.set_page_visible(page,true);}
    h.frame(vec![]);
    for title in ["喝水时间到了","待办到时间了","会议提醒"] {
        assert!(h.app.history.iter().any(|alert|alert.title==title),"重新开启后应检查 {title}");
    }
    assert!(!h.app.pomo.running,"重新开启专注不自动启动计时");
}

#[test]
fn reopening_calendar_retries_interrupted_month_sync() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let cfg=crate::calendar::Config{provider:crate::calendar::Provider::WeCom,username:"test".into(),href:None,server:None};
    crate::calendar::save_config(&cfg).unwrap();
    h.app.calendar=crate::app::CalendarState::load();
    h.app.request_calendar_month(false);
    assert!(h.app.calendar.view.loading && h.app.calendar.feeds[0].month.loading);
    h.app.calendar.testing=true;
    h.app.calendar.form.open=true;
    h.app.pending.push(Cmd::CalendarSync);
    h.app.set_page_visible(CALENDAR_PAGE,false);
    assert!(!h.app.calendar.view.loading && !h.app.calendar.feeds[0].month.loading);
    assert!(!h.app.calendar.testing && !h.app.calendar.form.open);
    assert!(h.app.pending.is_empty());
    h.app.open_calendar(None);
    h.app.request_calendar_month(true);
    assert!(h.app.settings_open);
    assert!(!h.app.calendar.view.loading && h.app.pending.is_empty());
    h.app.set_page_visible(CALENDAR_PAGE,true);
    h.app.open_calendar(None);
    assert!(h.app.calendar.view.loading);
    assert!(h.app.pending.iter().any(|cmd|matches!(cmd,Cmd::CalendarMonth(_))));
}

fn meeting_with_link(link:&str)->crate::mail::Meeting {
    crate::mail::Meeting{join:Some(link.into()),end:Some(chrono::Local::now().timestamp()+3900),..meeting("产品方案评审")}
}

/// 设置 `DAOZAI_MEETING_PREVIEW_DIR` 时保存画面，供人工核对排版。
fn meeting_preview(h:&mut H,name:&str) {
    let Some(dest)=std::env::var_os("DAOZAI_MEETING_PREVIEW_DIR") else {return;};
    let dest=std::path::PathBuf::from(dest);std::fs::create_dir_all(&dest).unwrap();
    let mut raster=feature_raster_sized(crate::app::CANVAS_W,WIN_H);
    for _ in 0..40 {
        h.t+=1.0/60.0;
        let now=chrono::Local::now();
        let env=Env{t:h.t,clock:now.format("%H:%M:%S").to_string(),today:now.format("%Y-%m-%d").to_string(),date:"12月22日 周二".into(),cursor:h.cursor,..Default::default()};
        let raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(crate::app::CANVAS_W,WIN_H))),time:Some(h.t),focused:true,
            events:h.cursor.map(|p|vec![egui::Event::PointerMoved(p)]).unwrap_or_default(),
            viewports:std::iter::once((egui::ViewportId::ROOT,egui::ViewportInfo{native_pixels_per_point:Some(2.0),..Default::default()})).collect(),..Default::default()};
        let output=h.ctx.run(raw,|ctx|{egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx,|ui|{
            h.app.frame(ui,Rect::from_min_size(Pos2::ZERO,Vec2::new(WIN_W,WIN_H)),&env);
        });});
        raster.update_textures(&output.textures_delta);
        raster.buf.fill([0.20,0.24,0.32,1.0]);
        raster.draw(&h.ctx.tessellate(output.shapes,output.pixels_per_point),output.pixels_per_point);
        raster.free_textures(&output.textures_delta);
    }
    let mut rgba=Vec::new();raster.to_rgba8(&mut rgba);
    let image=image::RgbaImage::from_raw((crate::app::CANVAS_W*2.0)as u32,(WIN_H*2.0)as u32,rgba).unwrap();
    image::imageops::crop_imm(&image,200,0,880,470).to_image().save(dest.join(format!("{name}.png"))).unwrap();
}

fn opened_urls(h:&H)->Vec<&str> {
    h.cmds.iter().chain(&h.app.pending).filter_map(|cmd|match cmd{Cmd::OpenUrl(url)=>Some(url.as_str()),_=>None}).collect()
}

#[test]
fn meeting_reminder_joins_only_after_a_click() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    for (name,link,label) in [
        ("notice-tencent","https://meeting.tencent.com/dm/AbC123","加入腾讯会议"),
        ("notice-meet","https://meet.google.com/abc-defg-hij","加入 Google Meet"),
    ] {
        let mut h=H::new();h.frame(vec![]);
        h.app.meeting_alert(meeting_with_link(link),"飞书".into(),CALENDAR_PAGE);
        // 第二个来源没有链接，也不能让按钮消失。
        h.app.meeting_alert(meeting("产品方案评审"),"邮件邀请".into(),CALENDAR_PAGE);
        for _ in 0..60 {h.frame(vec![]);}
        meeting_preview(&mut h,name);
        assert!(opened_urls(&h).is_empty(),"未点击时不能打开链接");
        h.cmds.clear();h.app.pending.clear();
        h.app.notice.as_mut().unwrap().at=h.t;
        h.frame(vec![]);
        h.click_text(label);
        assert_eq!(opened_urls(&h),[link]);
        assert!(h.app.notice.is_none());
    }
}

#[test]
fn calendar_page_offers_join_for_the_next_meeting() {
    let _guard=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let link="https://meeting.tencent.com/dm/AbC123";
    let mut h=H::new();h.frame(vec![]);
    h.app.calendar.local=vec![crate::local_calendar::Entry{event:meeting_with_link(link),reminder:None}];
    h.app.open_calendar(None);
    h.hover(H::local(250.0,20.0),1.0);
    meeting_preview(&mut h,"calendar-join");
    h.click_text("加入腾讯会议");
    assert_eq!(opened_urls(&h),[link]);
}

#[test]
fn local_events_keep_a_safe_join_link() {
    let link="https://meeting.tencent.com/dm/AbC123";
    let entry=crate::local_calendar::Entry{event:meeting_with_link(link),reminder:Some(15)};
    let edited=crate::local_calendar::Draft::edit(&entry).entry().unwrap();
    assert_eq!(edited.event.join.as_deref(),Some(link));
    let row=|join:&str|format!(r#"[{{"uid":"a","title":"会","start":100,"end":200,"join":"{join}"}}]"#);
    assert_eq!(crate::local_calendar::decode(row(link).as_bytes()).unwrap()[0].event.join.as_deref(),Some(link));
    assert_eq!(crate::local_calendar::decode(row("https://evil.example/j/1").as_bytes()).unwrap()[0].event.join,None);
    assert_eq!(crate::local_calendar::decode(br#"[{"uid":"a","title":"x","start":100,"end":200}]"#).unwrap()[0].event.join,None);
}

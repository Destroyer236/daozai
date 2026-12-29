//! 连续动画与切歌后保留的堆内存应有界，字体预热和单帧临时分配不计入增长。
use std::{alloc::{GlobalAlloc,Layout,System},sync::atomic::{AtomicUsize,Ordering}};
use daozai::app::{App,Env,Options,WIN_W,WIN_H};
use eframe::egui;

struct CountingAllocator;
static LIVE:AtomicUsize=AtomicUsize::new(0);
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self,layout:Layout)->*mut u8 {
        let ptr=System.alloc(layout);if !ptr.is_null(){LIVE.fetch_add(layout.size(),Ordering::Relaxed);}ptr
    }
    unsafe fn dealloc(&self,ptr:*mut u8,layout:Layout){System.dealloc(ptr,layout);LIVE.fetch_sub(layout.size(),Ordering::Relaxed);}
    unsafe fn realloc(&self,ptr:*mut u8,old:Layout,size:usize)->*mut u8 {
        let next=System.realloc(ptr,old,size);
        if !next.is_null(){if size>=old.size(){LIVE.fetch_add(size-old.size(),Ordering::Relaxed);}else{LIVE.fetch_sub(old.size()-size,Ordering::Relaxed);}}
        next
    }
}
#[global_allocator]
static ALLOCATOR:CountingAllocator=CountingAllocator;
static MEASURE:std::sync::Mutex<()>=std::sync::Mutex::new(());

#[test]
fn animated_font_sizes_keep_the_glyphs_without_retaining_every_size(){
    let _measure=MEASURE.lock().unwrap_or_else(|e|e.into_inner());
    let fonts=egui::epaint::text::Fonts::new(1.25,4096,Default::default());
    // 电量数字随展开进度从 100% 缩至 80%，各次动画的采样时刻略有不同。
    let draw=|size:f32|{
        fonts.begin_pass(1.25,4096);
        let font=egui::FontId::proportional(size);
        ['7','2'].map(|c|fonts.glyph_width(&font,c))
    };
    let widths=[6.6,6.0,5.28].map(draw);
    for i in 0..512 {draw(6.6-1.32*i as f32/511.0);}
    let _=fonts.font_image_delta();
    let before=LIVE.load(Ordering::Relaxed);
    for i in 0..10_000 {draw(6.6-1.32*i as f32/9999.0);}
    let retained=LIVE.load(Ordering::Relaxed).saturating_sub(before);
    assert_eq!([6.6,6.0,5.28].map(draw),widths);
    assert!(fonts.font_image_delta().is_none(),"字号缓存回收时不应重建字形图集");
    assert!(retained<256*1024,"动画中间字号持续累积，新增 {retained} 字节");
}

#[test]
fn changing_songs_does_not_retain_per_song_animation_state(){
    let _measure=MEASURE.lock().unwrap_or_else(|e|e.into_inner());
    let root=std::env::temp_dir().join(format!("daozai-lyrics-memory-{}",std::process::id()));
    std::env::set_var("DAOZAI_DATA_DIR",&root);
    for expanded in [false,true] {
    let ctx=egui::Context::default();let mut app=App::new(&ctx,Options{fetch_lyrics:false,pet_idle:1e9});
    app.settings.island_lyrics=true;app.settings.pet=false;
    if expanded{app.show_page(0);}
    let lyrics=daozai::lyrics::parse_lrc("[00:00]切歌后的当前歌词\n[00:10]下一句歌词");
    let mut env=Env{clock:"16:00:00".into(),today:"2026-11-04".into(),
        media:daozai::smtc::NowPlaying{source:"cloudmusic.exe".into(),artist:"测试".into(),duration:120.0,position:5.0,playing:true,..Default::default()},..Default::default()};
    fn draw(ctx:&egui::Context,app:&mut App,env:&mut Env){
        env.t+=1.0/60.0;
        let _=ctx.run(egui::RawInput{time:Some(env.t),screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(WIN_W,WIN_H))),..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{app.frame(ui,egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(WIN_W,WIN_H)),env);});
        });
    }
    if expanded{env.cursor=Some(egui::pos2(WIN_W/2.0,12.0));}
    let mut baseline=0;
    for song in 0..13_000 {
        env.media.title=format!("测试歌曲 {song}");env.media.song_id=Some(song+1);
        draw(&ctx,&mut app,&mut env);
        app.set_lyrics(&env.media.title,"测试",120.0,lyrics.clone());
        draw(&ctx,&mut app,&mut env);
        if song==999{baseline=LIVE.load(Ordering::Relaxed);}
    }
    let retained=LIVE.load(Ordering::Relaxed).saturating_sub(baseline);
    println!("展开={expanded}，切换额外 12000 首歌曲后，新增保留堆内存：{retained} 字节");
    assert!(retained<128*1024,"历史歌曲的动画状态持续累积：新增 {retained} 字节");
    }
}

use super::{Painter, WgpuConfiguration};
use crate::{WgpuError, WgpuSetup};
use egui::{Color32, Context, Event, RawInput, Rect, UserData, ViewportId};
use std::sync::Arc;
use winit::{
    dpi::PhysicalSize, event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows,
    window::Window,
};

/// 使用真实 DX12 队列和交换链，注入可重复的取帧失败。
pub fn verify_dx12_surface_recovery() {
    let mut config = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        // 用设备上限复现读回缓冲分配失败，不耗尽机器的真实内存。
        let descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut desc = descriptor(adapter);
            desc.required_limits.max_buffer_size = 1024 * 1024;
            desc
        });
    }
    let ctx = Context::default();
    let mut painter = pollster::block_on(Painter::new(ctx.clone(), config, 1, None, false, false));
    if painter
        .instance
        .enumerate_adapters(wgpu::Backends::DX12)
        .is_empty()
    {
        eprintln!("当前环境没有 DX12 适配器，跳过硬件回归");
        return;
    }

    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    #[allow(deprecated)]
    let window = event_loop
        .create_window(
            Window::default_attributes()
                .with_visible(false)
                .with_inner_size(PhysicalSize::new(64, 64)),
        )
        .unwrap();
    match pollster::block_on(painter.set_window(ViewportId::ROOT, Some(Arc::new(window)))) {
        Ok(()) => {}
        Err(WgpuError::NoSuitableAdapterFound(..)) => {
            eprintln!("当前环境的 DX12 适配器不支持窗口交换链，跳过硬件回归");
            return;
        }
        Err(error) => panic!("初始化 DX12 测试窗口失败：{error}"),
    }
    let state = painter.render_state().unwrap();
    assert_eq!(state.adapter.get_info().backend, wgpu::Backend::Dx12);

    let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.));
    let mut texture = ctx.load_texture(
        "取帧失败期间更新的纹理",
        egui::ColorImage::new([1, 1], Color32::RED),
        Default::default(),
    );
    let draw = |painter: &mut Painter, image, screenshot| {
        let output = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                ctx.layer_painter(egui::LayerId::background()).image(
                    image,
                    screen,
                    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
            },
        );
        let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(!meshes.is_empty());
        painter.paint_and_update_textures(
            ViewportId::ROOT,
            output.pixels_per_point,
            [0.; 4],
            &meshes,
            &output.textures_delta,
            if screenshot {
                vec![UserData::default()]
            } else {
                Vec::new()
            },
        );
    };

    draw(&mut painter, texture.id(), false);
    state.device.poll(wgpu::Maintain::Wait);
    let buffer_count = || state.device.get_internal_counters().hal.buffers.read();
    // 模拟远程桌面切换时连续超时，确认交换链重新配置后恢复正常提交。
    for count in [1, 2, 0, 1] {
        painter.surface_error_for_test = Some(wgpu::SurfaceError::Timeout);
        draw(&mut painter, texture.id(), false);
        assert!(!painter.last_presented(), "超时的子窗口必须重试，不能复用这帧");
        assert_eq!(painter.surfaces[&ViewportId::ROOT].timeouts.count, count);
    }
    let timeouts = &mut painter.surfaces.get_mut(&ViewportId::ROOT).unwrap().timeouts;
    assert!(timeouts.retry_at.is_some());
    timeouts.retry_at = Some(web_time::Instant::now());
    for _ in 0..2 {
        painter.surface_error_for_test = Some(wgpu::SurfaceError::Timeout);
        draw(&mut painter, texture.id(), false);
    }
    assert_eq!(painter.surfaces[&ViewportId::ROOT].timeouts.count, 0);
    assert!(painter.surfaces[&ViewportId::ROOT].timeouts.retry_at.unwrap() > web_time::Instant::now());
    draw(&mut painter, texture.id(), false);
    assert!(painter.surfaces[&ViewportId::ROOT].timeouts.retry_at.is_none());
    state.device.poll(wgpu::Maintain::Wait);
    let baseline = buffer_count();
    assert!(baseline > 0, "回归测试需要启用 DX12 缓冲计数");

    texture.set(
        egui::ColorImage::new([1, 1], Color32::GREEN),
        Default::default(),
    );
    let retired = ctx.load_texture(
        "跳帧中上传并释放的纹理",
        egui::ColorImage::new([1, 1], Color32::BLUE),
        Default::default(),
    );
    let retired_id = retired.id();
    drop(retired);
    for batch in 0..8 {
        for _ in 0..64 {
            painter.surface_error_for_test = Some(wgpu::SurfaceError::Outdated);
            draw(&mut painter, texture.id(), false);
        }
        // 已排队但从未提交的上传，即使 poll(Wait) 也不会释放。
        state.device.poll(wgpu::Maintain::Wait);
        let count = buffer_count();
        assert!(
            count <= baseline + 4,
            "第 {} 批跳帧后 DX12 缓冲持续积压：{baseline} → {count}",
            batch + 1
        );
    }
    assert!(state.renderer.read().texture(&retired_id).is_none());

    // 768 × 512 需要 1.5 MiB。只跳过读回，不能退出、交付坏帧或丢掉纹理更新。
    let resize = |painter: &mut Painter, w: u32, h: u32| {
        painter.on_window_resized(ViewportId::ROOT, w.try_into().unwrap(), h.try_into().unwrap());
    };
    resize(&mut painter, 768, 512);
    draw(&mut painter, texture.id(), true);
    state.device.poll(wgpu::Maintain::Wait);
    assert!(painter.capture_rx.try_recv().is_err(), "缓冲分配失败时不应交付截图");
    assert!(painter.capture_retry_at.is_some(), "分配失败后应限制重试频率");
    resize(&mut painter, 64, 64);
    painter.capture_retry_at = Some(web_time::Instant::now() + std::time::Duration::from_secs(60));
    draw(&mut painter, texture.id(), true);
    state.device.poll(wgpu::Maintain::Wait);
    assert!(painter.capture_rx.try_recv().is_err(), "等待重试期间不应继续申请读回缓冲");
    painter.capture_retry_at = Some(web_time::Instant::now());
    draw(&mut painter, texture.id(), true);
    assert!(painter.capture_retry_at.is_none());
    state.device.poll(wgpu::Maintain::Wait);
    let mut events = Vec::new();
    painter.handle_screenshots(&mut events);
    let image = events
        .into_iter()
        .find_map(|event| match event {
            Event::Screenshot { image, .. } => Some(image),
            _ => None,
        })
        .expect("取帧恢复后应成功生成截图");
    let [width, height] = image.size;
    let pixel = image.pixels[(height / 2) * width + width / 2];
    assert_eq!(pixel, Color32::GREEN, "恢复首帧应显示跳帧期间更新的纹理");
    assert!(painter.last_presented());
    // 收起时不再靠绘制下一张图推动队列，当前帧必须能独立交付，且不能唤醒额外一帧。
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = wakes.clone();
    ctx.set_request_repaint_callback(move |_| {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    draw(&mut painter, texture.id(), true);
    wakes.store(0, std::sync::atomic::Ordering::Relaxed);
    let mut events = Vec::new();
    let start = std::time::Instant::now();
    while events.is_empty() && start.elapsed().as_secs() < 3 {
        painter.handle_screenshots(&mut events);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(matches!(events.as_slice(), [Event::Screenshot { .. }]), "没有后续绘制也要交付");
    assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 0);

    // 取一块未按行对齐的半透明内容，对照同一张整图逐像素核对边缘和原点。
    let region = crate::capture::ReadbackRegion { surface: [64, 64], origin: [13, 9], size: [37, 41] };
    let mut frames = vec![];
    for (direct, crop, layer) in [
        (false, None, false), (true, None, false), (true, Some(region), false),
        (true, Some(region), true), (true, None, false),
    ] {
        let surface=&painter.surfaces[&ViewportId::ROOT];
        if direct {
            Painter::configure_surface(ViewportId::ROOT, surface, &state, &painter.configuration).unwrap();
        } else {
            let mut config=surface.surface.get_default_config(&state.adapter, 64, 64).unwrap();
            config.format=state.target_format;
            config.usage=wgpu::TextureUsages::RENDER_ATTACHMENT;
            surface.surface.configure(&state.device, &config);
        }
        let output = ctx.run(RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
            ctx.layer_painter(egui::LayerId::background()).circle_filled(
                egui::pos2(29.25, 27.5), 15.25, Color32::from_rgba_unmultiplied(30, 150, 240, 182),
            );
        });
        painter.paint_and_update_textures_with_readback_region(
            ViewportId::ROOT, output.pixels_per_point, [0.; 4],
            &mut ctx.tessellate(output.shapes, output.pixels_per_point),
            &output.textures_delta, vec![UserData::default()], crop, layer,
        );
        state.device.poll(wgpu::Maintain::Wait);
        let (_, data, frame) = painter.capture_rx.try_recv().unwrap();
        assert_eq!(data[0].data.as_ref().and_then(|d| d.downcast_ref::<crate::capture::ReadbackRegion>()), crop.as_ref());
        assert_eq!(painter.screen_capture_state.as_ref().unwrap().direct(), direct);
        assert_eq!(painter.last_presented(), !layer, "分层窗口已接管时不再呈现整张主窗");
        frames.push(frame);
    }
    assert!(frames[0]==frames[1],"直接读回和中间纹理应逐像素相同");
    assert_eq!(frames[2].size, [37, 41]);
    assert!(frames[2] == frames[3], "小画布与整窗截取结果不一致");
    assert!(frames[0] == frames[4], "切回普通窗口后首帧应正常呈现");
    assert!(frames[2].pixels.iter().any(|p| p.a() != 0 && p.a() != 255));
    for y in 0..41 {
        for x in 0..37 {
            assert_eq!(frames[0][(x + 13, y + 9)], frames[2][(x, y)]);
        }
    }
    println!(
        "{}：连续跳过 512 帧，缓冲数 {} → {}，恢复首帧纹理正常",
        state.adapter.get_info().name,
        baseline,
        buffer_count()
    );
}

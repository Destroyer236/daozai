//! OpenGL 初始化失败时使用独立的图形后端。
//!
//! 典型场景：笔记本接扩展坞 / DisplayLink 外接屏、远程桌面、显卡驱动缺失时，窗口所在的显示设备
//! 只有 Windows 自带的 OpenGL 1.1（GDI Generic），egui_glow 报「requires OpenGL 2.0+」。
//! 这时改用 Direct3D 12 重新启动，不需要用户拔扩展坞。

/// 兼容图形后端（低功耗显卡优先）：指定 Direct3D 12 或 Vulkan。
fn compatible(mut options:eframe::NativeOptions,backends:eframe::wgpu::Backends)->eframe::NativeOptions {
    options.renderer=eframe::Renderer::Wgpu;
    let handle_error=options.wgpu_options.on_surface_error.clone();
    options.wgpu_options.on_surface_error=std::sync::Arc::new(move |error| match error {
        eframe::wgpu::SurfaceError::Lost | eframe::wgpu::SurfaceError::Outdated =>
            eframe::egui_wgpu::SurfaceErrorAction::RecreateSurface,
        other=>handle_error(other),
    });
    #[cfg(all(windows, feature = "sdk-material"))]
    if backends!=eframe::wgpu::Backends::DX12 {options.wgpu_options.direct_composition=false;}
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup)=&mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends=backends;
        setup.power_preference=power_preference(std::env::var("DAOZAI_GPU").ok().as_deref());
        // DX12 在一块显卡上渲染、再交给另一块显卡驱动的屏幕显示时，部分驱动（AMD 核显 + 独显直连，#351）
        // 每次呈现都会泄漏几百 KB 进程内存。优先用驱动岛所在屏幕的显卡，避开跨显卡呈现。
        #[cfg(windows)]
        if backends==eframe::wgpu::Backends::DX12 {
            let prefer_high=setup.power_preference==eframe::wgpu::PowerPreference::HighPerformance;
            setup.native_adapter_selector=Some(std::sync::Arc::new(move|adapters,surface|select_display_adapter(adapters,surface,prefer_high)));
        }
        // 默认的 Performance 让 DX12 分配器按 256MB 显存块 + 64MB 上传块预留。核显没有独立显存，
        // 这些都算进岛仔进程内存（实测 60MB → 530MB）。岛仔的纹理只有几 MB，按小块分配即可。
        let base=setup.device_descriptor.clone();
        setup.device_descriptor=std::sync::Arc::new(move|adapter|small_memory_blocks(base(adapter),backends));
    }
    options
}
/// 选择兼容渲染用的显卡时考虑的条件。
#[derive(Clone,Copy,Debug,Default,PartialEq)]
struct AdapterFit {
    /// 岛所在的屏幕接在这块显卡上。
    owns_island_display:bool,
    /// 这块显卡至少驱动一块屏幕（独显直连时核显一块都不驱动）。
    drives_display:bool,
    integrated:bool,
    discrete:bool,
}

/// 先选驱动岛所在屏幕的显卡，其次选驱动任意屏幕的显卡，最后按功耗偏好。条件相同时保持系统枚举顺序。
fn pick_adapter(fits:&[AdapterFit],prefer_high:bool)->Option<usize> {
    let power=|fit:&AdapterFit|if prefer_high {fit.discrete} else {fit.integrated};
    (0..fits.len()).max_by_key(|&index|{
        let fit=&fits[index];
        (fit.owns_island_display,fit.drives_display,power(fit),std::cmp::Reverse(index))
    })
}

#[cfg(windows)]
fn select_display_adapter(adapters:&[eframe::wgpu::Adapter],surface:Option<&eframe::wgpu::Surface<'_>>,prefer_high:bool)->Result<eframe::wgpu::Adapter,String> {
    let usable:Vec<&eframe::wgpu::Adapter>=adapters.iter()
        .filter(|adapter|surface.is_none_or(|surface|adapter.is_surface_supported(surface)))
        .collect();
    let island=island_monitor(&daozai::model::Settings::load().display_id,&daozai::display_layout::connected());
    let fits:Vec<AdapterFit>=usable.iter().map(|adapter|{
        let kind=adapter.get_info().device_type;
        let monitors=adapter_monitors(adapter);
        AdapterFit{
            owns_island_display:island.is_some_and(|island|monitors.contains(&island)),
            drives_display:!monitors.is_empty(),
            integrated:kind==eframe::wgpu::DeviceType::IntegratedGpu,
            discrete:kind==eframe::wgpu::DeviceType::DiscreteGpu,
        }
    }).collect();
    let index=pick_adapter(&fits,prefer_high).ok_or_else(||"没有能显示到岛仔窗口的 DX12 显卡".to_string())?;
    Ok(usable[index].clone())
}

/// 岛体所在屏幕的 HMONITOR。未选屏幕或所选屏幕未连接时为主屏，跟随鼠标时为光标所在的屏幕。
#[cfg(windows)]
pub(crate) fn island_monitor(display_id:&str,displays:&[daozai::display_layout::Display])->Option<isize> {
    use windows::Win32::{Foundation::POINT,Graphics::Gdi::{MonitorFromPoint,MONITOR_DEFAULTTOPRIMARY}};
    let (x,y)=if display_id==daozai::follow_display::FOLLOW_CURSOR {
        crate::desktop_cursor().unwrap_or_default()
    } else {
        let b=daozai::display_layout::selected(displays,display_id)?.bounds;
        (b.left+(b.right-b.left)/2,b.top+(b.bottom-b.top)/2)
    };
    let monitor=unsafe{MonitorFromPoint(POINT{x,y},MONITOR_DEFAULTTOPRIMARY)};
    (!monitor.is_invalid()).then_some(monitor.0 as isize)
}

/// 这块 DX12 显卡当前驱动的屏幕。
#[cfg(windows)]
pub(crate) fn adapter_monitors(adapter:&eframe::wgpu::Adapter)->Vec<isize> {
    let Some(raw)=(unsafe{adapter.as_hal::<eframe::wgpu::hal::api::Dx12,_,_>(|hal|hal.map(|adapter|adapter.raw_dxgi_adapter().clone()))}) else {return Vec::new()};
    (0..).map_while(|index|unsafe{raw.EnumOutputs(index)}.ok())
        .filter_map(|output|unsafe{output.GetDesc()}.ok())
        .filter(|desc|desc.AttachedToDesktop.as_bool())
        .map(|desc|desc.Monitor.0 as isize)
        .collect()
}

/// 排障用：`DAOZAI_GPU=high` 在双显卡电脑上改用独立显卡，其余情况沿用低功耗显卡。
fn power_preference(value:Option<&str>)->eframe::wgpu::PowerPreference {
    if value.is_some_and(|value|value.trim().eq_ignore_ascii_case("high")) {eframe::wgpu::PowerPreference::HighPerformance}
    else {eframe::wgpu::PowerPreference::LowPower}
}
fn small_memory_blocks(mut descriptor:eframe::wgpu::DeviceDescriptor<'static>,backends:eframe::wgpu::Backends)->eframe::wgpu::DeviceDescriptor<'static>{
    // DX12 按绑定上限预建整张描述符表。常驻纹理只有几十张，保留 1.6 万个位置。
    descriptor.required_limits.max_non_sampler_bindings=if backends==eframe::wgpu::Backends::DX12 {16_384} else {65_536};
    // DX12 和 Vulkan 都从 4 MiB 起分配，大画布可按需扩展，不降低分辨率。
    descriptor.memory_hints=eframe::wgpu::MemoryHints::Manual{
        suballocated_device_memory_block_size:(4*1024*1024)..(8*1024*1024),
    };
    descriptor
}

/// 兼容渲染优先使用 Direct3D 12，普通启动失败后交给外层尝试 OpenGL。
fn launch_compatible(options:eframe::NativeOptions,launch:&mut impl FnMut(eframe::NativeOptions)->eframe::Result<()>)->eframe::Result<()> {
    // 玻璃透镜只能用 Direct3D 12。用户选了它就按它启动，以前留下的 Vulkan 偏好只用于其他皮肤。
    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    let lens=options.wgpu_options.direct_composition && builtin_lens_selected(&daozai::model::Settings::load());
    #[cfg(not(all(windows, feature = "sdk-js", feature = "sdk-material")))]
    let lens=false;
    launch_compatible_with(daozai::renderer::compat_prefers_vulkan() && !lens,options,launch)
}

/// `prefer_vulkan`：Direct3D 12 在这台电脑上内存失控过（见 `renderer::request_backend_fallback`），先用 Vulkan。
fn launch_compatible_with(prefer_vulkan:bool,options:eframe::NativeOptions,launch:&mut impl FnMut(eframe::NativeOptions)->eframe::Result<()>)->eframe::Result<()> {
    if prefer_vulkan {
        match launch(compatible(options.clone(),eframe::wgpu::Backends::VULKAN)) {
            Err(eframe::Error::Wgpu(_))=>{}
            result=>return result,
        }
    }
    let first=launch(compatible(options.clone(),eframe::wgpu::Backends::DX12));
    #[cfg(all(windows, feature = "sdk-material"))]
    let first=match first {
        Err(eframe::Error::Wgpu(eframe::egui_wgpu::WgpuError::DirectComposition(_))) if options.wgpu_options.direct_composition=>{
            let mut fallback=options.clone();
            fallback.wgpu_options.direct_composition=false;
            launch(compatible(fallback,eframe::wgpu::Backends::DX12))
        }
        result=>result,
    };
    // Direct3D 12 失败后不再自动尝试 Vulkan：装了多个虚拟显示适配器的机器上，
    // vulkan-1.dll 会在枚举时进程级崩溃（0xc0000005），Rust 的错误捕获接不住。
    // 把错误交回 run_with 的 OpenGL 兜底；Vulkan 仅在 prefer_vulkan 时显式启用。
    first
}

pub fn run(options:eframe::NativeOptions,launch:impl FnMut(eframe::NativeOptions)->eframe::Result<()>)->eframe::Result<()> {
    // 上次崩在显卡 OpenGL 驱动里时，崩溃处理留下的标记会在这里转成设置。
    let _=daozai::renderer::apply_pending_fallback();
    let renderer=std::env::var("DAOZAI_RENDERER").unwrap_or_default();
    run_with_renderer(&renderer,options,launch)
}

#[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
pub(crate) fn builtin_lens_selected(settings: &daozai::model::Settings) -> bool {
    settings.skin.is_lens()
        && !daozai::sdk_spike::LocalPlugins::startup_has_selected_skin(
            &daozai::model::config_dir().join("local-plugins"),
        )
}

/// 排障时 `wgpu` 走正常的兼容后端顺序，`vulkan` 只尝试 Vulkan。
fn run_with_renderer(renderer:&str,options:eframe::NativeOptions,mut launch:impl FnMut(eframe::NativeOptions)->eframe::Result<()>)->eframe::Result<()> {
    let renderer=renderer.trim();
    if renderer.eq_ignore_ascii_case("vulkan") {
        if matches!(&options.wgpu_options.wgpu_setup,eframe::egui_wgpu::WgpuSetup::Existing(setup)
            if setup.adapter.get_info().backend!=eframe::wgpu::Backend::Vulkan)
        {
            return Err(eframe::Error::AppCreation("强制 Vulkan 渲染要求使用 Vulkan 设备".into()));
        }
        daozai::renderer::set_compat_active(true);
        return launch(compatible(options,eframe::wgpu::Backends::VULKAN)).map_err(|error|{
            daozai::renderer::set_compat_active(false);
            eframe::Error::AppCreation(format!("强制 Vulkan 渲染启动失败：{error}").into())
        });
    }
    let forced=renderer.eq_ignore_ascii_case("wgpu");
    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    let (compat_enabled, lens) = {
        let settings = daozai::model::Settings::load();
        (settings.render_compat, !daozai::material::falling_back() && builtin_lens_selected(&settings))
    };
    #[cfg(not(all(windows, feature = "sdk-js", feature = "sdk-material")))]
    let (compat_enabled, lens) = (!forced && daozai::renderer::compat_requested(), false);
    let compat_first=forced || compat_enabled || lens;
    #[cfg(all(windows, feature = "sdk-material"))]
    let options={
        let mut options=options;
        let debug=daozai::material::debug_requested();
        #[cfg(feature="sdk-js")]
        let installed=compat_enabled && !daozai::material::falling_back() && !debug
            && daozai::sdk_spike::LocalPlugins::startup_material(&daozai::model::config_dir().join("local-plugins"));
        #[cfg(not(feature="sdk-js"))]
        let installed=false;
        daozai::material::configure_startup(&mut options,compat_first,debug || lens || installed);
        options
    };
    run_with(compat_first,options,launch)
}

fn opengl(mut options:eframe::NativeOptions)->eframe::NativeOptions {
    options.renderer=eframe::Renderer::Glow;
    #[cfg(all(windows, feature = "sdk-material"))]
    {options.wgpu_options.direct_composition=false;}
    options
}

fn run_with(compat_first:bool,options:eframe::NativeOptions,mut launch:impl FnMut(eframe::NativeOptions)->eframe::Result<()>)->eframe::Result<()> {
    if compat_first {
        // 兼容渲染是被要求的（设置、崩溃标记或环境变量），但这台电脑可能根本没有 DX12 / Vulkan 设备
        // （远程桌面、虚拟机、只有基本显示适配器、老显卡）。这时退回 OpenGL，不让用户每次都打不开。
        daozai::renderer::set_compat_active(true);
        let error=match launch_compatible(options.clone(),&mut launch) {
            Err(error @ eframe::Error::Wgpu(_))=>error,
            result=>return result,
        };
        daozai::renderer::set_compat_active(false);
        return launch(opengl(options)).map_err(|fallback|eframe::Error::AppCreation(format!(
            "兼容图形后端无法启动：{error}\nOpenGL 也无法启动：{fallback}\n请安装电脑厂商提供的显卡驱动后重试。"
        ).into()));
    }
    let options=opengl(options);
    let fallback_options=options.clone();
    let error=match launch(options) {
        Ok(())=>return Ok(()),
        Err(error @ (eframe::Error::OpenGL(_)|eframe::Error::Glutin(_)|eframe::Error::NoGlutinConfigs(..)))=>error,
        Err(error)=>return Err(error),
    };
    daozai::renderer::set_compat_active(true);
    launch_compatible(fallback_options,&mut launch).map_err(|fallback|eframe::Error::AppCreation(format!(
        "OpenGL 初始化失败：{error}\n兼容图形后端也无法启动：{fallback}\n请安装电脑厂商提供的显卡驱动后重试。"
    ).into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_timeouts_recover_without_reconfiguring_every_frame() {
        let mut window=eframe::egui_wgpu::winit::SurfaceTimeouts::default();
        assert!(!window.recover(true));
        assert!(!window.recover(false));
        assert!(!window.recover(true));
        assert!(!window.recover(true));
        assert!(window.recover(true));
        for _ in 0..9 { assert!(!window.recover(true),"连续快速超时不应反复重配交换链"); }
        assert!(!window.recover(false));
        assert!(!window.recover(true));
        assert!(!window.recover(true));
        assert!(window.recover(true),"取帧恢复后再次中断应重新计数");
    }

    #[test]
    fn opengl_20_failure_retries_without_opengl(){
        let mut attempts=0;
        let result=run_with(false,eframe::NativeOptions::default(),|options|{
            attempts+=1;
            if attempts==1 {
                assert_eq!(options.renderer,eframe::Renderer::Glow);
                return Err(eframe::Error::OpenGL("egui_glow requires OpenGL 2.0+.".to_owned().into()));
            }
            assert_eq!(options.renderer,eframe::Renderer::Wgpu);
            let eframe::egui_wgpu::WgpuSetup::CreateNew(setup)=options.wgpu_options.wgpu_setup else{panic!("应创建兼容图形设备")};
            assert!(!setup.instance_descriptor.backends.contains(eframe::wgpu::Backends::GL));
            Ok(())
        });
        assert!(result.is_ok());assert_eq!(attempts,2);
    }

    #[test]
    fn compatible_surface_recovers_only_when_the_display_changed(){
        use eframe::{egui_wgpu::SurfaceErrorAction, wgpu::{Backends, SurfaceError}};
        for backend in [Backends::DX12, Backends::VULKAN] {
            let options=compatible(eframe::NativeOptions::default(),backend);
            let handle=options.wgpu_options.on_surface_error;
            for error in [SurfaceError::Lost,SurfaceError::Outdated] {
                assert!(matches!(handle(error), SurfaceErrorAction::RecreateSurface));
            }
            for error in [SurfaceError::Timeout,SurfaceError::OutOfMemory,SurfaceError::Other] {
                assert!(matches!(handle(error), SurfaceErrorAction::SkipFrame));
            }
        }
    }

    #[test]
    fn compatible_rendering_does_not_auto_retry_vulkan_after_dx12_failure(){
        let mut backends=Vec::new();
        let result=launch_compatible(eframe::NativeOptions::default(),&mut |options|{
            let eframe::egui_wgpu::WgpuSetup::CreateNew(setup)=options.wgpu_options.wgpu_setup else{panic!("应创建兼容图形设备")};
            backends.push(setup.instance_descriptor.backends);
            Err(eframe::Error::Wgpu(eframe::egui_wgpu::WgpuError::NoSuitableAdapterFound("测试".into())))
        });
        assert!(result.is_err(),"Direct3D 12 失败应把错误交回 run_with 的 OpenGL 兜底");
        assert_eq!(backends,[eframe::wgpu::Backends::DX12],"不能再自动尝试 Vulkan");
    }

    #[test]
    fn forced_vulkan_tries_only_vulkan(){
        let mut attempts=0;
        run_with_renderer(" Vulkan ",eframe::NativeOptions::default(),|options|{
            attempts+=1;
            assert_eq!(options.renderer,eframe::Renderer::Wgpu);
            let eframe::egui_wgpu::WgpuSetup::CreateNew(setup)=options.wgpu_options.wgpu_setup else{panic!("应创建 Vulkan 设备")};
            assert_eq!(setup.instance_descriptor.backends,eframe::wgpu::Backends::VULKAN);
            Ok(())
        }).unwrap();
        assert_eq!(attempts,1);
    }

    #[test]
    fn forced_vulkan_error_does_not_try_another_backend(){
        let mut attempts=0;
        let error=run_with_renderer("vulkan",eframe::NativeOptions::default(),|_|{
            attempts+=1;
            Err(no_adapter())
        }).unwrap_err().to_string();
        assert_eq!(attempts,1);
        assert!(error.contains("Vulkan") && error.contains("测试"),"{error}");
    }

    #[cfg(all(windows, feature = "sdk-material"))]
    #[test]
    fn compatible_fallbacks_drop_the_transparent_swapchain() {
        let mut options=eframe::NativeOptions::default();
        daozai::material::configure_startup(&mut options,true,true);
        let mut attempts=Vec::new();
        run_with(true,options,|options|{
            attempts.push((options.renderer,options.wgpu_options.direct_composition));
            if options.renderer==eframe::Renderer::Wgpu {Err(no_adapter())} else {Ok(())}
        }).unwrap();
        assert_eq!(attempts,[
            (eframe::Renderer::Wgpu,true),
            (eframe::Renderer::Glow,false),
        ]);
    }

    #[cfg(all(windows, feature = "sdk-material"))]
    #[test]
    fn direct_composition_failure_retries_ordinary_dx12() {
        let mut options=eframe::NativeOptions::default();
        daozai::material::configure_startup(&mut options,true,true);
        let mut attempts=Vec::new();
        launch_compatible(options,&mut |options|{
            let eframe::egui_wgpu::WgpuSetup::CreateNew(setup)=options.wgpu_options.wgpu_setup else{panic!("应创建兼容图形设备")};
            let direct_composition=options.wgpu_options.direct_composition;
            attempts.push((setup.instance_descriptor.backends,direct_composition));
            if direct_composition {
                Err(eframe::Error::Wgpu(eframe::egui_wgpu::WgpuError::DirectComposition("测试".into())))
            } else {Ok(())}
        }).unwrap();
        assert_eq!(attempts,[(eframe::wgpu::Backends::DX12,true),(eframe::wgpu::Backends::DX12,false)]);
    }

    #[test]
    fn compatible_rendering_uses_small_gpu_memory_blocks(){
        let base=eframe::wgpu::DeviceDescriptor{label:Some("egui wgpu device"),required_limits:eframe::wgpu::Limits{max_texture_dimension_2d:8192,..Default::default()},..Default::default()};
        let dx12=small_memory_blocks(base.clone(),eframe::wgpu::Backends::DX12);
        assert!(matches!(dx12.memory_hints,eframe::wgpu::MemoryHints::Manual{suballocated_device_memory_block_size} if suballocated_device_memory_block_size.start==4*1024*1024));
        assert_eq!(dx12.required_limits.max_texture_dimension_2d,8192);
        assert_eq!(dx12.required_limits.max_non_sampler_bindings,16_384);
        let descriptor=small_memory_blocks(base,eframe::wgpu::Backends::VULKAN);
        assert!(matches!(descriptor.memory_hints,eframe::wgpu::MemoryHints::Manual{suballocated_device_memory_block_size} if suballocated_device_memory_block_size.start==4*1024*1024),"Vulkan 也应使用适合小窗口的分配块");
        assert_eq!(descriptor.required_limits.max_texture_dimension_2d,8192,"保留 egui 的其他设备要求");
        assert_eq!(descriptor.required_limits.max_non_sampler_bindings,65_536);
    }

    #[test]
    fn application_errors_do_not_restart_the_application(){
        let mut attempts=0;
        assert!(run_with(false,eframe::NativeOptions::default(),|_|{
            attempts+=1;Err(eframe::Error::AppCreation("应用初始化失败".into()))
        }).is_err());
        assert_eq!(attempts,1);
    }

    #[test]
    fn successful_opengl_run_is_not_restarted(){
        let mut attempts=0;
        run_with(false,eframe::NativeOptions::default(),|options|{
            attempts+=1;assert_eq!(options.renderer,eframe::Renderer::Glow);Ok(())
        }).unwrap();
        assert_eq!(attempts,1);
    }

    fn no_adapter()->eframe::Error { eframe::Error::Wgpu(eframe::egui_wgpu::WgpuError::NoSuitableAdapterFound("测试".into())) }

    #[test]
    fn requested_compat_without_any_adapter_falls_back_to_opengl(){
        let mut renderers=Vec::new();
        let result=run_with(true,eframe::NativeOptions::default(),|options|{
            renderers.push(options.renderer);
            if options.renderer==eframe::Renderer::Wgpu {Err(no_adapter())} else {Ok(())}
        });
        assert!(result.is_ok());
        assert_eq!(renderers,[eframe::Renderer::Wgpu,eframe::Renderer::Glow],"DX12 没有设备时直接退回 OpenGL，不再自动尝试 Vulkan");
    }

    #[test]
    fn requested_compat_that_works_does_not_try_opengl(){
        let mut renderers=Vec::new();
        run_with(true,eframe::NativeOptions::default(),|options|{renderers.push(options.renderer);Ok(())}).unwrap();
        assert_eq!(renderers,[eframe::Renderer::Wgpu]);
    }

    #[test]
    fn requested_compat_app_errors_do_not_try_opengl(){
        let mut attempts=0;
        assert!(run_with(true,eframe::NativeOptions::default(),|_|{attempts+=1;Err(eframe::Error::AppCreation("应用初始化失败".into()))}).is_err());
        assert_eq!(attempts,1);
    }

    #[test]
    fn requested_compat_and_opengl_failures_are_both_reported(){
        let error=run_with(true,eframe::NativeOptions::default(),|options|{
            if options.renderer==eframe::Renderer::Wgpu {Err(no_adapter())} else {Err(eframe::Error::OpenGL("OpenGL 2.0".to_owned().into()))}
        }).unwrap_err().to_string();
        assert!(error.contains("测试") && error.contains("OpenGL 2.0"),"{error}");
    }

    #[test]
    fn both_failures_are_preserved_in_the_report(){
        let mut attempts=0;
        let error=run_with(false,eframe::NativeOptions::default(),|_|{
            attempts+=1;
            if attempts==1{Err(eframe::Error::OpenGL("OpenGL 2.0".to_owned().into()))}
            else{Err(eframe::Error::AppCreation("没有可用的图形设备".into()))}
        }).unwrap_err().to_string();
        assert!(error.contains("OpenGL 2.0") && error.contains("没有可用的图形设备"));
        assert_eq!(attempts,2);
    }
}

/// #351：兼容渲染选显卡与后端回退。
#[cfg(test)]
mod adapter_tests {
    use super::*;

    fn no_adapter()->eframe::Error { eframe::Error::Wgpu(eframe::egui_wgpu::WgpuError::NoSuitableAdapterFound("测试".into())) }

    #[test]
    fn display_adapter_wins_over_power_preference(){
        let integrated=AdapterFit{integrated:true,..Default::default()};
        let discrete=AdapterFit{discrete:true,..Default::default()};
        let driving=|fit:AdapterFit|AdapterFit{drives_display:true,..fit};
        let island=|fit:AdapterFit|AdapterFit{owns_island_display:true,drives_display:true,..fit};
        // 独显直连：核显不驱动任何屏幕，改用独显（#351）。
        assert_eq!(pick_adapter(&[integrated,driving(discrete)],false),Some(1));
        // 混合模式、岛在独显接的外接屏上：用独显，避免跨显卡呈现。
        assert_eq!(pick_adapter(&[driving(integrated),island(discrete)],false),Some(1));
        // 混合模式、岛在核显接的内屏上：保持核显，省电。
        assert_eq!(pick_adapter(&[island(integrated),driving(discrete)],false),Some(0));
        assert_eq!(pick_adapter(&[island(integrated),driving(discrete)],true),Some(0),"排障开关不改屏幕所属显卡");
        // 都不驱动屏幕（远程桌面、虚拟显示器）：按功耗偏好。
        assert_eq!(pick_adapter(&[discrete,integrated],false),Some(1));
        assert_eq!(pick_adapter(&[discrete,integrated],true),Some(0));
        // 条件相同时保持系统枚举顺序。
        assert_eq!(pick_adapter(&[integrated,integrated],false),Some(0));
        assert_eq!(pick_adapter(&[],false),None);
    }

    #[test]
    fn dx12_memory_fallback_starts_with_vulkan_then_dx12(){
        let backends=|prefer_vulkan:bool,fail:&[eframe::wgpu::Backends]|{
            let mut tried=Vec::new();
            let result=launch_compatible_with(prefer_vulkan,eframe::NativeOptions::default(),&mut |options|{
                let eframe::egui_wgpu::WgpuSetup::CreateNew(setup)=options.wgpu_options.wgpu_setup else{panic!("应创建兼容图形设备")};
                tried.push(setup.instance_descriptor.backends);
                if fail.contains(&setup.instance_descriptor.backends) {Err(no_adapter())} else {Ok(())}
            });
            (result.is_ok(),tried)
        };
        use eframe::wgpu::Backends;
        assert_eq!(backends(true,&[]),(true,vec![Backends::VULKAN]),"先用 Vulkan");
        assert_eq!(backends(true,&[Backends::VULKAN]),(true,vec![Backends::VULKAN,Backends::DX12]),"Vulkan 不可用时回到 DX12");
        assert_eq!(backends(true,&[Backends::VULKAN,Backends::DX12]),(false,vec![Backends::VULKAN,Backends::DX12]),"不重复尝试 Vulkan");
        assert_eq!(backends(false,&[]),(true,vec![Backends::DX12]));
    }

    #[test]
    fn gpu_override_only_switches_to_high_performance(){
        use eframe::wgpu::PowerPreference::{HighPerformance,LowPower};
        assert_eq!(power_preference(None),LowPower);
        assert_eq!(power_preference(Some(" High ")),HighPerformance);
        assert_eq!(power_preference(Some("low")),LowPower);
        assert_eq!(power_preference(Some("nvidia")),LowPower,"无法识别的值沿用默认");
    }
}

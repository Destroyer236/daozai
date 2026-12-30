#![allow(clippy::missing_errors_doc)]
#![allow(clippy::undocumented_unsafe_blocks)]

use crate::capture::{capture_channel, CaptureReceiver, CaptureSender, CaptureState, ReadbackRegion};
use crate::{renderer, RenderState, SurfaceErrorAction, WgpuConfiguration};
use egui::{Context, Event, UserData, ViewportId, ViewportIdMap, ViewportIdSet};
use std::{
    num::NonZeroU32,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

static SURFACE_FAILURES: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
static SKIPPED_FRAME_SUBMISSIONS: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
fn window_present_mode(
    viewport: ViewportId, backend: wgpu::Backend, vendor: u32, mode: wgpu::PresentMode,
) -> wgpu::PresentMode {
    // Intel 的 Windows Vulkan 驱动在反复销毁 FIFO 子窗时会遗留事件句柄。
    // 只调整自动模式下的子窗，主窗与显式指定的模式保持原样。
    if viewport != ViewportId::ROOT && backend == wgpu::Backend::Vulkan
        && vendor == 0x8086 && mode == wgpu::PresentMode::AutoVsync
    {
        wgpu::PresentMode::AutoNoVsync
    } else {
        mode
    }
}

#[cfg(all(test, windows))]
#[test]
fn only_intel_vulkan_secondary_windows_use_automatic_nonblocking_present() {
    use wgpu::{Backend::{Dx12, Vulkan}, PresentMode::{AutoNoVsync, AutoVsync, Fifo}};
    let settings = ViewportId::from_hash_of("settings");
    assert_eq!(window_present_mode(settings, Vulkan, 0x8086, AutoVsync), AutoNoVsync);
    assert_eq!(window_present_mode(ViewportId::ROOT, Vulkan, 0x8086, AutoVsync), AutoVsync);
    assert_eq!(window_present_mode(settings, Dx12, 0x8086, AutoVsync), AutoVsync);
    assert_eq!(window_present_mode(settings, Vulkan, 0x10de, AutoVsync), AutoVsync);
    assert_eq!(window_present_mode(settings, Vulkan, 0x8086, Fifo), Fifo);
}

#[cfg(all(windows, feature = "surface-test"))]
mod surface_recovery_test;
#[cfg(all(windows, feature = "surface-test"))]
#[doc(hidden)]
pub use surface_recovery_test::verify_dx12_surface_recovery;

/// 取出采样期间的取帧失败计数（超时、过期、丢失、内存不足、其他）和跳帧提交次数。
pub fn take_surface_failures() -> ([usize; 5], usize) {
    (
        std::array::from_fn(|i| SURFACE_FAILURES[i].swap(0, Ordering::Relaxed)),
        SKIPPED_FRAME_SUBMISSIONS.swap(0, Ordering::Relaxed),
    )
}

/// 每个窗口独立统计连续超时，成功取帧或遇到其他错误后重新计数。
#[derive(Default)]
pub struct SurfaceTimeouts {
    count: u8,
    retry_at: Option<web_time::Instant>,
}

impl SurfaceTimeouts {
    /// 单次阻塞仍跳帧，持续阻塞时才重建交换链。
    pub fn recover(&mut self, timeout: bool) -> bool {
        if !timeout {
            *self = Self::default();
            return false;
        }
        self.count += 1;
        if self.count < 3 { return false; }
        self.count = 0;
        // 快速超时期间仍允许窗口处理消息，限制交换链重配频率。
        let now = web_time::Instant::now();
        if self.retry_at.is_some_and(|retry| now < retry) { return false; }
        self.retry_at = Some(now + std::time::Duration::from_secs(2));
        true
    }
}

struct SurfaceState {
    timeouts: SurfaceTimeouts,
    surface: wgpu::Surface<'static>,
    alpha_mode: wgpu::CompositeAlphaMode,
    width: u32,
    height: u32,
    #[cfg(all(windows, feature = "direct-composition"))]
    dcomp: Option<DirectCompositionTarget>,
}

#[cfg(all(windows, feature = "direct-composition"))]
use std::sync::atomic::AtomicIsize;
#[cfg(all(windows, feature = "direct-composition"))]
use windows::Win32::Graphics::DirectComposition::IDCompositionDevice;

#[cfg(all(windows, feature = "direct-composition"))]
static DCOMP_HWND: AtomicIsize = AtomicIsize::new(0);
#[cfg(all(windows, feature = "direct-composition"))]
static DCOMP_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// 查询此窗口是否已经启用 DirectComposition 透明交换链。
#[cfg(all(windows, feature = "direct-composition"))]
pub fn direct_composition_active(hwnd: isize) -> bool {
    hwnd != 0 && DCOMP_HWND.load(Ordering::Relaxed) == hwnd
}

/// 判断根窗口能否使用空闲等待的重绘节奏。
#[cfg(all(windows, feature = "direct-composition"))]
pub fn has_direct_composition_surface() -> bool {
    DCOMP_HWND.load(Ordering::Relaxed) != 0
}

/// 取出最近一次 DirectComposition 初始化或配置错误。
#[cfg(all(windows, feature = "direct-composition"))]
pub fn take_direct_composition_error() -> Option<String> {
    DCOMP_ERROR.lock().unwrap().take()
}

/// 保存错误，供宿主写入材质诊断日志。
#[cfg(all(windows, feature = "direct-composition"))]
pub fn record_direct_composition_error(error: String) {
    *DCOMP_ERROR.lock().unwrap() = Some(error);
}

#[cfg(all(windows, feature = "direct-composition"))]
struct DirectCompositionTarget {
    hwnd: isize,
    device: IDCompositionDevice,
    _target: windows::Win32::Graphics::DirectComposition::IDCompositionTarget,
    _window: Arc<winit::window::Window>,
}

#[cfg(all(windows, feature = "direct-composition"))]
impl Drop for DirectCompositionTarget {
    fn drop(&mut self) {
        let _ = DCOMP_HWND.compare_exchange(self.hwnd, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

#[cfg(all(windows, feature = "direct-composition"))]
fn create_direct_composition_surface(
    window: Arc<winit::window::Window>,
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Surface<'static>, DirectCompositionTarget), crate::WgpuError> {
    use crate::WgpuError::DirectComposition;
    use windows::core::Interface as _;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::DirectComposition::DCompositionCreateDevice2;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

    let RawWindowHandle::Win32(win32) = window.window_handle()?.as_raw() else {
        return Err(DirectComposition("无法取得 Win32 窗口句柄".into()));
    };
    let hwnd = win32.hwnd.get();

    // 用同一 DXGI 适配器创建 D3D11 设备，兼顾无法从 D3D12 查询 IDXGIDevice 的驱动。
    let dxgi_adapter = unsafe {
        adapter.as_hal::<wgpu::hal::api::Dx12, _, _>(|hal| {
            hal.map(|adapter| adapter.raw_dxgi_adapter().clone())
        })
    }
    .ok_or_else(|| DirectComposition("当前适配器未使用 Direct3D 12".into()))?;
    let mut d3d11: Option<ID3D11Device> = None;
    unsafe {
        D3D11CreateDevice(
            &dxgi_adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            None,
            Default::default(),
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d11),
            None,
            None,
        )
    }
    .map_err(|error| DirectComposition(format!("D3D11CreateDevice：{error}")))?;
    let d3d11 = d3d11.ok_or_else(|| DirectComposition("D3D11CreateDevice 未返回设备".into()))?;
    let dxgi_device: IDXGIDevice = d3d11
        .cast()
        .map_err(|error| DirectComposition(format!("IDXGIDevice：{error}")))?;
    let device: IDCompositionDevice = unsafe { DCompositionCreateDevice2(&dxgi_device) }
        .map_err(|error| DirectComposition(format!("DCompositionCreateDevice2：{error}")))?;
    let visual = unsafe { device.CreateVisual() }
        .map_err(|error| DirectComposition(format!("CreateVisual：{error}")))?;
    let target = unsafe { device.CreateTargetForHwnd(HWND(hwnd as *mut _), true) }
        .map_err(|error| DirectComposition(format!("CreateTargetForHwnd：{error}")))?;
    unsafe { target.SetRoot(&visual) }
        .map_err(|error| DirectComposition(format!("SetRoot：{error}")))?;

    // wgpu-hal 持有 visual 的 COM 引用。SurfaceState 先释放 Surface，再释放 target 和窗口。
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CompositionVisual(
            visual.as_raw(),
        ))?
    };
    Ok((
        surface,
        DirectCompositionTarget {
            hwnd,
            device,
            _target: target,
            _window: window,
        },
    ))
}

#[cfg(all(windows, feature = "direct-composition"))]
fn configure_direct_composition(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    target: &DirectCompositionTarget,
) -> Result<(), crate::WgpuError> {
    use crate::WgpuError::DirectComposition;
    use wgpu::ErrorFilter;

    for filter in [
        ErrorFilter::Validation,
        ErrorFilter::Internal,
        ErrorFilter::OutOfMemory,
    ] {
        device.push_error_scope(filter);
    }
    surface.configure(device, config);
    let mut error = None;
    for _ in 0..3 {
        error = error.or(pollster::block_on(device.pop_error_scope()));
    }
    if let Some(error) = error {
        return Err(DirectComposition(error.to_string()));
    }
    // wgpu-hal 已给 visual 设置交换链内容，此处提交 DComp 合成树。
    unsafe { target.device.Commit() }
        .map_err(|error| DirectComposition(format!("Commit：{error}")))?;
    DCOMP_HWND.store(target.hwnd, Ordering::Relaxed);
    Ok(())
}

/// Everything you need to paint egui with [`wgpu`] on [`winit`].
///
/// Alternatively you can use [`crate::Renderer`] directly.
///
/// NOTE: all egui viewports share the same painter.
pub struct Painter {
    context: Context,
    configuration: WgpuConfiguration,
    msaa_samples: u32,
    support_transparent_backbuffer: bool,
    dithering: bool,
    depth_format: Option<wgpu::TextureFormat>,
    screen_capture_state: Option<CaptureState>,
    capture_retry_at: Option<web_time::Instant>,
    last_presented: bool,
    layer_texture: Option<wgpu::Texture>,
    #[cfg(windows)]
    layer_failed: bool,

    instance: wgpu::Instance,
    render_state: Option<RenderState>,
    #[cfg(all(windows, feature = "surface-test"))]
    surface_error_for_test: Option<wgpu::SurfaceError>,
    #[cfg(all(windows, feature = "direct-composition"))]
    direct_composition_error: Option<crate::WgpuError>,

    // Per viewport/window:
    depth_texture_view: ViewportIdMap<wgpu::TextureView>,
    msaa_texture_view: ViewportIdMap<wgpu::TextureView>,
    surfaces: ViewportIdMap<SurfaceState>,
    capture_tx: CaptureSender,
    capture_rx: CaptureReceiver,
}

impl Painter {
    /// Manages [`wgpu`] state, including surface state, required to render egui.
    ///
    /// Only the [`wgpu::Instance`] is initialized here. Device selection and the initialization
    /// of render + surface state is deferred until the painter is given its first window target
    /// via [`set_window()`](Self::set_window). (Ensuring that a device that's compatible with the
    /// native window is chosen)
    ///
    /// Before calling [`paint_and_update_textures()`](Self::paint_and_update_textures) a
    /// [`wgpu::Surface`] must be initialized (and corresponding render state) by calling
    /// [`set_window()`](Self::set_window) once you have
    /// a [`winit::window::Window`] with a valid `.raw_window_handle()`
    /// associated.
    pub async fn new(
        context: Context,
        configuration: WgpuConfiguration,
        msaa_samples: u32,
        depth_format: Option<wgpu::TextureFormat>,
        support_transparent_backbuffer: bool,
        dithering: bool,
    ) -> Self {
        let (capture_tx, capture_rx) = capture_channel();
        let instance = configuration.wgpu_setup.new_instance().await;

        Self {
            context,
            configuration,
            msaa_samples,
            support_transparent_backbuffer,
            dithering,
            depth_format,
            screen_capture_state: None,
            capture_retry_at: None,
            last_presented: false,
            layer_texture: None,
            #[cfg(windows)]
            layer_failed: false,

            instance,
            render_state: None,
            #[cfg(all(windows, feature = "surface-test"))]
            surface_error_for_test: None,
            #[cfg(all(windows, feature = "direct-composition"))]
            direct_composition_error: None,

            depth_texture_view: Default::default(),
            surfaces: Default::default(),
            msaa_texture_view: Default::default(),

            capture_tx,
            capture_rx,
        }
    }

    /// 取出根窗口在运行期发生的 DirectComposition 错误。
    #[cfg(all(windows, feature = "direct-composition"))]
    pub fn take_direct_composition_error(&mut self) -> Option<crate::WgpuError> {
        self.direct_composition_error.take()
    }

    /// Get the [`RenderState`].
    ///
    /// Will return [`None`] if the render state has not been initialized yet.
    pub fn render_state(&self) -> Option<RenderState> {
        self.render_state.clone()
    }

    fn configure_surface(
        viewport_id: ViewportId,
        surface_state: &SurfaceState,
        render_state: &RenderState,
        config: &WgpuConfiguration,
    ) -> Result<(), crate::WgpuError> {
        profiling::function_scope!();

        let width = surface_state.width;
        let height = surface_state.height;

        #[cfg(windows)]
        let adapter = render_state.adapter.get_info();
        #[cfg(windows)]
        let present_mode = window_present_mode(viewport_id, adapter.backend, adapter.vendor, config.present_mode);
        #[cfg(not(windows))]
        let present_mode = {
            let _ = viewport_id;
            config.present_mode
        };
        let mut surf_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: render_state.target_format,
            present_mode,
            alpha_mode: surface_state.alpha_mode,
            view_formats: vec![render_state.target_format],
            ..surface_state
                .surface
                .get_default_config(&render_state.adapter, width, height)
                .expect("The surface isn't supported by this adapter")
        };

        if let Some(desired_maximum_frame_latency) = config.desired_maximum_frame_latency {
            surf_config.desired_maximum_frame_latency = desired_maximum_frame_latency;
        }

        #[cfg(all(windows, feature = "direct-composition"))]
        if let Some(target) = &surface_state.dcomp {
            return configure_direct_composition(
                &surface_state.surface,
                &render_state.device,
                &surf_config,
                target,
            );
        }

        // 普通 DX12 窗口可以在呈现前直接读回；透明合成和不支持复制的表面沿用原路径。
        #[cfg(windows)]
        if adapter.backend == wgpu::Backend::Dx12
            && surface_state.surface.get_capabilities(&render_state.adapter).usages.contains(wgpu::TextureUsages::COPY_SRC)
        {
            surf_config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        surface_state.surface.configure(&render_state.device, &surf_config);
        Ok(())
    }

    /// Updates (or clears) the [`winit::window::Window`] associated with the [`Painter`]
    ///
    /// This creates a [`wgpu::Surface`] for the given Window (as well as initializing render
    /// state if needed) that is used for egui rendering.
    ///
    /// This must be called before trying to render via
    /// [`paint_and_update_textures`](Self::paint_and_update_textures)
    ///
    /// # Portability
    ///
    /// _In particular it's important to note that on Android a it's only possible to create
    /// a window surface between `Resumed` and `Paused` lifecycle events, and Winit will panic on
    /// attempts to query the raw window handle while paused._
    ///
    /// On Android [`set_window`](Self::set_window) should be called with `Some(window)` for each
    /// `Resumed` event and `None` for each `Paused` event. Currently, on all other platforms
    /// [`set_window`](Self::set_window) may be called with `Some(window)` as soon as you have a
    /// valid [`winit::window::Window`].
    ///
    /// # Errors
    /// If the provided wgpu configuration does not match an available device.
    pub async fn set_window(
        &mut self,
        viewport_id: ViewportId,
        window: Option<Arc<winit::window::Window>>,
    ) -> Result<(), crate::WgpuError> {
        profiling::scope!("Painter::set_window"); // profile_function gives bad names for async functions

        if let Some(window) = window {
            let size = window.inner_size();
            if !self.surfaces.contains_key(&viewport_id) {
                #[cfg(all(windows, feature = "direct-composition"))]
                if self.configuration.direct_composition && viewport_id == ViewportId::ROOT {
                    return self.add_direct_composition_surface(window).await;
                }

                let surface = self.instance.create_surface(window)?;
                self.add_surface(surface, viewport_id, size).await?;
            }
        } else {
            #[cfg(all(windows, feature = "direct-composition"))]
            if self.configuration.direct_composition {
                self.surfaces.remove(&viewport_id);
                return Ok(());
            }

            log::warn!("No window - clearing all surfaces");
            self.surfaces.clear();
        }
        Ok(())
    }

    /// Updates (or clears) the [`winit::window::Window`] associated with the [`Painter`] without taking ownership of the window.
    ///
    /// Like [`set_window`](Self::set_window) except:
    ///
    /// # Safety
    /// The user is responsible for ensuring that the window is alive for as long as it is set.
    pub async unsafe fn set_window_unsafe(
        &mut self,
        viewport_id: ViewportId,
        window: Option<&winit::window::Window>,
    ) -> Result<(), crate::WgpuError> {
        profiling::scope!("Painter::set_window_unsafe"); // profile_function gives bad names for async functions

        if let Some(window) = window {
            let size = window.inner_size();
            if !self.surfaces.contains_key(&viewport_id) {
                let surface = unsafe {
                    self.instance
                        .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::from_window(&window)?)?
                };
                self.add_surface(surface, viewport_id, size).await?;
            }
        } else {
            log::warn!("No window - clearing all surfaces");
            self.surfaces.clear();
        }
        Ok(())
    }

    #[cfg(all(windows, feature = "direct-composition"))]
    async fn add_direct_composition_surface(
        &mut self,
        window: Arc<winit::window::Window>,
    ) -> Result<(), crate::WgpuError> {
        let size = window.inner_size();
        if self.render_state.is_none() {
            self.render_state = Some(
                RenderState::create(
                    &self.configuration,
                    &self.instance,
                    None,
                    self.depth_format,
                    self.msaa_samples,
                    self.dithering,
                )
                .await?,
            );
        }
        let adapter = &self.render_state.as_ref().unwrap().adapter;
        let (surface, target) = create_direct_composition_surface(window, &self.instance, adapter)?;
        if !surface
            .get_capabilities(adapter)
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            return Err(crate::WgpuError::DirectComposition(
                "交换链不支持预乘 alpha".into(),
            ));
        }
        self.install_surface(
            ViewportId::ROOT,
            SurfaceState {
                surface,
                timeouts: SurfaceTimeouts::default(),
                width: size.width.max(1),
                height: size.height.max(1),
                alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
                dcomp: Some(target),
            },
        )
    }

    async fn add_surface(
        &mut self,
        surface: wgpu::Surface<'static>,
        viewport_id: ViewportId,
        size: winit::dpi::PhysicalSize<u32>,
    ) -> Result<(), crate::WgpuError> {
        let render_state = if let Some(render_state) = &self.render_state {
            render_state
        } else {
            let render_state = RenderState::create(
                &self.configuration,
                &self.instance,
                Some(&surface),
                self.depth_format,
                self.msaa_samples,
                self.dithering,
            )
            .await?;
            self.render_state.get_or_insert(render_state)
        };
        let alpha_mode = if self.support_transparent_backbuffer {
            let supported_alpha_modes = surface.get_capabilities(&render_state.adapter).alpha_modes;

            // Prefer pre multiplied over post multiplied!
            if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied) {
                wgpu::CompositeAlphaMode::PostMultiplied
            } else {
                log::warn!("Transparent window was requested, but the active wgpu surface does not support a `CompositeAlphaMode` with transparency.");
                wgpu::CompositeAlphaMode::Auto
            }
        } else {
            wgpu::CompositeAlphaMode::Auto
        };
        self.install_surface(
            viewport_id,
            SurfaceState {
                surface,
                timeouts: SurfaceTimeouts::default(),
                width: size.width,
                height: size.height,
                alpha_mode,
                #[cfg(all(windows, feature = "direct-composition"))]
                dcomp: None,
            },
        )
    }

    fn install_surface(
        &mut self,
        viewport_id: ViewportId,
        surface: SurfaceState,
    ) -> Result<(), crate::WgpuError> {
        let width = NonZeroU32::new(surface.width);
        let height = NonZeroU32::new(surface.height);
        self.surfaces.insert(viewport_id, surface);
        let Some(width) = width else {
            log::debug!("The window width was zero; skipping generate textures");
            return Ok(());
        };
        let Some(height) = height else {
            log::debug!("The window height was zero; skipping generate textures");
            return Ok(());
        };
        if let Err(error) =
            self.resize_and_generate_depth_texture_view_and_msaa_view(viewport_id, width, height)
        {
            self.surfaces.remove(&viewport_id);
            return Err(error);
        }
        Ok(())
    }

    /// Returns the maximum texture dimension supported if known
    ///
    /// This API will only return a known dimension after `set_window()` has been called
    /// at least once, since the underlying device and render state are initialized lazily
    /// once we have a window (that may determine the choice of adapter/device).
    pub fn max_texture_side(&self) -> Option<usize> {
        self.render_state
            .as_ref()
            .map(|rs| rs.device.limits().max_texture_dimension_2d as usize)
    }

    fn resize_and_generate_depth_texture_view_and_msaa_view(
        &mut self,
        viewport_id: ViewportId,
        width_in_pixels: NonZeroU32,
        height_in_pixels: NonZeroU32,
    ) -> Result<(), crate::WgpuError> {
        profiling::function_scope!();

        let width = width_in_pixels.get();
        let height = height_in_pixels.get();

        let render_state = self.render_state.as_ref().unwrap();
        let surface_state = self.surfaces.get_mut(&viewport_id).unwrap();

        surface_state.width = width;
        surface_state.height = height;

        Self::configure_surface(viewport_id, surface_state, render_state, &self.configuration)?;

        if let Some(depth_format) = self.depth_format {
            self.depth_texture_view.insert(
                viewport_id,
                render_state
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("egui_depth_texture"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: self.msaa_samples,
                        dimension: wgpu::TextureDimension::D2,
                        format: depth_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[depth_format],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
        }

        if let Some(render_state) = (self.msaa_samples > 1)
            .then_some(self.render_state.as_ref())
            .flatten()
        {
            let texture_format = render_state.target_format;
            self.msaa_texture_view.insert(
                viewport_id,
                render_state
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("egui_msaa_texture"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: self.msaa_samples,
                        dimension: wgpu::TextureDimension::D2,
                        format: texture_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[texture_format],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
        };
        Ok(())
    }

    pub fn on_window_resized(
        &mut self,
        viewport_id: ViewportId,
        width_in_pixels: NonZeroU32,
        height_in_pixels: NonZeroU32,
    ) {
        profiling::function_scope!();

        if let Some(surface) = self.surfaces.get(&viewport_id) {
            // 同尺寸通知仍触发重绘。跳过重复分配，表面丢失时由取帧错误路径单独重建。
            if cfg!(windows) && (surface.width, surface.height) == (width_in_pixels.get(), height_in_pixels.get()) {
                return;
            }
            if let Err(error) = self.resize_and_generate_depth_texture_view_and_msaa_view(
                viewport_id,
                width_in_pixels,
                height_in_pixels,
            ) {
                #[cfg(not(all(windows, feature = "direct-composition")))]
                log::warn!("{error}");
                #[cfg(all(windows, feature = "direct-composition"))]
                {
                    self.direct_composition_error = Some(error);
                }
            }
        } else {
            log::warn!("Ignoring window resize notification with no surface created via Painter::set_window()");
        }
    }

    /// 只应用纹理增量，不绘制。用于最小化的窗口：纹理由所有窗口共用，不能跳过。
    pub fn update_textures(&mut self, textures_delta: &epaint::textures::TexturesDelta) {
        let Some(render_state) = self.render_state.as_mut() else {
            return;
        };
        let mut renderer = render_state.renderer.write();
        for (id, image_delta) in &textures_delta.set {
            renderer.update_texture(&render_state.device, &render_state.queue, *id, image_delta);
        }
        if !textures_delta.set.is_empty() {
            // 提交已排队的上传，避免缓冲积压。
            render_state.queue.submit([]);
        }
        for id in &textures_delta.free {
            renderer.free_texture(id);
        }
    }

    /// Returns two things:
    ///
    /// The approximate number of seconds spent on vsync-waiting (if any),
    /// and the captures captured screenshot if it was requested.
    ///
    /// If `capture_data` isn't empty, a screenshot will be captured.
    pub fn paint_and_update_textures(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &epaint::textures::TexturesDelta,
        capture_data: Vec<UserData>,
    ) -> f32 {
        self.paint(
            viewport_id,
            pixels_per_point,
            clear_color,
            clipped_primitives,
            textures_delta,
            capture_data,
            None,
            false,
        )
    }

    /// 使用单独的分层窗口显示时，将可见部分直接画进等大的小纹理。
    /// 仅移动本帧三角网格的坐标。原窗口的输入、命中区、输入法仍以完整画布为准。
    #[cfg(windows)]
    fn prepare_layer(
        &mut self,
        region: ReadbackRegion,
        pixels_per_point: f32,
        primitives: &mut [epaint::ClippedPrimitive],
    ) -> bool {
        let Some(surface) = self.surfaces.get(&ViewportId::ROOT) else { return false; };
        if self.layer_failed || self.msaa_samples > 1 || self.depth_format.is_some()
            || !region.is_crop_of([surface.width, surface.height])
            || primitives.iter().any(|p| matches!(p.primitive, epaint::Primitive::Callback(_))) {
            return false;
        }
        let Some(state) = self.render_state.as_ref() else { return false; };
        let [width, height] = region.size;
        if self.layer_texture.as_ref().is_none_or(|t| {
            t.width() != width || t.height() != height || t.format() != state.target_format
        }) {
            let device = &state.device;
            device.push_error_scope(wgpu::ErrorFilter::Validation);
            device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("layered_readback"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: state.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let memory = pollster::block_on(device.pop_error_scope());
            let validation = pollster::block_on(device.pop_error_scope());
            if let Some(error) = memory.or(validation) {
                log::warn!("无法创建分层画布，恢复窗口读回：{error}");
                self.layer_failed = true;
                return false;
            }
            self.layer_texture = Some(texture);
        }
        let [x, y] = region.origin;
        let delta = -egui::vec2(x as f32, y as f32) / pixels_per_point;
        for primitive in primitives {
            primitive.clip_rect = primitive.clip_rect.translate(delta);
            if let epaint::Primitive::Mesh(mesh) = &mut primitive.primitive {
                mesh.translate(delta);
            }
        }
        true
    }

    /// 仅当这一帧只有一项截图请求时，允许按指定的物理像素裁区读回。
    #[allow(clippy::too_many_arguments)]
    pub fn paint_and_update_textures_with_readback_region(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &mut [epaint::ClippedPrimitive],
        textures_delta: &epaint::textures::TexturesDelta,
        capture_data: Vec<UserData>,
        readback_region: Option<ReadbackRegion>,
        layered_only: bool,
    ) -> f32 {
        let readback_region = readback_region.filter(|_| capture_data.len() == 1);
        #[cfg(windows)]
        let layer = layered_only && viewport_id == ViewportId::ROOT && readback_region
            .is_some_and(|crop| self.prepare_layer(crop, pixels_per_point, clipped_primitives));
        #[cfg(not(windows))]
        let layer = false;
        if !layer && viewport_id == ViewportId::ROOT {
            self.layer_texture = None;
        }
        self.paint(viewport_id, pixels_per_point, clear_color, clipped_primitives,
            textures_delta, capture_data, readback_region, layer)
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &epaint::textures::TexturesDelta,
        capture_data: Vec<UserData>,
        readback_region: Option<ReadbackRegion>,
        layer: bool,
    ) -> f32 {
        profiling::function_scope!();
        self.last_presented = false;

        // 在途读回已达上限时本帧不截图，丢弃这次请求，由调用方下一帧重新请求。
        let capture = !capture_data.is_empty()
            && self.capture_retry_at.is_none_or(|at| web_time::Instant::now() >= at)
            && self.screen_capture_state.as_ref().is_none_or(CaptureState::can_capture);
        if layer && !capture {
            self.update_textures(textures_delta);
            return 0.0;
        }
        let mut vsync_sec = 0.0;

        let Some(render_state) = self.render_state.as_mut() else {
            return vsync_sec;
        };
        let Some(surface_state) = self.surfaces.get_mut(&viewport_id) else {
            return vsync_sec;
        };

        let mut encoder =
            render_state
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("encoder"),
                });

        // Upload all resources for the GPU.
        let screen_descriptor = renderer::ScreenDescriptor {
            size_in_pixels: if layer { readback_region.unwrap().size } else { [surface_state.width, surface_state.height] },
            pixels_per_point,
        };

        let user_cmd_bufs = {
            let mut renderer = render_state.renderer.write();
            for (id, image_delta) in &textures_delta.set {
                renderer.update_texture(
                    &render_state.device,
                    &render_state.queue,
                    *id,
                    image_delta,
                );
            }

            renderer.update_buffers(
                &render_state.device,
                &render_state.queue,
                &mut encoder,
                clipped_primitives,
                &screen_descriptor,
            )
        };

        let output_frame = if layer { Ok(None) } else {
            profiling::scope!("get_current_texture");
            // This is what vsync-waiting happens on my Mac.
            let start = web_time::Instant::now();
            #[cfg(all(windows, feature = "surface-test"))]
            let output_frame = match self.surface_error_for_test.take() {
                Some(error) => Err(error),
                None => surface_state.surface.get_current_texture(),
            };
            #[cfg(not(all(windows, feature = "surface-test")))]
            let output_frame = surface_state.surface.get_current_texture();
            vsync_sec += start.elapsed().as_secs_f32();
            output_frame.map(Some)
        };

        let free_textures = |state: &RenderState| {
            let mut renderer = state.renderer.write();
            for id in &textures_delta.free {
                renderer.free_texture(id);
            }
        };
        let stalled = surface_state.timeouts.recover(matches!(output_frame, Err(wgpu::SurfaceError::Timeout)));
        let output_frame = match output_frame {
            Ok(frame) => frame,
            Err(err) => {
                let kind = match err {
                    wgpu::SurfaceError::Timeout => 0,
                    wgpu::SurfaceError::Outdated => 1,
                    wgpu::SurfaceError::Lost => 2,
                    wgpu::SurfaceError::OutOfMemory => 3,
                    wgpu::SurfaceError::Other => 4,
                };
                SURFACE_FAILURES[kind].fetch_add(1, Ordering::Relaxed);

                #[cfg(all(windows, feature = "direct-composition"))]
                if surface_state.dcomp.is_some()
                    && matches!(err, wgpu::SurfaceError::OutOfMemory | wgpu::SurfaceError::Other)
                {
                    self.direct_composition_error =
                        Some(crate::WgpuError::DirectComposition(err.to_string()));
                    return vsync_sec;
                }

                // 绘制已跳过，仍要提交纹理、顶点等已排队的上传，避免缓冲逐帧积压。
                // 先丢弃绘制命令，再提交上传，最后处理本帧的纹理释放。
                drop(user_cmd_bufs);
                drop(encoder);
                render_state.queue.submit([]);
                SKIPPED_FRAME_SUBMISSIONS.fetch_add(1, Ordering::Relaxed);
                free_textures(render_state);

                #[cfg(all(windows, feature = "direct-composition"))]
                if surface_state.dcomp.is_some() {
                    self.direct_composition_error = match err {
                        _ if stalled || matches!(err, wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                            Self::configure_surface(viewport_id, surface_state, render_state, &self.configuration)
                                .err()
                        }
                        _ => None,
                    };
                    return vsync_sec;
                }

                if stalled || matches!(
                    (*self.configuration.on_surface_error)(err),
                    SurfaceErrorAction::RecreateSurface
                ) {
                    if let Err(error) =
                        Self::configure_surface(viewport_id, surface_state, render_state, &self.configuration)
                    {
                        log::warn!("{error}");
                    }
                }
                return vsync_sec;
            }
        };

        let mut capture_buffer = None;
        {
            let renderer = render_state.renderer.read();
            let texture = match &output_frame {
                Some(frame) => &frame.texture,
                None => self.layer_texture.as_ref().unwrap(),
            };

            let target_texture = if capture {
                let capture_state = self.screen_capture_state.get_or_insert_with(|| {
                    CaptureState::new(&render_state.device, texture)
                });
                capture_state.update(&render_state.device, texture);

                capture_state.render_target(texture)
            } else {
                texture
            };
            let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());

            let (view, resolve_target) = (self.msaa_samples > 1)
                .then_some(self.msaa_texture_view.get(&viewport_id))
                .flatten()
                .map_or((&target_view, None), |texture_view| {
                    (texture_view, Some(&target_view))
                });

            let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui_render"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear_color[0] as f64,
                            g: clear_color[1] as f64,
                            b: clear_color[2] as f64,
                            a: clear_color[3] as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: self.depth_texture_view.get(&viewport_id).map(|view| {
                    wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            // It is very unlikely that the depth buffer is needed after egui finished rendering
                            // so no need to store it. (this can improve performance on tiling GPUs like mobile chips or Apple Silicon)
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            // Forgetting the pass' lifetime means that we are no longer compile-time protected from
            // runtime errors caused by accessing the parent encoder before the render pass is dropped.
            // Since we don't pass it on to the renderer, we should be perfectly safe against this mistake here!
            renderer.render(
                &mut render_pass.forget_lifetime(),
                clipped_primitives,
                &screen_descriptor,
            );

            if capture {
                if let Some(capture_state) = &mut self.screen_capture_state {
                    capture_buffer = if let Some(frame) = &output_frame {
                        capture_state.copy_textures_with_region(&render_state.device, frame, &mut encoder, readback_region)
                    } else {
                        // 小画布原点已平移到 (0,0)，回包仍带完整窗口中的位置。
                        capture_state.copy_to_buffer(&render_state.device, &mut encoder, texture, None)
                            .map(|buffer| (buffer, readback_region))
                    };
                    // 避免按刷新率重复申请。补回 egui 预扣的一帧，防止空闲重绘早于重试时间。
                    self.capture_retry_at = capture_buffer.is_none().then(|| {
                        use std::time::Duration;
                        let delay = Duration::from_millis(250);
                        let retry_at = web_time::Instant::now() + delay;
                        let predicted = self.context.input_for(viewport_id, |i| Duration::from_secs_f32(i.predicted_dt));
                        self.context.request_repaint_after_for(delay + predicted, viewport_id);
                        retry_at
                    });
                }
            }
        }

        let encoded = {
            profiling::scope!("CommandEncoder::finish");
            encoder.finish()
        };

        // Submit the commands: both the main buffer and user-defined ones.
        {
            profiling::scope!("Queue::submit");
            // wgpu doesn't document where vsync can happen. Maybe here?
            let start = web_time::Instant::now();
            render_state
                .queue
                .submit(user_cmd_bufs.into_iter().chain([encoded]));
            vsync_sec += start.elapsed().as_secs_f32();
        };

        // Free textures marked for destruction **after** queue submit since they might still be used in the current frame.
        // Calling `wgpu::Texture::destroy` on a texture that is still in use would invalidate the command buffer(s) it is used in.
        // However, once we called `wgpu::Queue::submit`, it is up for wgpu to determine how long the underlying gpu resource has to live.
        free_textures(render_state);

        if let Some((capture_buffer, region)) = capture_buffer {
            if let Some(screen_capture_state) = &mut self.screen_capture_state {
                screen_capture_state.read_screen_rgba_with_region(
                    self.context.clone(),
                    capture_buffer,
                    capture_data,
                    self.capture_tx.clone(),
                    viewport_id,
                    region,
                );
            }
        }

        if let Some(output_frame) = output_frame {
            profiling::scope!("present");
            // wgpu doesn't document where vsync can happen. Maybe here?
            let start = web_time::Instant::now();
            output_frame.present();
            self.last_presented = true;
            vsync_sec += start.elapsed().as_secs_f32();
        }

        vsync_sec
    }

    /// 刚才的绘制是否已提交到窗口。超时或表面失效时不能沿用这一帧。
    pub fn last_presented(&self) -> bool { self.last_presented }

    /// Call this at the beginning of each frame to receive the requested screenshots.
    pub fn handle_screenshots(&self, events: &mut Vec<Event>) {
        if let (Some(capture), Some(state)) = (&self.screen_capture_state, &self.render_state) {
            capture.poll_for_input(&state.device);
        }
        for (viewport_id, user_data, screenshot) in self.capture_rx.try_iter() {
            let screenshot = Arc::new(screenshot);
            for data in user_data {
                events.push(Event::Screenshot {
                    viewport_id,
                    user_data: data,
                    image: screenshot.clone(),
                });
            }
        }
    }

    pub fn gc_viewports(&mut self, active_viewports: &ViewportIdSet) {
        self.surfaces.retain(|id, _| active_viewports.contains(id));
        self.depth_texture_view
            .retain(|id, _| active_viewports.contains(id));
        self.msaa_texture_view
            .retain(|id, _| active_viewports.contains(id));
    }

    #[allow(clippy::needless_pass_by_ref_mut, clippy::unused_self)]
    pub fn destroy(&mut self) {
        // TODO(emilk): something here?
    }
}

use std::{sync::Arc, time::Instant};

use winit::{
    event_loop::ActiveEventLoop,
    window::{Window, WindowId},
};

use egui::ViewportId;
#[cfg(feature = "accesskit")]
use egui_winit::accesskit_winit;

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod win11_dpi_workaround {
    use std::cell::Cell;
    use std::sync::OnceLock;

    use raw_window_handle::HasWindowHandle as _;
    use winapi::um::winuser::{
        SWP_NOMOVE, SWP_NOSIZE, WINDOWPOS, WM_DPICHANGED, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
    };
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::UI::Shell::{
        DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass,
    };
    use winit::window::Window;

    const SUBCLASS_ID: usize = 0x4441_4F5A_0495;

    #[repr(C)]
    struct OsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(version: *mut OsVersionInfoW) -> i32;
    }

    thread_local! {
        static PENDING_DPI_RECT: Cell<Option<(isize, RECT)>> = const { Cell::new(None) };
    }

    struct PendingDpiGuard(Option<(isize, RECT)>);

    impl Drop for PendingDpiGuard {
        fn drop(&mut self) {
            PENDING_DPI_RECT.set(self.0);
        }
    }

    pub(crate) fn is_windows_11_build(major: u32, build: u32) -> bool {
        major > 10 || (major == 10 && build >= 22000)
    }

    fn is_windows_11_or_later() -> bool {
        static IS_WIN11: OnceLock<bool> = OnceLock::new();
        *IS_WIN11.get_or_init(|| {
            let mut info = OsVersionInfoW {
                dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
                dw_major_version: 0,
                dw_minor_version: 0,
                dw_build_number: 0,
                dw_platform_id: 0,
                sz_csd_version: [0; 128],
            };
            // SAFETY: `info` is a valid zero-initialized `OSVERSIONINFOW` with its size set.
            let status = unsafe { RtlGetVersion(&mut info) };
            status >= 0 && is_windows_11_build(info.dw_major_version, info.dw_build_number)
        })
    }

    /// Work around winit 0.30.x `WM_DPICHANGED` monitor-nudging feedback loop on Windows 11
    /// (`rust-windowing/winit#4041`, fixed upstream in winit PR #4341 for 0.31+).
    ///
    /// On Windows 11, winit 0.30's Windows 10 conservative-rect + `MonitorFromWindow` nudge loop
    /// can push a window back onto the old monitor during `WM_DPICHANGED`, causing repeated DPI
    /// transitions that shrink or exponentially grow the window while dragging across mixed-DPI
    /// screens. Allowing winit's `WM_DPICHANGED` handler to update its internal scale factor while
    /// rewriting its `SetWindowPos` call in `WM_WINDOWPOSCHANGING` to use the OS-provided
    /// `suggested_rect` preserves winit's DPI state without the feedback loop.
    pub(crate) fn install(window: &Window) {
        if !is_windows_11_or_later() {
            return;
        }
        if let Ok(handle) = window.window_handle() {
            if let raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw() {
                let hwnd = handle.hwnd.get() as HWND;
                install_hwnd(hwnd);
            }
        }
    }

    pub(crate) fn install_hwnd(hwnd: HWND) {
        // SAFETY: `hwnd` is a valid window owned by this thread; `dpi_change_subclass` removes
        // itself on `WM_NCDESTROY`.
        unsafe {
            SetWindowSubclass(hwnd, Some(dpi_change_subclass), SUBCLASS_ID, 0);
        }
    }

    unsafe extern "system" fn dpi_change_subclass(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _subclass_id: usize,
        _ref_data: usize,
    ) -> LRESULT {
        if msg == WM_NCDESTROY {
            // SAFETY: Removing our own subclass on window destruction before forwarding.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(dpi_change_subclass), SUBCLASS_ID);
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
        }

        if msg == WM_DPICHANGED && lparam != 0 {
            // SAFETY: Windows guarantees `lparam` points to the suggested `RECT` for `WM_DPICHANGED`.
            let suggested = unsafe { *(lparam as *const RECT) };
            let prev = PENDING_DPI_RECT.replace(Some((hwnd as isize, suggested)));
            let _guard = PendingDpiGuard(prev);
            // SAFETY: Forwarding message unchanged to winit's window proc so `scale_factor` and
            // `WindowEvent::ScaleFactorChanged` are updated normally.
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }

        if msg == WM_WINDOWPOSCHANGING && lparam != 0 {
            if let Some((target, suggested)) = PENDING_DPI_RECT.get() {
                if target == hwnd as isize {
                    // SAFETY: Windows guarantees `lparam` points to `WINDOWPOS` for
                    // `WM_WINDOWPOSCHANGING`.
                    let wp = unsafe { &mut *(lparam as *mut WINDOWPOS) };
                    if (wp.flags & (SWP_NOMOVE | SWP_NOSIZE)) == 0 {
                        PENDING_DPI_RECT.set(None);
                        wp.x = suggested.left;
                        wp.y = suggested.top;
                        wp.cx = suggested.right - suggested.left;
                        wp.cy = suggested.bottom - suggested.top;
                    }
                }
            }
        }

        // SAFETY: Forwarding unhandled messages to the next proc in the subclass chain.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }
}

pub(crate) fn install_windows_dpi_change_workaround(window: &Window) {
    #[cfg(target_os = "windows")]
    win11_dpi_workaround::install(window);
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

#[cfg(target_os = "windows")]
pub(crate) fn install_windows_dpi_change_subclass_raw(hwnd: *mut std::ffi::c_void) {
    win11_dpi_workaround::install_hwnd(hwnd);
}

#[cfg(target_os = "windows")]
pub(crate) fn is_windows_11_dpi_workaround_build(major: u32, build: u32) -> bool {
    win11_dpi_workaround::is_windows_11_build(major, build)
}

#[allow(unsafe_code)]
pub fn process_viewport_commands(
    egui_ctx: &egui::Context,
    info: &mut egui::ViewportInfo,
    commands: impl IntoIterator<Item = egui::ViewportCommand>,
    window: &Window,
    actions_requested: &mut egui::ahash::HashSet<egui_winit::ActionRequested>,
) {
    for command in commands {
        #[cfg(target_os = "windows")]
        if matches!(command, egui::ViewportCommand::Focus) {
            use raw_window_handle::HasWindowHandle as _;
            use winapi::um::winuser::{GetForegroundWindow, IsIconic, IsWindowVisible, SetFocus, SetForegroundWindow};
            // winit 的强制激活会注入 Alt，可能触发前台程序的语音或其他快捷键。
            if let Ok(handle) = window.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw() {
                    let hwnd = handle.hwnd.get() as _;
                    unsafe {
                        if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
                            SetForegroundWindow(hwnd);
                            if GetForegroundWindow() == hwnd { SetFocus(hwnd); }
                        }
                    }
                }
            }
            continue;
        }
        egui_winit::process_viewport_commands(egui_ctx, info, std::iter::once(command), window, actions_requested);
    }
}

/// Create an egui context, restoring it from storage if possible.
pub fn create_egui_context(storage: Option<&dyn crate::Storage>) -> egui::Context {
    profiling::function_scope!();

    pub const IS_DESKTOP: bool = cfg!(any(
        target_os = "freebsd",
        target_os = "linux",
        target_os = "macos",
        target_os = "openbsd",
        target_os = "windows",
    ));

    let egui_ctx = egui::Context::default();

    egui_ctx.set_embed_viewports(!IS_DESKTOP);

    egui_ctx.options_mut(|o| {
        // eframe supports multi-pass (Context::request_discard).
        o.max_passes = 2.try_into().unwrap();
    });

    let memory = crate::native::epi_integration::load_egui_memory(storage).unwrap_or_default();
    egui_ctx.memory_mut(|mem| *mem = memory);

    egui_ctx
}

/// The custom even `eframe` uses with the [`winit`] event loop.
#[derive(Debug)]
pub enum UserEvent {
    /// A repaint is requested.
    RequestRepaint {
        /// What to repaint.
        viewport_id: ViewportId,

        /// When to repaint.
        when: Instant,

        /// What the cumulative pass number was when the repaint was _requested_.
        cumulative_pass_nr: u64,
    },

    /// A request related to [`accesskit`](https://accesskit.dev/).
    #[cfg(feature = "accesskit")]
    AccessKitActionRequest(accesskit_winit::Event),
}

#[cfg(feature = "accesskit")]
impl From<accesskit_winit::Event> for UserEvent {
    fn from(inner: accesskit_winit::Event) -> Self {
        Self::AccessKitActionRequest(inner)
    }
}

pub trait WinitApp {
    fn egui_ctx(&self) -> Option<&egui::Context>;

    fn window(&self, window_id: WindowId) -> Option<Arc<Window>>;

    fn window_id_from_viewport_id(&self, id: ViewportId) -> Option<WindowId>;

    fn save(&mut self);

    fn save_and_destroy(&mut self);

    fn run_ui_and_paint(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
    ) -> crate::Result<EventResult>;

    fn suspended(&mut self, event_loop: &ActiveEventLoop) -> crate::Result<EventResult>;

    fn resumed(&mut self, event_loop: &ActiveEventLoop) -> crate::Result<EventResult>;

    fn device_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        device_id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) -> crate::Result<EventResult>;

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: winit::event::WindowEvent,
    ) -> crate::Result<EventResult>;

    #[cfg(feature = "accesskit")]
    fn on_accesskit_event(&mut self, event: accesskit_winit::Event) -> crate::Result<EventResult>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventResult {
    Wait,

    /// Causes a synchronous repaint inside the event handler. This should only
    /// be used in special situations if the window must be repainted while
    /// handling a specific event. This occurs on Windows when handling resizes.
    ///
    /// `RepaintNow` creates a new frame synchronously, and should therefore
    /// only be used for extremely urgent repaints.
    RepaintNow(WindowId),

    /// Queues a repaint for once the event loop handles its next redraw. Exists
    /// so that multiple input events can be handled in one frame. Does not
    /// cause any delay like `RepaintNow`.
    RepaintNext(WindowId),

    RepaintAt(WindowId, Instant),

    /// Causes a save of the client state when the persistence feature is enabled.
    Save,

    Exit,
}

#[cfg(feature = "accesskit")]
pub(crate) fn on_accesskit_window_event(
    egui_winit: &mut egui_winit::State,
    window_id: WindowId,
    event: &accesskit_winit::WindowEvent,
) -> EventResult {
    match event {
        accesskit_winit::WindowEvent::InitialTreeRequested => {
            egui_winit.egui_ctx().enable_accesskit();
            // Because we can't provide the initial tree synchronously
            // (because that would require the activation handler to access
            // the same mutable state as the winit event handler), some
            // AccessKit platform adapters will use a placeholder tree
            // until we send the first tree update. To minimize the possible
            // bad effects of that workaround, repaint and send the tree
            // immediately.
            EventResult::RepaintNow(window_id)
        }
        accesskit_winit::WindowEvent::ActionRequested(request) => {
            egui_winit.on_accesskit_action_request(request.clone());
            // As a form of user input, accessibility actions should cause
            // a repaint, but not until the next regular frame.
            EventResult::RepaintNext(window_id)
        }
        accesskit_winit::WindowEvent::AccessibilityDeactivated => {
            egui_winit.egui_ctx().disable_accesskit();
            // Disabling AccessKit support should have no visible effect,
            // so there's no need to repaint.
            EventResult::Wait
        }
    }
}

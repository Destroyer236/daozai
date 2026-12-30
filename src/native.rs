//! Windows 的非激活窗口、形状区域与命中测试。
//!
//! 对齐原版实测（`BUILD-ORDER-v1.md` §1/§5）：
//! - `WS_POPUP` + `WS_EX_TOPMOST|TOOLWINDOW|NOACTIVATE`，透明交换链窗口另有 `WS_EX_NOREDIRECTIONBITMAP`；
//! - `SetWindowRgn` 用三种矩形：收起 179×34@(230,0)、展开 512×186@(64,0)、
//!   极简收起 112×14@(264,0)，坐标是 640×190 逻辑点；
//! - 命中区与 region 分开：收起 143×22@(253,5)、展开 416×132@(110,5)，
//!   命中区外 `HTTRANSPARENT`，真实点击落给下层窗口；
//! - 前台窗口切走（`EVENT_SYSTEM_FOREGROUND`，且不是本进程）时通知主线程收起；
//! - 原版没有可用的 Esc 收起入口（§2.5），这里也不注册键盘钩子。

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use crate::model::{KeyCombination, MousePassthroughKey};
use crate::poll_clock::PollClock;
use crate::window_bounds::{preserve_overlap, WindowBounds};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, CombineRgn, CreatePolygonRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, HRGN, RGN_OR, WINDING};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetCapture, ReleaseCapture, VK_CONTROL, VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT, VK_XBUTTON1, VK_XBUTTON2};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

#[path = "native_capture.rs"]
mod capture;

const SUBCLASS_ID: usize = 0x4E55_5341; // "DAOZAI"
const ISLAND_HOTKEY_IDS: [i32; 2] = [0x4440, 0x4441];
const OFFICE_HOTKEY_IDS: [i32; 2] = [0x4450, 0x4451];
type HotkeySlot = std::thread::LocalKey<std::cell::Cell<Option<(HWND, i32, KeyCombination)>>>;
type HotkeyFlag = std::thread::LocalKey<std::cell::Cell<bool>>;
#[allow(dead_code)]
const WS_EX_NOREDIRECTIONBITMAP: isize = 0x0020_0000;

#[derive(Default)]
pub struct WindowUpdateTimings {
    input: Duration,
    crop: Duration,
    gl_readback: Duration,
    crop_overlay: Duration,
    dwm_flush: Duration,
    hit: Duration,
    backdrop: Duration,
    region: Duration,
    style: Duration,
}

impl std::fmt::Display for WindowUpdateTimings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
        write!(
            f,
            "输入 {:.1}、裁剪 {:.1}（GL 读回 {:.1}、过渡层 {:.1}、DwmFlush {:.1}）、命中区 {:.1}、模糊底板 {:.1}、轮廓 {:.1}、样式 {:.1}",
            ms(self.input), ms(self.crop), ms(self.gl_readback), ms(self.crop_overlay),
            ms(self.dwm_flush), ms(self.hit), ms(self.backdrop), ms(self.region), ms(self.style),
        )
    }
}

/// 命中区（物理像素，窗口坐标，left/top/right/bottom）。
static HIT: OnceLock<Mutex<Vec<(i32, i32, i32, i32)>>> = OnceLock::new();
/// 全屏隐藏时窗口只保留一小块不可见的触摸唤醒区：只让触摸命中，鼠标仍返回 HTTRANSPARENT 透传。
static TOUCH_WAKE_ONLY: AtomicBool = AtomicBool::new(false);
/// 最近一帧的 egui 缩放因子，原生触摸识别用它把客户区物理像素换算成逻辑点。
static TOUCH_PPP: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// 触摸/笔提升成鼠标消息时，`GetMessageExtraInfo` 的低 32 位带此签名（低 8 位是触点编号）。
/// 64 位下返回值可能符号扩展，先截成 u32 再比较，避免高位把触摸误判成物理鼠标。
fn touch_extra_signature(extra: usize) -> bool {
    ((extra as u32) & 0xFF51_5700) == 0xFF51_5700
}

/// 这条命中测试消息是否来自触摸/笔（系统提升成鼠标消息时会在扩展信息里带签名）。
fn message_from_touch() -> bool {
    let extra = unsafe { GetMessageExtraInfo() };
    touch_extra_signature(extra.0 as usize)
}
/// 前台窗口切到别的进程时置位，由主线程消费。
static FG_CHANGED: AtomicBool = AtomicBool::new(false);
static DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);
/// 空白点击监看的当前目标窗口；非零时后台轮询线程每 12ms 检查一次全局鼠标按键，兜底全屏应用里收不到低级钩子的情况。
static TOUCH_BLANK_TARGET: AtomicUsize = AtomicUsize::new(0);
static TOUCH_BLANK_POLLER: AtomicBool = AtomicBool::new(false);
// 前台事件在安装钩子的 UI 线程上派发。
thread_local! {
    static FG_CONTEXT: std::cell::RefCell<Option<eframe::egui::Context>> = const { std::cell::RefCell::new(None) };
    static CLICK_THROUGH_HOLD: std::cell::Cell<ClickThroughHold> = std::cell::Cell::new(ClickThroughHold::default());
    static ISLAND_HOTKEY: std::cell::Cell<Option<(HWND, i32, KeyCombination)>> = const { std::cell::Cell::new(None) };
    static ISLAND_HOTKEY_PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static OFFICE_HOTKEY: std::cell::Cell<Option<(HWND, i32, KeyCombination)>> = const { std::cell::Cell::new(None) };
    static OFFICE_HOTKEY_PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PAGE_WHEEL_TARGET: std::cell::Cell<Option<(HWND,RECT)>> = const { std::cell::Cell::new(None) };
    static RESIZING_CROP: std::cell::Cell<Option<(HWND,bool)>> = const { std::cell::Cell::new(None) };
    /// 触摸展开会话期间临时安装的空白点击监看钩子（只在会话内安装，避免常驻全局鼠标钩子）。
    static TOUCH_TAP_HOOK: std::cell::Cell<Option<HHOOK>> = const { std::cell::Cell::new(None) };
    static TOUCH_TAP_HWND: std::cell::Cell<Option<HWND>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy, Default)]
struct ClickThroughHold {
    hwnd: HWND,
    backdrop: Option<HWND>,
    passive: bool,
    key: Option<MousePassthroughKey>,
    key_down: bool,
    active: bool,
}

impl ClickThroughHold {
    fn sync(key_down: bool, button_down: bool) -> bool {
        let mut hold = CLICK_THROUGH_HOLD.get();
        if hold.hwnd.0.is_null() { return false; }

        // 一次鼠标操作从按下到松开都应交给同一个窗口。
        let active = if button_down { hold.active } else { key_down };
        let changed = active != hold.active;
        hold.key_down = key_down;
        hold.active = active;
        CLICK_THROUGH_HOLD.set(hold);

        if changed {
            unsafe {
                // 分层显示和裁剪过渡会把承载窗口的 alpha 设为 1，临时穿透要保留它。
                let mut alpha = 255;
                let keep_layered = GetLayeredWindowAttributes(hold.hwnd, None, Some(&mut alpha), None).is_ok()
                    && alpha == crate::layered::OWNER_ALPHA;
                set_mouse_passthrough_style(hold.hwnd, hold.passive || active, keep_layered);
                if active {
                    PAGE_WHEEL_TARGET.set(None);
                    if GetCapture() == hold.hwnd {
                        let _ = ReleaseCapture();
                    }
                    if let Some(backdrop) = hold.backdrop {
                        let _ = ShowWindow(backdrop, SW_HIDE);
                    }
                }
            }
        }
        active
    }
}

fn any_mouse_button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) < 0 })
}

fn held_after_key_event(key: MousePassthroughKey, code: u32, down: bool, is_down: impl Fn(u16) -> bool) -> Option<bool> {
    let key = key.virtual_key();
    if code == u32::from(key) { return Some(down); }
    let [left, right] = match key {
        key if key == VK_MENU.0 => [VK_LMENU.0, VK_RMENU.0],
        key if key == VK_CONTROL.0 => [VK_LCONTROL.0, VK_RCONTROL.0],
        key if key == VK_SHIFT.0 => [VK_LSHIFT.0, VK_RSHIFT.0],
        _ => return None,
    };
    // 钩子收到事件时，这个键的异步状态还没更新。只查询另一侧按键。
    if code == u32::from(left) { Some(down || is_down(right)) }
    else if code == u32::from(right) { Some(down || is_down(left)) }
    else { None }
}

const WM_PASSTHROUGH_KEY:u32=WM_APP+0x352;
static PASSTHROUGH_WINDOW:AtomicUsize=AtomicUsize::new(0);

pub(crate) fn post_click_through_key(code:u32,down:bool){
    if !matches!(code,0x10..=0x12 | 0xa0..=0xa5 | 0x70..=0x7b){return;}
    let hwnd=HWND(PASSTHROUGH_WINDOW.load(Ordering::Acquire) as *mut _);
    if !hwnd.0.is_null(){
        unsafe{let _=PostMessageW(hwnd,WM_PASSTHROUGH_KEY,WPARAM(code as usize),LPARAM(down as isize));}
    }
}

fn click_through_key_changed(code: u32, down: bool) {
    let Some(key) = CLICK_THROUGH_HOLD.get().key else { return; };
    if let Some(held) = held_after_key_event(key, code, down, |key| unsafe { GetAsyncKeyState(i32::from(key)) < 0 }) {
        update_click_through_key(held);
    }
}

pub fn set_mouse_passthrough_key(key: Option<MousePassthroughKey>) {
    let hold = CLICK_THROUGH_HOLD.get();
    if hold.key == key { return; }
    CLICK_THROUGH_HOLD.set(ClickThroughHold { key, ..hold });
    PASSTHROUGH_WINDOW.store(if key.is_some(){hold.hwnd.0 as usize}else{0},Ordering::Release);
    update_click_through_key(false);
}

fn update_click_through_key(down: bool) {
    let hold = CLICK_THROUGH_HOLD.get();
    if hold.hwnd.0.is_null() || hold.key_down == down { return; }
    ClickThroughHold::sync(down, any_mouse_button_down());
    FG_CONTEXT.with_borrow(|context| {
        if let Some(context) = context {
            context.request_repaint_of(eframe::egui::ViewportId::ROOT);
        }
    });
}

unsafe fn set_mouse_passthrough_style(hwnd: HWND, passive: bool, keep_layered: bool) {
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let transparent = WS_EX_TRANSPARENT.0 as isize;
    let layered = WS_EX_LAYERED.0 as isize;
    if passive && (ex & (transparent | layered)) != (transparent | layered) {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | transparent | layered);
        if !keep_layered {
            let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA);
        }
    } else if !passive && ex & transparent != 0 {
        let remove = if keep_layered { transparent } else { transparent | layered };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !remove);
    }
}

// 仅在切页把鼠标留在岛外时接续垂直滚轮。点击、横滚和移出都会立即交还下层窗口。
unsafe extern "system" fn on_page_wheel(code:i32,wp:WPARAM,lp:LPARAM)->LRESULT {
    if code==HC_ACTION as i32 {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL,VK_MENU,VK_SHIFT};
        let msg=wp.0 as u32;
        let modified=msg==WM_MOUSEWHEEL && [VK_CONTROL,VK_MENU,VK_SHIFT].iter().any(|key|GetAsyncKeyState(key.0 as i32)<0);
        if route_page_wheel(msg,&*(lp.0 as *const MSLLHOOKSTRUCT),modified) {return LRESULT(1);}
    }
    CallNextHookEx(None,code,wp,lp)
}

// 仅在触摸展开会话期间监看窗口外的空白点击：命中区之外的鼠标/触摸按下立刻通知界面收起。
// 触摸点在窗口外时触摸事件不会送进岛仔窗口，因此不能只靠窗口内的 Touch 事件。
unsafe fn touch_blank_click_outside(hwnd:HWND,pt:POINT)->bool {
    let mut window=RECT::default();
    GetWindowRect(hwnd,&mut window).is_ok()
        && !inside_hit(pt.x-window.left,pt.y-window.top)
}

unsafe extern "system" fn on_touch_blank_tap(code:i32,wp:WPARAM,lp:LPARAM)->LRESULT {
    if code==HC_ACTION as i32 {
        let msg=wp.0 as u32;
        if msg==WM_LBUTTONDOWN || msg==WM_RBUTTONDOWN {
            if let Some(hwnd)=TOUCH_TAP_HWND.get() {
                let event=&*(lp.0 as *const MSLLHOOKSTRUCT);
                // 会话期间（触摸展开后的停留期/全屏唤出期）空白处的任何按下都应立刻收起；
                // 不再只认触摸签名：全屏应用/系统提升消息里扩展信息可能为空或变化，物理鼠标点空白同样应收起。
                if touch_blank_click_outside(hwnd,event.pt) {
                    crate::touch::note_blank_tap();
                    FG_CONTEXT.with_borrow(|ctx|{if let Some(ctx)=ctx {ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);}});
                }
            }
        }
    }
    CallNextHookEx(None,code,wp,lp)
}

/// 全局按键轮询兜底：某些全屏应用/触摸路径不会把触点提升成可被 WH_MOUSE_LL 看到的左键消息。
/// 仅在触摸展开期间轮询，会话结束就退出。
fn ensure_touch_blank_poller(ctx:eframe::egui::Context) {
    if TOUCH_BLANK_POLLER.swap(true,Ordering::AcqRel) { return; }
    let spawned=std::thread::Builder::new().name("daozai-touch-blank".into()).spawn(move||{
        let mut was_down=false;
        let mut armed=false;
        loop {
            std::thread::sleep(Duration::from_millis(12));
            let raw=TOUCH_BLANK_TARGET.load(Ordering::Acquire);
            if raw==0 {
                TOUCH_BLANK_POLLER.store(false,Ordering::Release);
                // 交接时若已有新会话，确保只留一个监听线程。
                if TOUCH_BLANK_TARGET.load(Ordering::Acquire)==0 || TOUCH_BLANK_POLLER.swap(true,Ordering::AcqRel) {return;}
                armed=false;
                continue;
            }
            unsafe {
                let hwnd=HWND(raw as *mut _);
                if !IsWindow(hwnd).as_bool() {TOUCH_BLANK_TARGET.store(0,Ordering::Release);armed=false;was_down=false;continue;}
                let down=GetAsyncKeyState(VK_LBUTTON.0 as i32)<0 || GetAsyncKeyState(VK_RBUTTON.0 as i32)<0;
                if !armed {armed=true;was_down=down;continue;}
                if down && !was_down {
                    let mut cursor=POINT::default();
                    if GetCursorPos(&mut cursor).is_ok() && touch_blank_click_outside(hwnd,cursor) {
                        crate::touch::note_blank_tap();
                        ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
                    }
                }
                was_down=down;
            }
        }
    });
    if spawned.is_err() {TOUCH_BLANK_POLLER.store(false,Ordering::Release);}
}

unsafe fn route_page_wheel(msg:u32,event:&MSLLHOOKSTRUCT,modified:bool)->bool {
    let Some((hwnd,area))=PAGE_WHEEL_TARGET.get() else {return false};
    let p=event.pt;
    let inside=p.x>=area.left && p.x<area.right && p.y>=area.top && p.y<area.bottom;
    if inside && msg==WM_MOUSEMOVE {return false;}
    if inside && msg==WM_MOUSEWHEEL {
        // 新页边缘与续滚范围略有重叠，落在可操作区域内的滚轮仍走原生分发。
        let mut window=RECT::default();
        if GetWindowRect(hwnd,&mut window).is_ok() && inside_hit(p.x-window.left,p.y-window.top) {return false;}
        if !modified {
            let pos=LPARAM(((p.x as u16 as u32) | ((p.y as u16 as u32)<<16)) as isize);
            if PostMessageW(hwnd,WM_MOUSEWHEEL,WPARAM((event.mouseData & 0xffff0000) as usize),pos).is_ok() {return true;}
        }
    }
    PAGE_WHEEL_TARGET.set(None);
    FG_CONTEXT.with_borrow(|ctx|{if let Some(ctx)=ctx {ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);}});
    false
}

// `WS_EX_NOREDIRECTIONBITMAP` 只能在 CreateWindowEx 时设置（运行时 SetWindowLongPtrW
// 会回 ERROR_INVALID_PARAMETER），本项目用 GL 合成窗口，加上这一位后画面上什么都
// 看不到，因此不使用；具体见 `apply_style` 注释与交付说明。

fn hit() -> &'static Mutex<Vec<(i32, i32, i32, i32)>> {
    HIT.get_or_init(|| Mutex::new(Vec::new()))
}

fn inside_hit(x: i32, y: i32) -> bool {
    hit().lock().unwrap_or_else(|e|e.into_inner()).iter().any(|&(l,t,r,b)|x>=l&&x<r&&y>=t&&y<b)
}

fn file_drag_region(region:(i32,i32,i32,i32),zone:Option<(i32,i32,i32,i32)>,capture:bool)->(i32,i32,i32,i32){
    match zone.filter(|_|capture) {
        Some(zone)=>(region.0.min(zone.0),region.1.min(zone.1),region.2.max(zone.2),region.3.max(zone.3)),
        None=>region,
    }
}

#[derive(Default)]
struct DragCapture {
    origin: Option<(i32,i32)>,
    moved: bool,
}

impl DragCapture {
    fn update(&mut self,down:bool,cursor:Option<(i32,i32)>,zone:Option<(i32,i32,i32,i32)>,threshold:(i32,i32))->bool {
        let Some(cursor)=cursor.filter(|_|down && zone.is_some()) else {
            *self=Self::default();
            return false;
        };
        let inside=|(x,y):(i32,i32)|zone.is_some_and(|(l,t,r,b)|x>=l && x<r && y>=t && y<b);
        let origin=*self.origin.get_or_insert(cursor);
        self.moved|=(cursor.0-origin.0).abs()>threshold.0 || (cursor.1-origin.1).abs()>threshold.1;
        // 只接收从感应区外拖进来的文件：在岛下方的标签栏里按下（含连续点击、拖标签、选文字）
        // 不能扩大窗口区域，否则 HTTRANSPARENT 拦不住跨进程点击，下层窗口会点不动。
        self.moved && !inside(origin) && inside(cursor)
    }
}

#[derive(Clone,Copy,Default)]
struct PointerWake {
    canvas: Option<RECT>,
    hover_area: Option<RECT>,
    outside_hover_cursor: Option<(i32,i32)>,
}

impl PointerWake {
    fn hover_contains(self, cursor:POINT)->bool {
        let Some((canvas,edge))=self.canvas.zip(self.hover_area) else {return false;};
        let (x,y)=(cursor.x-canvas.left,cursor.y-canvas.top);
        x>=edge.left && x<edge.right && y>=edge.top && y<edge.bottom
    }
}

fn collapsed_hover_area(pill:Option<eframe::egui::Rect>,strip:Option<eframe::egui::Rect>,ppp:f32,dock:crate::model::Dock)->Option<RECT> {
    let mut area=strip.or(pill)?;
    if !area.is_positive() {return None;}
    if strip.is_none() {
        if dock.is_side() {return None;}
        let gap=crate::app::PILL_GAP.min(area.height());
        if dock==crate::model::Dock::Bottom {area.min.y=area.bottom()-gap;}
        else {area.max.y=area.top()+gap;}
    }
    // 细线按左闭右开区间向上取整，保证唤醒与实际悬停从同一个物理像素开始。
    let px=|v:f32|if strip.is_some() {(v*ppp).ceil() as i32}else{(v*ppp).round() as i32};
    Some(RECT{left:px(area.left()),top:px(area.top()),right:px(area.right()),bottom:px(area.bottom())})
}

/// 每 80 ms 检查拖放和收不到鼠标消息的悬停位置。
fn watch_drag(hwnd:HWND,ctx:eframe::egui::Context,wake:Arc<Mutex<PointerWake>>){
    let raw=hwnd.0 as isize;
    let mut was_down=false;
    let mut last_hover=None;
    let mut was_over_hover_area=false;
    let _=std::thread::Builder::new().name("daozai-drag-watch".into()).spawn(move||loop{
        std::thread::sleep(std::time::Duration::from_millis(80));
        unsafe {
            let hwnd=HWND(raw as *mut _);
            if !IsWindow(hwnd).as_bool(){return;}
            let down=GetAsyncKeyState(VK_LBUTTON.0 as i32)<0 || GetAsyncKeyState(VK_RBUTTON.0 as i32)<0;
            // 松开后补一帧，让拖放状态及时复位；否则静止时一秒才画一帧，连续点击会沿用上次的按下位置。
            if was_down && !down {ctx.request_repaint();}
            was_down=down;
            let passive=GetWindowLongPtrW(hwnd,GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize != 0;
            let wake=*wake.lock().unwrap_or_else(|e|e.into_inner());
            let mut cursor=POINT::default();
            if (down || passive || wake.hover_area.is_some() || wake.outside_hover_cursor.is_some())
                && GetCursorPos(&mut cursor).is_err(){continue;}
            if wake.outside_hover_cursor.is_some_and(|last| last != (cursor.x,cursor.y)) {
                ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
            }
            // 扩展区在原生轮廓外，进入时开始悬停计时，离开时及时解除收起锁。
            let over_hover_area=!down && wake.hover_contains(cursor);
            if over_hover_area!=was_over_hover_area {ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);}
            was_over_hover_area=over_hover_area;
            if !down && !passive {last_hover=None;continue;}
            let mut rect=RECT::default();
            if GetWindowRect(hwnd,&mut rect).is_err(){continue;}
            if down {
                // 感应区允许从可见框外拖入，缩紧外框后仍按原画布唤醒。
                if let Some(bounds)=wake.canvas {rect=bounds;}
            } else {
                // 细条点穿后收不到鼠标移入事件，在它的可见区域内移动才唤醒绘制。
                let pos=(cursor.x-rect.left,cursor.y-rect.top);
                if last_hover.replace(pos)==Some(pos){continue;}
                let mut bounds=RECT::default();
                windows::Win32::Graphics::Gdi::GetWindowRgnBox(hwnd,&mut bounds);
                if pos.0<bounds.left || pos.0>=bounds.right || pos.1<bounds.top || pos.1>=bounds.bottom {continue;}
            }
            if cursor.x>=rect.left && cursor.x<rect.right && cursor.y>=rect.top && cursor.y<rect.bottom {ctx.request_repaint();}
        }
    });
}

// 图形上下文和原生样式就绪后重新启用逐像素合成；不能只依赖创建 HWND 时的请求。
fn enable_alpha_composition(hwnd:HWND)->windows::core::Result<()> {
    #[cfg(feature = "sdk-material")]
    if eframe::egui_wgpu::winit::direct_composition_active(hwnd.0 as isize) {return Ok(());}
    use windows::Win32::Graphics::Dwm::{DwmEnableBlurBehindWindow,DWM_BLURBEHIND,DWM_BB_ENABLE,DWM_BB_BLURREGION};
    unsafe {
        let region=CreateRectRgn(0,0,-1,-1);
        if region.0.is_null(){return Err(windows::core::Error::from_win32());}
        let blur=DWM_BLURBEHIND{dwFlags:DWM_BB_ENABLE|DWM_BB_BLURREGION,fEnable:true.into(),hRgnBlur:region,..Default::default()};
        let result=DwmEnableBlurBehindWindow(hwnd,&blur);
        let _=DeleteObject(region);
        result
    }
}

// ---------- 毛玻璃：窗口区域 ----------
//
// 兼容后端（无逐像素透明）按轮廓裁剪窗口区域；毛玻璃的实时模糊见 `composition.rs`。

/// Windows「透明效果」开关；读不到时返回 None。
fn system_transparency() -> Option<bool> {
    use windows::{core::w, Win32::System::Registry::*};
    let mut value = 1u32; let mut size = 4u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("EnableTransparency"), RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size)) }.is_ok();
    ok.then_some(value != 0)
}

/// 是否使用合成引擎的实时模糊。系统「透明效果」关闭时宿主背景画刷只会画出一块纯色，
/// 却仍要合成器为这扇窗口持续工作；部分核显旧驱动在这种状态下会整机闪屏卡死，因此直接不用，
/// 由岛体自己画半透明底色。注册表每 2 秒最多读一次；状态变化时写一条诊断。
fn compositor_blur_allowed() -> bool {
    use std::cell::Cell;
    thread_local! { static CACHE: Cell<(Option<std::time::Instant>, Option<bool>)> = const { Cell::new((None, None)) }; }
    CACHE.with(|cache| {
        let (at, last) = cache.get();
        if let (Some(at), Some(last)) = (at, last) { if at.elapsed() < Duration::from_secs(2) { return last; } }
        let allowed = system_transparency() != Some(false);
        if last.is_some_and(|last| last != allowed) || last.is_none() && !allowed {
            glass_diagnostic(if allowed { "系统透明效果已开启，恢复合成引擎模糊" } else { "系统透明效果关闭，不使用合成引擎模糊" });
        }
        cache.set((Some(std::time::Instant::now()), Some(allowed)));
        allowed
    })
}

/// 毛玻璃诊断：写到数据目录的 glass-diagnostics.txt（只记录状态变化，不会持续增长）。
fn glass_diagnostic(message: &str) {
    use std::io::Write;
    let path = crate::model::config_dir().join("glass-diagnostics.txt");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024) { let _ = std::fs::write(&path, b""); }
    let transparency = {
        match system_transparency() { Some(true) => "开", Some(false) => "关", None => "未知" }
    };
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} · {} · 系统透明效果：{}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), message, transparency);
    }
}

/// 把逻辑坐标的轮廓换算成物理像素，作为去重的键和区域的输入。
fn glass_key(shapes: &[crate::app::GlassShape], ppp: f32) -> Vec<i32> {
    use crate::app::GlassShape;
    let px = |v: f32| (v * ppp).round() as i32;
    let mut key = Vec::new();
    for shape in shapes {
        match shape {
            GlassShape::Outline(_) | GlassShape::Notch { .. } | GlassShape::Docked { .. } => {
                let points = shape.outline();
                key.push(-1);
                key.push(points.len() as i32);
                for p in &points { key.push(px(p.x)); key.push(px(p.y)); }
            }
            GlassShape::Round(r, radius) => {
                key.extend([-2, px(r.left()), px(r.top()), px(r.right()), px(r.bottom()), px(*radius * 2.0)]);
            }
        }
    }
    key
}

/// 按 `glass_key` 的结果合成窗口区域（多块轮廓取并集）。
unsafe fn glass_region(key: &[i32]) -> Option<HRGN> {
    let mut out: Option<HRGN> = None;
    let mut i = 0;
    while i < key.len() {
        let part = match key[i] {
            -1 => {
                let n = key[i + 1] as usize;
                let points: Vec<POINT> = (0..n).map(|j| POINT { x: key[i + 2 + j * 2], y: key[i + 3 + j * 2] }).collect();
                i += 2 + n * 2;
                if points.len() < 3 { continue; }
                CreatePolygonRgn(&points, WINDING)
            }
            _ => {
                let (l, t, r, b, d) = (key[i + 1], key[i + 2], key[i + 3], key[i + 4], key[i + 5]);
                i += 6;
                CreateRoundRectRgn(l, t, r + 1, b + 1, d, d)
            }
        };
        if part.0.is_null() { continue; }
        match out {
            None => out = Some(part),
            Some(all) => {
                let _ = CombineRgn(all, all, part, RGN_OR);
                let _ = DeleteObject(part);
            }
        }
    }
    out
}

/// 窗口接管设置成功的区域，设置失败时由调用方释放。
pub(crate) fn apply_outline(hwnd:HWND,key:&[i32],redraw:bool)->bool {
    apply_outline_with_feather(hwnd,key,redraw,false,[0,0])
}

fn apply_outline_with_feather(hwnd:HWND,key:&[i32],redraw:bool,feather:bool,[x,y]:[i32;2])->bool {
    use windows::Win32::Graphics::Gdi::{OffsetRgn, RGN_COPY};
    unsafe {
        let Some(rgn)=glass_region(key) else{return false;};
        if feather {
            // 常驻窗口仍按形状让出透明留白，边界保留 2 个物理像素给羽化和坐标取整。
            let edge=CreateRectRgn(0,0,0,0);
            if !edge.0.is_null() {
                for (dx,dy) in [(1,0),(-1,0),(0,1),(0,-1)] {
                    for _ in 0..2 {
                        let _=CombineRgn(edge,rgn,HRGN::default(),RGN_COPY);
                        let _=OffsetRgn(edge,dx,dy);
                        let _=CombineRgn(rgn,rgn,edge,RGN_OR);
                    }
                }
                let _=DeleteObject(edge);
            }
        }
        if x!=0 || y!=0 {let _=OffsetRgn(rgn,-x,-y);}
        if SetWindowRgn(hwnd,rgn,redraw)!=0 {return true;}
        let _=DeleteObject(rgn);
        false
    }
}

/// Win32 `TOUCHINPUT` 的本机布局（windows crate 没启用 Touch feature，直接声明避免改依赖特性）。
#[repr(C)]
#[derive(Clone, Copy)]
struct RawTouchInput {
    x: i32,
    y: i32,
    h_source: isize,
    id: u32,
    flags: u32,
    mask: u32,
    time: u32,
    extra_info: usize,
    cx_contact: u32,
    cy_contact: u32,
}
const RAW_TOUCH_INPUT_ZERO: RawTouchInput = RawTouchInput {
    x: 0,
    y: 0,
    h_source: 0,
    id: 0,
    flags: 0,
    mask: 0,
    time: 0,
    extra_info: 0,
    cx_contact: 0,
    cy_contact: 0,
};
const TOUCHEVENTF_MOVE: u32 = 0x0001;
const TOUCHEVENTF_DOWN: u32 = 0x0002;
const TOUCHEVENTF_UP: u32 = 0x0004;

#[link(name = "user32")]
extern "system" {
    fn GetTouchInputInfo(
        h: *mut core::ffi::c_void,
        count: u32,
        inputs: *mut RawTouchInput,
        size: i32,
    ) -> i32;
}

fn touch_scale() -> f32 {
    let ppp = f32::from_bits(TOUCH_PPP.load(Ordering::Relaxed));
    if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 }
}

fn repaint_for_touch() {
    FG_CONTEXT.with_borrow(|ctx| {
        if let Some(ctx) = ctx { ctx.request_repaint_of(eframe::egui::ViewportId::ROOT); }
    });
}

/// 直接读 `WM_TOUCH` 里的原始触点（屏幕千分之一像素 -> 窗口局部逻辑点），不依赖 winit/egui 的坐标转换。
unsafe fn observe_touch_message(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let count = (wp.0 & 0xffff) as usize;
    if count == 0 || count > 64 { return; }
    let mut inputs = vec![RAW_TOUCH_INPUT_ZERO; count];
    if GetTouchInputInfo(
        lp.0 as *mut core::ffi::c_void,
        count as u32,
        inputs.as_mut_ptr(),
        std::mem::size_of::<RawTouchInput>() as i32,
    ) == 0 {
        return;
    }
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() { return; }
    let ppp = touch_scale();
    for input in &inputs {
        let phase = if input.flags & TOUCHEVENTF_DOWN != 0 {
            crate::touch::NativeTouchPhase::Start
        } else if input.flags & TOUCHEVENTF_UP != 0 {
            crate::touch::NativeTouchPhase::End
        } else if input.flags & TOUCHEVENTF_MOVE != 0 {
            crate::touch::NativeTouchPhase::Move
        } else {
            continue;
        };
        let local_x = input.x as f32 / 100.0 - rect.left as f32;
        let local_y = input.y as f32 / 100.0 - rect.top as f32;
        let inside = phase == crate::touch::NativeTouchPhase::Start
            && inside_hit(local_x.round() as i32, local_y.round() as i32);
        if crate::touch::native_touch(input.id as u64, phase, local_x / ppp, local_y / ppp, inside) {
            repaint_for_touch();
        }
    }
}

/// 触摸被系统提升成鼠标消息时的兜底轨迹（同一根手指会同时有 WM_TOUCH 和这些消息）。
unsafe fn observe_touch_mouse(hwnd: HWND, msg: u32, lp: LPARAM) {
    let phase = match msg {
        WM_LBUTTONDOWN => crate::touch::NativeTouchPhase::Start,
        WM_MOUSEMOVE => crate::touch::NativeTouchPhase::Move,
        WM_LBUTTONUP => crate::touch::NativeTouchPhase::End,
        _ => return,
    };
    let x = (lp.0 & 0xffff) as u16 as i16 as i32;
    let y = ((lp.0 >> 16) & 0xffff) as u16 as i16 as i32;
    let mut pt = POINT { x, y };
    if !ClientToScreen(hwnd, &mut pt).as_bool() { return; }
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() { return; }
    let local_x = pt.x - rect.left;
    let local_y = pt.y - rect.top;
    let ppp = touch_scale();
    let inside = phase == crate::touch::NativeTouchPhase::Start && inside_hit(local_x, local_y);
    if crate::touch::native_touch(
        crate::touch::NATIVE_MOUSE_ID,
        phase,
        local_x as f32 / ppp,
        local_y as f32 / ppp,
        inside,
    ) {
        repaint_for_touch();
    }
}

/// 命中区外 `HTTRANSPARENT`（鼠标投给下层窗口），命中区内 `HTCLIENT`。
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg==WM_PASSTHROUGH_KEY && CLICK_THROUGH_HOLD.get().hwnd==hwnd {
        click_through_key_changed(wp.0 as u32,lp.0!=0);
        return LRESULT(0);
    }
    let bound = |slot: &'static HotkeySlot| msg == WM_HOTKEY && slot.get().is_some_and(|(owner, id, _)| owner == hwnd && wp.0 == id as usize);
    let pressed: Option<&'static HotkeyFlag> = if bound(&ISLAND_HOTKEY) { Some(&ISLAND_HOTKEY_PRESSED) } else if bound(&OFFICE_HOTKEY) { Some(&OFFICE_HOTKEY_PRESSED) } else { None };
    if let Some(pressed) = pressed {
        pressed.set(!pressed.get());
        FG_CONTEXT.with_borrow(|context| {
            if let Some(context) = context { context.request_repaint_of(eframe::egui::ViewportId::ROOT); }
        });
        return LRESULT(0);
    }
    // 先记录原始触摸轨迹，再把消息原样交还给 winit/eframe，不改变原有输入分发。
    if msg == WM_TOUCH {
        observe_touch_message(hwnd, wp, lp);
    } else if matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP) && message_from_touch() {
        observe_touch_mouse(hwnd, msg, lp);
    }
    if msg==WM_NCCALCSIZE && wp.0!=0 && lp.0!=0
        && RESIZING_CROP.get().is_some_and(|(window,_)|window==hwnd)
    {
        let params=lp.0 as *mut NCCALCSIZE_PARAMS;
        let previous=(*params).rgrc[2];
        let result=DefSubclassProc(hwnd,msg,wp,lp);
        if let Some(common)=preserve_overlap(previous,(*params).rgrc[0]) {
            // 有效源和目标都是同一块屏幕区域。默认保留客户区左上角会把旧画面搬走。
            (*params).rgrc[1]=common;
            (*params).rgrc[2]=common;
            RESIZING_CROP.set(Some((hwnd,true)));
            return LRESULT(WVR_VALIDRECTS as isize);
        }
        return result;
    }
    if msg==WM_DISPLAYCHANGE || (msg==WM_SETTINGCHANGE && wp.0==SPI_SETWORKAREA.0 as usize) {
        DISPLAY_CHANGED.store(true,Ordering::Relaxed);
    }
    if matches!(msg,WM_DWMCOMPOSITIONCHANGED|WM_DISPLAYCHANGE|WM_DWMCOLORIZATIONCOLORCHANGED)
        || (msg==WM_SHOWWINDOW && wp.0!=0) {
        // 隐藏创建到首次显示、隐藏后恢复时也要恢复透明；等框架处理完窗口状态再应用。
        let result=DefSubclassProc(hwnd,msg,wp,lp);
        let _=enable_alpha_composition(hwnd);
        return result;
    }
    // 保留框架的焦点通知；lParam=-1 禁止系统在激活时重画透明窗口的顶边。
    if msg==WM_NCACTIVATE {return DefSubclassProc(hwnd,msg,wp,LPARAM(-1));}
    if msg==WM_NCPAINT {return LRESULT(0);}
    if msg == WM_MOUSEACTIVATE
        && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0
    {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if msg == WM_NCHITTEST {
        let hold = CLICK_THROUGH_HOLD.get();
        if hold.hwnd == hwnd && hold.active { return LRESULT(HTTRANSPARENT as isize); }
        // 全屏隐藏的触摸唤醒区：只有触摸按命中区接收，鼠标一律透传给下层窗口/游戏。
        if TOUCH_WAKE_ONLY.load(Ordering::Relaxed) && !message_from_touch() {
            return LRESULT(HTTRANSPARENT as isize);
        }
        let x = (lp.0 & 0xffff) as u16 as i16 as i32;
        let y = ((lp.0 >> 16) & 0xffff) as u16 as i16 as i32;
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_ok() {
            let px = x - rect.left;
            let py = y - rect.top;
            return if inside_hit(px, py) {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            };
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND || hwnd.0.is_null() {
        return;
    }
    let mut pid = 0u32;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    // 自己（含托盘窗口）拿到前台不算「切走」
    if pid != 0 && pid != GetCurrentProcessId() {
        PAGE_WHEEL_TARGET.set(None);
        FG_CHANGED.store(true, Ordering::Relaxed);
        FG_CONTEXT.with_borrow(|context| {
            if let Some(ctx)=context {ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);}
        });
    }
}

/// winit 会在显示/改属性时重写窗口样式，所以每帧按需兜一次底。
unsafe fn apply_style(hwnd: HWND, editing: bool, raise: bool) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    let want = (style | WS_POPUP.0 as isize)
        & !((WS_CAPTION.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0)
            as isize);
    let mut frame_changed = false;
    if want != style {
        SetWindowLongPtrW(hwnd, GWL_STYLE, want);
        frame_changed = true;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    // 透明交换链的 WS_EX_NOREDIRECTIONBITMAP 在创建窗口时设置，这里保留已有的位。
    // 去掉会露在任务栏的 APPWINDOW；拖放由 OLE RegisterDragDrop 处理，也去掉 ACCEPTFILES。
    // 置顶由 SetWindowPos 管理，避免样式标记与实际窗口层级脱节。
    let mut want_ex = (ex | WS_EX_TOOLWINDOW.0 as isize)
        & !(WS_EX_APPWINDOW.0 as isize)
        & !(WS_EX_ACCEPTFILES.0 as isize);
    if editing {
        want_ex &= !(WS_EX_NOACTIVATE.0 as isize);
    } else {
        want_ex |= WS_EX_NOACTIVATE.0 as isize;
    }
    if want_ex != ex {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex);
    }
    let topmost = ex & WS_EX_TOPMOST.0 as isize != 0;
    if frame_changed || !topmost || raise {
        // 只有真的 SetWindowPos(HWND_TOPMOST) 才会让 TOPMOST 位生效
        // 每次展开重新抬高实际层级；标记存在时仍可能被别的窗口盖住。
        let mut flags=SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // 输入状态只切换激活权限，避免重画无边框窗口的非客户区。
        if frame_changed {flags|=SWP_FRAMECHANGED;}
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            flags,
        );
    }
}

/// 这些渲染路径交给系统的画面可能没有可用的透明通道，透明画布会显示成黑框（#72：AMD RX 6750 GRE 等）。
/// 但同为 AMD，也有不少机器逐像素透明完全正常（#152 RX 5600、#114 AMD 核显）。所以这里只决定
/// 「不直接信任系统合成」：画面改由分层窗口逐像素显示（见 `present_frame`），两类机器都不会有黑框，
/// 边缘也保持抗锯齿；不再像 v0.6.63–0.6.64 那样直接用二值的窗口区域硬裁剪（圆角、肩部全是台阶）。
fn surface_needs_outline_clip(backend:Option<eframe::wgpu::Backend>,vendor:&str,renderer:&str)->bool {
    use eframe::wgpu::Backend;
    if matches!(backend,Some(Backend::Dx12|Backend::Vulkan)){return true;}
    if renderer.to_ascii_lowercase().contains("radeon"){return true;}
    [vendor,renderer].into_iter().any(|name|{
        let name=name.to_ascii_lowercase();
        name.contains("advanced micro devices") || name.split(|c:char|!c.is_ascii_alphanumeric()).any(|word|matches!(word,"amd"|"ati"))
    })
}

/// 只识别同屏顶部的宽条窗口，普通弹窗、全屏窗口和其他屏幕不触发抬高。
unsafe fn top_bar_above(hwnd:HWND,bounds:crate::display_layout::Bounds,target:Option<RECT>)->bool {
    use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, NULLREGION};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    let mut island=RECT::default();
    if !IsWindowVisible(hwnd).as_bool() || GetWindowRect(hwnd,&mut island).is_err(){return false;}
    if let Some(target)=target {
        if GetWindowRgnBox(hwnd,&mut RECT::default())==NULLREGION {return false;}
        island.left=island.left.max(target.left);
        island.top=island.top.max(target.top);
        island.right=island.right.min(target.right);
        island.bottom=island.bottom.min(target.bottom);
        if island.left>=island.right || island.top>=island.bottom {return false;}
    }
    let mut current=hwnd;
    let click_through=(WS_EX_LAYERED|WS_EX_TRANSPARENT).0 as isize;
    while let Ok(previous)=GetWindow(current,GW_HWNDPREV) {
        current=previous;
        let style=GetWindowLongPtrW(current,GWL_EXSTYLE);
        if style&WS_EX_TOPMOST.0 as isize==0 || style&click_through==click_through
            || !IsWindowVisible(current).as_bool() || !IsWindowEnabled(current).as_bool() {continue;}
        let mut bar=RECT::default();
        if GetWindowRect(current,&mut bar).is_ok()
            && bar.top<=bounds.top && bar.bottom>bounds.top
            && bar.bottom-bar.top<=(bounds.bottom-bounds.top)/8
            && bar.right-bar.left>=(bounds.right-bounds.left)/2
            && bar.left<island.right && bar.right>island.left
            && bar.top<island.bottom && bar.bottom>island.top {
            return true;
        }
    }
    false
}

/// 兼容后端的分层窗口状态。Direct3D 首帧交付前先保持主窗口的区域为空。
#[derive(Default)]
enum Layering {
    Starting(Option<Instant>),
    /// 不需要（透明合成正常）或还没收到第一帧。
    #[default]
    Pending,
    Active(crate::layered::Layered),
    /// 读不到 alpha 或系统拒绝：一直用轮廓裁剪。
    Unavailable,
}

/// 本机验证分层显示的开关：None 不启用；Some(false) 按需要分层的显卡处理；Some(true) 另外假装读回的画面没有透明通道。
fn layering_disabled()->bool {
    std::env::var("DAOZAI_LAYERED").is_ok_and(|value|value.trim()=="0")
}

fn outline_test()->Option<bool> {
    static VALUE:std::sync::OnceLock<Option<bool>>=std::sync::OnceLock::new();
    *VALUE.get_or_init(||match std::env::var("DAOZAI_OUTLINE_TEST").ok()?.trim().to_ascii_lowercase().as_str() {
        "alpha"=>Some(false),
        "opaque"=>Some(true),
        _=>None,
    })
}

#[derive(Default)]
enum CropRetry {
    #[default]
    None,
    Available,
    WaitingForFrame,
}

#[derive(Default)]
struct Crop {
    full: Option<RECT>,
    wide_placement: Option<(f32, f32)>,
    applied: Option<RECT>,
    plan: WindowBounds,
    requested: Option<(eframe::egui::Rect,bool)>,
    supported: bool,
    retry: CropRetry,
    managed_surface: bool,
    canvas_changed: bool,
    gl: Option<Arc<eframe::glow::Context>>,
    front_ready: bool,
    request_back: bool,
    back: Option<(eframe::egui_wgpu::capture::ReadbackRegion,Vec<u8>)>,
    bridge: Option<crate::layered::Layered>,
    growing_since: Option<Instant>,
    drag_wake: Arc<Mutex<PointerWake>>,
}

impl Crop {
    fn lost_frame(&mut self) {
        self.supported=false;
        self.requested=None;
        if matches!(self.retry,CropRetry::Available) {self.retry=CropRetry::WaitingForFrame;}
    }
}

pub struct Window {
    hwnd: HWND,
    capture_exclusion: capture::Exclusion,
    crop: Crop,
    layering: Layering,
    region: (i32, i32, i32, i32),
    expanded: bool,
    hook: HWINEVENTHOOK,
    page_wheel_hook: Option<HHOOK>,
    browser_state: (Option<bool>,PollClock),
    drag_capture: DragCapture,
    /// 当前生效的贴合轮廓（物理像素键）、毛玻璃的合成模糊层与其状态。
    glass: Option<Vec<i32>>,
    backdrop: Option<crate::composition::Backdrop>,
    blur: bool,
    blur_unavailable: bool,
    opaque_surface: bool,
    /// 已归属到任务栏的窗口和对应的任务栏句柄。
    taskbar_owned: Vec<(isize,isize)>,
    /// 读回画面没有透明通道时，用来补算边缘 alpha 的岛体轮廓（物理像素）。
    outline: ShapeAlpha,
}

/// 按岛体轮廓补出来的 alpha：轮廓每帧随 `update` 更新，蒙版只在轮廓或画面尺寸变化时重算。
#[derive(Default)]
struct ShapeAlpha {
    /// 读回的画面确实没有透明通道，正在用轮廓补 alpha。
    active: bool,
    resident_pill: Option<eframe::egui::Rect>,
    key: Vec<i32>,
    polygons: Vec<Vec<(f32, f32)>>,
    mask: Option<([usize; 2], Vec<i32>, Vec<u8>)>,
    frame: Vec<u8>,
}

impl ShapeAlpha {
    fn set_shapes(&mut self, shapes: &[crate::app::GlassShape], ppp: f32) {
        let key = glass_key(shapes, ppp);
        if key == self.key { return; }
        self.polygons = shapes.iter().map(|shape| shape.outline().iter().map(|p| (p.x * ppp, p.y * ppp)).collect()).collect();
        self.key = key;
    }

    fn covers_resident_pill(&self, size: [usize; 2], rgba: &[u8], origin: [u32; 2]) -> bool {
        let Some(pill) = self.resident_pill else { return true; };
        // 在稳定岛体的四侧内缩取样，避开圆角和抗锯齿边缘。
        let inner = pill.shrink2(pill.size().min(eframe::egui::Vec2::splat(8.0)) * 0.25);
        [inner.left_center(), inner.right_center(), inner.center_top(), inner.center_bottom()]
            .into_iter().all(|point| {
                let x = point.x.floor() as isize - origin[0] as isize;
                let y = point.y.floor() as isize - origin[1] as isize;
                x >= 0 && y >= 0 && (x as usize) < size[0] && (y as usize) < size[1]
                    && rgba[(y as usize * size[0] + x as usize) * 4 + 3] != 0
            })
    }

    /// 把读回的画面套上轮廓 alpha，返回交给分层窗口的画面。
    fn apply(&mut self, size: [usize; 2], rgba: &[u8]) -> &[u8] {
        if !self.mask.as_ref().is_some_and(|(s, k, _)| *s == size && *k == self.key) {
            self.mask = Some((size, self.key.clone(), crate::layered::coverage_mask(size, &self.polygons)));
        }
        let (_, _, mask) = self.mask.as_ref().unwrap();
        crate::layered::apply_mask(rgba, mask, &mut self.frame);
        &self.frame
    }
}

impl Window {
    pub fn hwnd(&self)->HWND {self.hwnd}

    pub fn set_island_hotkey(&self, key: Option<&str>) -> bool {
        let shortcut = match key {
            Some(key) => match KeyCombination::parse_island(key) {
                Some(shortcut) => Some(shortcut),
                None => return false,
            },
            None => None,
        };
        set_island_hotkey(self.hwnd, shortcut)
    }

    pub fn take_island_hotkey(&self) -> bool {
        ISLAND_HOTKEY_PRESSED.replace(false)
    }

    /// 快捷输入的全局快捷键；`None` 表示注销。
    pub fn set_office_hotkey(&self, value: Option<&str>) -> bool {
        let shortcut = match value.map(KeyCombination::parse_island) {
            Some(None) => return false,
            shortcut => shortcut.flatten(),
        };
        bind_hotkey(self.hwnd, shortcut, &OFFICE_HOTKEY, &OFFICE_HOTKEY_PRESSED, OFFICE_HOTKEY_IDS)
    }

    pub fn take_office_hotkey(&self) -> bool { OFFICE_HOTKEY_PRESSED.replace(false) }

    pub fn capture_exclusion_supported() -> bool { capture::supported() }

    pub fn set_capture_exclusion(&mut self, desired: bool) {
        let targets = self.capture_targets();
        self.capture_exclusion.set(desired, targets);
    }

    #[cfg(feature = "sdk-material")]
    pub fn ensure_material_capture_exclusion(&mut self) -> Result<bool, String> {
        let targets = self.capture_targets();
        self.capture_exclusion.ensure(targets)
    }

    #[cfg(feature = "sdk-material")]
    pub fn restore_capture_exclusion(&mut self, desired: bool) {
        let targets = self.capture_targets();
        self.capture_exclusion.restore(desired, targets);
    }

    pub fn take_capture_exclusion_error(&mut self) -> Option<String> {
        self.capture_exclusion.take_error()
    }

    fn capture_targets(&self) -> capture::Targets {
        use capture::Target;
        [
            Some(Target { hwnd: self.hwnd, name: "岛仔主窗口" }),
            match &self.layering {
                Layering::Active(layered) => Some(Target { hwnd: layered.display(), name: "岛仔分层显示窗口" }),
                _ => None,
            },
            self.crop.bridge.as_ref().map(|layer| Target { hwnd: layer.display(), name: "岛仔裁剪过渡窗口" }),
            self.backdrop.as_ref().map(|backdrop| Target { hwnd: backdrop.hwnd(), name: "岛仔毛玻璃底板" }),
        ]
    }

    fn apply_capture_to_new_window(&mut self, hwnd: HWND, name: &'static str) {
        let existing = self.capture_targets();
        self.capture_exclusion.add(capture::Target { hwnd, name }, existing);
    }

    pub fn page_scroll_cancelled(&self)->bool {
        self.page_wheel_hook.is_some() && PAGE_WHEEL_TARGET.get().is_none()
    }

    pub fn set_page_scroll_area(&mut self,area:Option<eframe::egui::Rect>,ppp:f32) {
        unsafe {
            let area = area.filter(|_| !CLICK_THROUGH_HOLD.get().active);
            if let Some((r,window))=area.zip(self.canvas_rect()) {
                let x=|v:f32|window.left+(v*ppp).round() as i32;
                let y=|v:f32|window.top+(v*ppp).round() as i32;
                if self.page_wheel_hook.is_none() {
                    use windows::Win32::{Foundation::HINSTANCE,System::LibraryLoader::GetModuleHandleW};
                    self.page_wheel_hook=GetModuleHandleW(None).ok().and_then(|m|
                        SetWindowsHookExW(WH_MOUSE_LL,Some(on_page_wheel),HINSTANCE(m.0),0).ok());
                }
                PAGE_WHEEL_TARGET.set(Some((self.hwnd,RECT{left:x(r.left()),top:y(r.top()),right:x(r.right()),bottom:y(r.bottom())})));
            } else if let Some(hook)=self.page_wheel_hook.take() {
                PAGE_WHEEL_TARGET.set(None);
                let _=UnhookWindowsHookEx(hook);
            }
        }
    }

    pub fn holding_through_strip(&self)->bool {
        let hold = CLICK_THROUGH_HOLD.get();
        // 临时穿透期间也暂停悬停展开，直到下层窗口收到鼠标抬起。
        if hold.hwnd == self.hwnd && hold.active { return true; }
        unsafe {GetWindowLongPtrW(self.hwnd,GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize != 0
            && [VK_LBUTTON,VK_RBUTTON,VK_MBUTTON].iter().any(|key|GetAsyncKeyState(key.0 as i32)<0)}
    }

    /// 共享时前台通常是被演示的应用，只按实际重叠的置顶工具栏判断。
    pub fn yield_to_meeting_bar(&self) -> bool {
        self.yield_to_toolbar(crate::system::is_meeting_window)
    }

    fn yield_to_toolbar(&self, matches:impl Fn(HWND)->bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
        let (l,t,r,b)=self.region;
        if l>=r || t>=b {return false;}
        unsafe {
            let mut island=RECT::default();
            if GetWindowRect(self.hwnd,&mut island).is_err(){return false;}
            let mut next=GetWindow(self.hwnd,GW_HWNDFIRST);
            let mut below=false;
            // 窗口在遍历期间可能重排，限制单次检查的数量。
            for _ in 0..128 {
                let Ok(hwnd)=next else {break;};
                next=GetWindow(hwnd,GW_HWNDNEXT);
                if hwnd==self.hwnd {below=true;continue;}
                let style=GetWindowLongPtrW(hwnd,GWL_EXSTYLE);
                if style & WS_EX_TOPMOST.0 as isize==0 {break;}
                if style & WS_EX_TRANSPARENT.0 as isize!=0 || !IsWindowVisible(hwnd).as_bool()
                    || !IsWindowEnabled(hwnd).as_bool() {continue;}
                let mut bar=RECT::default();
                if GetWindowRect(hwnd,&mut bar).is_err() || bar.right<=island.left+l || bar.left>=island.left+r
                    || bar.bottom<=island.top+t || bar.top>=island.top+b
                    || bar.right-bar.left<2*(bar.bottom-bar.top)
                    || bar.bottom-bar.top>2*windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as i32
                    || !matches(hwnd) {continue;}
                if below {
                    // 只移动自己的窗口，显示层、命中窗口和模糊底板保持原有顺序。
                    let flags=SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE;
                    let mut after=hwnd;
                    if let Layering::Active(layer)=&self.layering {
                        let _=SetWindowPos(layer.display(),after,0,0,0,0,flags);
                        after=layer.display();
                    }
                    let _=SetWindowPos(self.hwnd,after,0,0,0,0,flags);
                    if let Some(backdrop)=&self.backdrop {
                        let _=SetWindowPos(backdrop.hwnd(),self.hwnd,0,0,0,0,flags);
                    }
                }
                return true;
            }
        }
        false
    }

    /// 顶栏遮挡通知或整岛时，恢复输入窗口及分层画面的层级，保留前台焦点。
    pub fn keep_above_top_bar(&mut self,bounds:crate::display_layout::Bounds,notice:Option<(eframe::egui::Rect,f32)>) {
        let target=if let Some((rect,ppp))=notice {
            let Some(canvas)=self.canvas_rect() else {return;};
            let x=|v:f32|canvas.left+(v*ppp).round() as i32;
            let y=|v:f32|canvas.top+(v*ppp).round() as i32;
            Some(RECT{left:x(rect.left()),top:y(rect.top()),right:x(rect.right()),bottom:y(rect.bottom())})
        } else {None};
        let raised=unsafe{
            top_bar_above(self.hwnd,bounds,target)
                && !self.yield_to_meeting_bar()
                && SetWindowPos(self.hwnd,HWND_TOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE).is_ok()
        };
        if raised {
            if let Layering::Active(layered)=&mut self.layering {layered.sync(self.hwnd,true);}
        }
    }

    pub fn handle(&self)->isize {self.hwnd.0 as isize}

    /// 归属到任务栏：系统始终把归属窗口排在任务栏上面，打开开始菜单、任务栏升到更高层时也一起上去。
    /// 传 None 时恢复独立窗口。归属必须在任务栏升层之前建立，之后再设无效。
    /// 返回岛体是否已经归属到任务栏。
    pub fn follow_taskbar(&mut self,taskbar:Option<isize>)->bool {
        let owner=taskbar.map(|handle|HWND(handle as _)).filter(|hwnd|unsafe{IsWindow(*hwnd)}.as_bool());
        if owner.is_none() && self.taskbar_owned.is_empty() {return false;}
        // 任务栏在高层时读不到属主。此时解除归属后没法再挂上，等它回到普通层再解除。
        if owner.is_none() && self.taskbar_owned.iter().any(|&(hwnd,taskbar)|unsafe {
            IsWindow(HWND(hwnd as _)).as_bool() && IsWindow(HWND(taskbar as _)).as_bool() && GetWindow(HWND(hwnd as _),GW_OWNER).unwrap_or_default().is_invalid()
        }) {return false;}
        let wanted=owner.unwrap_or_default();
        let mut windows=vec![self.hwnd];
        if let Layering::Active(layered)=&self.layering {windows.push(layered.display());}
        let visible=windows.len();
        if let Some(backdrop)=&self.backdrop {windows.push(backdrop.hwnd());}
        // 任务栏升层期间设置不会生效，读回一致才算归属成功，否则下一帧再试；已归属的窗口升层后读不到属主，不再重设。
        let previous=std::mem::take(&mut self.taskbar_owned);
        let mut attached=owner.is_some();
        for (index,hwnd) in windows.into_iter().enumerate() {
            let pair=(hwnd.0 as isize,wanted.0 as isize);
            let owned=previous.contains(&pair) || unsafe {
                SetWindowLongPtrW(hwnd,GWLP_HWNDPARENT,pair.1);
                GetWindow(hwnd,GW_OWNER).unwrap_or_default()==wanted
            };
            if owned && owner.is_some() {self.taskbar_owned.push(pair);}
            // 模糊底板排在最后，缺了它岛体仍然可见。
            if !owned && index<visible {attached=false;}
        }
        attached
    }

    /// 点击任务栏会把它提到岛仔上面，这里恢复输入窗口、分层画面和模糊底板的层级，不改变前台焦点。
    pub fn keep_above_taskbar(&mut self,taskbar:isize) {
        let taskbar=HWND(taskbar as _);
        if !crate::taskbar_lane::above(taskbar,self.hwnd) {return;}
        let flags=SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE;
        if unsafe{SetWindowPos(self.hwnd,HWND_TOPMOST,0,0,0,0,flags)}.is_err() {return;}
        if let Layering::Active(layered)=&mut self.layering {layered.sync(self.hwnd,true);}
        if let Some(backdrop)=&self.backdrop {let _=unsafe{SetWindowPos(backdrop.hwnd(),self.hwnd,0,0,0,0,flags)};}
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = cc.window_handle().ok()?.as_raw() else { return None };
        let hwnd = HWND(handle.hwnd.get() as *mut _);
        #[cfg(feature = "sdk-material")]
        let direct_composition=eframe::egui_wgpu::winit::direct_composition_active(handle.hwnd.get());
        #[cfg(not(feature = "sdk-material"))]
        let direct_composition=false;
        let hook = unsafe {
            apply_style(hwnd, false, false);
            let _=enable_alpha_composition(hwnd);
            let _ = SetWindowSubclass(hwnd, Some(subclass), SUBCLASS_ID, 0);
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        FG_CONTEXT.set(Some(cc.egui_ctx.clone()));
        CLICK_THROUGH_HOLD.set(ClickThroughHold { hwnd, ..Default::default() });
        // 区域用哨兵值：首帧（包括启动即隐藏的空区域）也必须真正调用 SetWindowRgn，
        // 否则整块透明画布会挡住下层程序的点击。
        let backend=cc.wgpu_render_state.as_ref().map(|state|state.adapter.get_info().backend);
        let (vendor,renderer)=cc.gl.as_ref().map(|gl|{
            use eframe::glow::HasContext;
            unsafe{(gl.get_parameter_string(eframe::glow::VENDOR),gl.get_parameter_string(eframe::glow::RENDERER))}
        }).unwrap_or_default();
        // 本机验证用：DAOZAI_OUTLINE_TEST=alpha 按 AMD 等路径处理；=opaque 再假装读回的画面没有透明通道。
        let opaque_surface=!direct_composition && (surface_needs_outline_clip(backend,&vendor,&renderer) || outline_test().is_some());
        if opaque_surface{glass_diagnostic(&format!("渲染兼容：{vendor} {renderer} {backend:?}，不直接信任系统透明合成，首帧前先按轮廓裁剪"));}
        // 收紧外框只走 OpenGL 前缓冲读回；GPU 材质的透明交换链不收紧。
        let crop=Crop{supported:cc.gl.is_some() && !opaque_surface && !direct_composition,gl:cc.gl.clone(),..Default::default()};
        watch_drag(hwnd,cc.egui_ctx.clone(),Arc::clone(&crop.drag_wake));
        // 排障用：DAOZAI_LAYERED=0 不读回画面，直接走轮廓裁剪，用来区分内存问题出在读回还是图形后端本身。
        let layering=if direct_composition || layering_disabled() {Layering::Unavailable}
            else if backend==Some(eframe::wgpu::Backend::Dx12) {Layering::Starting(None)} else {Layering::Pending};
        if opaque_surface && layering_disabled() {glass_diagnostic("渲染兼容：排障开关已关闭分层窗口，按轮廓裁剪显示");}
        Some(Self { hwnd, capture_exclusion: capture::Exclusion::default(), crop, layering, region: (i32::MIN, 0, 0, 0), expanded: false, hook, page_wheel_hook:None, browser_state:(None,PollClock::default()), drag_capture:DragCapture::default(), glass:None, backdrop:None, blur:false, blur_unavailable:false,taskbar_owned: Vec::new(), opaque_surface, outline:ShapeAlpha::default() })
    }

    /// 使用目标屏幕的物理坐标定位，并在缩放、岛体大小、水平位置或屏幕连接变化后重新校正。
    /// `scale` 是主窗口的实际像素比（系统 DPI × 岛体大小），画布按它同步调整物理尺寸。
    /// `lane` 是任务栏模式的画布中线（物理像素）和画布高度（逻辑点），给出时不使用 `offset` 和 `shift`。
    /// `shift` 是 OLED 像素偏移的位移（物理像素），按当前停靠画面的屏幕余量收窄后叠加。
    pub fn place_on_display(&mut self, scale:f32, bounds:crate::display_layout::Bounds, offset:f32, dock:crate::model::Dock, shift:(i32,i32), canvas:crate::display_layout::Canvas, lane:Option<(i32,f32)>)->bool {
        unsafe {
            let horizontal_width=canvas.width;
            // 顶部：水平居中 + 水平偏移；左右：贴边 + 竖直偏移，画布换成竖向的大小。
            let origin=if dock.is_side() {
                crate::display_layout::side_origin(bounds,dock,canvas.side,crate::side_dock::SIDE_HALF_EXTENT,scale,offset)
            } else {crate::display_layout::canvas_origin(bounds,dock,scale,offset,&canvas)};
            let Some((x,y))=origin else{return false;};
            // OLED 像素偏移只沿不贴边的一轴让开。位置拉满或屏幕太窄时少挪、不挪，
            // 贴边的一侧也保持严丝合缝，刘海不会和屏幕边缘裂开。
            let half=if dock.is_side() {crate::side_dock::SIDE_HALF_EXTENT}
                else {canvas.half_extent};
            let (back,forth)=crate::display_layout::shift_slack(bounds,scale,half,offset,dock);
            let (dx,dy)=(shift.0.clamp(-back,forth),shift.1.clamp(-back,forth));
            let canvas_height=lane.map_or(canvas.height,|(_,height)|height);
            let (x,y)=if let Some((center,_))=lane {
                (center-(horizontal_width*scale/2.0).round() as i32,bounds.bottom-(canvas_height*scale).round() as i32)
            } else if dock.is_side() {(x,y+dy)} else {(x+dx,y)};
            let (canvas_w,canvas_h)=if dock.is_side() {canvas.side}
                else {(horizontal_width+crate::app::CANVAS_W-crate::app::WIN_W,canvas_height)};
            let (w,h)=((canvas_w*scale).round() as i32,(canvas_h*scale).round() as i32);
            let full=RECT{left:0,top:0,right:w,bottom:h};
            let region=self.crop.applied.unwrap_or(full);
            let (x,y,w,h)=(x+region.left,y+region.top,region.right-region.left,region.bottom-region.top);
            let mut current=RECT::default();
            if GetWindowRect(self.hwnd,&mut current).is_err(){return false;}
            let moved=(current.left,current.top)!=(x,y);
            let old_size=(current.right-current.left,current.bottom-current.top);
            let resized=old_size!=(w,h);
            if moved||resized {
                let flags=SWP_NOACTIVATE|SWP_NOZORDER|if resized{SET_WINDOW_POS_FLAGS(0)}else{SWP_NOSIZE};
                if SetWindowPos(self.hwnd,None,x,y,w,h,flags).is_err(){return false;}
                if !dock.is_side() && offset == 0.0 && self.crop.applied.is_none()
                    && w > old_size.0 && h == old_size.1 && current.top == y
                    && ((current.left - x) - (w - old_size.0) / 2).abs() <= 1 {
                    if let Layering::Active(layered) = &mut self.layering {
                        layered.keep_frame_position_after_widening(x - current.left);
                    }
                }
            }
            self.crop.canvas_changed|=self.crop.full!=Some(full) && self.crop.applied.is_some();
            self.crop.full=Some(full);
            self.crop.wide_placement=if dock.is_side() {(canvas.side.0>crate::side_dock::SIDE_W).then_some((canvas.side.0,scale))}
                else {(horizontal_width>crate::app::WIN_W).then_some((horizontal_width,scale))};
            self.crop.drag_wake.lock().unwrap_or_else(|e|e.into_inner()).canvas=self.canvas_rect();
            true
        }
    }

    pub fn paint_offset(&self)->Option<[i32;2]> {
        self.crop.managed_surface.then(||self.crop.applied.map_or([0,0],|r|[r.left,r.top]))
    }

    fn canvas_rect(&self)->Option<RECT>{
        let mut r=RECT::default();
        unsafe {GetWindowRect(self.hwnd,&mut r).ok()?;}
        if let Some(full)=self.crop.full {
            let [x,y]=self.paint_offset().unwrap_or_default();
            r.left-=x;
            r.top-=y;
            r.right=r.left+full.right;
            r.bottom=r.top+full.bottom;
        }
        Some(r)
    }

    pub fn watch_outside_hover(&mut self, pill_hit: Option<eframe::egui::Rect>, strip_hover: Option<eframe::egui::Rect>, cursor: Option<(i32,i32)>, ppp: f32, dock: crate::model::Dock) {
        // 只唤醒悬停检查，原生点击区域仍按可见轮廓处理。
        let mut wake = self.crop.drag_wake.lock().unwrap_or_else(|e|e.into_inner());
        wake.hover_area = collapsed_hover_area(pill_hit,strip_hover,ppp,dock);
        wake.outside_hover_cursor = cursor;
    }

    pub fn request_crop(&mut self, bounds:Option<eframe::egui::Rect>, transitioning:bool) {
        self.crop.requested=bounds.filter(|_|self.crop.supported).map(|bounds|(bounds,transitioning));
    }

    pub fn supports_compact_bounds(&self)->bool {self.crop.supported && self.crop.full.is_some()}

    fn crop_region(&self, surface:[u32;2])->Option<eframe::egui_wgpu::capture::ReadbackRegion> {
        let (left,top,right,bottom)=self.region;
        crate::crop_front_buffer::visible_region(surface,RECT{left,top,right,bottom})
    }

    pub fn capture_crop_frame(&mut self, gl:&eframe::glow::Context, size:[u32;2]) {
        if !self.crop.request_back {return;}
        self.crop.back=self.crop_region(size).and_then(|region|{
            crate::crop_front_buffer::read_region(gl,region,eframe::glow::BACK).map(|raw|(region,raw))
        });
        if self.crop.back.is_none() {
            self.crop.lost_frame();
        }
    }

    pub fn begin_crop_frame(&mut self, front_ready:bool) {
        self.crop.front_ready=front_ready;
        if !self.crop.request_back {self.crop.back=None;}
        self.crop.request_back=false;
        if let Some(start)=self.crop.growing_since {
            if front_ready {
                self.crop.growing_since=None;
            } else if start.elapsed()>=Duration::from_secs(1) {
                // 图形表面未恢复时退回固定画布，避免旧剪区一直挡住新内容。
                self.crop.growing_since=None;
                self.crop.lost_frame();
            }
        }
        if front_ready {
            // 隐藏窗口仍保留系统合成位图，新画面交换完成后连过渡窗口一起释放。
            if let Some(mut layer)=self.crop.bridge.take() {layer.detach(self.hwnd);}
            // 只有之前成功收紧过的窗口才重试一次，等完整画面恢复后重新计时。
            if self.crop.applied.is_none() && matches!(self.crop.retry,CropRetry::WaitingForFrame) {
                self.crop.retry=CropRetry::None;
                self.crop.plan=WindowBounds::default();
                self.crop.supported=true;
            }
        }
    }

    fn cover_previous_frame(&mut self, current:RECT, timings:&mut WindowUpdateTimings)->bool {
        use crate::crop_front_buffer::{read_region, usable_transparency};
        let (w,h)=(current.right-current.left,current.bottom-current.top);
        if !self.crop.front_ready || self.crop.bridge.is_some() {
            return false;
        }
        let start=Instant::now();
        // 部分驱动读出的前缓冲全透明。只在收紧外框时重试一次，核对刚交换的画面。
        let Some(region)=self.crop_region([w as u32,h as u32]) else{return false;};
        let pixels=if let Some((captured,raw))=self.crop.back.take() {
            if captured!=region {return false;}
            raw
        } else {
            let Some(gl)=&self.crop.gl else{return false;};
            let Some(front)=read_region(gl,region,eframe::glow::FRONT) else{return false;};
            if front.iter().all(|&v|v==0) {
                self.crop.request_back=true;
                return false;
            }
            front
        };
        if !usable_transparency(&pixels) {return false;}
        timings.gl_readback=start.elapsed();
        let overlay_start=Instant::now();
        let Ok(mut layer)=crate::layered::Layered::new() else {
            timings.crop_overlay=overlay_start.elapsed();
            return false;
        };
        let target = capture::Target { hwnd: layer.display(), name: "岛仔裁剪过渡窗口" };
        self.apply_capture_to_new_window(target.hwnd,target.name);
        let targets = self.capture_targets();
        let hwnd = self.hwnd;
        let shown = matches!(self.capture_exclusion.render(targets, Some(target), || {
            layer.cover(hwnd, region, &pixels)
        }), Ok(true));
        timings.crop_overlay=overlay_start.elapsed();
        let ready=shown && {
            let start=Instant::now();
            let ready=unsafe{windows::Win32::Graphics::Dwm::DwmFlush().is_ok()};
            timings.dwm_flush=start.elapsed();
            ready
        };
        if ready {self.crop.bridge=Some(layer);} else {layer.detach(self.hwnd);}
        ready
    }

    fn resize_crop(&mut self, canvas:RECT, current:RECT, target:RECT, frame:RECT, timings:&mut WindowUpdateTimings)->bool {
        if preserve_overlap(current,target)==Some(current) {
            use windows::Win32::Graphics::Gdi::{GetWindowRgn,OffsetRgn,RGN_AND};
            unsafe {
                let clip=CreateRectRgn(0,0,0,0);
                let client=CreateRectRgn(0,0,current.right-current.left,current.bottom-current.top);
                // 只保留旧客户区内真正可见的像素，包括圆角和不相连的区域。
                let copied=GetWindowRgn(self.hwnd,clip).0!=0 && CombineRgn(clip,clip,client,RGN_AND).0!=0
                    && OffsetRgn(clip,current.left-target.left,current.top-target.top).0!=0;
                let _=DeleteObject(client);
                if !copied || !self.move_crop_window(canvas,target) {
                    let _=DeleteObject(clip);
                    return false;
                }
                // WVR_VALIDRECTS 将旧画面留在屏幕原位，新增区域等新尺寸的首帧交换后再开放。
                if SetWindowRgn(self.hwnd,clip,false)!=0 {
                    self.crop.growing_since=Some(Instant::now());
                } else {
                    let _=DeleteObject(clip);
                    self.crop.supported=false;
                    self.crop.requested=None;
                }
                self.region=(i32::MIN,0,0,0);
                self.glass=None;
                return true;
            }
        }
        // 静止收紧会裁掉一部分旧像素，使用过渡窗口接手上一帧。
        if !self.cover_previous_frame(current,timings) {
            if !self.crop.request_back {self.crop.lost_frame();}
            return false;
        }
        let current_region=RECT{
            left:self.region.0.saturating_add(current.left),
            top:self.region.1.saturating_add(current.top),
            right:self.region.2.saturating_add(current.left),
            bottom:self.region.3.saturating_add(current.top),
        };
        let cover=RECT{
            left:current_region.left.min(frame.left)-current.left.max(target.left),
            top:current_region.top.min(frame.top)-current.top.max(target.top),
            right:current_region.right.max(frame.right)-current.left.min(target.left),
            bottom:current_region.bottom.max(frame.bottom)-current.top.min(target.top),
        };
        unsafe {
            let region=CreateRectRgn(cover.left,cover.top,cover.right,cover.bottom);
            if SetWindowRgn(self.hwnd,region,false)==0 {
                let _=DeleteObject(region);
                return false;
            }
            self.region=(cover.left,cover.top,cover.right,cover.bottom);
            self.glass=None;
        }
        self.move_crop_window(canvas,target)
    }

    fn move_crop_window(&mut self, canvas:RECT, target:RECT)->bool {
        unsafe {
            RESIZING_CROP.set(Some((self.hwnd,false)));
            let result=SetWindowPos(self.hwnd,None,canvas.left+target.left,canvas.top+target.top,
                target.right-target.left,target.bottom-target.top,SWP_NOACTIVATE|SWP_NOZORDER|SWP_FRAMECHANGED);
            let preserved=RESIZING_CROP.replace(None).is_some_and(|(_,preserved)|preserved);
            if result.is_err() {return false;}
            self.crop.applied=(Some(target)!=self.crop.full).then_some(target);
            self.crop.managed_surface=true;
            if !preserved {
                // 合成器未接受同屏幕坐标保留，后续沿用原固定外框。
                self.crop.supported=false;
                self.crop.requested=None;
            } else if self.crop.applied.is_some() {
                self.crop.retry=CropRetry::Available;
            }
            true
        }
    }

    fn restore_full_canvas(&mut self, canvas:RECT)->bool {
        if let Some(mut layer)=self.crop.bridge.take(){layer.detach(self.hwnd);}
        // 前缓冲不可用时直接恢复外框，旧剪区和输入坐标在本帧重算。
        if unsafe {SetWindowPos(self.hwnd,None,canvas.left,canvas.top,canvas.right-canvas.left,canvas.bottom-canvas.top,
            SWP_NOACTIVATE|SWP_NOZORDER|SWP_NOCOPYBITS)}.is_err() {return false;}
        self.crop.applied=None;
        self.crop.canvas_changed=false;
        self.region=(i32::MIN,0,0,0);
        self.glass=None;
        true
    }

    /// 系统背景模糊是否正在生效（毛玻璃皮肤据此选择着色深浅）。
    pub fn blur_active(&self)->bool {self.blur}
    pub fn opaque_surface(&self)->bool {self.opaque_surface}

    #[cfg(feature = "sdk-material")]
    pub fn material_window(&self) -> Option<HWND> {
        eframe::egui_wgpu::winit::direct_composition_active(self.hwnd.0 as isize).then_some(self.hwnd)
    }

    /// 是否需要每帧读回画面交给分层窗口（兼容后端，且分层窗口仍可用）。
    pub fn wants_frames(&self)->bool {self.opaque_surface && !matches!(self.layering,Layering::Unavailable)}

    pub fn waiting_for_first_layered_frame(&self)->bool {matches!(self.layering,Layering::Starting(_))}

    pub fn layered_readback_surface(&self) -> Option<[u32; 2]> {
        if !matches!(self.layering, Layering::Active(_)) || self.outline.active || self.crop.applied.is_some() {
            return None;
        }
        self.crop.full.map(|rect| [rect.right as u32, rect.bottom as u32])
    }

    pub fn present_frame(&mut self,size:[usize;2],rgba:&[u8])->bool {
        self.present_readback(size, rgba, None).unwrap_or(false)
    }

    /// 交付一帧预乘 RGBA。画面无效时返回 None，请求一张新的整帧。
    pub fn present_readback(&mut self, size: [usize; 2], rgba: &[u8], region: Option<eframe::egui_wgpu::capture::ReadbackRegion>) -> Option<bool> {
        if !self.wants_frames() { return Some(false); }
        if let Layering::Active(layered) = &mut self.layering {
            if !unsafe { IsWindow(layered.display()).as_bool() } {
                // 显示层失效时，即使像素未变也要重新建立窗口和截图排除。
                layered.detach(self.hwnd);
                self.layering = Layering::Pending;
                self.glass = None;
                self.region = (i32::MIN, 0, 0, 0);
                glass_diagnostic("渲染兼容：显示窗口失效，等待完整画面重建");
            }
        }
        if size.contains(&0) || rgba.len() != size[0] * size[1] * 4 { return None; }
        if let Some(region) = region {
            if self.layered_readback_surface() != Some(region.surface) || size != region.size.map(|axis| axis as usize) {
                return None;
            }
        }
        let real = region.is_some() || crate::layered::has_real_alpha(size, rgba) && outline_test() != Some(true);
        if real {
            if !self.outline.covers_resident_pill(size, rgba, region.map_or([0, 0], |r| r.origin))
                || self.outline.resident_pill.is_none() && !rgba.chunks_exact(4).any(|pixel| pixel[3] != 0)
            {
                return None;
            }
        } else if self.outline.polygons.is_empty() {
            return None;
        }
        if matches!(self.layering,Layering::Starting(_) | Layering::Pending) {
            match crate::layered::Layered::new() {
                Ok(mut layered)=>{
                    let target = capture::Target { hwnd: layered.display(), name: "岛仔分层显示窗口" };
                    self.apply_capture_to_new_window(target.hwnd, target.name);
                    let targets = self.capture_targets();
                    let hwnd = self.hwnd;
                    let frame=if real {rgba} else {self.outline.apply(size,rgba)};
                    match self.capture_exclusion.render(targets, Some(target), || layered.present(hwnd, size, frame)) {
                        Ok(true)=>{
                            self.outline.active=!real;
                            glass_diagnostic(if real {"渲染兼容：已切换为分层窗口逐像素透明（边缘抗锯齿）"}
                                else {"渲染兼容：读回的画面没有透明通道，按岛体轮廓补算边缘透明度（分层窗口，边缘抗锯齿）"});
                            self.layering=Layering::Active(layered);
                            return Some(true);
                        }
                        Ok(false)=>return None,
                        Err(error)=>{
                            layered.detach(self.hwnd);
                            glass_diagnostic(&format!("渲染兼容：首帧无法交给分层窗口，回到轮廓裁剪：{error:?}"));
                            self.layering=Layering::Unavailable;
                            return Some(false);
                        }
                    }
                }
                Err(error)=>{
                    glass_diagnostic(&format!("渲染兼容：分层显示窗口创建失败：{error:?}"));
                    self.layering=Layering::Unavailable;return Some(false);
                }
            }
        }
        let targets = self.capture_targets();
        let hwnd = self.hwnd;
        let Layering::Active(layered)=&mut self.layering else {return Some(false)};
        let frame=if real {rgba} else {self.outline.apply(size,rgba)};
        match self.capture_exclusion.render(targets, None, || layered.present_readback(hwnd, size, frame, region)) {
            // 切到分层窗口后，下一次 update 换回矩形区域（岛仔窗口本身已几乎不可见，只负责命中）。
            Ok(result)=>{
                if result.is_some() && self.outline.active == real {
                    self.outline.active = !real;
                    glass_diagnostic(if real { "渲染兼容：读回透明通道已恢复" }
                        else { "渲染兼容：读回透明通道丢失，按岛体轮廓补算边缘透明度" });
                }
                result
            }
            Err(error)=>{
                glass_diagnostic(&format!("渲染兼容：分层窗口不可用，回到轮廓裁剪：{error:?}"));
                layered.detach(self.hwnd);
                self.layering=Layering::Unavailable;
                self.glass=None;self.region=(i32::MIN,0,0,0);
                Some(false)
            }
        }
    }

    pub fn logical_origin(&self,scale:f32)->Option<eframe::egui::Pos2>{
        let r=self.canvas_rect()?;
        Some(eframe::egui::pos2(r.left as f32/scale,r.top as f32/scale))
    }

    pub fn take_display_change(&self)->bool {DISPLAY_CHANGED.swap(false,Ordering::Relaxed)}

    pub fn take_foreground_change(&mut self)->bool {
        let changed=FG_CHANGED.swap(false,Ordering::Relaxed);
        if changed {self.browser_state.1=PollClock::default();}
        changed
    }

    pub fn browser_at_top(&mut self,settings:&crate::model::Settings)->Option<bool> {
        if self.browser_state.1.ready(Duration::from_millis(100)) {
            let bounds=self.canvas_rect().map(|mut rect|{
                if let Some((width,scale))=self.crop.wide_placement {
                    // 浏览器避让以原有面板宽度为判断区间，保持实际屏幕中心和 DPI。
                    if settings.dock.is_side() {
                        let (middle,half)=((rect.top+rect.bottom)/2,(crate::side_dock::SIDE_H*scale/2.0).round() as i32);
                        (rect.top,rect.bottom)=(middle-half,middle+half);
                    }
                    match settings.dock {
                        crate::model::Dock::Left=>{rect.right=rect.left+(crate::side_dock::SIDE_W*scale).round() as i32;return rect;}
                        crate::model::Dock::Right=>{rect.left=rect.right-(crate::side_dock::SIDE_W*scale).round() as i32;return rect;}
                        _=>{}
                    }
                    rect.left+=((width-crate::app::WIN_W)*scale/2.0).round() as i32;
                    rect.right=rect.left+(crate::app::CANVAS_W*scale).round() as i32;
                }
                rect
            });
            self.browser_state=(bounds.and_then(|r|crate::system::browser_at_top(r,settings)),PollClock::now());
        }
        self.browser_state.0
    }

    /// 区域参数均为画布内的逻辑坐标 (x, y, 宽, 高)。
    pub fn update(
        &mut self,
        region: (f32, f32, f32, f32),
        hit_rect: (f32, f32, f32, f32),
        notice_hit: Option<(f32,f32,f32,f32)>,
        file_drop_zone: Option<(f32,f32,f32,f32)>,
        glass: Option<&[crate::app::GlassShape]>,
        blur: bool,
        ppp: f32,
        editing: bool,
        expanded: bool,
        resident_clip: Option<&[crate::app::GlassShape]>,
    ) -> (Option<Duration>, WindowUpdateTimings) {
        let mut timings=WindowUpdateTimings::default();
        let mut stage_start=Instant::now();
        self.capture_exclusion.recheck(stage_start, self.capture_targets());
        TOUCH_PPP.store(ppp.to_bits(), Ordering::Relaxed);
        let mut stage_elapsed=||{
            let now=Instant::now();
            now-std::mem::replace(&mut stage_start,now)
        };
        let px = |v: f32| (v * ppp).round() as i32;
        let r = (px(region.0), px(region.1), px(region.0 + region.2), px(region.1 + region.3));
        // 仅在拖动进入感应区后扩大 OLE 接收区域，避免普通点击改变透明窗口裁剪。
        let hold = CLICK_THROUGH_HOLD.get();
        let temporary_passthrough = hold.hwnd == self.hwnd && (hold.key.is_some() || hold.active)
            && ClickThroughHold::sync(hold.key.is_some_and(|key| unsafe {
                GetAsyncKeyState(i32::from(key.virtual_key())) < 0
            }), any_mouse_button_down());
        let button_down=unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)<0 || GetAsyncKeyState(VK_RBUTTON.0 as i32)<0};
        let zone=file_drop_zone.filter(|_| !temporary_passthrough).map(|(x,y,w,h)|(px(x),px(y),px(x+w),px(y+h)));
        let canvas=self.canvas_rect();
        let mut cursor=POINT::default();
        let cursor=canvas.filter(|_|unsafe{GetCursorPos(&mut cursor).is_ok()}).map(|r|(cursor.x-r.left,cursor.y-r.top));
        let threshold=unsafe{((GetSystemMetrics(SM_CXDRAG)/2).max(1),(GetSystemMetrics(SM_CYDRAG)/2).max(1))};
        let capture=self.drag_capture.update(button_down,cursor,zone,threshold);
        let r=file_drag_region(r,zone,capture);
        timings.input=stage_elapsed();
        let mut wait=None;
        let mut resized=false;
        if let Some((canvas,full))=canvas.zip(self.crop.full) {
            let current=self.crop.applied.unwrap_or(full);
            let frame=RECT{left:r.0,top:r.1,right:r.2,bottom:r.3};
            // 隐藏时照常清空窗口区域，避免用 1×1 窗口触发显卡重配。
            if self.crop.growing_since.is_some() {
                wait=Some(Duration::from_millis(32));
            } else if frame.left<frame.right && frame.top<frame.bottom {
                let target=if let Some((tight,transitioning))=self.crop.requested.filter(|_|!self.crop.canvas_changed) {
                    let to_px=|v:f32|v*ppp;
                    let tight=RECT{
                        left:(to_px(tight.left()).floor() as i32).max(frame.left).clamp(0,full.right),
                        top:(to_px(tight.top()).floor() as i32).max(frame.top).clamp(0,full.bottom),
                        right:(to_px(tight.right()).ceil() as i32).min(frame.right).clamp(0,full.right),
                        bottom:(to_px(tight.bottom()).ceil() as i32).min(frame.bottom).clamp(0,full.bottom),
                    };
                    let (target,delay)=self.crop.plan.target(current,if capture {full} else {tight},full,transitioning||capture,Instant::now());
                    wait=delay;
                    target
                } else {
                    self.crop.plan=WindowBounds::default();
                    full
                };
                if target!=current {
                    resized=self.crop.supported && self.resize_crop(canvas,current,target,frame,&mut timings);
                    if !resized && !self.crop.request_back {
                        self.crop.supported=false;
                        self.crop.requested=None;
                    }
                    // 正常切换在下一帧结束交接，失败时本帧直接恢复固定外框。
                    if self.crop.request_back || resized || self.crop.applied.is_some() && self.restore_full_canvas(canvas) {
                        wait=Some(Duration::ZERO);
                    }
                }
                if target==current || resized {self.crop.canvas_changed=false;}
            }
        }
        timings.crop=stage_elapsed();
        let [x,y]=self.paint_offset().unwrap_or_default();
        let local=|(l,t,r,b):(i32,i32,i32,i32)|(l-x,t-y,r-x,b-y);
        // 读回长期不可用时沿用轮廓裁剪，避免岛体一直隐藏。
        let hold_startup=if let Layering::Starting(since)=&mut self.layering {
            let now=Instant::now();
            if now.duration_since(*since.get_or_insert(now))<Duration::from_secs(1) {true}
            else {self.layering=Layering::Pending;false}
        } else {false};
        let r=if hold_startup {(0,0,0,0)} else {local(r)};
        let h = (
            px(hit_rect.0),
            px(hit_rect.1),
            px(hit_rect.0 + hit_rect.2),
            px(hit_rect.1 + hit_rect.3),
        );
        let mut hits=vec![local(h)];
        // 仍有画面但没有点击目标时，让系统直接把输入分派给下层进程。
        let passive=r.2>r.0 && r.3>r.1 && h.2==h.0 && notice_hit.is_none() && !capture;
        if let Some((x,y,w,h))=notice_hit {hits.push(local((px(x),px(y),px(x+w),px(y+h))));}
        *hit().lock().unwrap_or_else(|e| e.into_inner()) = hits;
        // 收起时主窗口和毛玻璃底板都按可见轮廓向下层进程让出鼠标。
        let resident_key=resident_clip.filter(|_|!capture && !hold_startup && r.0<r.2 && r.1<r.3)
            .map(|shapes|glass_key(shapes,ppp));
        timings.hit=stage_elapsed();
        // 分层窗口显示的是带真实透明通道的画面时，系统模糊同样能透出来（模糊底板紧贴在岛仔窗口下方，
        // 分层显示窗口在上方）；只有轮廓裁剪或按轮廓补 alpha（内部不透明）时才关掉模糊。
        let layered_alpha=matches!(self.layering,Layering::Active(_)) && !self.outline.active;
        match glass.filter(|g|blur && !passive && !temporary_passthrough && !g.is_empty() && !self.blur_unavailable && self.crop.applied.is_none() && (!self.opaque_surface || layered_alpha) && compositor_blur_allowed()) {
            Some(shapes) => {
                if self.backdrop.is_none() {
                    match crate::composition::Backdrop::new() {
                        Ok(backdrop) => {
                            self.apply_capture_to_new_window(backdrop.hwnd(), "岛仔毛玻璃底板");
                            glass_diagnostic("合成引擎模糊底板已创建");
                            self.backdrop = Some(backdrop);
                        }
                        Err(error) => {
                            glass_diagnostic(&format!("合成引擎模糊层创建失败：{error:?}"));
                            self.blur_unavailable = true;
                        }
                    }
                }
                let targets = self.capture_targets();
                let hwnd = self.hwnd;
                if let Some(backdrop) = &mut self.backdrop {
                    let pieces = crate::app::blur_pieces(shapes, ppp);
                    match self.capture_exclusion.render(targets, None, || backdrop.show(hwnd, &pieces, resident_key.as_deref())) {
                        Ok(()) => self.blur = true,
                        Err(error) => {
                            glass_diagnostic(&format!("模糊层更新失败：{error:?}"));
                            backdrop.hide();
                            self.blur = false;
                            self.blur_unavailable = true;
                        }
                    }
                }
            }
            None => {
                if let Some(backdrop) = &mut self.backdrop { backdrop.hide(); }
                self.blur = false;
            }
        }
        timings.backdrop=stage_elapsed();
        // 记下岛体轮廓：读回画面没有透明通道时，分层窗口按它补算边缘 alpha。
        if self.opaque_surface {
            if let Some(shapes)=glass.filter(|g|!g.is_empty()) {self.outline.set_shapes(shapes,ppp);}
            self.outline.resident_pill = match resident_clip.and_then(|shapes| shapes.first()) {
                Some(crate::app::GlassShape::Round(rect, _)
                    | crate::app::GlassShape::Notch { rect, .. }
                    | crate::app::GlassShape::Docked { rect, .. }) => Some(*rect * ppp),
                _ => None,
            };
        }
        // 不可靠的透明合成路径按真实轮廓裁剪，避免圆角外侧和透明画布留下黑底。
        let outline_clip=self.opaque_surface && !hold_startup && !matches!(self.layering,Layering::Active(_));
        // 可靠的透明合成直接绘制软边，分层显示和不透明兜底仍使用原有的输入轮廓。
        let feather=resident_key.is_some() && !self.opaque_surface;
        let covered_resize=resized && self.crop.bridge.is_some()
            || self.crop.growing_since.is_some() && r.0<r.2 && r.1<r.3;
        match resident_key.or_else(||glass.filter(|_|outline_clip).map(|shapes|glass_key(shapes,ppp))) {
            Some(key) => {
                if !covered_resize && self.glass.as_ref()!=Some(&key) && apply_outline_with_feather(self.hwnd,&key,true,feather,[x,y]) {
                    self.glass=Some(key);
                    // 保留可见外框，供紧凑窗口切换时遮罩上一帧。
                    self.region=r;
                }
            }
            None if !covered_resize && (self.region != r || self.glass.is_some()) => {
                unsafe {
                    let rgn = CreateRectRgn(r.0, r.1, r.2, r.3);
                    if SetWindowRgn(self.hwnd, rgn, true) != 0 {
                        self.region = r;
                        self.glass=None;
                    } else {
                        let _ = DeleteObject(rgn);
                    }
                }
            }
            None => {}
        }
        timings.region=stage_elapsed();
        let raise=expanded && !self.expanded;
        unsafe { apply_style(self.hwnd, editing, raise) };
        if let Layering::Active(layered)=&mut self.layering {layered.sync(self.hwnd,raise);}
        if raise {self.yield_to_meeting_bar();}
        let keep_layered = self.crop.bridge.is_some() || matches!(self.layering, Layering::Active(_));
        let hold = CLICK_THROUGH_HOLD.get();
        if hold.hwnd == self.hwnd {
            CLICK_THROUGH_HOLD.set(ClickThroughHold {
                backdrop: self.backdrop.as_ref().map(crate::composition::Backdrop::hwnd),
                passive,
                ..hold
            });
            if hold.active && self.blur {
                if let Some(backdrop) = &mut self.backdrop { backdrop.hide(); }
                self.blur = false;
            }
            if hold.key_down || hold.active {
                let interval = Duration::from_millis(if hold.key_down == hold.active { 80 } else { 16 });
                wait = Some(wait.map_or(interval, |delay| delay.min(interval)));
            }
        }
        let hold = CLICK_THROUGH_HOLD.get();
        unsafe { set_mouse_passthrough_style(self.hwnd, passive || hold.hwnd == self.hwnd && hold.active, keep_layered); }
        self.expanded = expanded;
        timings.style=stage_elapsed();
        (wait,timings)
    }

    /// 极简和全屏隐藏时只为触摸保留命中区，按住穿透键时仍把输入全部交给下层。
    /// `strip` 是画布逻辑坐标的 (left, top, width, height)，与 `FrameOut` 的矩形元组一致；None 时关闭触摸专用命中。
    pub fn set_touch_region(&mut self, strip: Option<(f32, f32, f32, f32)>, ppp: f32, hidden: bool) {
        TOUCH_PPP.store(ppp.to_bits(), Ordering::Relaxed);
        let hold = CLICK_THROUGH_HOLD.get();
        let Some((l, t, w, h)) = strip.filter(|_| !(hold.hwnd == self.hwnd && hold.active)) else {
            TOUCH_WAKE_ONLY.store(false, Ordering::Relaxed);
            return;
        };
        let px = |v: f32| (v * ppp).round() as i32;
        let [ox, oy] = self.paint_offset().unwrap_or_default();
        let strip = (px(l) - ox, px(t) - oy, px(l + w) - ox, px(t + h) - oy);
        if strip.0 >= strip.2 || strip.1 >= strip.3 {
            TOUCH_WAKE_ONLY.store(false, Ordering::Relaxed);
            return;
        }
        *hit().lock().unwrap_or_else(|e| e.into_inner()) = vec![strip];
        TOUCH_WAKE_ONLY.store(true, Ordering::Relaxed);
        unsafe {
            if hidden {
                let rgn = CreateRectRgn(strip.0, strip.1, strip.2, strip.3);
                if SetWindowRgn(self.hwnd, rgn, false) != 0 {
                    self.region = strip;
                    self.glass = None;
                } else {
                    let _ = DeleteObject(rgn);
                }
            }
            // WS_EX_TRANSPARENT 也会透传触摸，此处由 WM_NCHITTEST 单独放行鼠标。
            let keep_layered = self.crop.bridge.is_some() || matches!(self.layering, Layering::Active(_));
            set_mouse_passthrough_style(self.hwnd, false, keep_layered);
        }
    }

    /// 只在触摸展开会话内安装空白点击钩子；其余时间不挂全局鼠标钩子。
    pub fn set_touch_blank_watch(&mut self, active: bool) {
        TOUCH_BLANK_TARGET.store(if active { self.hwnd.0 as usize } else { 0 }, Ordering::Release);
        if active {
            FG_CONTEXT.with_borrow(|ctx|{if let Some(ctx)=ctx {ensure_touch_blank_poller(ctx.clone());}});
        }
        unsafe {
            if active {
                if TOUCH_TAP_HOOK.get().is_some() {
                    TOUCH_TAP_HWND.set(Some(self.hwnd));
                    return;
                }
                use windows::Win32::Foundation::HINSTANCE;
                use windows::Win32::System::LibraryLoader::GetModuleHandleW;
                if let Some(hook)=GetModuleHandleW(None).ok().and_then(|m|
                    SetWindowsHookExW(WH_MOUSE_LL,Some(on_touch_blank_tap),HINSTANCE(m.0),0).ok()) {
                    TOUCH_TAP_HOOK.set(Some(hook));
                    TOUCH_TAP_HWND.set(Some(self.hwnd));
                }
            } else if let Some(hook)=TOUCH_TAP_HOOK.take() {
                TOUCH_TAP_HWND.set(None);
                let _=UnhookWindowsHookEx(hook);
            }
        }
    }

}

fn set_island_hotkey(hwnd: HWND, shortcut: Option<KeyCombination>) -> bool {
    bind_hotkey(hwnd, shortcut, &ISLAND_HOTKEY, &ISLAND_HOTKEY_PRESSED, ISLAND_HOTKEY_IDS)
}

fn bind_hotkey(hwnd: HWND, shortcut: Option<KeyCombination>, slot: &'static HotkeySlot, pressed: &'static HotkeyFlag, ids: [i32; 2]) -> bool {
    let previous = slot.get().filter(|(owner, _, _)| *owner == hwnd);
    if previous.map(|(_, _, key)| key) == shortcut { return true; }
    let next = shortcut.map(|shortcut| {
        let [first, second] = ids;
        let id = if previous.is_some_and(|(_, id, _)| id == first) { second } else { first };
        (hwnd, id, shortcut)
    });
    // 先确认新键可以注册，失败时保留正在使用的旧键。
    if let Some((_, id, key)) = next {
        let modifiers = HOT_KEY_MODIFIERS(u32::from(key.modifiers)) | MOD_NOREPEAT;
        if unsafe { RegisterHotKey(hwnd, id, modifiers, u32::from(key.key)) }.is_err() { return false; }
    }
    if let Some((_, id, _)) = previous {
        if unsafe { UnregisterHotKey(hwnd, id) }.is_err() {
            if let Some((_, id, _)) = next { let _ = unsafe { UnregisterHotKey(hwnd, id) }; }
            return false;
        }
    }
    slot.set(next);
    pressed.set(false);
    true
}

impl Drop for Window {
    fn drop(&mut self) {
        set_island_hotkey(self.hwnd, None);
        bind_hotkey(self.hwnd, None, &OFFICE_HOTKEY, &OFFICE_HOTKEY_PRESSED, OFFICE_HOTKEY_IDS);
        self.set_page_scroll_area(None,1.0);
        self.set_touch_blank_watch(false);
        if CLICK_THROUGH_HOLD.get().hwnd == self.hwnd {
            PASSTHROUGH_WINDOW.store(0,Ordering::Release);
            CLICK_THROUGH_HOLD.set(ClickThroughHold::default());
            FG_CONTEXT.set(None);
        }
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(subclass), SUBCLASS_ID);
            if !self.hook.is_invalid() {
                let _ = UnhookWinEvent(self.hook);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static NATIVE_STATE_LOCK:Mutex<()>=Mutex::new(());

    #[test]
    fn island_hotkey_rebind_preserves_old_shortcut_on_conflict() {
        let _guard = NATIVE_STATE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        unsafe {
            let create_window = || CreateWindowExW(WS_EX_TOOLWINDOW, windows::core::w!("STATIC"), None,
                WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            let hwnd = create_window();
            let other = create_window();
            SetWindowSubclass(hwnd, Some(subclass), SUBCLASS_ID, 0).unwrap();
            let first = KeyCombination::parse_island("Ctrl+Alt+Shift+F9").unwrap();
            let second = KeyCombination::parse_island("Ctrl+Alt+Shift+F10").unwrap();
            assert!(set_island_hotkey(hwnd, Some(first)));
            let (_, old_id, _) = ISLAND_HOTKEY.get().unwrap();
            let blocked_id = 0x4442;
            let modifiers = HOT_KEY_MODIFIERS(u32::from(second.modifiers));
            RegisterHotKey(other, blocked_id, modifiers, u32::from(second.key)).unwrap();
            assert!(!set_island_hotkey(hwnd, Some(second)));
            SendMessageW(hwnd, WM_HOTKEY, WPARAM(old_id as usize), LPARAM(0));
            assert!(ISLAND_HOTKEY_PRESSED.replace(false));

            UnregisterHotKey(other, blocked_id).unwrap();
            assert!(set_island_hotkey(hwnd, Some(second)));
            let (_, new_id, _) = ISLAND_HOTKEY.get().unwrap();
            SendMessageW(hwnd, WM_HOTKEY, WPARAM(old_id as usize), LPARAM(0));
            assert!(!ISLAND_HOTKEY_PRESSED.get());
            SendMessageW(hwnd, WM_HOTKEY, WPARAM(new_id as usize), LPARAM(0));
            assert!(ISLAND_HOTKEY_PRESSED.replace(false));
            assert!(set_island_hotkey(hwnd, None));
            DestroyWindow(other).unwrap();
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn wide_minimal_hover_wakes_outside_the_visible_strip_at_scaled_canvas_offsets() {
        use crate::model::Dock;
        use eframe::egui::{pos2,Rect};
        let canvas=RECT{left:-1920,top:-240,right:0,bottom:1200};
        let strip=Rect::from_min_max(pos2(256.,0.),pos2(384.,24.5));
        let pill=Rect::from_min_max(pos2(298.,0.),pos2(342.,10.5));
        for ppp in [1.,1.25,1.5,2.,3.] {
            let cursor=|x:f32,y:f32|POINT{x:canvas.left+(x*ppp).round() as i32,y:canvas.top+(y*ppp).round() as i32};
            let area=collapsed_hover_area(Some(pill),Some(strip),ppp,Dock::Top);
            let wake=PointerWake{canvas:Some(canvas),hover_area:area,..Default::default()};
            assert!(wake.hover_contains(cursor(372.,20.)));
            assert!(!wake.hover_contains(cursor(372.,26.)));
            assert!(!wake.hover_contains(cursor(386.,1.)));
            let side=collapsed_hover_area(None,Some(strip),ppp,Dock::Left);
            assert!(PointerWake{hover_area:side,..wake}.hover_contains(cursor(372.,20.)));
        }
        // 底边细线在 150% 下从物理坐标 863.25 开始。提前一个像素唤醒会错过真正的进入。
        let bottom=Rect::from_min_max(pos2(256.,575.5),pos2(384.,600.));
        let area=collapsed_hover_area(None,Some(bottom),1.5,Dock::Bottom);
        let wake=PointerWake{canvas:Some(canvas),hover_area:area,..Default::default()};
        let at=|y|POINT{x:canvas.left+480,y:canvas.top+y};
        assert!(!wake.hover_contains(at(863)));
        assert!(wake.hover_contains(at(864)));
        assert!(!wake.hover_contains(at(900)));
    }

    #[test]
    fn collapsed_pill_wakes_at_the_docked_edge_outside_the_native_outline() {
        use crate::model::Dock;
        use eframe::egui::{pos2,Rect};
        use windows::Win32::Graphics::Gdi::PtInRegion;
        let canvas=RECT{left:-900,top:-200,right:400,bottom:400};
        for ppp in [1.0,1.25,1.5,2.0] {
            let px=|v:f32|(v*ppp).round() as i32;
            for (dock,hit,body,edge,past_edge) in [
                (Dock::Top,Rect::from_min_max(pos2(200.0,0.0),pos2(400.0,40.0)),
                    Rect::from_min_max(pos2(200.0,6.0),pos2(400.0,36.0)),0,-1),
                (Dock::Bottom,Rect::from_min_max(pos2(200.0,160.0),pos2(400.0,200.0)),
                    Rect::from_min_max(pos2(200.0,164.0),pos2(400.0,194.0)),px(200.0)-1,px(200.0)),
            ] {
                // 裁紧后的 HWND 可以挪到胶囊边框内，唤醒坐标仍使用原画布起点。
                let wake=PointerWake{canvas:Some(canvas),hover_area:collapsed_hover_area(Some(hit),None,ppp,dock),..Default::default()};
                let point=POINT{x:canvas.left+px(300.0),y:canvas.top+edge};
                assert!(wake.hover_contains(point),"{dock:?} / {ppp}：屏幕边缘应唤醒");
                assert!(!wake.hover_contains(POINT{x:canvas.left+px(199.0),..point}));
                assert!(!wake.hover_contains(POINT{y:canvas.top+past_edge,..point}));
                let disabled=PointerWake{hover_area:None,..wake};
                assert!(!disabled.hover_contains(point));
                let key=glass_key(&[crate::app::GlassShape::Round(body,15.0)],ppp);
                unsafe {
                    let native_outline=glass_region(&key).unwrap();
                    let inside=PtInRegion(native_outline,px(300.0),edge).as_bool();
                    let _=DeleteObject(native_outline);
                    assert!(!inside,"唤醒区域没有扩大原生点击范围");
                }
            }
        }
    }

    #[test]
    fn page_wheel_forwards_only_until_click_or_departure(){unsafe{
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,windows::core::w!("STATIC"),None,WS_POPUP,0,0,1,1,None,None,None,None).unwrap();
        let target=Some((hwnd,RECT{left:-101,top:50,right:-89,bottom:80}));
        let mut window=RECT::default();
        GetWindowRect(hwnd,&mut window).unwrap();
        let panel=(-110-window.left,40-window.top,-80-window.left,58-window.top);
        let saved=std::mem::replace(&mut *hit().lock().unwrap(),vec![panel]);
        let event=MSLLHOOKSTRUCT{pt:POINT{x:-95,y:65},mouseData:(-30i16 as u16 as u32)<<16,..Default::default()};
        for (cancel,modified) in [(WM_LBUTTONDOWN,false),(WM_MOUSEHWHEEL,false),(WM_MOUSEMOVE,false),(WM_MOUSEWHEEL,true)] {
            PAGE_WHEEL_TARGET.set(target);
            let overlap=MSLLHOOKSTRUCT{pt:POINT{x:-95,y:55},..event};
            assert!(!route_page_wheel(WM_MOUSEWHEEL,&overlap,false),"移入重叠处时滚轮由岛内原生控件接收");
            assert!(route_page_wheel(WM_MOUSEWHEEL,&event,false));
            let mut message=MSG::default();
            assert!(PeekMessageW(&mut message,hwnd,WM_MOUSEWHEEL,WM_MOUSEWHEEL,PM_REMOVE).as_bool());
            assert_eq!((message.wParam.0>>16) as i16,-30);
            let point=if cancel==WM_MOUSEMOVE {POINT{x:-88,y:65}}else{event.pt};
            assert!(!route_page_wheel(cancel,&MSLLHOOKSTRUCT{pt:point,..event},modified));
            assert!(!route_page_wheel(WM_MOUSEWHEEL,&event,false));
            assert!(!PeekMessageW(&mut message,hwnd,WM_MOUSEWHEEL,WM_MOUSEWHEEL,PM_REMOVE).as_bool());
        }
        *hit().lock().unwrap()=saved;
        DestroyWindow(hwnd).unwrap();
    }}

    #[test]
    fn opaque_surface_clips_black_background_even_without_system_blur(){
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        use windows::Win32::Graphics::Gdi::{GetWindowRgn,PtInRegion};
        for (backend,vendor,renderer) in [
            (Some(eframe::wgpu::Backend::Dx12),"",""),
            (Some(eframe::wgpu::Backend::Vulkan),"",""),
            (None,"ATI Technologies Inc.","AMD Radeon RX 6750 GRE 12GB"),
            (None,"Advanced Micro Devices, Inc.","Radeon RX 7900 XT"),
        ] {for blur_unavailable in [true,false] {for ppp in [1.0,1.25,1.5,2.0] {unsafe {
            let px=|v:f32|(v*ppp).round() as i32;
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP,-10000,-10000,px(400.0),px(200.0),None,None,None,None).unwrap();
            let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();
            {
                let mut native=Window{taskbar_owned: Vec::new(),hwnd,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable,opaque_surface:surface_needs_outline_clip(backend,vendor,renderer),outline:ShapeAlpha::default()};
                let shapes=[crate::app::GlassShape::Round(eframe::egui::Rect::from_min_max(eframe::egui::pos2(80.0,60.0),eframe::egui::pos2(320.0,160.0)),25.0)];
                native.update((0.0,0.0,400.0,200.0),(80.0,60.0,240.0,100.0),None,None,Some(&shapes),true,ppp,false,false,None);
                let region=CreateRectRgn(0,0,0,0);
                GetWindowRgn(hwnd,region);
                assert!(PtInRegion(region,px(200.0),px(100.0)).as_bool());
                assert!(!PtInRegion(region,px(10.0),px(10.0)).as_bool(),"兼容后端不能保留画布上的黑色背景：{backend:?} / {vendor} / {renderer}");
                assert!(!PtInRegion(region,px(81.0),px(61.0)).as_bool(),"圆角外侧必须透出桌面");
                assert!(!native.blur);
                assert!(native.backdrop.is_none(),"轮廓兼容模式不能再启用独立模糊底板");
                native.update((0.0,0.0,0.0,0.0),(0.0,0.0,0.0,0.0),None,None,None,false,ppp,false,false,None);
                GetWindowRgn(hwnd,region);
                assert!(!PtInRegion(region,px(200.0),px(100.0)).as_bool(),"隐藏时不能留下上一帧轮廓");
                let _=DeleteObject(region);
            }
            *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
            let _=DestroyWindow(hwnd);
        }}}}
    }

    /// 部分 AMD 显卡的 OpenGL：读回的画面没有透明通道。过去这里直接退回轮廓裁剪（圆角、肩部全是锯齿），
    /// 现在要切到分层窗口，并按岛体轮廓补出带过渡的边缘 alpha。
    #[test]
    fn opaque_readback_uses_outline_alpha_instead_of_jagged_clip(){
        use crate::app::GlassShape;
        use eframe::egui::{pos2,Rect};
        use windows::Win32::Graphics::Gdi::{CreateRectRgn,DeleteObject,GetWindowRgn,PtInRegion};
        unsafe {
            let (w,h)=(400usize,200usize);
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,windows::core::w!("BUTTON"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,-10000,-10000,w as i32,h as i32,None,None,None,None).unwrap();
            let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();
            {
                let mut native=Window{taskbar_owned: Vec::new(),hwnd,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:false,opaque_surface:true,outline:ShapeAlpha::default()};
                let island=crate::shape::outline(Rect::from_min_max(pos2(80.0,0.0),pos2(320.0,60.0)),12.0,10.0,20.0);
                let shapes=[GlassShape::Outline(island)];
                // 读回的画面：岛体黑色、画布也是黑色，alpha 全部 255——和 AMD OpenGL 读回的一样。
                let opaque=[0u8,0,0,255].repeat(w*h);
                assert!(!native.present_frame([w,h],&opaque),"还没收到轮廓时先保持轮廓裁剪");
                assert!(matches!(native.layering,Layering::Pending));
                native.update((0.0,0.0,w as f32,h as f32),(80.0,0.0,240.0,60.0),None,None,Some(&shapes),true,1.0,false,false,None);
                assert!(native.wants_frames());
                assert!(native.present_frame([w,h],&opaque),"读不到透明通道也要切到分层窗口");
                assert!(matches!(native.layering,Layering::Active(_)) && native.outline.active);
                let frame=&native.outline.frame;
                let alpha=|x:usize,y:usize|frame[(y*w+x)*4+3];
                assert_eq!(alpha(200,30),255,"岛体内部不透明");
                assert_eq!(alpha(10,150),0,"画布空白处透明，不能留黑底");
                let soft=(0..h).flat_map(|y|(0..w).map(move|x|(x,y))).filter(|&(x,y)|(1..255).contains(&alpha(x,y))).count();
                assert!(soft>=80,"圆角和肩部要有抗锯齿过渡像素，实际 {soft}");
                assert!(frame.chunks_exact(4).all(|p|p[0]<=p[3]&&p[1]<=p[3]&&p[2]<=p[3]),"必须是合法的预乘颜色");
                // 切到分层窗口后不再用轮廓裁剪岛仔窗口本身。
                native.update((0.0,0.0,w as f32,h as f32),(80.0,0.0,240.0,60.0),None,None,Some(&shapes),true,1.0,false,false,None);
                let region=CreateRectRgn(0,0,0,0);
                if GetWindowRgn(hwnd,region).0!=0 {assert!(PtInRegion(region,10,150).as_bool(),"分层显示后窗口区域应回到矩形");}
                let _=DeleteObject(region);
                assert!(!native.present_frame([w,h],&opaque),"画面没变时不重复提交");
            }
            *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
            let _=DestroyWindow(hwnd);
        }
    }

    #[test]
    fn frame_control_dx12_startup_hands_off_only_a_valid_visible_frame() {
        use crate::app::GlassShape;
        use eframe::egui::{pos2,Rect};
        use windows::Win32::Graphics::Gdi::{GetWindowRgnBox,NULLREGION};
        unsafe {
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,-10000,-10000,32,16,None,None,None,None).unwrap();
            let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();
            {
                let mut native=Window{taskbar_owned: Vec::new(),hwnd,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Starting(None),region:(i32::MIN,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:true,opaque_surface:true,outline:ShapeAlpha::default()};
                let shapes=[GlassShape::Round(Rect::from_min_max(pos2(3.0,1.0),pos2(28.0,14.0)),4.0)];
                let update=|window:&mut Window| window.update((0.0,0.0,32.0,16.0),(3.0,1.0,25.0,13.0),None,None,Some(&shapes),true,1.0,false,false,None);
                let mut frame=[0u8;32*16*4];
                update(&mut native);
                assert_eq!(GetWindowRgnBox(hwnd,&mut RECT::default()),NULLREGION);
                assert!(!native.present_frame([32,16],&frame),"全透明时继续等待");
                frame[(4+4*32)*4..(5+4*32)*4].fill(255);
                assert!(!native.present_frame([16,32],&frame),"定位前读回的旧尺寸不得生效");
                assert!(matches!(native.layering,Layering::Starting(_)));
                update(&mut native);
                assert_eq!(GetWindowRgnBox(hwnd,&mut RECT::default()),NULLREGION);
                native.layering=Layering::Starting(Some(Instant::now()-Duration::from_secs(1)));
                update(&mut native);
                assert!(matches!(native.layering,Layering::Pending) && native.wants_frames());
                assert_ne!(GetWindowRgnBox(hwnd,&mut RECT::default()),NULLREGION,"超时后恢复轮廓显示并继续等待有效读回");
                assert!(!native.present_frame([32,16],&[0u8;32*16*4]),"迟到的空帧不覆盖兜底画面");
                native.layering=Layering::Starting(None);
                update(&mut native);
                assert!(native.present_frame([32,16],&frame));
                let Layering::Active(layered)=&native.layering else {panic!("有效首帧应接管显示")};
                assert!(!IsWindowVisible(layered.display()).as_bool(),"命中区域开放前保持不显示");
                let mut alpha=0;
                GetLayeredWindowAttributes(hwnd,None,Some(&mut alpha),None).unwrap();
                assert_eq!(alpha,1,"开放区域前主交换链已淡化");
                update(&mut native);
                let Layering::Active(layered)=&native.layering else {panic!("分层窗口应保持活动")};
                assert!(IsWindowVisible(layered.display()).as_bool());
                assert_ne!(GetWindowRgnBox(hwnd,&mut RECT::default()),NULLREGION);
                native.crop.full = Some(RECT { left: 0, top: 0, right: 32, bottom: 16 });
                let region = eframe::egui_wgpu::capture::ReadbackRegion {
                    surface: [32, 16], origin: [4, 2], size: [20, 12],
                };
                let pixels = [0, 0, 0, 255].repeat(20 * 12);
                assert_eq!(native.present_readback([20, 12], &pixels, Some(region)), Some(true));
                assert_eq!(native.present_readback([20, 12], &pixels, Some(region)), Some(false));
                let stale = eframe::egui_wgpu::capture::ReadbackRegion { surface: [64, 16], ..region };
                assert_eq!(native.present_readback([20, 12], &pixels, Some(stale)), None);
                let Layering::Active(layered)=&native.layering else {panic!("裁切读回仍使用分层窗口")};
                let (mut owner, mut display) = (RECT::default(), RECT::default());
                GetWindowRect(hwnd, &mut owner).unwrap();
                GetWindowRect(layered.display(), &mut display).unwrap();
                assert_eq!((display.left - owner.left, display.top - owner.top), (4, 2));
                assert_eq!((display.right - display.left, display.bottom - display.top), (20, 12));

                // 透明边角仍然有效，右侧和底部却已被截掉。不能用残帧替换上一张画面。
                native.update((0.0,0.0,32.0,16.0),(3.0,1.0,25.0,13.0),None,None,Some(&shapes),false,1.0,false,false,Some(&shapes));
                let mut clipped = [0u8; 32 * 16 * 4];
                for y in 1..8 {
                    for x in 3..16 { clipped[(y * 32 + x) * 4 + 3] = 255; }
                }
                assert_eq!(native.present_readback([32, 16], &clipped, None), None, "完整尺寸的读回也可能只有部分岛体");
                assert_eq!(native.present_readback([20, 12], &pixels, Some(region)), None, "裁区跨过岛体时重新读整帧");
                let opaque = [0, 0, 0, 255].repeat(32 * 16);
                assert!(native.present_frame([32, 16], &opaque));
                assert!(native.outline.active, "分层接管后丢失 alpha 也应按轮廓补算");
                assert_eq!(native.outline.frame[(7 * 32 + 23) * 4 + 3], 255);
                assert_eq!(native.outline.frame[3], 0);
                let complete = native.outline.frame.clone();
                assert_eq!(native.present_readback([32, 16], &complete, None), Some(false));
                assert!(!native.outline.active, "完整的透明帧恢复后重新使用原始 alpha");
                let Layering::Active(layered)=&native.layering else {panic!("分层窗口应可用")};
                DestroyWindow(layered.display()).unwrap();
                assert_eq!(native.present_readback([32,16], &complete, None),Some(true),"相同画面也须重建丢失的显示窗口");
                let Layering::Active(layered)=&native.layering else {panic!("分层窗口应已恢复")};
                assert!(IsWindow(layered.display()).as_bool());
                let notch=[GlassShape::Notch { rect:Rect::from_min_max(pos2(3.,1.),pos2(28.,14.)),flare:2.,flare_h:2.,radius:4. }];
                native.update((0.,0.,32.,16.),(3.,1.,25.,13.),None,None,Some(&notch),false,1.,false,false,Some(&notch));
                assert_eq!(native.present_readback([32,16], &clipped, None),None,"刘海也须拒收只剩左上角的残帧");
                assert_eq!(native.present_readback([32,16], &complete, None),Some(false));
                update(&mut native);
                assert_eq!(native.present_readback([32,16], &[0;32*16*4], None),None,"过渡中的空帧不能替换有效画面");
            }
            *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
            let _=DestroyWindow(hwnd);
        }
    }

    #[test]
    fn outline_clip_preserves_other_opengl_drivers_and_recognizes_amd_variants(){
        for (vendor,renderer) in [("NVIDIA Corporation","NVIDIA GeForce RTX 4060"),("Intel","Intel(R) UHD Graphics"),("Mesa","llvmpipe (LLVM 20.1.1, 256 bits)"),("Microsoft Corporation","GDI Generic")]{
            assert!(!surface_needs_outline_clip(None,vendor,renderer),"正常驱动不能被错误识别为 AMD：{vendor}");
        }
        for (vendor,renderer) in [("AMD","Radeon RX 6750 GRE"),("ati technologies inc.","Radeon"),("Mesa","AMD Radeon RX 6800 (radeonsi)"),("Mesa","Radeon RX 6750 GRE (radeonsi)")]{
            assert!(surface_needs_outline_clip(None,vendor,renderer),"需要识别 AMD 厂商与渲染器：{vendor} / {renderer}");
        }
    }

    #[test]
    fn glass_region_follows_the_island_outline_instead_of_its_bounding_box(){
        use crate::app::GlassShape;
        use eframe::egui::{pos2,Rect};
        use windows::Win32::Graphics::Gdi::PtInRegion;
        let outline=crate::shape::outline(Rect::from_min_max(pos2(100.0,0.0),pos2(300.0,60.0)),5.0,8.0,20.0);
        let shapes=[GlassShape::Outline(outline),GlassShape::Round(Rect::from_min_max(pos2(320.0,0.0),pos2(360.0,30.0)),10.0)];
        let key=glass_key(&shapes,1.5);
        assert_eq!(key,glass_key(&shapes,1.5),"同一帧轮廓的键必须稳定，避免每帧重设区域");
        assert_ne!(key,glass_key(&shapes,1.25));
        unsafe {
            let rgn=glass_region(&key).expect("轮廓应能生成区域");
            assert!(PtInRegion(rgn,300,45).as_bool(),"岛体中央在区域内");
            assert!(!PtInRegion(rgn,152,88).as_bool(),"底部圆角外侧不能出现模糊");
            assert!(PtInRegion(rgn,510,20).as_bool(),"通知详情等圆角块也在区域内");
            assert!(!PtInRegion(rgn,470,20).as_bool(),"两块之间保持透明");
            let _=DeleteObject(rgn);
        }
    }

    #[test]
    fn resident_region_preserves_antialiasing_without_capturing_transparent_space() {
        use windows::Win32::Graphics::Gdi::{GetWindowRgn,PtInRegion};
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        unsafe {
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP,-10000,-10000,1000,200,None,None,None,None).unwrap();
            let mut native=Window{taskbar_owned: Vec::new(),hwnd,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:true,opaque_surface:false,outline:ShapeAlpha::default()};
            use eframe::egui::{pos2,vec2,Rect};
            use crate::app::GlassShape;
            for width in [180.0,500.0] {
                let bar=(64.0,7.0,width,30.0);
                let rect=Rect::from_min_size(pos2(bar.0,bar.1),vec2(bar.2,bar.3));
                for shape in [GlassShape::Round(rect,15.0),GlassShape::Notch{rect,flare:5.0,flare_h:8.0,radius:12.5}] {
                    for ppp in [1.0,1.25,1.75] {
                        let shapes=std::slice::from_ref(&shape);
                        let raw=glass_region(&glass_key(shapes,ppp)).unwrap();
                        native.update((32.0,0.0,width+64.0,48.0),bar,None,None,None,false,ppp,false,false,Some(shapes));
                        let rgn=CreateRectRgn(0,0,0,0);
                        let _=GetWindowRgn(hwnd,rgn);
                        for y in [(8.0*ppp).round() as i32,(22.0*ppp).round() as i32,(35.0*ppp).round() as i32] {
                            let center=((bar.0+width/2.0)*ppp).round() as i32;
                            let left=(0..center).find(|&x|PtInRegion(raw,x,y).as_bool()).unwrap();
                            let right=(center..1000).rev().find(|&x|PtInRegion(raw,x,y).as_bool()).unwrap();
                            assert!(PtInRegion(rgn,left-1,y).as_bool() && PtInRegion(rgn,right+1,y).as_bool(),
                                "{width} / {ppp}：窗口不能裁掉轮廓外的抗锯齿像素");
                            let outside_left=((bar.0-8.0)*ppp).round() as i32;
                            let outside_right=((bar.0+width+8.0)*ppp).round() as i32;
                            assert!(!PtInRegion(rgn,outside_left,y).as_bool() && !PtInRegion(rgn,outside_right,y).as_bool(),
                                "{width} / {ppp}：轮廓两端的留白仍应交给下层窗口");
                        }
                        let _=DeleteObject(raw);
                        let _=DeleteObject(rgn);
                    }
                }
            }
            drop(native);
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn drag_capture_ignores_clicks_and_pointer_jitter() {
        let mut capture=DragCapture::default();let zone=Some((110,0,530,120));
        assert!(!capture.update(true,Some((300,60)),zone,(4,4)),"感应区内按下不能直接扩大窗口");
        assert!(!capture.update(true,Some((302,61)),zone,(4,4)),"点击时的小幅抖动不算拖动");
        assert!(!capture.update(false,Some((302,61)),zone,(4,4)));
    }

    #[test]
    fn drag_capture_ignores_repeated_clicks_below_the_island_without_an_observed_release() {
        // 极简模式一秒才画一帧：两次点击之间可能没有一帧看到松开。
        let mut capture=DragCapture::default();let zone=Some((110,0,530,120));
        assert!(!capture.update(true,Some((200,60)),zone,(4,4)));
        assert!(!capture.update(true,Some((380,60)),zone,(4,4)),"在岛下方连续点击不同标签不能被当成拖文件");
        assert!(!capture.update(true,Some((300,30)),zone,(4,4)),"在感应区内拖动标签或选文字也不能扩大窗口");
    }

    #[test]
    fn drag_capture_requires_movement_and_entry_and_resets_after_release() {
        let mut capture=DragCapture::default();let zone=Some((110,0,530,120));
        assert!(!capture.update(true,Some((700,400)),zone,(4,4)));
        assert!(!capture.update(true,Some((650,300)),zone,(4,4)),"远处拖动不能改变岛的区域");
        assert!(capture.update(true,Some((300,60)),zone,(4,4)),"拖到感应区后允许接收文件");
        assert!(!capture.update(true,Some((700,400)),zone,(4,4)),"离开感应区应恢复区域");
        assert!(capture.update(true,Some((300,60)),zone,(4,4)));
        assert!(!capture.update(false,Some((300,60)),zone,(4,4)));
        assert!(!capture.update(true,Some((300,60)),zone,(4,4)),"下一次点击不能沿用上次拖动状态");
        assert!(!capture.update(true,None,zone,(4,4)));
        assert!(!capture.update(true,Some((300,60)),None,(4,4)));
    }

    #[test]
    fn top_bar_mode_restores_z_order_without_raising_over_unrelated_windows(){
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        struct TestWindow(HWND);
        impl Drop for TestWindow {fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}}
        unsafe fn above(first:HWND,second:HWND)->bool {
            let mut current=first;
            while let Ok(next)=GetWindow(current,GW_HWNDNEXT){if next==second{return true;}current=next;}
            false
        }
        unsafe {
            let bounds=crate::display_layout::Bounds{left:-10480,top:-10000,right:-8560,bottom:-8920};
            let flags=SWP_NOACTIVATE|SWP_SHOWWINDOW;
            let create=||TestWindow(CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,-10000,-10000,416,140,None,None,None,None).unwrap());
            for layered in [false,true] {
                let island=create();let cover=create();
                let mut native=Window{hwnd:island.0,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:false,taskbar_owned: Vec::new(),opaque_surface:false,outline:ShapeAlpha::default()};
                if layered {
                    let mut display=crate::layered::Layered::new().unwrap();
                    display.present(island.0,[416,140],&vec![0;416*140*4]).unwrap();
                    native.layering=Layering::Active(display);
                }
                let display=match &native.layering {Layering::Active(layered)=>layered.display(),_=>island.0};
                let foreground=GetForegroundWindow();
                SetWindowPos(cover.0,HWND_TOPMOST,bounds.left,bounds.top,1920,32,flags).unwrap();
                assert!(top_bar_above(display,bounds,None),"复现顶栏遮挡，兼容渲染={layered}");
                native.keep_above_top_bar(bounds,None);
                assert!(!top_bar_above(display,bounds,None),"收起时也应恢复实际层级，兼容渲染={layered}");
                assert_eq!(GetForegroundWindow(),foreground,"置顶不能抢走输入焦点");
                for (x,y,w,h) in [(-10000,-10000,400,140),(-10480,-10000,1920,300),(-10480,-10000,1920,1080),(-10480,-9600,1920,32),(-12400,-10000,1920,32)] {
                    SetWindowPos(cover.0,HWND_TOPMOST,x,y,w,h,flags).unwrap();
                    assert!(!top_bar_above(display,bounds,None),"普通弹窗、全屏窗口和其他屏幕不触发顶栏适配");
                    native.keep_above_top_bar(bounds,None);
                    assert!(above(cover.0,display),"不应越过无关弹窗争抢置顶");
                }
                SetWindowPos(cover.0,HWND_TOPMOST,bounds.left,bounds.top,1920,32,flags).unwrap();
                let _=ShowWindow(cover.0,SW_HIDE);
                assert!(!top_bar_above(display,bounds,None),"隐藏的顶栏不触发抬高");
            }
        }
    }

    #[test]
    fn collapsed_notice_restores_clicks_when_the_top_bar_covers_it() {
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        struct TestWindow(HWND);
        impl Drop for TestWindow {fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}}

        unsafe {
            use eframe::egui::{Pos2,Rect};
            // 屏幕外的可见窗口也参与命中测试，不遮挡实际桌面或移动鼠标。
            let bounds=crate::display_layout::Bounds{left:-12000,top:-10000,right:-10080,bottom:-8920};
            let (left,top)=(bounds.left+900,bounds.top);
            let create=|x,w,h|TestWindow(CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,
                windows::core::w!("BUTTON"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,x,top,w,h,None,None,None,None).unwrap());
            let find=|x,y|WindowFromPoint(POINT{x:left+x,y:top+y});
            let flags=SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE;
            let region=(0.0,0.0,300.0,80.0);
            let empty=(0.0,0.0,0.0,0.0);
            let notice=(100.0,12.0,160.0,20.0);
            let target=Rect::from_min_max(Pos2::new(100.0,12.0),Pos2::new(260.0,32.0));
            let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();

            for layered in [false,true] {
                let island=create(left,450,120);
                let cover=create(bounds.left,1920,48);
                SetWindowSubclass(island.0,Some(subclass),SUBCLASS_ID,0).unwrap();
                let mut native=Window{hwnd:island.0,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:false,taskbar_owned: Vec::new(),opaque_surface:false,outline:ShapeAlpha::default()};
                if layered {
                    let mut display=crate::layered::Layered::new().unwrap();
                    assert!(display.present(island.0,[450,120],&vec![255;450*120*4]).unwrap());
                    native.layering=Layering::Active(display);
                }

                for compact in [false,true] {
                    let (main_hit,notice_hit)=if compact {(empty,Some(notice))} else {(notice,None)};
                    // 模拟面板收起时，普通通知更新主命中区，紧凑通知使用独立命中区。
                    native.update(region,main_hit,notice_hit,None,None,false,1.5,false,false,None);
                    // 窄顶栏覆盖主窗口左侧，但到不了按 150% 换算后的通知。
                    SetWindowPos(cover.0,HWND_TOPMOST,bounds.left,top,1024,48,SWP_NOACTIVATE).unwrap();
                    native.keep_above_top_bar(bounds,Some((target,1.5)));
                    let short_bar_stayed_above=top_bar_above(island.0,bounds,None);

                    SetWindowPos(cover.0,HWND_TOPMOST,bounds.left,top,1920,48,SWP_NOACTIVATE).unwrap();
                    let obscured=find(255,33);
                    let foreground=GetForegroundWindow();
                    native.keep_above_top_bar(bounds,Some((target,1.5)));
                    let clickable=find(255,33);
                    let outside=find(40,33);
                    let foreground_after=GetForegroundWindow();

                    SetWindowPos(cover.0,HWND_TOPMOST,0,0,0,0,flags).unwrap();
                    let obscured_again=find(255,33);
                    native.keep_above_top_bar(bounds,Some((target,1.5)));
                    let clickable_again=find(255,33);
                    native.update(region,empty,None,None,None,false,1.5,false,false,None);
                    let dismissed=find(255,33);
                    *hit().lock().unwrap_or_else(|e|e.into_inner())=saved.clone();

                    assert!(short_bar_stayed_above,"通知按 150% 换成物理坐标后没有被短顶栏挡住，层级应保持");
                    assert_eq!(obscured,cover.0,"顶栏在前时按钮被挡，兼容渲染={layered}，紧凑通知={compact}");
                    assert_eq!(clickable,island.0,"恢复层级后应命中负责交互的主窗口，兼容渲染={layered}，紧凑通知={compact}");
                    assert_eq!(outside,cover.0,"通知外仍应命中任务栏");
                    assert_eq!(foreground_after,foreground,"恢复通知的交互不能抢走焦点");
                    assert_eq!(obscured_again,cover.0,"任务栏重新置顶后应再次形成遮挡");
                    assert_eq!(clickable_again,island.0,"同一条通知应能恢复二次遮挡");
                    assert_eq!(dismissed,cover.0,"通知关闭后原位置应恢复点穿");
                }
            }
        }
    }

    #[test]
    fn meeting_toolbar_keeps_clicks_when_the_island_expands() {
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        struct TestWindow(HWND);
        impl Drop for TestWindow {fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}}
        unsafe {
            let create=|width,height|TestWindow(CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,
                windows::core::w!("BUTTON"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,-10000,-10000,width,height,None,None,None,None).unwrap());
            let at=|y|WindowFromPoint(POINT{x:-9990,y:-10000+y});
            let foreground=GetForegroundWindow();
            for layered in [false,true] {
                let island=create(416,140);
                let bar=create(560,48);
                let mut native=Window{hwnd:island.0,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,416,140),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:false,taskbar_owned: Vec::new(),opaque_surface:false,outline:ShapeAlpha::default()};
                if layered {
                    let mut display=crate::layered::Layered::new().unwrap();
                    display.present(island.0,[416,140],&vec![255;416*140*4]).unwrap();
                    native.layering=Layering::Active(display);
                }
                apply_style(island.0,false,true);
                if let Layering::Active(display)=&mut native.layering {display.sync(island.0,true);}
                assert_eq!(at(20),island.0,"展开时复现共享按钮被遮挡");
                assert!(!native.yield_to_meeting_bar(),"其他应用不参与会议避让");
                assert_eq!(at(20),island.0);
                let _=ShowWindow(bar.0,SW_HIDE);
                assert!(!native.yield_to_toolbar(|hwnd|hwnd==bar.0),"隐藏的工具栏不参与避让");
                let flags=SWP_NOACTIVATE|SWP_SHOWWINDOW;
                SetWindowPos(bar.0,island.0,-10000,-10000,900,480,flags).unwrap();
                assert!(!native.yield_to_toolbar(|hwnd|hwnd==bar.0),"会议主窗不能当作工具栏");
                SetWindowPos(bar.0,island.0,-10000,-10000,560,48,flags).unwrap();
                assert!(native.yield_to_toolbar(|hwnd|hwnd==bar.0));
                assert_eq!(at(20),bar.0,"共享工具栏应能接收点击");
                assert_eq!(at(80),island.0,"未重叠部分仍能操作岛仔");
                if let Layering::Active(display)=&mut native.layering {
                    display.sync(island.0,false);
                    assert_eq!(GetWindow(display.display(),GW_HWNDPREV).unwrap(),bar.0);
                    assert_eq!(at(20),bar.0,"显示层同步不能重新挡住工具栏");
                }
                SetWindowPos(bar.0,HWND_TOPMOST,-12000,-10000,560,48,SWP_NOACTIVATE).unwrap();
                assert!(!native.yield_to_toolbar(|hwnd|hwnd==bar.0),"移开后应解除避让");
                assert_eq!(at(20),island.0);
                assert_eq!(GetForegroundWindow(),foreground);
            }
        }
    }

    #[test]
    fn expanding_raises_the_island_without_activating_it(){
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        struct TestWindow(HWND);
        impl Drop for TestWindow {fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}}
        unsafe fn above(first:HWND,second:HWND)->bool {
            let mut current=first;
            while let Ok(next)=GetWindow(current,GW_HWNDNEXT){
                if next==second{return true;}
                current=next;
            }
            false
        }
        unsafe {
            // 窗口在屏幕外可见，才能验证实际桌面层级；不激活，也不遮挡用户桌面。
            let create=||TestWindow(CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,-10000,-10000,416,140,None,None,None,None).unwrap());
            let island=create();let cover=create();
            let flags=SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE;
            apply_style(island.0,false,false);
            SetWindowPos(cover.0,HWND_TOPMOST,0,0,0,0,flags).unwrap();
            assert!(above(cover.0,island.0),"先复现其他窗口盖住岛体");
            let foreground=GetForegroundWindow();
            let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();
            let mut native=Window{hwnd:island.0,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:false,taskbar_owned: Vec::new(),opaque_surface:false,outline:ShapeAlpha::default()};
            let update=|native:&mut Window,expanded|native.update((0.0,0.0,416.0,140.0),(0.0,0.0,416.0,140.0),None,None,None,false,1.0,false,expanded,None);
            update(&mut native,true);
            assert!(above(island.0,cover.0),"展开时必须重新抬高实际窗口层级，不能只检查置顶标记");
            assert_eq!(GetForegroundWindow(),foreground,"悬停展开不能抢走当前应用的输入焦点");
            SetWindowPos(cover.0,HWND_TOPMOST,0,0,0,0,flags).unwrap();
            update(&mut native,true);
            assert!(above(cover.0,island.0),"展开后不能每帧与其他弹窗争抢层级");
            update(&mut native,false);
            assert!(above(cover.0,island.0),"收起时不抬高层级");
            // 模拟只剩置顶标记、实际顺序落在普通窗口后面的情况。
            SetWindowPos(island.0,HWND_NOTOPMOST,0,0,0,0,flags).unwrap();
            SetWindowPos(cover.0,HWND_NOTOPMOST,0,0,0,0,flags).unwrap();
            SetWindowLongPtrW(island.0,GWL_EXSTYLE,GetWindowLongPtrW(island.0,GWL_EXSTYLE)|WS_EX_TOPMOST.0 as isize);
            assert!(above(cover.0,island.0));
            update(&mut native,true);
            assert!(above(island.0,cover.0),"再次展开也必须恢复实际置顶顺序");
            assert_eq!(GetForegroundWindow(),foreground);
            *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
        }
    }

    #[test]
    fn file_drag_expands_region_only_when_capture_is_active(){
        let island=(230,0,410,42);let zone=(110,0,530,120);
        assert_eq!(file_drag_region(island,Some(zone),false),island,"普通悬停不扩大原生区域");
        assert_eq!(file_drag_region(island,Some(zone),true),zone,"拖入感应区应覆盖岛下方");
        assert_eq!(file_drag_region(island,None,true),island,"关闭置物架或隐藏岛时不接收外围拖放");
        let expanded=(64,0,576,220);
        assert_eq!(file_drag_region(expanded,Some(zone),true),expanded,"展开后的文件区不应被感应区裁掉");
    }

    #[test]
    fn crop_growth_keeps_the_screen_overlap_and_hit_coordinates_without_readback() {
        check_crop_change_without_gl(true,false);
    }

    #[test]
    fn crop_readback_failure_restores_full_canvas_and_hit_coordinates() {
        check_crop_change_without_gl(false,false);
    }

    #[test]
    fn crop_retries_once_after_a_known_good_window_loses_its_front_buffer() {
        check_crop_change_without_gl(false,true);
    }

    fn check_crop_change_without_gl(growing:bool,previously_shrunk:bool) {
        use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();
        unsafe {
            let full=RECT{left:0,top:0,right:600,bottom:300};
            let compact=RECT{left:135,top:9,right:225,bottom:54};
            let canvas=RECT{left:-11000,top:-10000,right:-10400,bottom:-9700};
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,windows::core::w!("STATIC"),None,WS_POPUP,
                canvas.left+compact.left,canvas.top+compact.top,compact.right-compact.left,compact.bottom-compact.top,
                None,None,None,None).unwrap();
            SetWindowSubclass(hwnd,Some(subclass),SUBCLASS_ID,0).unwrap();
            let clip=CreateRoundRectRgn(0,0,90,45,12,12);
            assert_ne!(SetWindowRgn(hwnd,clip,false),0);
            let mut native=Window{hwnd,capture_exclusion:Default::default(),
                crop:Crop{full:Some(full),applied:Some(compact),supported:true,managed_surface:true,front_ready:true,..Default::default()},
                layering:Layering::Pending,region:(0,0,90,45),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,
                browser_state:(None,PollClock::now()),drag_capture:Default::default(),glass:None,backdrop:None,
                blur:false,blur_unavailable:false,taskbar_owned: Vec::new(),opaque_surface:false,outline:ShapeAlpha::default()};
            if previously_shrunk {
                assert!(native.move_crop_window(canvas,full));
                assert!(native.move_crop_window(canvas,compact));
                native.begin_crop_frame(false);
            }
            let body=eframe::egui::Rect::from_min_max(eframe::egui::pos2(48.0,12.0),eframe::egui::pos2(248.0,138.0));
            if growing {
                native.request_crop(Some(body),true);
            } else {
                let smaller=eframe::egui::Rect::from_min_max(eframe::egui::pos2(100.0,12.0),eframe::egui::pos2(130.0,25.0));
                let target=RECT{left:150,top:18,right:195,bottom:38};
                native.crop.plan.target(compact,target,full,false,Instant::now()-Duration::from_secs(1));
                native.request_crop(Some(smaller),false);
            }
            let bounds=(body.left(),body.top(),body.width(),body.height());
            let (repaint,timings)=native.update(bounds,bounds,None,None,None,false,1.5,false,true,None);
            let mut actual=RECT::default();
            GetWindowRect(hwnd,&mut actual).unwrap();
            let mut region=RECT::default();
            if growing {
                use windows::Win32::Graphics::Gdi::{GetWindowRgn,PtInRegion};
                let shown=CreateRectRgn(0,0,0,0);
                for first in [true,false] {
                    if !first {
                        native.begin_crop_frame(false);
                        native.update(bounds,bounds,None,None,None,false,1.5,false,true,None);
                    }
                    assert_ne!(GetWindowRgn(hwnd,shown).0,0);
                    assert!(PtInRegion(shown,180,30).as_bool(),"旧岛体的中心应留在屏幕原位");
                    assert!(!PtInRegion(shown,135,9).as_bool(),"交接期间仍须保留原窗口的圆角");
                    assert!(!PtInRegion(shown,300,120).as_bool(),"新尺寸画面尚未交换时不能露出新增区域");
                }
                let _=DeleteObject(shown);
                native.begin_crop_frame(true);
                native.update(bounds,bounds,None,None,None,false,1.5,false,true,None);
            }
            GetWindowRgnBox(hwnd,&mut region);
            let hit_at_panel=inside_hit(360,190);
            let offset=native.paint_offset();
            let supported=native.supports_compact_bounds();
            if !growing {
                native.begin_crop_frame(false);
                assert!(!native.supports_compact_bounds(),"画面未恢复时保持完整外框");
                native.begin_crop_frame(true);
                assert_eq!(native.supports_compact_bounds(),previously_shrunk,"仅成功收紧过的窗口可以重试");
                if previously_shrunk {
                    native.request_crop(Some(body),false);
                    let (delay,_)=native.update(bounds,bounds,None,None,None,false,1.5,false,true,None);
                    assert!(delay.is_some_and(|wait|!wait.is_zero()),"先等外框稳定再重试");
                    let target=RECT{left:72,top:18,right:372,bottom:207};
                    native.crop.plan=WindowBounds::default();
                    native.crop.plan.target(full,target,full,false,Instant::now()-Duration::from_secs(1));
                    native.update(bounds,bounds,None,None,None,false,1.5,false,true,None);
                    native.begin_crop_frame(true);
                    assert!(!native.supports_compact_bounds(),"读回仍不可用时禁止反复尝试");
                }
            }
            drop(native);
            DestroyWindow(hwnd).unwrap();
            *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;

            assert_eq!(actual,canvas);
            assert_eq!(region,RECT{left:72,top:18,right:372,bottom:207});
            assert!(hit_at_panel,"面板右下角应使用完整画布的物理坐标");
            assert_eq!(offset,Some([0,0]));
            assert_eq!(supported,growing,"扩容须保留收紧能力；静止收紧时读回失败应恢复固定画布");
            assert_eq!(repaint,Some(Duration::ZERO));
            if growing {assert_eq!(timings.gl_readback,Duration::ZERO);}
            assert_eq!(timings.crop_overlay,Duration::ZERO);
            assert_eq!(timings.dwm_flush,Duration::ZERO);
        }
    }

    #[test]
    fn file_capture_below_the_island_still_returns_click_through(){
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        unsafe {
            let saved=std::mem::replace(&mut *hit().lock().unwrap_or_else(|e|e.into_inner()),vec![(230,0,410,42)]);
            let hwnd=CreateWindowExW(WS_EX_NOACTIVATE,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP,0,0,640,270,None,None,None,None).unwrap();
            SetWindowSubclass(hwnd,Some(subclass),SUBCLASS_ID,0).unwrap();
            let region=file_drag_region((230,0,410,42),Some((110,0,530,120)),true);
            let rgn=CreateRectRgn(region.0,region.1,region.2,region.3);assert_ne!(SetWindowRgn(hwnd,rgn,false),0);
            let mut rect=RECT::default();GetWindowRect(hwnd,&mut rect).unwrap();
            let point=|x:i32,y:i32|LPARAM((((rect.top+y) as u32)<<16|((rect.left+x) as u16 as u32)) as isize);
            assert_eq!(SendMessageW(hwnd,WM_NCHITTEST,WPARAM(0),point(500,80)).0,HTTRANSPARENT as isize,"感应区中的普通点击仍须穿透");
            assert_eq!(SendMessageW(hwnd,WM_NCHITTEST,WPARAM(0),point(320,15)).0,HTCLIENT as isize,"岛体本身仍可交互");
            CLICK_THROUGH_HOLD.set(ClickThroughHold { hwnd, ..Default::default() });
            ClickThroughHold::sync(true,false);
            let during=SendMessageW(hwnd,WM_NCHITTEST,WPARAM(0),point(320,15)).0;
            ClickThroughHold::sync(false,false);
            CLICK_THROUGH_HOLD.set(ClickThroughHold::default());
            let _=DestroyWindow(hwnd);*hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
            assert_eq!(during,HTTRANSPARENT as isize,"按住穿透键时岛体不能继续声明命中");
        }
    }

    #[test]
    fn mouse_passthrough_yields_native_hits_and_restores_them_with_or_without_layered_display() {
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        unsafe {
            let create=||CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE|WS_EX_TOPMOST,windows::core::w!("BUTTON"),windows::core::w!(""),WS_POPUP|WS_VISIBLE,80,80,80,32,None,None,None,None).unwrap();
            for layered_display in [false, true] {
                let tab=create();
                let island=create();
                let mut native=Window{hwnd:island,capture_exclusion:Default::default(),crop:Crop::default(),layering:Layering::Pending,region:(0,0,0,0),expanded:false,hook:HWINEVENTHOOK::default(),page_wheel_hook:None,browser_state:(None,PollClock::now()),drag_capture:DragCapture::default(),glass:None,backdrop:None,blur:false,blur_unavailable:false,taskbar_owned: Vec::new(),opaque_surface:false,outline:ShapeAlpha::default()};
                let saved=hit().lock().unwrap_or_else(|e|e.into_inner()).clone();
                let find=|x,y|std::thread::spawn(move||WindowFromPoint(POINT{x,y}).0 as usize).join().unwrap();
                let region=(0.0,0.0,80.0,32.0);
                let display = layered_display.then(|| {
                    let mut layered = crate::layered::Layered::new().unwrap();
                    let pixels = vec![255; 80 * 32 * 4];
                    assert!(layered.present(island, [80, 32], &pixels).unwrap());
                    let display = layered.display();
                    native.layering = Layering::Active(layered);
                    display
                });
                CLICK_THROUGH_HOLD.set(ClickThroughHold { hwnd: island, ..Default::default() });
                assert!(ClickThroughHold::sync(true, false));
                assert!(native.holding_through_strip(), "按住穿透键时不能激活悬停展开");
                native.set_touch_region(Some(region),1.0,false);
                assert_ne!(GetWindowLongPtrW(island,GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize,0,
                    "触摸唤醒不能取消用户按住的跨进程穿透");
                assert!(ClickThroughHold::sync(false, true));
                assert!(native.holding_through_strip(), "先松热键也要等底层鼠标操作完成");
                assert!(!ClickThroughHold::sync(false, false));
                assert!(!native.holding_through_strip());
                native.update(region,(0.0,0.0,0.0,0.0),None,None,None,false,1.0,false,false,None);
                let display_stayed_visible = display.is_none_or(|hwnd| IsWindowVisible(hwnd).as_bool());
                let center=find(120,84);
                let margin=find(130,96);
                native.update(region,region,None,None,None,false,1.0,false,true,None);
                let panel=find(120,84);
                drop(native);
                let _=DestroyWindow(island);
                let _=DestroyWindow(tab);
                *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
                assert!(display_stayed_visible, "穿透时分层画面仍应可见");
                assert_eq!((center,margin),(tab.0 as usize,tab.0 as usize),"开启穿透后下方窗口应获得命中");
                assert_eq!(panel,island.0 as usize,"展开后面板应恢复命中");
            }
        }
    }

    #[test]
    fn hold_click_through_uses_the_new_key_event_and_keeps_the_other_alt_key_held() {
        let key = MousePassthroughKey::default();
        let left = VK_LMENU.0;
        let right = VK_RMENU.0;
        assert_eq!(held_after_key_event(key, left.into(), true, |_| false), Some(true));
        assert_eq!(held_after_key_event(key, right.into(), false, |key| key == left), Some(true));
        assert_eq!(held_after_key_event(key, left.into(), false, |key| key == left), Some(false));
        assert_eq!(held_after_key_event(key, u32::from(b'A'), true, |_| true), None);
    }

    #[test]
    fn hold_click_through_keeps_native_hit_ownership_until_mouse_up() {
        let _guard = NATIVE_STATE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        unsafe {
            let create = || CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                windows::core::w!("BUTTON"), None, WS_POPUP | WS_VISIBLE,
                80, 80, 80, 32, None, None, None, None).unwrap();
            let external = std::env::var("DAOZAI_HOLD_TEST_UNDERLAY_PID").ok().map(|pid| {
                let below = FindWindowW(windows::core::w!("BUTTON"), windows::core::w!("DaozaiHoldTestUnderlay")).unwrap();
                let mut owner = 0;
                GetWindowThreadProcessId(below, Some(&mut owner));
                assert_eq!(owner, pid.parse::<u32>().unwrap());
                assert_ne!(owner, GetCurrentProcessId());
                below
            });
            for layered in [false, true] {
                let below = external.unwrap_or_else(create);
                let backdrop = create();
                let island = create();
                let mut display = layered.then(|| {
                    let mut layer = crate::layered::Layered::new().unwrap();
                    assert!(layer.present(island, [80, 32], &vec![255; 80 * 32 * 4]).unwrap());
                    layer
                });
                CLICK_THROUGH_HOLD.set(ClickThroughHold {
                    hwnd: island,
                    backdrop: Some(backdrop),
                    ..Default::default()
                });
                let hit = || WindowFromPoint(POINT { x: 110, y: 90 });
                assert_eq!(hit(), island);
                click_through_key_changed(VK_LMENU.0.into(), true);
                assert_eq!(hit(), island, "默认关闭时 Alt 不应改写点击目标");
                click_through_key_changed(VK_LMENU.0.into(), false);
                set_mouse_passthrough_key(Some(MousePassthroughKey::default()));
                assert_eq!(hit(), island, "开启开关本身不应改写点击目标");

                assert!(!ClickThroughHold::sync(true, true), "已经开始的岛仔拖动继续归岛仔");
                assert_eq!(hit(), island);
                ClickThroughHold::sync(false, false);
                PAGE_WHEEL_TARGET.set(Some((island, RECT::default())));
                click_through_key_changed(VK_LMENU.0.into(), true);
                assert_eq!(hit(), below, "Alt 生效应早于下一次窗口更新");
                assert!(!IsWindowVisible(backdrop).as_bool());
                assert!(PAGE_WHEEL_TARGET.get().is_none());
                assert!(display.as_ref().is_none_or(|layer| IsWindowVisible(layer.display()).as_bool()));

                assert!(ClickThroughHold::sync(false, true), "先松 Alt 时，底层仍应收到鼠标松开");
                assert_eq!(hit(), below);
                assert!(!ClickThroughHold::sync(false, false));
                assert_eq!(hit(), island);

                let mut alpha = 0;
                let alpha_result = GetLayeredWindowAttributes(island, None, Some(&mut alpha), None);
                if layered {
                    assert!(alpha_result.is_ok());
                    assert_eq!(alpha, crate::layered::OWNER_ALPHA);
                } else {
                    assert_eq!(GetWindowLongPtrW(island, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize, 0);
                }

                let custom = MousePassthroughKey::parse("F9");
                click_through_key_changed(VK_LMENU.0.into(), true);
                assert_eq!(hit(), below);
                set_mouse_passthrough_key(Some(custom));
                assert_eq!(hit(), island, "改键后旧键应立即解除穿透");
                click_through_key_changed(VK_LMENU.0.into(), true);
                assert_eq!(hit(), island);
                click_through_key_changed(custom.virtual_key().into(), true);
                assert_eq!(hit(), below);
                set_mouse_passthrough_key(None);
                assert_eq!(hit(), island, "关闭开关后应恢复岛仔命中");
                click_through_key_changed(custom.virtual_key().into(), true);
                assert_eq!(hit(), island, "关闭后自定义键也不能穿透");
                set_mouse_passthrough_key(Some(custom));
                assert_eq!(hit(), island, "重新开启后等待下一次按键");

                let hold = CLICK_THROUGH_HOLD.get();
                CLICK_THROUGH_HOLD.set(ClickThroughHold { passive: true, ..hold });
                set_mouse_passthrough_style(island, true, layered);
                click_through_key_changed(custom.virtual_key().into(), true);
                click_through_key_changed(custom.virtual_key().into(), false);
                assert_eq!(hit(), below, "快捷键松开时应保留原有的穿透状态");

                CLICK_THROUGH_HOLD.set(ClickThroughHold::default());
                if let Some(layer) = &mut display { layer.detach(island); }
                DestroyWindow(island).unwrap();
                DestroyWindow(backdrop).unwrap();
                if external.is_none() { DestroyWindow(below).unwrap(); }
            }
        }
    }

    #[test]
    fn right_notice_keeps_empty_space_below_the_main_bar_click_through(){
        let _guard=NATIVE_STATE_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        let saved=std::mem::replace(&mut *hit().lock().unwrap_or_else(|e|e.into_inner()),vec![(100,0,400,30),(372,0,760,96)]);
        assert!(inside_hit(600,70));assert!(inside_hit(200,15));assert!(!inside_hit(200,70));
        *hit().lock().unwrap_or_else(|e|e.into_inner())=saved;
    }

    #[test]
    fn activation_keeps_focus_messages_but_suppresses_nonclient_paint(){
        #[derive(Default)]
        struct Capture{activation:Vec<(usize,isize)>,paint:u32}
        unsafe extern "system" fn observe(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,data:usize)->LRESULT{
            let capture=&mut *(data as *mut Capture);
            if msg==WM_NCACTIVATE{capture.activation.push((wp.0,lp.0));}
            if msg==WM_NCPAINT{capture.paint+=1;return LRESULT(0);}
            DefSubclassProc(hwnd,msg,wp,lp)
        }
        unsafe{
            let mut capture=Capture::default();
            let hwnd=CreateWindowExW(WS_EX_NOACTIVATE,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP,0,0,100,50,None,None,None,None).unwrap();
            SetWindowSubclass(hwnd,Some(observe),SUBCLASS_ID+2,&mut capture as *mut Capture as usize).unwrap();
            SetWindowSubclass(hwnd,Some(subclass),SUBCLASS_ID,0).unwrap();
            for active in [1,0]{let result=SendMessageW(hwnd,WM_NCACTIVATE,WPARAM(active),LPARAM(0));if active==0{assert_ne!(result.0,0,"仍须允许切换到其他窗口");}}
            SendMessageW(hwnd,WM_NCPAINT,WPARAM(1),LPARAM(0));
            let _=DestroyWindow(hwnd);
            assert_eq!(capture.activation,[(1,-1),(0,-1)],"仍需通知窗口框架焦点变化，同时阻止系统重画顶边");
            assert_eq!(capture.paint,0,"透明岛体不能交给系统绘制非客户区");
        }
    }

    #[test]
    fn editing_mode_does_not_recalculate_the_native_window_frame(){
        unsafe extern "system" fn count_frame(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,data:usize)->LRESULT {
            if msg==WM_NCCALCSIZE {*(data as *mut u32)+=1;}
            DefSubclassProc(hwnd,msg,wp,lp)
        }
        struct TestWindow(HWND);
        impl Drop for TestWindow {fn drop(&mut self){unsafe{let _=DestroyWindow(self.0);}}}
        unsafe {
            let mut count=0u32;
            // 与实际岛体一样，从已置顶窗口验证输入状态切换。
            let window=TestWindow(CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOPMOST,windows::core::w!("STATIC"),windows::core::w!(""),WS_POPUP,0,0,100,50,None,None,None,None).unwrap());
            SetWindowSubclass(window.0,Some(count_frame),SUBCLASS_ID+1,&mut count as *mut u32 as usize).unwrap();
            apply_style(window.0,false,false);count=0;
            for editing in [true,false,true,false] {apply_style(window.0,editing,false);}
            apply_style(window.0,false,true);
            assert_eq!(count,0,"添加和退出输入时不应触发原生边框重算，避免顶端白条闪现");
            assert_ne!(GetWindowLongPtrW(window.0,GWL_EXSTYLE)&WS_EX_TOPMOST.0 as isize,0,"仍应保持岛体置顶");
        }
    }

    #[test]
    fn mouse_click_keeps_overlay_inactive_except_when_editing() {
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.0); } }
        }
        unsafe {
            let window = TestWindow(CreateWindowExW(
                WS_EX_NOACTIVATE, windows::core::w!("STATIC"), windows::core::w!(""),
                WS_POPUP, 0, 0, 100, 50, None, None, None, None,
            ).unwrap());
            SetWindowSubclass(window.0, Some(subclass), SUBCLASS_ID, 0).unwrap();
            let click = LPARAM(((WM_LBUTTONDOWN << 16) | HTCLIENT) as isize);
            assert_eq!(SendMessageW(window.0, WM_MOUSEACTIVATE, WPARAM(0), click).0, MA_NOACTIVATE as isize);
            let style = GetWindowLongPtrW(window.0, GWL_EXSTYLE);
            SetWindowLongPtrW(window.0, GWL_EXSTYLE, style & !(WS_EX_NOACTIVATE.0 as isize));
            assert_eq!(SendMessageW(window.0, WM_MOUSEACTIVATE, WPARAM(0), click).0, MA_ACTIVATE as isize);
        }
    }

    #[test]
    fn touch_extra_signature_handles_64_bit_sign_extension() {
        // 触摸/笔提升成鼠标消息的签名（低 8 位是触点编号，高位在 64 位下可能被符号扩展）。
        assert!(touch_extra_signature(0xFF51_5700));
        assert!(touch_extra_signature(0xFFFF_FFFF_FF51_5723));
        assert!(!touch_extra_signature(0xFF51_5A00), "笔的签名不等于触摸");
        assert!(!touch_extra_signature(0), "物理鼠标没有触摸签名");
    }
}

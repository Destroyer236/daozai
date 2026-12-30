//! Windows 状态采样与经用户授权的通知读取。
use std::collections::{BTreeSet,HashMap};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Result, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetKeyState, GetLastInputInfo, LASTINPUTINFO, VK_CAPITAL, VK_NUMLOCK,
    VK_SCROLL,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{NotificationKinds, UserNotification, UserNotificationChangedEventArgs};
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Networking::Connectivity::{NetworkInformation,NetworkStatusChangedEventHandler};

#[path="notification_wake.rs"]
pub(crate) mod notification_wake;
use notification_wake::{NotificationEvent, NotificationLog};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub volume: Option<(u32, bool)>,
    pub audio_endpoint: Option<String>,
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
    pub network: bool,
    pub network_kind: NetworkKind,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Observation {
    pub system: Snapshot,
    pub input: Option<crate::input::State>,
    #[cfg(feature="sdk-js")]
    pub plugin_input_state: crate::input::PluginInputState,
}

// 事件可能成批到达，只在原有设备采样点合并查询。订阅失败时沿用原频率。
struct NetworkWatch {
    token:Option<EventRegistrationToken>,
    changed:Arc<std::sync::atomic::AtomicBool>,
    checked:crate::poll_clock::PollClock,
}
impl NetworkWatch {
    fn start()->Self {
        let changed=Arc::new(std::sync::atomic::AtomicBool::new(false));
        let signal=changed.clone();
        let token=NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_|{
            signal.store(true,std::sync::atomic::Ordering::Release);
            Ok(())
        })).ok();
        Self{token,changed,checked:Default::default()}
    }

    fn due(&mut self)->bool {
        if self.token.is_none() || self.changed.swap(false,std::sync::atomic::Ordering::AcqRel) || self.checked.ready(Duration::from_secs(15)) {
            self.checked=crate::poll_clock::PollClock::now();
            return true;
        }
        false
    }
}
impl Drop for NetworkWatch {
    fn drop(&mut self) {
        if let Some(token)=self.token.take(){let _=NetworkInformation::RemoveNetworkStatusChanged(token);}
    }
}

#[test]
fn network_changes_are_coalesced_and_failed_subscription_keeps_polling(){
    let mut watch=NetworkWatch{token:Some(Default::default()),changed:Arc::default(),checked:Default::default()};
    let initial=watch.due();
    let steady=watch.due();
    for _ in 0..3 {watch.changed.store(true,std::sync::atomic::Ordering::Release);}
    let change=watch.due();
    let repeated=watch.due();
    watch.token=None;
    assert!(initial && !steady && change && !repeated);
    assert!(watch.due() && watch.due());
}

/// 跨进程输入法查询和 COM 状态采样留在后台，只在状态改变时唤醒界面。
pub fn observe(ctx:eframe::egui::Context,initial:Snapshot,input:Option<crate::input::State>)->Receiver<Observation> {
    let(tx,rx)=mpsc::sync_channel(1);
    std::thread::Builder::new().name("daozai-system".into()).spawn(move||{
        let mut current=Observation{system:initial,input,
            #[cfg(feature="sdk-js")] plugin_input_state:Default::default()};
        let mut delivered=None;
        let mut last_fullscreen = None;
        #[cfg(feature="sdk-js")]
        let mut previous_input=None;
        let mut sampled=crate::poll_clock::PollClock::default();
        let mut input_at=sampled;
        let mut controls_at=sampled;
        let mut meter=None;
        let mut network=None;
        loop {
            if controls_at.ready(Duration::from_millis(100)) {
                controls_at=crate::poll_clock::PollClock::now();
                let identity=crate::input::State::identity();
                let changed=identity.map(|state|(state.context,state.layout))!=current.input.map(|state|(state.context,state.layout));
                if changed || crate::input::switch_recent() || input_at.ready(std::time::Duration::from_secs(1)){
                    current.input=crate::input::State::read();input_at=crate::poll_clock::PollClock::now();
                }
                let activity = fullscreen(false);
                if activity != last_fullscreen {
                    last_fullscreen = activity;
                    ctx.request_repaint();
                }
            }
            if sampled.ready(Duration::from_millis(500)){
                current.system.refresh_devices(&mut meter);
                if network.get_or_insert_with(NetworkWatch::start).due(){current.system.refresh_network();}
                sampled=crate::poll_clock::PollClock::now();
            }
            // 音量单独采样，复用默认端点，避免频繁查询网络、锁定键和音频设备。
            current.system.sample_volume(&mut meter);
            #[cfg(feature="sdk-js")]
            {
                current.plugin_input_state.update(previous_input,current.input,current.system.caps,current.system.num,current.system.scroll);
                previous_input=current.input;
            }
            if delivered.as_ref()!=Some(&current) {
                match tx.try_send(current.clone()) {
                    Ok(())=>{delivered=Some(current.clone());ctx.request_repaint();},
                    Err(mpsc::TrySendError::Disconnected(_))=>return,
                    Err(mpsc::TrySendError::Full(_))=>{},
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }).ok();
    rx
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkKind { Wifi, Ethernet, #[default] Other }
impl Snapshot {
    pub fn read() -> Self {
        let mut state=Self::default();
        let mut meter=None;
        state.refresh_devices(&mut meter);
        state.refresh_network();
        state.sample_volume(&mut meter);
        state
    }

    fn refresh_devices(&mut self, meter:&mut Option<IAudioEndpointVolume>) {
        unsafe {
            let device=audio_device().ok();
            let audio_endpoint=device.as_ref().and_then(|d|d.GetId().ok()).and_then(|id|{
                let text=id.to_string().ok();
                windows::Win32::System::Com::CoTaskMemFree(Some(id.0 as _));
                text
            });
            if meter.is_none() || audio_endpoint.is_none() || self.audio_endpoint!=audio_endpoint {
                *meter=device.and_then(|d|d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL,None).ok());
            }
            // 采样线程没有窗口循环，先检查自己的消息队列，再读取三个锁定键的切换位。
            let _=PeekMessageW(&mut MSG::default(),None,WM_KEYFIRST,WM_KEYLAST,PM_NOREMOVE);
            let toggled=|key:windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY|GetKeyState(i32::from(key.0))&1!=0;
            *self=Self{volume:None,audio_endpoint,caps:toggled(VK_CAPITAL),num:toggled(VK_NUMLOCK),scroll:toggled(VK_SCROLL),..*self};
        }
    }

    fn refresh_network(&mut self) {
        let profile=NetworkInformation::GetInternetConnectionProfile().ok();
        self.network=profile.as_ref().and_then(|p|p.GetNetworkConnectivityLevel().ok()).is_some_and(|v|v==windows::Networking::Connectivity::NetworkConnectivityLevel::InternetAccess);
        self.network_kind=profile.as_ref().map(|p| {
            if p.IsWlanConnectionProfile().unwrap_or(false){NetworkKind::Wifi}
            else if p.NetworkAdapter().ok().and_then(|a|a.IanaInterfaceType().ok())==Some(6){NetworkKind::Ethernet}
            else{NetworkKind::Other}
        }).unwrap_or_default();
    }

    fn sample_volume(&mut self, meter:&mut Option<IAudioEndpointVolume>) {
        let Some(a)=meter else {return};
        match unsafe {(a.GetMasterVolumeLevelScalar(),a.GetMute())} {
            (Ok(level),Ok(mute))=>self.volume=Some(((level*100.0).round() as u32,mute.as_bool())),
            // 失效端点留到下次设备采样时重建，避免每帧重试。
            _=>*meter=None,
        }
    }

    pub fn changes(&self, old: &Self) -> Vec<(String, String)> {
        let mut out = vec![];
        if self.audio_endpoint == old.audio_endpoint && self.volume != old.volume {
            if let Some((v, mute)) = self.volume {
                out.push((
                    "系统音量".into(),
                    if mute {
                        "已静音".into()
                    } else {
                        format!("音量 {v}%")
                    },
                ));
            }
        }
        if self.caps != old.caps {
            out.push((
                "大写锁定".into(),
                if self.caps { "已开启" } else { "已关闭" }.into(),
            ));
        }
        if self.network != old.network || self.network && self.network_kind != old.network_kind {
            let kind=if self.network {self.network_kind}else{old.network_kind};
            let status=if self.network {"网络已连接"}else{"网络已断开"};
            out.push((
                "网络连接".into(),
                match kind {NetworkKind::Wifi=>format!("Wi-Fi · {status}"),NetworkKind::Ethernet=>format!("以太网 · {status}"),NetworkKind::Other=>status.into()},
            ));
        }
        out
    }
}
unsafe fn audio_device() -> Result<IMMDevice> {    thread_local! {static INITIALIZED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
    INITIALIZED.with(|v| {
        if !v.replace(true) {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    });
    // 每个采样线程复用枚举器，但每次仍查询当前默认设备，保留热插拔响应。
    thread_local! {static ENUMERATOR:std::cell::RefCell<Option<IMMDeviceEnumerator>>=const{std::cell::RefCell::new(None)};}
    ENUMERATOR.with(|slot| {
        let mut slot=slot.borrow_mut();
        if slot.is_none(){*slot=Some(CoCreateInstance(&MMDeviceEnumerator,None,CLSCTX_ALL)?);}
        let result=slot.as_ref().unwrap().GetDefaultAudioEndpoint(eRender,eConsole);
        if result.is_err(){*slot=None;}
        result
    })
}
unsafe fn audio() -> Result<IAudioEndpointVolume> {audio_device()?.Activate(CLSCTX_ALL,None)}
/// 设置主音量（0..100）；同时解除静音，拖动音量条时立刻能听到。
#[cfg(windows)]
pub fn set_volume(percent: u32) {
    unsafe {
        if let Ok(a) = audio() {
            let _ = a.SetMasterVolumeLevelScalar((percent.min(100) as f32) / 100.0, std::ptr::null());
            let _ = a.SetMute(false, std::ptr::null());
        }
    }
}

/// 切换静音，返回切换后的静音状态（拿不到设备时返回 None）。
#[cfg(windows)]
pub fn toggle_mute() -> Option<bool> {
    unsafe {
        let a = audio().ok()?;
        let muted = a.GetMute().ok()?.as_bool();
        a.SetMute(!muted, std::ptr::null()).ok()?;
        Some(!muted)
    }
}

/// 当前会话是否锁屏。查询走 WTS（一次本机 RPC），按 2 秒缓存，避免每帧都查。
pub fn screen_locked() -> bool {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::Win32::System::RemoteDesktop::{
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SERVER_HANDLE,
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
    };
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, locked)) = *cache {
        if at.elapsed() < Duration::from_secs(2) { return locked; }
    }
    let locked = unsafe {
        let mut buf = windows::core::PWSTR::null();
        let mut len = 0u32;
        if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buf, &mut len).is_ok() && !buf.is_null() {
            let info = &*(buf.0 as *const WTSINFOEXW);
            let locked = info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK as i32;
            WTSFreeMemory(buf.0 as *mut core::ffi::c_void);
            locked
        } else {
            false
        }
    };
    *cache = Some((Instant::now(), locked));
    locked
}

pub fn idle_seconds() -> f64 {
    unsafe {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            ..Default::default()
        };
        if GetLastInputInfo(&mut info).as_bool() {
            windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(info.dwTime)
                as f64
                / 1000.0
        } else {
            0.0
        }
    }
}
/// 前台窗口在全屏判定里需要的信息。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Foreground {
    hwnd: isize,
    pid: u32,
    /// 最终所有者窗口（没有所有者时是它自己）。
    root_owner: isize,
    /// 会在任务栏单独显示按钮的普通程序窗口（不是工具窗口、对话框或浮动面板）。
    app_window: bool,
}

/// 前台从全屏窗口切到别的窗口时，是否仍按原来的全屏处理（岛仔保持隐藏）。
///
/// 3ds Max、Photoshop 这类软件全屏时，插件面板、浮动工具条、
/// 属性对话框都是同一个程序的附属窗口；每点一下前台就在它们和主窗口之间来回切，
/// 过去岛仔会跟着「出现 → 消失」闪一次。只要原来的全屏窗口还盖着屏幕，
/// 而新的前台是它的附属窗口（被它拥有，或同一程序里不单独占任务栏的窗口），就继续隐藏。
/// 切到另一个程序、或同一程序里另开的普通窗口（如浏览器的新窗口）时照常显示。
fn keeps_fullscreen(last: Foreground, still_covers: bool, now: Option<Foreground>) -> bool {
    if !still_covers { return false; }
    match now {
        // 激活切换的瞬间前台可能是空的，不当成离开全屏。
        None => true,
        Some(now) => now.hwnd == last.hwnd || now.root_owner == last.hwnd || (now.pid == last.pid && !now.app_window),
    }
}

unsafe fn foreground_info(hwnd: HWND) -> Foreground {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let root = GetAncestor(hwnd, GA_ROOTOWNER);
    let root_owner = if root.0.is_null() { hwnd.0 as isize } else { root.0 as isize };
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let owned = !GetWindow(hwnd, GW_OWNER).unwrap_or_default().0.is_null();
    let app_window = ex & WS_EX_APPWINDOW.0 as isize != 0 || (!owned && ex & WS_EX_TOOLWINDOW.0 as isize == 0);
    Foreground { hwnd: hwnd.0 as isize, pid, root_owner, app_window }
}

/// 窗口盖满它所在的整块屏幕时返回该屏幕范围。
unsafe fn covering_monitor(hwnd: HWND) -> Option<crate::display_layout::Bounds> {
    if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return None;
    }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool()
    {
        return None;
    }
    let covers=r.left <= info.rcMonitor.left
        && r.top <= info.rcMonitor.top
        && r.right >= info.rcMonitor.right
        && r.bottom >= info.rcMonitor.bottom;
    // 任务栏自动隐藏时，普通最大化窗口的外框也可能覆盖整屏，但标题栏占掉了客户区顶部。
    // 以客户区是否盖满整屏为准，不看样式位：有的游戏全屏时保留标题栏样式和最大化标志、
    // 实际并不画标题栏，按样式位判断会把它们当成普通最大化（0.6.65 的无畏契约回归）。
    if covers && IsZoomed(hwnd).as_bool() && !client_covers(hwnd, &info.rcMonitor) {
        #[cfg(not(test))] log_maximized_exclusion(hwnd, r, info.rcMonitor);
        return None;
    }
    covers.then_some(crate::display_layout::Bounds {left:info.rcMonitor.left,top:info.rcMonitor.top,right:info.rcMonitor.right,bottom:info.rcMonitor.bottom})
}

/// 客户区（不含标题栏和边框）是否盖满整块屏幕。
unsafe fn client_covers(hwnd: HWND, monitor: &RECT) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let mut c = RECT::default();
    if GetClientRect(hwnd, &mut c).is_err() { return false; }
    let (mut tl, mut br) = (POINT { x: c.left, y: c.top }, POINT { x: c.right, y: c.bottom });
    if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool() { return false; }
    tl.x <= monitor.left && tl.y <= monitor.top && br.x >= monitor.right && br.y >= monitor.bottom
}

/// 诊断：盖满屏幕却按普通最大化处理（不隐藏岛仔）的窗口，每个窗口只记一次，便于核对用户反馈。
#[cfg(not(test))]
unsafe fn log_maximized_exclusion(hwnd: HWND, window: RECT, monitor: RECT) {
    use std::sync::Mutex;
    static LOGGED: Mutex<isize> = Mutex::new(0);
    let mut logged = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    if *logged == hwnd.0 as isize { return; }
    *logged = hwnd.0 as isize;
    let mut cls = [0u16; 128];
    let n = GetClassNameW(hwnd, &mut cls);
    let mut c = RECT::default();
    let _ = GetClientRect(hwnd, &mut c);
    let line = format!("{} 普通最大化不隐藏：类名={} 样式=0x{:08x} 扩展=0x{:08x} 窗口={:?} 客户区={}×{} 屏幕={:?}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), String::from_utf16_lossy(&cls[..n.max(0) as usize]),
        GetWindowLongPtrW(hwnd, GWL_STYLE) as u32, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
        (window.left, window.top, window.right, window.bottom), c.right - c.left, c.bottom - c.top,
        (monitor.left, monitor.top, monitor.right, monitor.bottom));
    crate::resources::append_log(&crate::model::config_dir().join("diagnostics"), "fullscreen.log", &line);
}

unsafe fn is_shell_surface(hwnd:HWND)->bool {
    if hwnd==GetShellWindow(){return true;}
    let mut class=[0u16;64];
    let len=GetClassNameW(hwnd,&mut class).max(0) as usize;
    ["Progman","WorkerW","Shell_TrayWnd"].iter()
        .any(|name|class[..len].iter().copied().eq(name.encode_utf16()))
}

// 无边框游戏通常和全屏视频一样铺满显示器，只在窗口或进程有游戏特征时认作游戏。
fn game_window_hint(class: &str, exe: &str) -> Option<bool> {
    let exe = exe.to_ascii_lowercase();
    if is_browser_process(&exe) || matches!(exe.as_str(), "vlc.exe" | "mpv.exe" | "potplayermini64.exe"
        | "powerpnt.exe" | "unrealeditor.exe" | "ue4editor.exe" | "unity.exe") {
        return Some(false);
    }
    let game = matches!(class, "UnrealWindow" | "UnityWndClass" | "Valve001")
        || exe.ends_with("-win64-shipping.exe") || exe.ends_with("-win32-shipping.exe")
        || matches!(exe.as_str(), "deltaforceclient.exe" | "deltaforce.exe" | "cs2.exe");
    game.then_some(true)
}

struct FullscreenWindow {
    foreground: Foreground,
    game_hint: Option<bool>,
    exclusive: Option<(Instant, bool)>,
}

impl FullscreenWindow {
    unsafe fn new(hwnd: HWND, foreground: Foreground) -> Self {
        let mut class = [0u16; 128];
        let len = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let path = process_image_path(foreground.pid);
        let exe = path.as_deref().and_then(|p| std::path::Path::new(p).file_name())
            .and_then(|name| name.to_str()).unwrap_or_default();
        Self { foreground, game_hint: game_window_hint(&String::from_utf16_lossy(&class[..len]), exe), exclusive: None }
    }

    fn is_game(&mut self) -> bool {
        use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
        if let Some(game) = self.game_hint { return game; }
        if let Some((at, game)) = self.exclusive {
            if at.elapsed() < Duration::from_millis(500) { return game; }
        }
        let game = unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN);
        self.exclusive = Some((Instant::now(), game));
        game
    }

    fn last_game_state(&self) -> bool {
        self.game_hint.or(self.exclusive.map(|(_, game)| game)).unwrap_or(false)
    }
}

// 后台负责在窗口原地切换全屏时唤醒界面，前台切换事件可立即刷新同一份采样。
pub fn fullscreen(foreground_changed: bool) -> Option<crate::display_layout::Fullscreen> {
    use std::sync::Mutex;
    struct Tracker {
        last: Option<FullscreenWindow>,
        sample: Option<(Instant, Option<crate::display_layout::Fullscreen>)>,
    }
    static TRACKER: Mutex<Tracker> = Mutex::new(Tracker { last: None, sample: None });
    let mut tracker = TRACKER.lock().unwrap_or_else(|e| e.into_inner());
    if !foreground_changed {
        if let Some((at, activity)) = tracker.sample {
            if at.elapsed() < Duration::from_millis(90) { return activity; }
        }
    }
    let activity = unsafe { fullscreen_for_window(GetForegroundWindow(), &mut tracker.last) };
    tracker.sample = Some((Instant::now(), activity));
    activity
}

unsafe fn fullscreen_for_window(hwnd: HWND, last: &mut Option<FullscreenWindow>) -> Option<crate::display_layout::Fullscreen> {
    use crate::display_layout::Fullscreen;
    let now = (!hwnd.0.is_null()).then(|| foreground_info(hwnd));
    if now.is_some_and(|info| info.pid == GetCurrentProcessId() || is_shell_surface(hwnd)) {
        *last = None;
        return None;
    }
    // 附属窗口取得焦点时，沿用主窗口前台时的游戏判定，包括占满屏幕的浮层。
    if let Some(previous) = last.as_ref() {
        let owner = previous.foreground;
        if now != Some(owner) {
            let monitor = covering_monitor(HWND(owner.hwnd as *mut _));
            if keeps_fullscreen(owner, monitor.is_some(), now) {
                return monitor.map(|monitor| Fullscreen { monitor, game: previous.last_game_state() });
            }
        }
    }
    if let Some(info) = now {
        if let Some(monitor) = covering_monitor(hwnd) {
            if last.as_ref().is_some_and(|w| w.foreground != info) { *last = None; }
            let window = last.get_or_insert_with(|| FullscreenWindow::new(hwnd, info));
            return Some(Fullscreen { monitor, game: window.is_game() });
        }
    }
    *last = None;
    None
}

#[cfg(test)]
mod fullscreen_follow_tests {
    use super::*;

    const MAX: Foreground = Foreground { hwnd: 100, pid: 7, root_owner: 100, app_window: true };

    #[test]
    fn fullscreen_game_hints_distinguish_borderless_games_from_video_and_editors() {
        assert_eq!(game_window_hint("UnrealWindow", ""), Some(true));
        assert_eq!(game_window_hint("UnityWndClass", "Example.exe"), Some(true));
        assert_eq!(game_window_hint("CustomWindow", "DeltaForceClient-Win64-Shipping.exe"), Some(true));
        assert_eq!(game_window_hint("UnrealWindow", "UnrealEditor.exe"), Some(false));
        assert_eq!(game_window_hint("Chrome_WidgetWin_1", "msedge.exe"), Some(false));
        assert_eq!(game_window_hint("QtWindow", "vlc.exe"), Some(false));
        assert_eq!(game_window_hint("CustomWindow", "Viewer.exe"), None);
    }

    #[test]
    fn maximized_browser_and_borderless_fullscreen_at_the_same_bounds_are_distinct() {
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, windows::core::w!("STATIC"),
                windows::core::w!(""), WS_OVERLAPPEDWINDOW | WS_MAXIMIZE, 0, 0, 320, 240, None, None, None, None).unwrap();
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            assert!(GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool());
            let r = info.rcMonitor;
            let cover = || SetWindowPos(hwnd, HWND_BOTTOM, r.left, r.top, r.right-r.left, r.bottom-r.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED).unwrap();
            cover();
            assert!(IsZoomed(hwnd).as_bool());
            let maximized = covering_monitor(hwnd);
            // Chromium 进入 F11 时移除标题栏和可调整大小的边框，仍可能保留最大化标志。
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            SetWindowLongPtrW(hwnd, GWL_STYLE, style & !((WS_CAPTION | WS_THICKFRAME).0 as isize));
            cover();
            let fullscreen = covering_monitor(hwnd);
            DestroyWindow(hwnd).unwrap();
            assert!(fullscreen.is_some(), "无边框全屏仍应隐藏岛仔");
            assert!(maximized.is_none(), "普通最大化即使盖满屏幕也应显示岛仔");
        }
    }

    #[test]
    fn game_that_keeps_caption_style_but_draws_no_caption_still_hides_the_island() {
        use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // 不留非客户区：样式里有标题栏，但客户区就是整个窗口（自绘或无边框全屏的游戏）。
            if m == WM_NCCALCSIZE && w.0 != 0 { return LRESULT(0); }
            DefWindowProcW(h, m, w, l)
        }
        unsafe {
            let class = windows::core::w!("DaozaiCaptionlessGame");
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class, windows::core::w!(""),
                WS_OVERLAPPEDWINDOW | WS_MAXIMIZE, 0, 0, 320, 240, None, None, None, None).unwrap();
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            assert!(GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool());
            let r = info.rcMonitor;
            SetWindowPos(hwnd, HWND_BOTTOM, r.left, r.top, r.right-r.left, r.bottom-r.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED).unwrap();
            let zoomed = IsZoomed(hwnd).as_bool();
            let captioned = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
            let result = covering_monitor(hwnd);
            DestroyWindow(hwnd).unwrap();
            assert!(zoomed && captioned, "复现条件：最大化且保留标题栏样式");
            assert!(result.is_some(), "客户区盖满整屏的全屏游戏应隐藏岛仔");
        }
    }

    #[test]
    fn plugin_panels_and_dialogs_of_the_fullscreen_app_keep_the_island_hidden() {
        // 被主窗口拥有的插件面板 / 对话框
        let owned = Foreground { hwnd: 200, pid: 7, root_owner: 100, app_window: false };
        assert!(keeps_fullscreen(MAX, true, Some(owned)));
        // 同一程序里不占任务栏的浮动工具窗口（没有设所有者）
        let tool = Foreground { hwnd: 201, pid: 7, root_owner: 201, app_window: false };
        assert!(keeps_fullscreen(MAX, true, Some(tool)));
        // 插件放在独立进程里、但窗口挂在主窗口下面
        let other_process = Foreground { hwnd: 202, pid: 9, root_owner: 100, app_window: false };
        assert!(keeps_fullscreen(MAX, true, Some(other_process)));
        // 激活切换瞬间前台为空
        assert!(keeps_fullscreen(MAX, true, None));
    }

    #[test]
    fn switching_to_another_app_or_leaving_fullscreen_shows_the_island() {
        let other_app = Foreground { hwnd: 300, pid: 9, root_owner: 300, app_window: true };
        assert!(!keeps_fullscreen(MAX, true, Some(other_app)), "切到别的程序时照常显示");
        // 同一程序新开的普通窗口（如浏览器的第二个窗口）也照常显示
        let second_window = Foreground { hwnd: 301, pid: 7, root_owner: 301, app_window: true };
        assert!(!keeps_fullscreen(MAX, true, Some(second_window)));
        // 原来的全屏窗口已经还原、最小化或关闭
        let owned = Foreground { hwnd: 200, pid: 7, root_owner: 100, app_window: false };
        assert!(!keeps_fullscreen(MAX, false, Some(owned)));
        assert!(!keeps_fullscreen(MAX, false, None));
    }
}

pub(crate) fn is_browser_process(name:&str)->bool {
    ["chrome.exe","msedge.exe","firefox.exe","brave.exe","vivaldi.exe","opera.exe",
        "arc.exe","zen.exe","chromium.exe","librewolf.exe","floorp.exe","waterfox.exe",
        "duckduckgo.exe","360se.exe","360chrome.exe","qqbrowser.exe","sogouexplorer.exe","quark.exe"]
        .iter().any(|browser|name.eq_ignore_ascii_case(browser))
}

fn browser_overlaps_island(browser:RECT,island:RECT,dock:crate::model::Dock)->bool {
    if dock.is_side() {return window_covers_side(browser,island,dock);}
    // 窗口是 CANVAS_W 宽的透明画布，岛体中心固定在画布左侧 WIN_W/2 处（与水平位置、大小无关）。
    let scale=(island.right-island.left) as f32/crate::app::CANVAS_W;
    let center=island.left as f32+crate::app::WIN_W*scale/2.0;
    let half=crate::app::PW*scale/2.0;
    (browser.left as f32)<center+half && (browser.right as f32)>center-half
        && if dock==crate::model::Dock::Bottom {
            browser.top<island.bottom && (browser.bottom as f32)>island.bottom as f32-crate::app::BAR_H*scale
        }else{(browser.top as f32)<island.top as f32+crate::app::BAR_H*scale && browser.bottom>island.top}
}

/// 左右停靠：画布是 SIDE_W × SIDE_H，岛体贴在画布的左 / 右边、竖直居中。
/// 前台窗口盖住岛所在的那一段屏幕边缘（例如最大化、全屏或贴边摆放）即视为遮挡。
fn window_covers_side(window:RECT,island:RECT,dock:crate::model::Dock)->bool {
    let scale=(island.right-island.left) as f32/crate::side_dock::SIDE_W;
    let cy=island.top as f32+crate::side_dock::SIDE_H*scale/2.0;
    let half=crate::app::PH*scale/2.0;
    let strip=crate::side_dock::SIDE_BAR_W*scale;
    let vertical=(window.top as f32)<cy+half && (window.bottom as f32)>cy-half;
    let horizontal=if dock==crate::model::Dock::Left {(window.left as f32)<island.left as f32+strip && window.right>island.left}
        else {(window.right as f32)>island.right as f32-strip && window.left<island.right};
    vertical && horizontal
}

pub fn browser_at_top(bounds:RECT,settings:&crate::model::Settings)->Option<bool> {
    unsafe {
        let foreground=GetForegroundWindow();
        if foreground.0.is_null(){return Some(false);}
        let mut pid=0;
        GetWindowThreadProcessId(foreground,Some(&mut pid));
        // 设置、托盘和岛内输入沿用此前的避让状态，避免自身窗口引起反复切换。
        if pid==GetCurrentProcessId(){return None;}
        if pid==0{return Some(false);}
        thread_local! { static LAST_MAIN: std::cell::Cell<Option<(HWND,u32)>> = const { std::cell::Cell::new(None) }; }
        LAST_MAIN.with(|last| avoidance_for_window(foreground,bounds,pid,settings,last,||process_image_path(pid)))
    }
}

pub(crate) fn is_meeting_window(hwnd:HWND)->bool {
    unsafe {
        let mut pid=0;
        GetWindowThreadProcessId(hwnd,Some(&mut pid));
        if pid==0 || pid==GetCurrentProcessId() {return false;}
        let Some(path)=process_image_path(pid) else {return false;};
        path.rsplit('\\').next().is_some_and(|name|name.eq_ignore_ascii_case("wemeetapp.exe"))
            && visible_avoidance_rect(hwnd).is_some()
    }
}

unsafe fn visible_avoidance_rect(hwnd:HWND)->Option<RECT> {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool(){return None;}
    let mut cloaked=0u32;
    let _=windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(hwnd,windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,(&mut cloaked as *mut u32).cast(),4);
    if cloaked!=0{return None;}
    let mut rect=RECT::default();
    GetWindowRect(hwnd,&mut rect).ok()?;
    Some(rect)
}

unsafe fn process_image_path(pid:u32)->Option<String> {
    let process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid).ok()?;
    let mut path=vec![0u16;32768];let mut length=path.len() as u32;
    let result=QueryFullProcessImageNameW(process,PROCESS_NAME_WIN32,PWSTR(path.as_mut_ptr()),&mut length);
    let _=CloseHandle(process);
    result.ok()?;
    Some(String::from_utf16_lossy(&path[..length as usize]))
}

// 无所有者的工具窗可能在岛仔启动时就已打开。只有同进程的主窗口唯一时才补认宿主。
unsafe fn unique_main_window(pid:u32)->Option<HWND> {
    use windows::Win32::Foundation::{BOOL,LPARAM};
    struct Search { pid:u32, main:Option<HWND> }
    unsafe extern "system" fn visit(hwnd:HWND,param:LPARAM)->BOOL {
        let search=&mut *(param.0 as *mut Search);
        let mut pid=0;GetWindowThreadProcessId(hwnd,Some(&mut pid));
        if pid==search.pid && !is_shell_surface(hwnd) && foreground_info(hwnd).app_window && visible_avoidance_rect(hwnd).is_some() {
            if search.main.is_some(){search.main=None;return BOOL(0);}
            search.main=Some(hwnd);
        }
        BOOL(1)
    }
    let mut search=Search{pid,main:None};
    EnumWindows(Some(visit),LPARAM((&mut search as *mut Search) as isize)).ok()?;
    search.main
}

unsafe fn process_covers_island(pid:u32,island:RECT,dock:crate::model::Dock)->bool {
    use windows::Win32::Foundation::{BOOL,LPARAM};
    struct Search { pid:u32, island:RECT, dock:crate::model::Dock, covered:bool }
    unsafe extern "system" fn visit(hwnd:HWND,param:LPARAM)->BOOL {
        let search=&mut *(param.0 as *mut Search);
        let mut pid=0;GetWindowThreadProcessId(hwnd,Some(&mut pid));
        if pid==search.pid && visible_avoidance_rect(hwnd).is_some_and(|rect|browser_overlaps_island(rect,search.island,search.dock)) {
            search.covered=true;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut search=Search{pid,island,dock,covered:false};
    let _=EnumWindows(Some(visit),LPARAM((&mut search as *mut Search) as isize));
    search.covered
}

unsafe fn avoidance_for_window(foreground:HWND,island:RECT,pid:u32,settings:&crate::model::Settings,last:&std::cell::Cell<Option<(HWND,u32)>>,image_path:impl FnOnce()->Option<String>)->Option<bool> {
    if !settings.browser_minimal{return Some(false);}
    // 桌面和文件夹窗口可以同属 explorer.exe，切到桌面时结束避让。
    if is_shell_surface(foreground){last.set(None);return Some(false);}
    if IsIconic(GetAncestor(foreground,GA_ROOTOWNER)).as_bool(){return Some(false);}
    let rect=visible_avoidance_rect(foreground);
    let overlaps=|rect|browser_overlaps_island(rect,island,settings.dock);
    let owner=GetWindow(foreground,GW_OWNER).ok();
    let info=foreground_info(foreground);
    if rect.is_some() && owner.is_none() && info.app_window {last.set(Some((foreground,pid)));}
    else if rect.is_some() && last.get().is_some_and(|(_,prev)|prev!=pid){last.set(None);}
    let path=std::cell::LazyCell::new(image_path);
    let matches=|p:&str|avoidance_matches(p,settings);
    if rect.is_some_and(overlaps) && path.as_deref().is_some_and(matches){return Some(true);}
    if !settings.avoid_browsers && settings.avoid_apps.is_empty(){return Some(false);}

    // 3ds Max 的插件可能以独立窗口获得焦点，或短暂无法读取可见矩形。
    // 只在已登记的 Max 进程仍有窗口实际遮岛时延续避让。
    if !settings.avoid_apps.is_empty() && path.as_deref().is_some_and(|p| {
        std::path::Path::new(p).file_name().is_some_and(|name|name.eq_ignore_ascii_case("3dsmax.exe"))
            && crate::avoidance::matches_rule(&settings.avoid_apps,p)
    }) && process_covers_island(pid,island,settings.dock) {return Some(true);}

    // 浮窗暂时读不到矩形时，仍可沿所有者链找到盖住岛体的窗口。
    // 这条关系也适用于由其他进程创建的浮窗。
    let mut parent=owner;
    while let Some(hwnd)=parent {
        if is_shell_surface(hwnd){break;}
        if IsIconic(hwnd).as_bool(){return Some(false);}
        if visible_avoidance_rect(hwnd).is_some_and(overlaps) {
            let mut owner_pid=0;GetWindowThreadProcessId(hwnd,Some(&mut owner_pid));
            let registered=if owner_pid==pid {path.as_deref().is_some_and(matches)}
                else {process_image_path(owner_pid).as_deref().is_some_and(matches)};
            if registered{
                if foreground_info(hwnd).app_window {last.set(Some((hwnd,owner_pid)));}
                return Some(true);
            }
        }
        parent=GetWindow(hwnd,GW_OWNER).ok();
    }
    if owner.is_some() || info.app_window || !path.as_deref().is_some_and(matches){return Some(false);}
    // 部分插件工具窗未登记 owner。优先跟随刚才操作的同进程主窗口，每次重新检查其位置。
    let host=match last.get() {
        Some((hwnd,prev)) if prev==pid && foreground_info(hwnd).pid==pid=>Some(hwnd),
        _=>unique_main_window(pid),
    };
    Some(host.and_then(|hwnd|visible_avoidance_rect(hwnd)).is_some_and(overlaps))
}

pub enum Incoming {
    Listening,
    Revoked,
    Status(String),
    Message(String, String, String, Option<crate::messenger::Target>, Vec<crate::messenger::Target>),
    Removed(crate::messenger::Unread),
}
#[path="toast_source.rs"]
mod toast_source;

fn notification_identity(n:&UserNotification,number:u32,created:i64,known:Option<crate::messenger::Messenger>)->(String,String){
    use crate::messenger::Messenger;
    let info=n.AppInfo().ok();
    let id=info.as_ref().and_then(|app|app.AppUserModelId().ok()).map(|id|id.to_string()).unwrap_or_default();
    let client=if !id.is_empty(){Messenger::from_notification_id(&id)}
        else{known.or_else(||toast_source::sender(number,created).and_then(|id|Messenger::from_notification_id(&id)))};
    if let Some(client)=client{return (client.name().into(),client.adapter().notification_id.into());}
    let name=info.and_then(|app|app.DisplayInfo().ok()).and_then(|display|display.DisplayName().ok())
        .map(|name|name.to_string()).filter(|name|!name.trim().is_empty()).unwrap_or_else(||"Windows 通知".into());
    let id=if id.is_empty(){name.clone()}else{id};
    (name,id)
}
#[cfg(feature = "sdk-js")]
pub(crate) fn connect_plugin_wechat(ctx: eframe::egui::Context, previews: BTreeSet<String>) -> Result<Notifications> {
    // 独立订阅只接收微信，常规任务栏提醒仍沿用原先的过滤规则。
    connect_inner(ctx, crate::messenger::NotificationFilter::Only(crate::messenger::Messenger::Wechat), 0, Some(previews))
}

pub(crate) fn is_wechat_notification(n: &UserNotification) -> bool {
    n.AppInfo().and_then(|info| info.AppUserModelId()).ok()
        .and_then(|id| crate::messenger::Messenger::from_notification_id(&id.to_string())) == Some(crate::messenger::Messenger::Wechat)
}

fn notification_body(n: &UserNotification, previews: Option<&BTreeSet<String>>) -> Result<String> {
    let binding = n
        .Notification()?
        .Visual()?
        .GetBinding(&HSTRING::from("ToastGeneric"))?;
    let texts = binding.GetTextElements()?;
    notification_text(texts.Size()?, previews, |i| Ok(texts.GetAt(i)?.Text()?.to_string()))
}

fn notification_text(count:u32, previews:Option<&BTreeSet<String>>, mut read:impl FnMut(u32)->Result<String>) -> Result<String> {
    let mut parts = vec![];
    if let Some(allowed) = previews {
        // 先读标题。未经双重同意时不向 Windows 请求正文，仍可匹配标题和给出诊断。
        if count < 2 {return Ok(String::new());}
        let title = read(0)?;
        let name = title.trim();
        if name.is_empty() || title.contains(" · ") || title.chars().any(char::is_control) || name.chars().count()>80 {
            return Ok(String::new());
        }
        if !allowed.contains(name) {return Ok(format!("{name} · 有新消息"));}
        parts.push(name.to_string());
    }
    for i in parts.len() as u32..count.min(8) {
        parts.push(read(i)?.chars().take(300).collect::<String>());
    }
    Ok(parts.join(" · "))
}
/// 停止信号独立于消息队列，断开后结束等待，不再读取通知。
pub struct Notifications {
    incoming: Receiver<Incoming>,
    stop: Arc<NotificationEvent>,
    taskbar_mask:Arc<std::sync::atomic::AtomicU8>,
}
impl Notifications {
    pub fn try_recv(&self)->std::result::Result<Incoming,mpsc::TryRecvError>{self.incoming.try_recv()}
    pub fn taskbar_settings(&self,settings:&crate::model::Settings){self.taskbar_mask.store(crate::messenger::toast_suppression(settings),std::sync::atomic::Ordering::Relaxed);}
}
impl Drop for Notifications {fn drop(&mut self){self.stop.signal();}}

struct NotificationSubscription<'a>(&'a UserNotificationListener, EventRegistrationToken);
impl Drop for NotificationSubscription<'_> {
    fn drop(&mut self) { let _ = self.0.RemoveNotificationChanged(self.1); }
}

#[path = "notification_cadence.rs"]
mod notification_cadence;
use notification_cadence::{Backoff, RefreshWindow, LOG_RETRY, SNAPSHOT_RETRY};

const NOTIFICATION_ACCOUNT_SAMPLE: Duration = Duration::from_secs(1);

// Opt-in tracing for Windows I/O comparisons; never record notification contents or identities.
fn trace_notification_failure(stage: &str, error: &windows::core::Error, retry_at: Option<Instant>) {
    if std::env::var_os("DAOZAI_NOTIFICATION_TRACE").as_deref() != Some(std::ffi::OsStr::new("1")) { return; }
    let retry_ms = retry_at.map(|at| at.saturating_duration_since(Instant::now()).as_millis());
    crate::resources::append_log(
        &crate::model::config_dir().join("diagnostics"), "notification-wake",
        &format!("{stage}: HRESULT=0x{:08X} retry_ms={retry_ms:?}", error.code().0 as u32),
    );
}

fn wait_for_notification_refresh(
    stop: &NotificationEvent, change: &NotificationEvent, native: bool,
    log: &mut Option<NotificationLog>, log_retry: &mut Backoff,
    retry_at: Option<Instant>, mut sample_accounts: impl FnMut(),
) -> Result<bool> {
    use windows::Win32::System::Threading::WaitForMultipleObjects;

    let start = Instant::now();
    let mut refresh = RefreshWindow::new(start, native || log.is_some(), retry_at);
    let mut sample_at = start + NOTIFICATION_ACCOUNT_SAMPLE;
    loop {
        if stop.is_signaled() { return Ok(false); }
        let now = Instant::now();
        if now >= refresh.deadline() { return Ok(true); }
        if now >= sample_at {
            // QQ 归属需要连续的账号样本，只枚举进程和窗口，无须读取通知列表。
            sample_accounts();
            sample_at = Instant::now() + NOTIFICATION_ACCOUNT_SAMPLE;
        }
        let remaining = refresh.deadline().min(sample_at).saturating_duration_since(Instant::now());
        let mut handles = [stop.handle(), change.handle(), stop.handle()];
        let count = if !refresh.listens_for_changes() { 1 }
            else if let Some(log) = log.as_ref() { handles[2] = log.event(); 3 }
            else if native { 2 } else { 1 };
        let wait = unsafe { WaitForMultipleObjects(&handles[..count], false, remaining.as_millis().max(1) as u32) };
        match wait {
            WAIT_OBJECT_0 => return Ok(false),
            WAIT_TIMEOUT => (),
            wait if wait.0 == WAIT_OBJECT_0.0 + 1 => refresh.dirty(Instant::now()),
            wait if wait.0 == WAIT_OBJECT_0.0 + 2 => match log.as_ref().unwrap().drain() {
                Ok(true) => { *log_retry = LOG_RETRY; refresh.dirty(Instant::now()); },
                Ok(false) => (),
                Err(error) => {
                    *log = None;
                    let retry_at = log_retry.failed(Instant::now());
                    trace_notification_failure("log-drain", &error, Some(retry_at));
                    refresh.source_lost();
                }
            },
            _ => return Err(windows::core::Error::from_win32()),
        }
    }
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum ToastBody {Skipped,Unavailable,Read(u64)}
#[derive(Clone,Copy,PartialEq,Eq)]
struct ToastVersion { created:i64, client:Option<crate::messenger::Messenger>, body:ToastBody }
impl ToastVersion {
    fn new(created:i64,client:Option<crate::messenger::Messenger>,body:Option<&str>)->Self{
        Self{created,client,body:body.map(|body|{let mut hash=std::collections::hash_map::DefaultHasher::new();body.hash(&mut hash);ToastBody::Read(hash.finish())}).unwrap_or(ToastBody::Skipped)}
    }
}
struct NotificationBaseline { previous:Option<HashMap<u32,ToastVersion>>,started:i64,primed:bool }
impl Default for NotificationBaseline {
    fn default()->Self{
        let started=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()
            .and_then(|time|i64::try_from(time.as_nanos()/100+116444736000000000).ok()).unwrap_or(i64::MAX);
        Self{previous:None,started,primed:false}
    }
}
impl NotificationBaseline {
    // 专用订阅不处理连接前创建的项目，包括重连后才出现在系统列表中的旧通知。
    fn admits(&self,scoped:bool,created:i64)->bool{!scoped || created>self.started}
    fn unchanged_other(&self,id:u32,created:i64)->Option<ToastVersion>{
        self.previous.as_ref()?.get(&id).copied().filter(|old|old.created==created && old.client.is_none() && old.body==ToastBody::Skipped)
    }
    fn changed(&self,id:u32,version:ToastVersion)->bool{
        let Some(previous)=&self.previous else{return version.created>self.started;};
        let Some(old)=previous.get(&id) else{return self.primed || version.created>self.started;};
        if old.created!=version.created{return true;}
        // 未读取、读取失败后的首次成功只建立指纹，避免通道切换和恢复读取时重放旧通知。
        matches!((old.body,version.body),(ToastBody::Read(before),ToastBody::Read(after)) if before!=after)
    }
    fn finish(&mut self,mut current:HashMap<u32,ToastVersion>,complete:bool){
        if !complete{if let Some(previous)=&self.previous{for (&id,&old) in previous{current.entry(id).or_insert(old);}}}
        self.previous=Some(current);self.primed|=complete;
    }
    fn observe(&self,id:u32,created:i64,client:Option<crate::messenger::Messenger>,tracked:bool,body:Result<String>)->(ToastVersion,Option<String>){
        let body=match body{
            Ok(body)=>body,
            Err(_)=>{
                if let Some(old)=self.previous.as_ref().and_then(|items|items.get(&id)).filter(|old|old.created==created && old.client==client){return (*old,None);}
                let version=ToastVersion{created,client,body:ToastBody::Unavailable};
                // 已确认是新通知时仍给通用提醒；恢复正文后只补指纹，不重复弹出。
                let message=self.changed(id,version).then(||if tracked{"有新消息".into()}else{"收到新通知".into()});
                return (version,message);
            }
        };
        let version=ToastVersion::new(created,client,tracked.then_some(body.as_str()));
        let message=self.changed(id,version).then(||if tracked && body.trim().is_empty(){"有新消息".into()}else{body});
        (version,message)
    }
}

fn channel_status(client:crate::messenger::Messenger)->String{
    use windows::UI::Notifications::{NotificationSetting,ToastNotificationManager};
    let name=client.name();
    match ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(client.adapter().notification_id)).and_then(|notifier|notifier.Setting()){
        Ok(NotificationSetting::Enabled)=>crate::tr!("{name} 系统通知通道可用", "{name} notifications are available";),
        Ok(NotificationSetting::DisabledForApplication)=>crate::tr!("{name} 系统通知已关闭，请在 Windows 通知设置中开启后重新连接", "{name} notifications are off. Enable them in Windows settings and reconnect.";),
        Ok(NotificationSetting::DisabledForUser)=>crate::tr!("Windows 系统通知已关闭，请开启后重新连接", "Windows notifications are off. Turn them on and reconnect.").into(),
        Ok(NotificationSetting::DisabledByGroupPolicy)=>crate::tr!("系统策略禁止通知", "System policy blocks notifications").into(),
        _=>crate::tr!("{name} 系统通知通道未就绪，请检查安装和通知设置后重新连接", "{name} notifications are unavailable. Check the app and its notification settings, then reconnect.";),
    }
}

/// 必须由窗口线程发起权限请求，后台仅读取新增或更新的通知。
pub fn connect(ctx:eframe::egui::Context,filter:crate::messenger::NotificationFilter) -> Result<Notifications> {
    connect_inner(ctx,filter,crate::messenger::toast_suppression(&crate::model::Settings::default()),None)
}
pub fn connect_with_settings(ctx:eframe::egui::Context,settings:&crate::model::Settings)->Result<Notifications>{
    connect_inner(ctx,crate::messenger::NotificationFilter::for_settings(settings),crate::messenger::toast_suppression(settings),None)
}
fn connect_inner(ctx:eframe::egui::Context,filter:crate::messenger::NotificationFilter,mask:u8,previews:Option<BTreeSet<String>>)->Result<Notifications>{
    let scoped=previews.is_some();
    let baseline=NotificationBaseline::default();
    let listener = UserNotificationListener::Current()?;
    let request = listener.RequestAccessAsync()?;
    let (tx, rx) = mpsc::sync_channel(32);
    let stop = Arc::new(NotificationEvent::new(true)?);
    let stopped = stop.clone();
    let change = Arc::new(NotificationEvent::new(false)?);
    let taskbar_mask=Arc::new(std::sync::atomic::AtomicU8::new(mask));let worker_mask=taskbar_mask.clone();
    std::thread::Builder::new().name("daozai-notifications".into()).spawn(move || {
        let send=|event|{
            let result=tx.send(event);
            if result.is_ok(){ctx.request_repaint();}
            result.is_ok()
        };
        let run = || -> Result<()> {
            unsafe {windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED)}?;
            struct Apartment;
            impl Drop for Apartment {fn drop(&mut self){unsafe{windows::Win32::System::WinRT::RoUninitialize();}}}
            let _apartment=Apartment;
            if request.get()? != UserNotificationListenerAccessStatus::Allowed {
                send(Incoming::Revoked);
                send(Incoming::Status(crate::tr!("Windows 未授予通知读取权限，可在系统设置中调整。", "Windows denied notification access. You can change it in system settings.").into()));
                return Ok(());
            }
            let listener = UserNotificationListener::Current()?;
            let handler = {
                let change = change.clone();
                TypedEventHandler::<UserNotificationListener, UserNotificationChangedEventArgs>::new(move |_, _| { change.signal(); Ok(()) })
            };
            let subscription = match listener.NotificationChanged(&handler) {
                Ok(token) => Some(NotificationSubscription(&listener, token)),
                Err(error) => { trace_notification_failure("winrt-subscribe", &error, None); None }
            };
            let mut log = None;
            let mut log_retry = LOG_RETRY;
            let mut snapshot_retry = SNAPSHOT_RETRY;
            let channels=crate::messenger::Messenger::ALL.into_iter().filter(|client|client.adapter().capture==crate::messenger::Capture::SystemToast)
                .filter(|client|filter.allows(client.adapter().notification_id)).map(channel_status).collect::<Vec<_>>().join("\n");
            let mut baseline=baseline;
            let mut accounts=crate::messenger::ToastAccounts::default();if !scoped{accounts.sample();}
            let mut last_status=String::new();
            loop {
                if stopped.is_signaled(){return Ok(());}
                // 常规桌面安装没有 MSIX 包身份，Windows 可能拒绝注册 WinRT 回调。
                if subscription.is_none() && log.is_none() && log_retry.is_due(Instant::now()) {
                    match NotificationLog::subscribe() {
                        Ok(wake) => log = Some(wake),
                        Err(error) => {
                            let retry_at = log_retry.failed(Instant::now());
                            trace_notification_failure("log-subscribe", &error, Some(retry_at));
                        }
                    }
                }
                let (items,count)=match listener.GetAccessStatus().and_then(|access|{
                    if access!=UserNotificationListenerAccessStatus::Allowed{return Ok(None);}
                    let items=listener.GetNotificationsAsync(NotificationKinds::Toast)?.get()?;let count=items.Size()?;
                    Ok(Some((items,count)))
                }){
                    Ok(Some(items))=>items,
                    Ok(None)=>{send(Incoming::Revoked);send(Incoming::Status(crate::tr!("通知权限已被关闭", "Notification access was turned off").into()));return Ok(());}
                    Err(error)=>{
                        let status=crate::tr!("Windows 通知暂时读取失败：{} · 将自动重试", "Could not read Windows notifications: {} · Retrying automatically";error.code());
                        if status!=last_status{send(Incoming::Status(status.clone()));last_status=status;}
                        let retry_at = snapshot_retry.failed(Instant::now());
                        trace_notification_failure("snapshot", &error, Some(retry_at));
                        if !wait_for_notification_refresh(&stopped,&change,subscription.is_some(),&mut log,&mut log_retry,Some(retry_at),||if !scoped{accounts.sample()})?{return Ok(());}
                        continue;
                    }
                };
                if !scoped{accounts.sample();}
                let mut current=HashMap::new();
                let mut complete=true;
                let mut messages=Vec::new();
                for i in 0..count {
                    let Ok(n)=items.GetAt(i) else{complete=false;continue};
                    let (Ok(number),Ok(created))=(n.Id(),n.CreationTime()) else{complete=false;continue};
                    let created=created.UniversalTime;
                    if !baseline.admits(scoped,created) || scoped && !is_wechat_notification(&n) { continue; }
                    if let Some(old)=baseline.unchanged_other(number,created){current.insert(number,old);continue;}
                    let known=baseline.previous.as_ref().and_then(|old|old.get(&number)).filter(|old|old.created==created).and_then(|old|old.client);
                    let (app,id)=notification_identity(&n,number,created,known);
                    // 普通任务栏提醒不读取微信正文。专用订阅只匹配明确的微信应用标识。
                    let client=crate::messenger::Messenger::from_notification_id(&id);
                    if !filter.allows(&id) || crate::messenger::suppresses_toast(&app,&id,worker_mask.load(std::sync::atomic::Ordering::Relaxed)){current.insert(number,ToastVersion::new(created,client,None));continue;}
                    let tracked=client.is_some();
                    // 已适配客户端同时检查正文变化；其他应用的启动历史不需要读取正文。
                    let body=if tracked || baseline.previous.is_some() || created>baseline.started{notification_body(&n,previews.as_ref())}else{Ok(String::new())};
                    let (version,body)=baseline.observe(number,created,client,tracked,body);
                    current.insert(number,version);
                    if let Some(body)=body{
                        if !body.trim().is_empty(){messages.push((created,number,app,id,body,client));}
                    }
                }
                // 同一批有多条 QQ 通知时，不能把一次闪动分配给多个账号的消息。
                let single_qq=messages.iter().filter(|m|m.5==Some(crate::messenger::Messenger::Qq)).count()==1;
                messages.sort_by_key(|item|item.0);
                let messages:Vec<_>=messages.into_iter().map(|(created,number,mut app,id,body,client)|{
                    let (target,choices)=client.filter(|client|client.adapter().capture==crate::messenger::Capture::SystemToast)
                        .map(|client|accounts.target(client,number,created,&mut app,single_qq)).unwrap_or_default();
                    (app,id,body,target,choices)
                }).collect();
                baseline.finish(current,complete);
                if complete {
                    for unread in accounts.retain(|client,id,created|baseline.previous.as_ref().and_then(|items|items.get(&id)).is_some_and(|item|item.created==created && item.client==Some(client))){
                        if !send(Incoming::Removed(unread)){return Ok(());}
                    }
                }
                for (app,id,body,target,choices) in messages {
                    if !send(Incoming::Message(app,id,body,target,choices)){return Ok(());}
                }
                let status=match filter{crate::messenger::NotificationFilter::Only(client)=>crate::tr!("仅监听 {} · {channels}", "Listening to {} only · {channels}";client.name()),crate::messenger::NotificationFilter::All=>crate::tr!("正在监听 Windows 通知 · 当前可见 {count} 条\n{channels}", "Listening to Windows notifications · Visible: {count}\n{channels}";)};
                if status!=last_status {
                    if !send(if scoped { Incoming::Listening } else { Incoming::Status(status.clone()) }){return Ok(());}
                    last_status=status;
                }
                let retry_at = if complete { snapshot_retry = SNAPSHOT_RETRY; None }
                    else { Some(snapshot_retry.failed(Instant::now())) };
                if !wait_for_notification_refresh(&stopped,&change,subscription.is_some(),&mut log,&mut log_retry,retry_at,||if !scoped{accounts.sample()})?{return Ok(());}
            }
        };
        if let Err(e) = run() {
            send(Incoming::Status(crate::tr!("Windows 暂不允许读取通知：{}。请检查通知访问权限与应用身份。", "Windows denied notification access: {}. Check permissions and app identity.";e.code())));
        }
    }).map_err(|_|windows::core::Error::from_win32())?;
    Ok(Notifications{incoming:rx,stop,taskbar_mask})
}

pub fn pick_files() -> Result<Vec<std::path::PathBuf>> {
    pick_files_for(crate::tr!("添加文件到置物架", "Add files to the shelf"),true)
}

pub fn pick_files_for(title:&str,multiple:bool) -> Result<Vec<std::path::PathBuf>> {
    use windows::Win32::UI::Shell::*;
    let mut options=FOS_FILEMUSTEXIST;
    if multiple{options|=FOS_ALLOWMULTISELECT;}
    pick_items_for(title,options)
}

pub(crate) fn shortcut_target(path: &std::path::Path) -> std::result::Result<std::path::PathBuf,Box<dyn std::error::Error>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
            UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH},
        },
    };
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut target = vec![0; 32768];
    let mut arguments = [0; 2];
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(PCWSTR(path.as_ptr()), STGM_READ)?;
        link.GetArguments(&mut arguments)?;
        if arguments[0] != 0 {
            return Err("请选择无启动参数的本机应用快捷方式".into());
        }
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let end = target.iter().position(|&code| code == 0).filter(|&end| end > 0)
        .ok_or_else(|| "快捷方式没有可用的本机目标")?;
    Ok(String::from_utf16(&target[..end])?.into())
}

pub fn pick_plugin_app() -> Result<Option<std::path::PathBuf>> {
    use windows::Win32::UI::Shell::*;
    let title = crate::tr!("选择本机应用或快捷方式", "Choose a local app or shortcut");
    Ok(pick_items_for(title, FOS_FILEMUSTEXIST | FOS_NODEREFERENCELINKS)?.into_iter().next())
}
pub fn pick_folder_for(title:&str) -> Result<Option<std::path::PathBuf>> {
    use windows::Win32::UI::Shell::*;
    Ok(pick_items_for(title,FOS_PICKFOLDERS | FOS_PATHMUSTEXIST)?.into_iter().next())
}

/// 解析系统文件/文件夹选择框的父窗口。
/// 仅绑定当前进程内可见、未最小化的普通窗口（例如「岛仔设置」），避免切到别的应用再切回时
/// 无主选择框被父窗口遮挡且界面假死；同时排除置顶浮层窗口（如主岛），避免选择框被强行置顶。
unsafe fn dialog_owner_for(candidate: HWND, current_pid: u32) -> Option<HWND> {
    if candidate.0.is_null() || !IsWindow(candidate).as_bool() {
        return None;
    }
    let root = GetAncestor(candidate, GA_ROOTOWNER);
    let owner = if !root.0.is_null() && IsWindow(root).as_bool() {
        root
    } else {
        candidate
    };
    let mut pid = 0u32;
    GetWindowThreadProcessId(owner, Some(&mut pid));
    if pid != current_pid || !IsWindowVisible(owner).as_bool() || IsIconic(owner).as_bool() {
        return None;
    }
    let overlay_bits = (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize;
    if GetWindowLongPtrW(owner, GWL_EXSTYLE) & overlay_bits != 0 {
        return None;
    }
    Some(owner)
}

unsafe fn dialog_owner_window() -> Option<HWND> {
    let current_pid = GetCurrentProcessId();
    dialog_owner_for(GetActiveWindow(), current_pid)
        .or_else(|| dialog_owner_for(GetForegroundWindow(), current_pid))
}

fn pick_items_for(title:&str,options:windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS) -> Result<Vec<std::path::PathBuf>> {
    unsafe {
        use windows::Win32::UI::Shell::*;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
        dialog.SetOptions(FOS_FORCEFILESYSTEM | options)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        if let Err(e) = dialog.Show(dialog_owner_window().unwrap_or_default()) {
            if e.code().0 as u32 == 0x800704c7 {
                return Ok(vec![]);
            }
            return Err(e);
        }
        let items = dialog.GetResults()?;
        let mut out = vec![];
        for i in 0..items.GetCount()? {
            let ptr = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let text = ptr.to_string()?;
            windows::Win32::System::Com::CoTaskMemFree(Some(ptr.0 as _));
            out.push(text.into());
        }
        Ok(out)
    }
}
/// 构建资源管理器可识别的文件数据对象。
fn file_data_object(paths: &[std::path::PathBuf]) -> Result<windows::Win32::System::Com::IDataObject> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::*;
    if paths.is_empty() {return Err(windows::Win32::Foundation::E_INVALIDARG.into());}
    unsafe {
        // 置物架上的文件可能不在同一个目录，向系统传递各自的绝对标识。
        let mut ids = Vec::with_capacity(paths.len());
        let result = (|| {
            for path in paths {
                let wide:Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                let id = ILCreateFromPathW(windows::core::PCWSTR(wide.as_ptr()));
                if id.is_null() {return Err(windows::core::Error::from_win32());}
                ids.push(id.cast_const());
            }
            SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None,&BHID_DataObject)
        })();
        for id in ids {ILFree(Some(id));}
        result
    }
}
fn text_format() -> windows::Win32::System::Com::FORMATETC {
    use windows::Win32::System::Com::{FORMATETC, DVASPECT_CONTENT, TYMED_HGLOBAL};
    FORMATETC {
        cfFormat: windows::Win32::System::Ole::CF_UNICODETEXT.0,
        dwAspect: DVASPECT_CONTENT.0 as u32,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

/// 直接交付 Unicode 文本，拖放不会污染系统剪贴板。
fn text_data_object(text: &str) -> Result<windows::Win32::System::Com::IDataObject> {
    use windows::Win32::Foundation::{GlobalFree, E_INVALIDARG};
    use windows::Win32::System::Com::{IDataObject, STGMEDIUM, STGMEDIUM_0};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
    use windows::Win32::UI::Shell::SHCreateDataObject;
    if text.is_empty() || text.contains('\0') {return Err(E_INVALIDARG.into());}
    let wide: Vec<u16> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain(Some(0)).collect();
    unsafe {
        let data: IDataObject = SHCreateDataObject(None, None, None)?;
        let mem = GlobalAlloc(GHND, std::mem::size_of_val(wide.as_slice()))?;
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            let err = windows::core::Error::from_win32();
            let _ = GlobalFree(mem);
            return Err(err);
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast(), wide.len());
        let _ = GlobalUnlock(mem);
        let format = text_format();
        let medium = STGMEDIUM {tymed:format.tymed, u:STGMEDIUM_0 {hGlobal:mem}, ..Default::default()};
        // 交接成功后由数据对象释放内存，失败时仍归本方。
        if let Err(err) = data.SetData(&format, &medium, true) {
            let _ = GlobalFree(mem);
            return Err(err);
        }
        Ok(data)
    }
}

pub fn drag_text(text: &str) -> Result<()> {
    drag_copy(|| text_data_object(text))
}

pub fn drag_files(paths: &[std::path::PathBuf]) -> Result<()> {
    drag_copy(|| file_data_object(paths))
}

/// 原生拖出只允许复制，取消拖放不会改变置物架与原文件。
fn drag_copy(create: impl FnOnce() -> Result<windows::Win32::System::Com::IDataObject>) -> Result<()> {
    unsafe {
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, DROPEFFECT_COPY};
        use windows::Win32::UI::Shell::SHDoDragDrop;
        let initialized = OleInitialize(None).is_ok();
        let result = create()
            .and_then(|data| SHDoDragDrop(None, &data, None, DROPEFFECT_COPY).map(|_| ()));
        if initialized {
            OleUninitialize();
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shelf_drag_text_preserves_unicode_and_crlf() {
        use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, ReleaseStgMedium};
        assert!(text_data_object("").is_err());
        assert!(text_data_object("a\0b").is_err());
        unsafe {
            OleInitialize(None).unwrap();
            let data = text_data_object("岛仔🌦\n一\r\n二").unwrap();
            let mut storage = data.GetData(&text_format()).unwrap();
            let mem = storage.u.hGlobal;
            let ptr = GlobalLock(mem);
            assert!(!ptr.is_null());
            let text = windows::core::PCWSTR(ptr.cast()).to_string().unwrap();
            let _ = GlobalUnlock(mem);
            ReleaseStgMedium(&mut storage);
            drop(data);
            OleUninitialize();
            assert_eq!(text, "岛仔🌦\r\n一\r\n二");
        }
    }

    #[test]
    fn notifications_wechat_scope_does_not_read_unselected_or_hidden_bodies() -> Result<()> {
        let selected=BTreeSet::from([String::from("朋友甲")]);
        for (scope,title,count) in [(BTreeSet::new(),"朋友甲",2),(selected.clone(),"朋友乙",2),(selected.clone(),"朋友甲 · 朋友乙",2),(selected.clone(),"朋友甲",1)]{
            let text=notification_text(count,Some(&scope),|i|{
                assert_eq!(i,0,"未许可的正文不应从 Windows 读取");
                Ok(title.into())
            })?;
            assert!(!text.contains("私密"));
            if count<2 || title.contains(" · ") {assert!(text.is_empty());}
            else {assert!(text.starts_with(title));}
        }
        assert_eq!(notification_text(2,Some(&selected),|i| Ok(["朋友甲","明天见"][i as usize].into()))?,"朋友甲 · 明天见");
        assert_eq!(notification_text(1,None,|_|Ok("普通提醒".into()))?,"普通提醒");
        Ok(())
    }
    #[test]
    fn notifications_wechat_scope_does_not_replay_delayed_history(){
        let baseline=NotificationBaseline{previous:Some(HashMap::new()),started:100,primed:true};
        for time in [99,100]{
            assert!(baseline.admits(false,time));
            assert!(!baseline.admits(true,time),"延迟出现的历史通知不能交给偏爱");
        }
        assert!(baseline.admits(true,101));
    }
    #[test]
    fn notifications_skip_history_but_detect_reused_ids_and_updated_content(){
        let mut baseline=NotificationBaseline{primed:true,..Default::default()};
        let first=ToastVersion::new(10,Some(crate::messenger::Messenger::Qq),Some("第一条"));
        assert!(!baseline.changed(1,first));
        baseline.previous=Some(HashMap::from([(1,first),(2,ToastVersion::new(10,None,None))]));
        assert!(!baseline.changed(1,first));
        assert!(baseline.changed(1,ToastVersion::new(10,Some(crate::messenger::Messenger::Qq),Some("第二条"))));
        assert!(baseline.changed(1,ToastVersion::new(11,Some(crate::messenger::Messenger::Qq),Some("第一条"))));
        assert!(baseline.unchanged_other(2,10).is_some());
        assert!(baseline.unchanged_other(1,10).is_none());
        assert!(baseline.unchanged_other(2,11).is_none());
        baseline.previous=Some(HashMap::new());assert!(baseline.changed(1,first));
    }
    #[test]
    fn notifications_arriving_during_connection_are_not_treated_as_old_history(){
        let baseline=NotificationBaseline{previous:None,started:100,primed:false};
        let (_,message)=baseline.observe(1,101,Some(crate::messenger::Messenger::Qq),true,Ok("连接期间的新消息".into()));
        assert!(message.is_some(),"连接期间才到达的新通知不能混入启动历史而漏报");
    }
    #[test]
    fn notifications_read_failures_do_not_replay_an_unchanged_qq_message(){
        let client=Some(crate::messenger::Messenger::Qq);
        let original=ToastVersion::new(10,client,Some("同一条消息"));
        let baseline=NotificationBaseline{previous:Some(HashMap::from([(1,original)])),..Default::default()};
        let (version,message)=baseline.observe(1,10,client,true,Err(windows::core::Error::from_win32()));
        assert!(message.is_none(),"临时读取失败不能变成空正文更新而重复提醒");
        assert!(version==original,"读取失败时保留上一轮指纹");
    }
    #[test]
    fn notifications_unreadable_new_toasts_remind_once_and_historical_toasts_stay_silent(){
        let client=Some(crate::messenger::Messenger::Qq);
        for (created,expected) in [(90,false),(110,true)]{
            let mut baseline=NotificationBaseline{previous:None,started:100,primed:false};
            let (version,message)=baseline.observe(1,created,client,true,Err(windows::core::Error::from_win32()));
            assert_eq!(message.is_some(),expected,"历史与连接期间的新通知必须区分");
            baseline.previous=Some(HashMap::from([(1,version)]));
            let (version,message)=baseline.observe(1,created,client,true,Ok("恢复后的正文".into()));
            assert!(message.is_none(),"正文恢复不能重弹同一条通知");
            baseline.previous=Some(HashMap::from([(1,version)]));
            assert!(baseline.observe(1,created,client,true,Ok("下一条消息".into())).1.is_some());
        }
    }
    #[test]
    fn notifications_office_channel_switch_does_not_replay_but_later_body_updates_remind(){
        for client in crate::messenger::Messenger::OFFICE{
            let mut baseline=NotificationBaseline{previous:Some(HashMap::from([(1,ToastVersion::new(10,Some(client),None))])),started:0,primed:true};
            assert!(baseline.unchanged_other(1,10).is_none(),"办公软件的捕获通道会切换，不能永久跳过");
            let (version,message)=baseline.observe(1,10,Some(client),true,Ok("切换前的旧消息".into()));
            assert!(message.is_none());baseline.previous=Some(HashMap::from([(1,version)]));
            assert!(baseline.observe(1,10,Some(client),true,Ok("切换后的新消息".into())).1.is_some());
        }
    }
    #[test]
    fn notifications_partial_snapshots_do_not_replay_old_items_or_drop_new_items(){
        let client=Some(crate::messenger::Messenger::Qq);
        let old=ToastVersion::new(90,client,Some("启动前的旧通知"));let fresh=ToastVersion::new(110,client,Some("连接后的新通知"));
        let mut baseline=NotificationBaseline{previous:None,started:100,primed:false};
        assert!(baseline.changed(2,fresh));baseline.finish(HashMap::from([(2,fresh)]),false);
        assert!(!baseline.changed(1,old),"首次只读到部分条目时，补读到的启动历史不能重放");
        assert!(!baseline.changed(2,fresh));baseline.finish(HashMap::from([(1,old),(2,fresh)]),true);
        baseline.finish(HashMap::from([(2,fresh)]),false);
        assert!(!baseline.changed(1,old),"临时漏读条目不能被当成移除后重新新增");
        let next=ToastVersion::new(120,client,Some("下一条"));assert!(baseline.changed(3,next));
        baseline.finish(HashMap::new(),true);
        assert!(baseline.previous.as_ref().unwrap().is_empty(),"成功读完整空列表后应清理历史，不能永久保留");
    }
    #[test]
    fn notifications_disconnect_signals_stop_without_waiting_for_new_messages(){
        let (_tx,incoming)=mpsc::sync_channel(32);
        let stopped=Arc::new(NotificationEvent::new(true).unwrap());
        let notifications=Notifications{incoming,stop:stopped.clone(),taskbar_mask:Arc::new(std::sync::atomic::AtomicU8::new(0))};
        let (sender,receiver)=mpsc::channel();let (sampled,samples)=mpsc::channel();
        std::thread::spawn(move || {
            let change=NotificationEvent::new(false).unwrap();
            let mut log_retry=LOG_RETRY;
            let result=wait_for_notification_refresh(&stopped,&change,true,&mut None,&mut log_retry,None,||{let _=sampled.send(());});
            sender.send(result.unwrap()).unwrap();
        });
        assert_eq!(samples.recv_timeout(Duration::from_secs(3)),Ok(()));
        assert_eq!(receiver.try_recv(),Err(mpsc::TryRecvError::Empty));
        drop(notifications);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(2)),Ok(false));
    }
    #[test]
    fn notifications_wake_on_changes_and_coalesce_a_burst(){
        let stop=NotificationEvent::new(true).unwrap();
        let change=NotificationEvent::new(false).unwrap();
        change.signal();
        change.signal();
        let started=Instant::now();
        let mut window=RefreshWindow::new(started,true,None);
        let fallback=window.deadline();
        window.dirty(started);
        let mut log_retry=LOG_RETRY;
        assert!(wait_for_notification_refresh(&stop,&change,true,&mut None,&mut log_retry,None,||{}).unwrap());
        let woke=Instant::now();
        assert!(woke>=window.deadline() && woke<fallback);
        assert!(!change.is_signaled());
    }
    #[test]
    fn browser_minimal_recognizes_browsers_without_matching_electron_apps(){
        for name in ["chrome.exe","MSEDGE.EXE","firefox.exe","brave.exe","zen.exe","QQBrowser.exe","quark.exe","Quark.exe","QUARK.EXE"] {
            assert!(is_browser_process(name),"应识别浏览器 {name}");
        }
        for name in ["Codex.exe","Code.exe","msedgewebview2.exe","explorer.exe","chrome-helper.exe","quark_proxy.exe","quark_pwa_launcher.exe","quark_host_client.exe","quark_swap_util.exe","QuarkUpdaterSetup.exe",""] {
            assert!(!is_browser_process(name),"不能将 {name} 当作浏览器");
        }
    }
    #[test]
    fn browser_minimal_checks_the_actual_top_overlap_on_the_island_monitor(){
        let island=RECT{left:560,top:0,right:1360,bottom:238};
        for browser in [RECT{left:0,top:-8,right:1920,bottom:1200},RECT{left:0,top:0,right:960,bottom:1150},RECT{left:700,top:10,right:1500,bottom:800}] {
            assert!(browser_overlaps_island(browser,island,crate::model::Dock::Top));
        }
        for browser in [RECT{left:100,top:150,right:1700,bottom:1100},RECT{left:1920,top:0,right:3840,bottom:1200},RECT{left:0,top:0,right:600,bottom:1000},RECT{left:0,top:-1200,right:1920,bottom:0}] {
            assert!(!browser_overlaps_island(browser,island,crate::model::Dock::Top));
        }
    }
    #[test]
    fn side_dock_avoidance_checks_the_covered_screen_edge(){
        use crate::model::Dock;
        // 1920×1080 屏幕，100% 缩放：左侧画布 0..500，竖直居中（240..840），岛体中心 y=540。
        let left=RECT{left:0,top:240,right:500,bottom:840};
        let right=RECT{left:1420,top:240,right:1920,bottom:840};
        let maximized=RECT{left:-8,top:-8,right:1928,bottom:1048};
        assert!(browser_overlaps_island(maximized,left,Dock::Left) && browser_overlaps_island(maximized,right,Dock::Right));
        let left_half=RECT{left:0,top:0,right:960,bottom:1040};
        assert!(browser_overlaps_island(left_half,left,Dock::Left) && !browser_overlaps_island(left_half,right,Dock::Right),"贴左半屏只遮住左侧");
        let floating=RECT{left:300,top:100,right:1600,bottom:900};
        assert!(!browser_overlaps_island(floating,left,Dock::Left) && !browser_overlaps_island(floating,right,Dock::Right),"没碰到边缘的窗口不避让");
        let top_strip=RECT{left:0,top:0,right:1920,bottom:300};
        assert!(!browser_overlaps_island(top_strip,left,Dock::Left),"没盖到岛所在的那一段边缘");
    }
    #[test]
    fn network_connection_uses_connected_wording() {
        let old=Snapshot::default();
        let mut connected=old.clone();connected.network=true;
        assert_eq!(connected.changes(&old),vec![("网络连接".into(),"网络已连接".into())]);
    }
    #[test]
    fn network_switches_transport_and_keeps_the_disconnected_type() {
        let wifi=Snapshot{network:true,network_kind:NetworkKind::Wifi,..Default::default()};
        let mut cable=wifi.clone();cable.network_kind=NetworkKind::Ethernet;
        assert_eq!(cable.changes(&wifi),vec![("网络连接".into(),"以太网 · 网络已连接".into())]);
        let mut off=cable.clone();off.network=false;off.network_kind=NetworkKind::Other;
        assert_eq!(off.changes(&cable),vec![("网络连接".into(),"以太网 · 网络已断开".into())]);
        assert_eq!(wifi.changes(&off),vec![("网络连接".into(),"Wi-Fi · 网络已连接".into())]);
    }
    #[test]
    fn switching_audio_endpoints_is_not_a_volume_adjustment() {
        let old=Snapshot{volume:Some((20,false)),audio_endpoint:Some("speakers".into()),network:true,..Default::default()};
        let mut new=old.clone();
        new.audio_endpoint=Some("headphones".into());new.volume=Some((80,false));new.caps=true;
        assert_eq!(new.changes(&old),vec![("大写锁定".into(),"已开启".into())]);
        let mut adjusted=new.clone();adjusted.volume=Some((60,false));
        assert_eq!(adjusted.changes(&new),vec![("系统音量".into(),"音量 60%".into())]);
        adjusted.volume=Some((60,true));
        assert_eq!(adjusted.changes(&new),vec![("系统音量".into(),"已静音".into())]);
        assert!(!old.changes(&new).iter().any(|(title,_)|title=="系统音量"));
    }

    #[test]
    fn dragged_file_exposes_native_file_drop_format() {
        unsafe {
            use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
            use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, CF_HDROP};
            let initialized = OleInitialize(None).is_ok();
            let path =
                std::env::temp_dir().join(format!("daozai-drag-test-{}.txt", std::process::id()));
            std::fs::write(&path, "test").unwrap();
            {
                let data = file_data_object(std::slice::from_ref(&path)).unwrap();
                let format = FORMATETC {
                    cfFormat: CF_HDROP.0,
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                    ..Default::default()
                };
                assert!(data.QueryGetData(&format).is_ok());
            }
            std::fs::remove_file(path).unwrap();
            if initialized {
                OleUninitialize();
            }
        }
    }

    #[test]
    fn dragged_files_keep_different_parents_and_duplicate_names() {
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, CF_HDROP, ReleaseStgMedium};
        use windows::Win32::UI::Shell::{HDROP,DragQueryFileW};
        let root=std::env::temp_dir().join(format!("daozai-drag-pair-{}",std::process::id()));
        let paths=["甲","乙"].map(|dir|root.join(dir).join("同名 文件.txt"));
        for p in &paths {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p,"测试").unwrap();
        }
        let mut files=Vec::new();
        unsafe {
            let initialized=OleInitialize(None).is_ok();
            assert!(file_data_object(&[]).is_err());
            let data=file_data_object(&paths).unwrap();
            let format=FORMATETC{cfFormat:CF_HDROP.0,dwAspect:DVASPECT_CONTENT.0,lindex:-1,tymed:TYMED_HGLOBAL.0 as u32,..Default::default()};
            let mut storage=data.GetData(&format).unwrap();
            let drop_handle=HDROP(storage.u.hGlobal.0);
            for i in 0..DragQueryFileW(drop_handle,u32::MAX,None) {
                let mut path=vec![0;DragQueryFileW(drop_handle,i,None) as usize+1];
                let len=DragQueryFileW(drop_handle,i,Some(&mut path));
                files.push(std::path::PathBuf::from(String::from_utf16(&path[..len as usize]).unwrap()));
            }
            ReleaseStgMedium(&mut storage);
            drop(data);
            if initialized {OleUninitialize();}
        }
        for p in &paths {
            std::fs::remove_file(p).unwrap();
            std::fs::remove_dir(p.parent().unwrap()).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
        assert_eq!(files,paths);
    }

    #[test]
    fn dialog_owner_binds_normal_process_window_and_skips_overlays_or_hidden_windows() {
        unsafe {
            let pid = GetCurrentProcessId();
            let normal = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                windows::core::w!(""),
                WS_OVERLAPPEDWINDOW,
                -10000,
                -10000,
                320,
                200,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let popup = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                windows::core::w!("STATIC"),
                windows::core::w!(""),
                WS_POPUP,
                -10000,
                -10000,
                160,
                120,
                normal,
                None,
                None,
                None,
            )
            .unwrap();
            let overlay = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                windows::core::w!("STATIC"),
                windows::core::w!(""),
                WS_POPUP,
                -10000,
                -10000,
                200,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();

            assert_eq!(dialog_owner_for(HWND::default(), pid), None);
            assert_eq!(dialog_owner_for(normal, pid), None, "隐藏窗口不应作为文件框父窗口");

            let _ = ShowWindow(normal, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(popup, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);

            assert_eq!(dialog_owner_for(normal, pid), Some(normal));
            assert_eq!(dialog_owner_for(popup, pid), Some(normal), "弹窗应解析到所属普通主窗口");
            assert_eq!(dialog_owner_for(normal, pid ^ 1), None, "非本进程窗口不应作为父窗口");
            assert_eq!(dialog_owner_for(overlay, pid), None, "置顶浮层窗口不应作为文件框父窗口");

            let _ = ShowWindow(normal, SW_SHOWMINNOACTIVE);
            assert_eq!(dialog_owner_for(normal, pid), None, "最小化窗口不应作为文件框父窗口");

            let _ = DestroyWindow(overlay);
            let _ = DestroyWindow(normal);
        }
    }
}

fn avoidance_matches(path:&str,settings:&crate::model::Settings)->bool {
    settings.browser_minimal && (crate::avoidance::matches_rule(&settings.avoid_apps,path)
        || settings.avoid_browsers && std::path::Path::new(path).file_name().and_then(|name|name.to_str()).is_some_and(is_browser_process))
}

pub(crate) fn avoidance_windows()->std::result::Result<Vec<crate::avoidance::Candidate>,String> {
    use windows::Win32::Foundation::{BOOL,LPARAM};
    unsafe extern "system" fn visit(hwnd:HWND,param:LPARAM)->BOOL {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowLongPtrW(hwnd,GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0!=0 {return BOOL(1);}
        let mut cloaked=0u32;
        let _=windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(hwnd,windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,(&mut cloaked as *mut u32).cast(),4);
        if cloaked!=0{return BOOL(1);}
        let mut title=[0u16;1024];let len=GetWindowTextW(hwnd,&mut title);
        if len==0 || is_shell_surface(hwnd){return BOOL(1);}
        let mut pid=0;GetWindowThreadProcessId(hwnd,Some(&mut pid));
        if pid==GetCurrentProcessId(){return BOOL(1);}
        let Some(path)=process_image_path(pid) else{return BOOL(1)};
        let items=&mut *(param.0 as *mut Vec<crate::avoidance::Candidate>);
        if items.iter().any(|a|crate::avoidance::same_app(&a.path,&path)){return BOOL(1);}
        let filename=std::path::Path::new(&path).file_name().and_then(|s|s.to_str()).unwrap_or("");
        let name=executable_description(&path).unwrap_or_else(||filename.trim_end_matches(".exe").to_string());
        items.push(crate::avoidance::Candidate{browser:is_browser_process(filename),path,name,title:String::from_utf16_lossy(&title[..len as usize])});
        BOOL(1)
    }
    let mut items:Vec<crate::avoidance::Candidate>=Vec::new();
    unsafe{EnumWindows(Some(visit),LPARAM(&mut items as *mut _ as isize))}.map_err(|_|"无法读取应用列表，请刷新重试".to_string())?;
    items.sort_by_key(|a|a.name.to_lowercase());
    Ok(items)
}

pub(crate) fn executable_description(path:&str)->Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW,GetFileVersionInfoW,VerQueryValueW};
    let path:Vec<u16>=path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let size=GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()),None);if size==0{return None;}
        let mut bytes=vec![0u8;size as usize];GetFileVersionInfoW(PCWSTR(path.as_ptr()),0,size,bytes.as_mut_ptr().cast()).ok()?;
        let mut ptr=std::ptr::null_mut();let mut len=0;
        if !VerQueryValueW(bytes.as_ptr().cast(),windows::core::w!("\\VarFileInfo\\Translation"),&mut ptr,&mut len).as_bool() || len<4{return None;}
        let translation=std::slice::from_raw_parts(ptr as *const u16,2);
        let key:Vec<u16>=format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription",translation[0],translation[1]).encode_utf16().chain(Some(0)).collect();
        if !VerQueryValueW(bytes.as_ptr().cast(),PCWSTR(key.as_ptr()),&mut ptr,&mut len).as_bool() || len<=1{return None;}
        let name=String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16,len as usize)).trim_end_matches('\0').trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(test)]
mod avoidance_tests {
    use super::*;

    #[test]
    fn explorer_avoidance_ignores_the_desktop_even_with_an_open_folder() {
        use windows::Win32::Foundation::{LPARAM,LRESULT,WPARAM};
        unsafe extern "system" fn proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT {DefWindowProcW(h,m,w,l)}
        unsafe {
            let desktop_class=windows::core::w!("WorkerW");
            let instance=windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap().into();
            let wc=WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:desktop_class,..Default::default()};
            assert_ne!(RegisterClassW(&wc),0);
            let create=|class,ex| CreateWindowExW(WS_EX_NOACTIVATE|ex,class,windows::core::w!(""),
                WS_POPUP|WS_VISIBLE,-10000,-10000,1920,1080,None,None,instance,None).unwrap();
            let desktop=create(desktop_class,WS_EX_TOOLWINDOW);
            let explorer=create(windows::core::w!("STATIC"),WS_EX_APPWINDOW);
            let island=RECT{left:-10000,top:-10000,right:-9040,bottom:-9900};
            let path=r"C:\Windows\explorer.exe";
            let mut settings=crate::model::Settings::default();
            settings.browser_minimal=true;
            settings.avoid_apps.push((path.into(),"文件资源管理器".into()));
            let last=std::cell::Cell::new(None);
            let poll=|hwnd| avoidance_for_window(hwnd,island,GetCurrentProcessId(),&settings,&last,||Some(path.into()));

            let covering=poll(explorer);
            let desktop_result=poll(desktop);
            let after_desktop=last.get();
            let back_to_explorer=poll(explorer);
            SetWindowPos(explorer,HWND_BOTTOM,-8000,-10000,1920,1080,SWP_NOACTIVATE).unwrap();
            let moved=poll(explorer);
            DestroyWindow(explorer).unwrap();
            DestroyWindow(desktop).unwrap();
            UnregisterClassW(desktop_class,instance).unwrap();

            assert_eq!(covering,Some(true),"文件夹窗口遮住岛仔时应避让");
            assert_eq!(desktop_result,Some(false),"切到桌面时不应触发或沿用资源管理器避让");
            assert_eq!(after_desktop,None,"桌面要清除上一次资源管理器窗口");
            assert_eq!(back_to_explorer,Some(true),"切回实际遮挡的文件夹窗口时应恢复避让");
            assert_eq!(moved,Some(false),"文件夹窗口移开后不应避让");
        }
    }

    #[test]
    fn registered_3ds_max_uses_visible_same_process_windows_for_avoidance() {
        unsafe {
            let create=|x,y,width,height| CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_APPWINDOW,windows::core::w!("STATIC"),
                windows::core::w!(""),WS_POPUP|WS_VISIBLE,x-10000,y-10000,width,height,None,None,None,None).unwrap();
            let island=RECT{left:-10000,top:-10000,right:-9040,bottom:-9900};
            let host=create(0,0,1920,1080);
            let panel=create(600,300,300,200);
            let mut settings=crate::model::Settings::default();
            settings.browser_minimal=true;
            let path=r"D:\Apps\Autodesk\3DSMAX.EXE";
            settings.avoid_apps.push((path.into(),"3ds Max".into()));
            let last=std::cell::Cell::new(None);
            let poll=|path:&str| {
                avoidance_for_window(panel,island,GetCurrentProcessId(),&settings,&last,||Some(path.into()))
            };
            let detached=poll(path);
            let unregistered=poll(r"D:\Other\3dsmax.exe");
            let _=ShowWindow(panel,SW_HIDE);
            let hidden_panel=poll(path);
            let _=ShowWindow(panel,SW_SHOWNOACTIVATE);
            SetWindowPos(host,HWND_BOTTOM,-8000,-10000,1920,1080,SWP_NOACTIVATE).unwrap();
            let moved=poll(path);
            SetWindowPos(host,HWND_BOTTOM,-10000,-10000,1920,1080,SWP_NOACTIVATE).unwrap();
            let _=ShowWindow(host,SW_SHOWMINNOACTIVE);
            let minimized=poll(path);
            DestroyWindow(panel).unwrap();
            DestroyWindow(host).unwrap();
            assert_eq!(detached,Some(true),"独立浮窗获得焦点时，仍遮住岛的 Max 窗口应触发避让");
            assert_eq!(hidden_panel,Some(true),"前台浮窗短暂不可用时，仍应检查实际遮住岛的窗口");
            assert_eq!([unregistered,moved,minimized],[Some(false);3]);
        }
    }

    #[test]
    fn registered_app_keeps_avoidance_when_its_plugin_panel_takes_focus() {
        unsafe {
            let create=|x,y,width,height,owner,ex| CreateWindowExW(WS_EX_NOACTIVATE|ex,windows::core::w!("STATIC"),
                windows::core::w!(""),WS_POPUP|WS_VISIBLE,x-10000,y-10000,width,height,owner,None,None,None).unwrap();
            let island=create(0,0,960,100,None,WS_EX_TOOLWINDOW);
            let host=create(0,0,1920,1080,None,WS_EX_APPWINDOW);
            let panel=create(600,300,300,200,Some(&host),WS_EX_TOOLWINDOW);
            let path=std::env::current_exe().unwrap();
            let mut settings=crate::model::Settings::default();
            settings.browser_minimal=true;
            settings.avoid_apps.push((path.to_string_lossy().into_owned(),"测试宿主".into()));
            let last=std::cell::Cell::new(None);
            let mut island_rect=RECT::default();
            GetWindowRect(island,&mut island_rect).unwrap();
            let poll=|window,settings:&crate::model::Settings| {
                let pid=GetCurrentProcessId();
                avoidance_for_window(window,island_rect,pid,settings,&last,||process_image_path(pid))
            };
            let results=[poll(host,&settings),poll(panel,&settings),poll(host,&settings)];
            let detached=create(600,300,300,200,None,WS_EX_TOOLWINDOW);
            let nested=create(700,400,100,100,Some(&panel),WS_EX_TOOLWINDOW);
            assert_eq!(poll(detached,&settings),Some(true),"无 owner 的同进程工具窗沿用刚获得焦点的主窗口");
            assert_eq!(poll(nested,&settings),Some(true),"嵌套插件对话框应找到宿主");
            assert_eq!(avoidance_for_window(panel,island_rect,0,&settings,&last,||None),Some(true),"面板进程不可识别时仍可通过所有者识别宿主");
            let independent=create(600,300,300,200,None,WS_EX_APPWINDOW);
            last.set(None);
            assert_eq!(poll(detached,&settings),Some(false),"两个可见主窗且无法确定宿主时，不借用后台窗口");
            let small=poll(independent,&settings);
            assert_eq!(poll(detached,&settings),Some(false),"当前主窗不遮岛时不能借用同进程另一个大窗");
            SetWindowPos(independent,HWND_BOTTOM,-9700,-9995,96,80,SWP_NOACTIVATE).unwrap();
            assert_eq!(poll(independent,&settings),Some(true),"小窗确实遮住岛时也要避让");
            assert_eq!(poll(host,&settings),Some(true));

            SetWindowPos(host,HWND_BOTTOM,-8000,-10000,1920,1080,SWP_NOACTIVATE).unwrap();
            let other_screen=[poll(host,&settings),poll(panel,&settings)];
            SetWindowPos(panel,HWND_TOP,-9700,-9995,96,80,SWP_NOACTIVATE).unwrap();
            assert_eq!(poll(panel,&settings),Some(true),"宿主在副屏时，浮窗自身遮住岛也应避让");
            SetWindowPos(panel,HWND_TOP,-9400,-9700,300,200,SWP_NOACTIVATE).unwrap();
            SetWindowPos(host,HWND_BOTTOM,-10000,-10000,1920,1080,SWP_NOACTIVATE).unwrap();
            let _=ShowWindow(host,SW_SHOWMINNOACTIVE);
            assert!(IsIconic(host).as_bool());
            let minimized=poll(host,&settings);
            let minimized_owner=poll(panel,&settings);
            let _=ShowWindow(host,SW_SHOWNOACTIVATE);
            let _=ShowWindow(panel,SW_HIDE);
            let hidden_panel=poll(panel,&settings);
            let hidden_panel_with_unknown_process=avoidance_for_window(panel,island_rect,0,&settings,&last,||None);
            let _=ShowWindow(detached,SW_HIDE);
            let hidden_tool=poll(detached,&settings);
            let _=ShowWindow(independent,SW_HIDE);
            let hidden_independent=poll(independent,&settings);
            let _=ShowWindow(host,SW_HIDE);
            let hidden_host=poll(panel,&settings);
            let _=ShowWindow(host,SW_SHOWNOACTIVATE);
            let _=ShowWindow(panel,SW_SHOWNOACTIVATE);
            settings.browser_minimal=false;
            let disabled=poll(panel,&settings);
            settings.browser_minimal=true;
            settings.avoid_apps.clear();
            let removed=poll(panel,&settings);
            DestroyWindow(detached).unwrap();
            DestroyWindow(independent).unwrap();
            DestroyWindow(host).unwrap();
            DestroyWindow(island).unwrap();
            assert_eq!(results,[Some(true);3],"焦点从宿主切到中央插件浮窗再切回时应持续避让");
            assert_eq!(small,Some(false),"同进程的独立小窗只检查自己的位置");
            assert_eq!(other_screen,[Some(false);2],"主窗口移到副屏后，浮窗也应停止避让");
            assert_eq!([hidden_panel,hidden_panel_with_unknown_process,hidden_tool],[Some(true);3],"前台浮窗不可见时仍应检查已识别的宿主");
            assert_eq!([minimized,minimized_owner,hidden_host,hidden_independent],[Some(false);4],"宿主收起或隐藏时结束避让，独立小窗也不能借用后台窗口");
            assert_eq!((disabled,removed),(Some(false),Some(false)));
        }
    }

    #[test]
    fn browser_popup_follows_its_owner_when_browser_avoidance_is_enabled() {
        unsafe {
            let create=|x,y,width,height,owner| CreateWindowExW(WS_EX_NOACTIVATE,windows::core::w!("STATIC"),
                windows::core::w!(""),WS_POPUP|WS_VISIBLE,x-10000,y-10000,width,height,owner,None,None,None).unwrap();
            let island=RECT{left:-10000,top:-10000,right:-9040,bottom:-9900};
            let host=create(0,0,1920,1080,None);
            let panel=create(600,300,300,200,Some(&host));
            let _=ShowWindow(panel,SW_HIDE);
            let mut settings=crate::model::Settings::default();
            settings.browser_minimal=true;
            let last=std::cell::Cell::new(None);
            let poll=|settings:&crate::model::Settings| {
                avoidance_for_window(panel,island,GetCurrentProcessId(),settings,&last,||Some(r"D:\Apps\chrome.exe".into()))
            };
            let enabled=poll(&settings);
            settings.avoid_browsers=false;
            let disabled=poll(&settings);
            DestroyWindow(host).unwrap();
            assert_eq!((enabled,disabled),(Some(true),Some(false)));
        }
    }

    #[test]
    fn avoidance_respects_master_browser_switch_and_custom_app_identity() {
        let mut settings=crate::model::Settings::default();
        settings.avoid_apps=vec![(r"D:\Apps\Editor.exe".into(),"编辑器".into())];
        assert!(!avoidance_matches(r"D:\Apps\Editor.exe",&settings));
        settings.browser_minimal=true;
        assert!(avoidance_matches(r"D:\Quark\quark.exe",&settings));
        assert!(avoidance_matches(r"d:\apps\EDITOR.EXE",&settings));
        assert!(!avoidance_matches(r"C:\Other\Editor.exe",&settings));
        settings.avoid_browsers=false;
        assert!(!avoidance_matches(r"D:\Quark\quark.exe",&settings));
        assert!(avoidance_matches(r"D:\Apps\Editor.exe",&settings));
        settings.avoid_apps.clear();
        assert!(!avoidance_matches(r"D:\Apps\Editor.exe",&settings));
    }
    #[test]
    fn avoidance_window_list_excludes_this_process_and_deduplicates_apps() {
        let entries=avoidance_windows().unwrap();
        let current=std::env::current_exe().unwrap().to_string_lossy().into_owned();
        for (index,app) in entries.iter().enumerate() {
            assert!(!crate::avoidance::same_app(&app.path,&current));
            assert!(!app.name.is_empty() && !app.title.is_empty());
            assert!(!entries[..index].iter().any(|previous|crate::avoidance::same_app(&previous.path,&app.path)));
        }
        let notepad=std::path::Path::new(r"C:\Windows\System32\notepad.exe");
        if notepad.exists(){assert!(executable_description(notepad.to_str().unwrap()).is_some());}
    }
}

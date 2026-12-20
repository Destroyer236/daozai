//! 任务栏停靠：岛仔仍是自己的置顶窗口，收起时落在任务栏的空位里，展开时停在任务栏上沿。
//!
//! 空位按任务栏按钮的真实位置计算。Windows 11 的任务栏按钮由 XAML 绘制，传统子窗口
//! （如 `MSTaskSwWClass`）的坐标与画面不一致，只能通过无障碍接口读取。

use crate::display_layout::{Bounds, ISLAND_HALF_EXTENT};
use crate::model::TaskbarSpot;

/// 与相邻按钮、屏幕边缘的间隔（未缩放的逻辑点）。
const BUTTON_GAP: f32 = 8.0;
const EDGE_GAP: f32 = 12.0;
/// 放得下一个常驻组件的最小空位。
const MIN_WIDTH: f32 = 76.0;
/// 另一处空位宽出这么多才搬过去，图标增减时不来回跳。
const MOVE_RATIO: f32 = 1.35;

/// 任务栏里可用的一段空位，物理像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// 所在任务栏的窗口句柄和可见范围。
    pub window: isize,
    pub bar: Bounds,
    pub left: i32,
    pub right: i32,
    /// 靠右端对齐（贴着托盘）；否则靠左端对齐。
    pub anchor_right: bool,
    /// 任务栏是浅色。
    pub light: bool,
    /// 拖到任务栏时，落在这条横坐标左边放左侧，右边放托盘旁。
    pub split: i32,
}

impl Slot {
    pub fn height(&self) -> i32 { self.bar.bottom - self.bar.top }
}

/// 换算到画布逻辑点的空位。横向以画布中线为原点，画布底边就是任务栏底边。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lane {
    pub height: f32,
    pub left: f32,
    pub width: f32,
    pub anchor_right: bool,
    /// 画布中线（也是展开面板的中心）的物理横坐标。
    pub center: i32,
}

impl Lane {
    pub fn new(slot: &Slot, screen: Bounds, ppp: f32) -> Option<Self> {
        if !ppp.is_finite() || ppp <= 0.0 || slot.right <= slot.left || slot.height() <= 0 { return None; }
        // 展开面板与胶囊同侧对齐，再收回屏幕内。
        let half = crate::app::PW / 2.0 * ppp;
        let center = if slot.anchor_right { slot.right as f32 - half } else { slot.left as f32 + half };
        let reserve = ISLAND_HALF_EXTENT * ppp;
        let (low, high) = (screen.left as f32 + reserve, screen.right as f32 - reserve);
        let center = if low <= high { center.clamp(low, high) } else { (screen.left + screen.right) as f32 / 2.0 }.round();
        Some(Self {
            height: slot.height() as f32 / ppp,
            left: (slot.left as f32 - center) / ppp,
            width: (slot.right - slot.left) as f32 / ppp,
            anchor_right: slot.anchor_right,
            center: center as i32,
        })
    }

    /// 宽 `width` 的岛体中心相对画布中线的位置。
    pub fn body_center(&self, width: f32) -> f32 {
        if self.anchor_right { self.left + self.width - width / 2.0 } else { self.left + width / 2.0 }
    }
}

/// 从已占用的横向区间里挑一段空位。`scale` 是系统缩放（不含岛体大小）。
#[cfg(any(windows, test))]
fn free_slot(window: isize, bar: Bounds, occupied: &[(i32, i32)], scale: f32, spot: TaskbarSpot, previous: Option<Slot>) -> Option<Slot> {
    let px = |v: f32| (v * scale).round() as i32;
    let mut occupied: Vec<_> = occupied.iter().map(|&(l, r)| (l.max(bar.left), r.min(bar.right))).filter(|(l, r)| r > l).collect();
    // 没有读到任何按钮说明任务栏还没准备好，不能当成整条空着。
    if occupied.is_empty() { return None; }
    occupied.sort_unstable();
    let mut slots = Vec::new();
    let mut from = bar.left;
    for (left, right) in occupied.into_iter().chain([(bar.right, bar.right)]) {
        if left > from {
            let slot = Slot {
                window, bar, light: false, split: 0, anchor_right: from != bar.left,
                left: from + px(if from == bar.left { EDGE_GAP } else { BUTTON_GAP }),
                right: left - px(if left == bar.right { EDGE_GAP } else { BUTTON_GAP }),
            };
            if slot.right - slot.left >= px(MIN_WIDTH) { slots.push(slot); }
        }
        from = from.max(right);
    }
    let width = |slot: &Slot| slot.right - slot.left;
    let (first, last) = (*slots.first()?, *slots.last()?);
    let split = if slots.len() > 1 { (first.right + last.left) / 2 } else { (bar.left + bar.right) / 2 };
    for slot in &mut slots { slot.split = split; }
    match spot {
        TaskbarSpot::Left => return slots.first().copied(),
        TaskbarSpot::Tray => return slots.last().copied(),
        TaskbarSpot::Auto => {}
    }
    let best = slots.iter().copied().max_by_key(width)?;
    let kept = previous.filter(|old| old.window == window && old.bar == bar).and_then(|old| {
        slots.iter().copied().filter(|slot| slot.left < old.right && slot.right > old.left && slot.anchor_right == old.anchor_right)
            .max_by_key(width)
    });
    Some(kept.filter(|slot| width(slot) as f32 * MOVE_RATIO >= width(&best) as f32).unwrap_or(best))
}

#[cfg(windows)]
pub use watch::Watch;

#[cfg(windows)]
mod watch {
    use super::*;
    use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};
    use std::time::Duration;
    use windows::core::{w, Interface, PCWSTR};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const TICK: Duration = Duration::from_millis(100);
    /// 每隔多少个周期重新读一次按钮位置。
    const SCAN_TICKS: u32 = 10;

    #[derive(Clone, Copy, PartialEq)]
    struct Target { screen: Bounds, work: Bounds, scale: f32, island: isize, spot: TaskbarSpot }

    #[derive(Default)]
    struct Shared { stop: AtomicBool, paused: AtomicBool, target: Mutex<Option<Target>>, slot: Mutex<Option<Slot>> }

    /// 后台读取任务栏空位，并在任务栏盖到岛仔上面时唤醒界面。
    pub struct Watch { shared: Arc<Shared> }

    impl Watch {
        pub fn start(wake: impl Fn() + Send + 'static) -> Self {
            let shared = Arc::new(Shared::default());
            let state = shared.clone();
            let _ = std::thread::Builder::new().name("daozai-taskbar-lane".into()).spawn(move || unsafe { run(&state, wake) });
            Self { shared }
        }

        /// 更新所在屏幕，返回最近一次读到的空位。
        pub fn slot(&self, display: &crate::display_layout::Display, island: isize, spot: TaskbarSpot, paused: bool) -> Option<Slot> {
            self.shared.paused.store(paused, Ordering::Relaxed);
            let target = Target { screen: display.bounds, work: display.work, scale: display.scale(1.0), island, spot };
            *self.shared.target.lock().unwrap_or_else(|e| e.into_inner()) = Some(target);
            self.shared.slot.lock().unwrap_or_else(|e| e.into_inner())
                .filter(|slot| slot.bar.left >= display.bounds.left && slot.bar.right <= display.bounds.right && slot.bar.bottom == display.bounds.bottom)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) { self.shared.stop.store(true, Ordering::Relaxed); }
    }

    unsafe fn run(shared: &Shared, wake: impl Fn()) {
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
        use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() { return; }
        {
            let ui: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok();
            if let Some(timed) = ui.as_ref().and_then(|ui| ui.cast::<IUIAutomation2>().ok()) {
                let _ = timed.SetConnectionTimeout(1500);
                let _ = timed.SetTransactionTimeout(1500);
            }
            let (mut tick, mut failures, mut last_target) = (0u32, 0u32, None);
            while let Some(ui) = ui.as_ref().filter(|_| !shared.stop.load(Ordering::Relaxed)) {
                let target = *shared.target.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(target) = target.filter(|_| !shared.paused.load(Ordering::Relaxed)) {
                    let previous = *shared.slot.lock().unwrap_or_else(|e| e.into_inner());
                    if tick % SCAN_TICKS == 0 || last_target != Some(target) {
                        last_target = Some(target);
                        let read = scan(ui, target, previous);
                        let slot = match read { Scan::Read(slot) => slot, _ => None };
                        failures = if slot.is_some() || matches!(read, Scan::Unreadable) { 0 } else { failures + 1 };
                        // 右键菜单、开始菜单打开时按钮可能读不到，任务栏还在就留在原位。
                        // 任务栏消失或确实没有空位，连续三次才放弃。
                        if slot != previous && (slot.is_some() || failures >= 3) {
                            *shared.slot.lock().unwrap_or_else(|e| e.into_inner()) = slot;
                            wake();
                        }
                    } else if previous.is_some_and(|slot| above(HWND(slot.window as _), HWND(target.island as _))) {
                        wake();
                    }
                }
                tick = tick.wrapping_add(1);
                std::thread::sleep(TICK);
            }
        }
        CoUninitialize();
    }

    unsafe fn window_bounds(hwnd: HWND) -> Option<Bounds> {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        Some(Bounds { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }

    unsafe fn window_pid(hwnd: HWND) -> u32 {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid
    }

    /// 目标屏幕底边的横向任务栏。
    unsafe fn find_bar(target: Target, known: Option<isize>) -> Option<(HWND, Bounds)> {
        let matching = |hwnd: HWND| {
            let mut bar = window_bounds(hwnd).filter(|_| IsWindowVisible(hwnd).as_bool())?;
            let screen = target.screen;
            if bar.left < screen.left || bar.right > screen.right || bar.bottom != screen.bottom
                || bar.right - bar.left <= (bar.bottom - bar.top) * 2 { return None; }
            // 小任务栏的窗口可能高于画面，以工作区让出的高度为准。
            if target.work.bottom > bar.top && target.work.bottom < bar.bottom { bar.top = target.work.bottom; }
            Some((hwnd, bar))
        };
        // 开始菜单打开时任务栏升到更高层，枚举窗口找不到它，先用上次的句柄。
        if let Some(found) = known.and_then(|known| matching(HWND(known as _))) { return Some(found); }
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut previous = HWND::default();
            while let Ok(hwnd) = FindWindowExW(HWND::default(), previous, class, PCWSTR::null()) {
                previous = hwnd;
                if let Some(found) = matching(hwnd) { return Some(found); }
            }
        }
        None
    }

    /// 一次扫描的结果。
    #[derive(Clone, Copy, Debug)]
    enum Scan { Missing, Unreadable, Read(Option<Slot>) }

    /// 系统（含任务栏）是否用浅色。
    unsafe fn light_taskbar() -> bool {
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let (mut value, mut size) = (0u32, 4u32);
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size)).is_ok() && value != 0
    }

    unsafe fn scan(ui: &IUIAutomation, target: Target, previous: Option<Slot>) -> Scan {
        let Some((hwnd, bar)) = find_bar(target, previous.map(|slot| slot.window)) else { return Scan::Missing };
        let Ok(mut occupied) = buttons(ui, hwnd, bar) else { return Scan::Unreadable };
        if occupied.is_empty() { return Scan::Unreadable; }
        if let Some(tray) = FindWindowExW(hwnd, None, w!("TrayNotifyWnd"), PCWSTR::null()).ok().and_then(|tray| window_bounds(tray)) {
            occupied.push((tray.left, tray.right));
        }
        occupied.extend(foreign_children(hwnd));
        let light = light_taskbar();
        Scan::Read(free_slot(hwnd.0 as isize, bar, &occupied, target.scale, target.spot, previous).map(|slot| Slot { light, ..slot }))
    }

    unsafe fn buttons(ui: &IUIAutomation, hwnd: HWND, bar: Bounds) -> windows::core::Result<Vec<(i32, i32)>> {
        // 一次取回全部位置，避免逐个按钮跨进程查询。
        let cache = ui.CreateCacheRequest()?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
        let button = ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(UIA_ButtonControlTypeId.0 as i32))?;
        let items = ui.ElementFromHandle(hwnd)?.FindAllBuildCache(TreeScope_Descendants, &button, &cache)?;
        let mut found = Vec::new();
        for index in 0..items.Length()? {
            let rect = items.GetElement(index)?.CachedBoundingRectangle()?;
            // 弹出的菜单和预览也挂在任务栏下面，只算任务栏范围内的按钮。
            if rect.right > rect.left && rect.top >= bar.top - 2 && rect.bottom <= bar.bottom + 2 && rect.bottom > rect.top { found.push((rect.left, rect.right)); }
        }
        Ok(found)
    }

    /// 其他程序嵌进任务栏的窗口（流量监控、额度显示等）。
    unsafe fn foreign_children(bar: HWND) -> Vec<(i32, i32)> {
        struct Search { pid: u32, found: Vec<(i32, i32)> }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
            let search = &mut *(data.0 as *mut Search);
            if window_pid(hwnd) != search.pid && IsWindowVisible(hwnd).as_bool() {
                if let Some(rect) = window_bounds(hwnd) { search.found.push((rect.left, rect.right)); }
            }
            BOOL(1)
        }
        let mut search = Search { pid: window_pid(bar), found: Vec::new() };
        let _ = EnumChildWindows(bar, Some(visit), LPARAM(&mut search as *mut Search as isize));
        search.found
    }

    #[test]
    #[ignore = "读取本机真实任务栏，手动运行"]
    fn live_taskbar_slot() {
        use windows::Win32::System::Com::*;
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            for display in crate::display_layout::connected() {
                let target = Target { screen: display.bounds, work: display.work, scale: display.scale(1.0), island: 0, spot: TaskbarSpot::Auto };
                let Some((hwnd, bar)) = find_bar(target, None) else { println!("{}：没有底部任务栏", display.label); continue };
                println!("{} {bar:?} 按钮 {:?} 外来 {:?}", display.label, buttons(&ui, hwnd, bar), foreign_children(hwnd));
                let start = std::time::Instant::now();
                for _ in 0..20 { scan(&ui, target, None); }
                println!("空位 {:?}，单次扫描 {:?}", scan(&ui, target, None), start.elapsed() / 20);
            }
        }
    }
}

/// `window` 的实际层级是否在 `island` 之上。
#[cfg(windows)]
pub(crate) fn above(window: windows::Win32::Foundation::HWND, island: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindow, GW_HWNDPREV};
    let mut current = island;
    // 窗口在遍历期间可能重排，限制单次检查的数量。
    for _ in 0..256 {
        match unsafe { GetWindow(current, GW_HWNDPREV) } {
            Ok(previous) if previous == window => return true,
            Ok(previous) if !previous.0.is_null() => current = previous,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Bounds = Bounds { left: 0, top: 1140, right: 1920, bottom: 1200 };

    #[test]
    fn centered_icons_leave_the_left_side_free() {
        let slot = free_slot(1, BAR, &[(630, 1291), (1479, 1920)], 1.25, TaskbarSpot::Auto, None).unwrap();
        assert_eq!((slot.left, slot.right, slot.anchor_right), (15, 620, false));
    }

    #[test]
    fn embedded_tools_and_left_aligned_icons_are_avoided() {
        let slot = free_slot(1, BAR, &[(0, 358), (630, 1291), (1479, 1920)], 1.25, TaskbarSpot::Auto, None).unwrap();
        assert_eq!((slot.left, slot.right, slot.anchor_right), (368, 620, true));
        let slot = free_slot(1, BAR, &[(0, 700), (1479, 1920)], 1.25, TaskbarSpot::Auto, None).unwrap();
        assert_eq!((slot.left, slot.right, slot.anchor_right), (710, 1469, true));
    }

    #[test]
    fn small_changes_keep_the_current_slot() {
        let first = free_slot(1, BAR, &[(400, 1200), (1580, 1920)], 1.0, TaskbarSpot::Auto, None).unwrap();
        assert!(!first.anchor_right);
        let next = free_slot(1, BAR, &[(390, 1110), (1580, 1920)], 1.0, TaskbarSpot::Auto, Some(first)).unwrap();
        assert!(!next.anchor_right, "另一处只宽出一点时不搬家");
        let next = free_slot(1, BAR, &[(200, 1000), (1580, 1920)], 1.0, TaskbarSpot::Auto, Some(next)).unwrap();
        assert!(next.anchor_right, "原空位明显变窄后换到更宽的一处");
    }

    #[test]
    fn chosen_spot_wins_over_the_widest_one() {
        let buttons = [(630, 1200), (1479, 1920)];
        let pick = |spot, previous| free_slot(1, BAR, &buttons, 1.25, spot, previous).unwrap();
        let auto = pick(TaskbarSpot::Auto, None);
        let tray = pick(TaskbarSpot::Tray, Some(auto));
        assert_eq!((auto.left, tray.left, tray.right, tray.anchor_right), (15, 1210, 1469, true));
        assert_eq!(pick(TaskbarSpot::Left, Some(tray)), auto);
        assert!(auto.right < auto.split && auto.split < tray.left, "分界落在图标区：{}", auto.split);
        // 指定的一侧放不下时用剩下的空位。
        let slot = free_slot(1, BAR, &[(0, 700), (1479, 1920)], 1.25, TaskbarSpot::Left, None).unwrap();
        assert_eq!(slot.left, 710);
    }

    #[test]
    fn full_or_unread_taskbars_have_no_slot() {
        assert_eq!(free_slot(1, BAR, &[(0, 1920)], 1.25, TaskbarSpot::Auto, None), None);
        assert_eq!(free_slot(1, BAR, &[], 1.25, TaskbarSpot::Auto, None), None);
        assert_eq!(free_slot(1, BAR, &[(40, 1900)], 1.25, TaskbarSpot::Auto, None), None);
    }

    #[test]
    fn lane_keeps_the_panel_on_screen_and_the_pill_at_its_anchor() {
        let screen = Bounds { top: 0, ..BAR };
        let slot = Slot { window: 1, bar: BAR, left: 15, right: 620, anchor_right: false, light: false, split: 960 };
        let lane = Lane::new(&slot, screen, 1.25).unwrap();
        assert_eq!((lane.center, lane.height), (300, 48.0));
        let left = lane.center as f32 + (lane.body_center(100.0) - 50.0) * 1.25;
        assert!((left - 15.0).abs() < 0.01);
        let slot = Slot { left: 1300, right: 1469, anchor_right: true, ..slot };
        let lane = Lane::new(&slot, screen, 1.25).unwrap();
        let right = lane.center as f32 + (lane.body_center(60.0) + 30.0) * 1.25;
        assert!((right - 1469.0).abs() < 0.01);
    }
}

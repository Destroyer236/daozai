//! 触控兼容层：轻点岛仔显示区域展开岛仔，左右滑动切换功能页，上滑收回。
//!
//! 触摸事件由 winit 转成 `egui::Event::Touch` 送进主循环，这里只读这一串事件：
//! 不额外开线程、不轮询，也不改原有输入路径。手势识别是一段纯逻辑状态机，
//! 判定结果交给 `App`，在下一帧按原有的「悬停展开 / 左右按钮翻页 / 强制收起」路径执行，因此
//! 鼠标、键盘、滚轮和插件的行为都不受影响。窗口外的空白触摸由原生层的短期低开销钩子兜底。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use eframe::egui::{Event, TouchPhase};

/// 手指手势。方向以内容跟随手指为准：手指向左滑动翻到下一页面，向右滑回上一页面。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// 手指刚按下，带着触点坐标。只记录起点，不因按下立即展开，避免按住不放误触。
    Press(f32, f32),
    /// 手指在原地点了一下（没有变成滑动），带着触点坐标。收起时点击岛仔区域展开，展开时用于判断是否点在空白处。
    Tap(f32, f32),
    /// 原生窗口子类直接识别出的轻点（不依赖 egui 触摸事件的坐标/投递）。
    /// 起点已经在原生命中区内校验过，界面直接按点击岛仔区域处理。
    NativeTap,
    /// 手指纵向往上拖：仅展开时由界面收回岛仔；收起状态不再用滑动展开。
    Collapse,
    /// 手指向左滑：下一页面（相当于点击右箭头）。
    NextPage,
    /// 手指向右滑：上一页面（相当于点击左箭头）。
    PrevPage,
}

/// 向上滑收回的位移阈值（逻辑点）：比展开略大，避免点按时的抖动误收回。
const COLLAPSE_DISTANCE: f32 = 24.0;
/// 左右翻页的位移阈值（逻辑点）。
const PAGE_DISTANCE: f32 = 48.0;
/// 翻页允许的纵向偏移（逻辑点）；超过就算斜拖，不翻页。
const PAGE_CROSS_LIMIT: f32 = 32.0;
/// 收回、翻页各自允许的手势时长（秒）：慢慢拖动不触发。
const COLLAPSE_WINDOW: f64 = 1.0;
const PAGE_WINDOW: f64 = 0.8;
/// 点按允许的位移与时长：超过就当成拖动，不算点按（防误触，不乱展开）。
const TAP_SLOP: f32 = 12.0;
const TAP_WINDOW: f64 = 0.35;
/// 判定「系统光标还停在触摸点」的容差（逻辑点）。
const STALE_TOLERANCE: f32 = 3.0;
/// 上一根手指的抬起事件丢失后，超过这个间隔就允许新手势重新开始（毫秒）。
/// 之前是 1500ms，连续尝试滑动时容易被一次丢失的 End 事件长时间挡住。
const STALE_TOUCH_MS: u64 = 200;

/// 纯手势状态机：`begin` 记起点，`feed` 在拖动中判定，`end` 松手收尾。
#[derive(Clone, Copy, Debug, Default)]
pub struct Tracker {
    origin: Option<(f32, f32)>,
    started: f64,
    fired: bool,
}

impl Tracker {
    pub const fn new() -> Self {
        Self { origin: None, started: 0.0, fired: false }
    }

    pub fn begin(&mut self, pos: (f32, f32), now: f64) {
        self.origin = Some(pos);
        self.started = now;
        self.fired = false;
    }

    /// 拖动过程中的判定。一次触摸最多给出一个手势，避免一次滑动连翻几页。
    pub fn feed(&mut self, pos: (f32, f32), now: f64) -> Option<Gesture> {
        let (x0, y0) = self.origin?;
        if self.fired {
            return None;
        }
        let dx = pos.0 - x0;
        let dy = pos.1 - y0;
        let elapsed = now - self.started;
        if -dy >= COLLAPSE_DISTANCE && -dy > dx.abs() * 1.2 && elapsed <= COLLAPSE_WINDOW {
            self.fired = true;
            return Some(Gesture::Collapse);
        }
        if dx.abs() >= PAGE_DISTANCE && dy.abs() <= PAGE_CROSS_LIMIT && elapsed <= PAGE_WINDOW {
            self.fired = true;
            return Some(if dx < 0.0 { Gesture::NextPage } else { Gesture::PrevPage });
        }
        None
    }

    /// 松手时按最终位置补判一次，再清空状态。
    pub fn end(&mut self, pos: (f32, f32), now: f64) -> Option<Gesture> {
        let mut gesture = self.feed(pos, now);
        if gesture.is_none() && !self.fired {
            if let Some((x0, y0)) = self.origin {
                let moved = ((pos.0 - x0).powi(2) + (pos.1 - y0).powi(2)).sqrt();
                if moved <= TAP_SLOP && now - self.started <= TAP_WINDOW {
                    gesture = Some(Gesture::Tap(pos.0, pos.1));
                }
            }
        }
        self.origin = None;
        self.fired = false;
        gesture
    }

    pub fn cancel(&mut self) {
        self.origin = None;
        self.fired = false;
    }

    pub fn active(&self) -> bool {
        self.origin.is_some()
    }
}

/// 正在跟的手指；`u64::MAX` 表示没有。
const NO_TOUCH: u64 = u64::MAX;

static TRACKER: Mutex<Tracker> = Mutex::new(Tracker::new());
static TRACKED: AtomicU64 = AtomicU64::new(NO_TOUCH);
/// 最后一次处理触摸事件的时间（毫秒）。窗口被隐藏等情况会丢掉抬起事件，用它来兜底。
static LAST_MS: AtomicU64 = AtomicU64::new(0);
/// 手指当前位置（窗口逻辑坐标），手指按下时直接当作光标位置。
static POINT_X: AtomicU32 = AtomicU32::new(0);
static POINT_Y: AtomicU32 = AtomicU32::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// 手指抬起后系统光标可能停在触摸点，岛仔会误以为指针还悬停着。
static STALE: AtomicBool = AtomicBool::new(false);
static STALE_X: AtomicU32 = AtomicU32::new(0);
static STALE_Y: AtomicU32 = AtomicU32::new(0);
/// 原生窗口在触摸会话期间监听到岛仔窗口外的点击（屏幕空白处），由界面下一帧消费收起。
static BLANK_TAP: AtomicBool = AtomicBool::new(false);
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn now() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

fn millis(at: f64) -> u64 {
    (at.max(0.0) * 1000.0) as u64
}

/// 处理本帧的触摸事件。返回 `None` 表示这一帧没有触摸，调用方不用做任何事。
pub fn observe_events(events: &[Event]) -> Option<Vec<Gesture>> {
    let mut gestures = Vec::new();
    let mut touched = false;
    for event in events {
        let Event::Touch { id, phase, pos, .. } = event else { continue };
        let id = id.0;
        let at = now();
        let mut tracker = TRACKER.lock().unwrap_or_else(|e| e.into_inner());
        match *phase {
            TouchPhase::Start => {
                // 同时只跟一根手指：其它手指的事件全部忽略。
                let tracked = TRACKED.load(Ordering::Relaxed);
                if tracked != NO_TOUCH && millis(at).saturating_sub(LAST_MS.load(Ordering::Relaxed)) < STALE_TOUCH_MS {
                    continue;
                }
                if tracked != NO_TOUCH {
                    // 上一次触摸没收到抬起（窗口被隐藏、切走），按新手势重新开始。
                    tracker.cancel();
                    ACTIVE.store(false, Ordering::Relaxed);
                }
                touched = true;
                TRACKED.store(id, Ordering::Relaxed);
                LAST_MS.store(millis(at), Ordering::Relaxed);
                tracker.begin((pos.x, pos.y), at);
                gestures.push(Gesture::Press(pos.x, pos.y));
                remember(pos.x, pos.y);
                ACTIVE.store(true, Ordering::Relaxed);
                STALE.store(false, Ordering::Relaxed);
            }
            TouchPhase::Move => {
                if TRACKED.load(Ordering::Relaxed) != id {
                    continue;
                }
                touched = true;
                LAST_MS.store(millis(at), Ordering::Relaxed);
                remember(pos.x, pos.y);
                if let Some(gesture) = tracker.feed((pos.x, pos.y), at) {
                    gestures.push(gesture);
                }
            }
            TouchPhase::End => {
                if TRACKED.load(Ordering::Relaxed) != id {
                    continue;
                }
                touched = true;
                LAST_MS.store(millis(at), Ordering::Relaxed);
                if let Some(gesture) = tracker.end((pos.x, pos.y), at) {
                    gestures.push(gesture);
                }
                finish(pos.x, pos.y);
            }
            TouchPhase::Cancel => {
                if TRACKED.load(Ordering::Relaxed) != id {
                    continue;
                }
                touched = true;
                LAST_MS.store(millis(at), Ordering::Relaxed);
                tracker.cancel();
                finish(pos.x, pos.y);
            }
        }
    }
    touched.then_some(gestures)
}

fn remember(x: f32, y: f32) {
    POINT_X.store(x.to_bits(), Ordering::Relaxed);
    POINT_Y.store(y.to_bits(), Ordering::Relaxed);
}

/// 一次触摸结束：停止跟踪，并记下松手的位置。
fn finish(x: f32, y: f32) {
    TRACKED.store(NO_TOUCH, Ordering::Relaxed);
    remember(x, y);
    ACTIVE.store(false, Ordering::Relaxed);
    STALE_X.store(x.to_bits(), Ordering::Relaxed);
    STALE_Y.store(y.to_bits(), Ordering::Relaxed);
    STALE.store(true, Ordering::Relaxed);
}


/// 手指还按着时的位置（窗口逻辑坐标）。触摸屏没有悬停，用它顶替光标位置。
pub fn cursor_point() -> Option<(f32, f32)> {
    ACTIVE
        .load(Ordering::Relaxed)
        .then(|| (f32::from_bits(POINT_X.load(Ordering::Relaxed)), f32::from_bits(POINT_Y.load(Ordering::Relaxed))))
}

/// 光标是否只是停在刚松手的位置（触摸提升成鼠标后的残留）。
///
/// 真的被鼠标移动过就返回 false 并清掉标记，后面的悬停判定照常进行。
pub fn stale_point(x: f32, y: f32) -> bool {
    if !STALE.load(Ordering::Relaxed) {
        return false;
    }
    let dx = f32::from_bits(STALE_X.load(Ordering::Relaxed)) - x;
    let dy = f32::from_bits(STALE_Y.load(Ordering::Relaxed)) - y;
    if dx.abs() <= STALE_TOLERANCE && dy.abs() <= STALE_TOLERANCE {
        return true;
    }
    STALE.store(false, Ordering::Relaxed);
    false
}

/// 原生低层鼠标钩子在触摸会话期间发现岛仔命中区之外的点击时记录一次空白点击。
pub fn note_blank_tap() {
    BLANK_TAP.store(true, Ordering::Release);
}

/// 取走并清空空白点击标记，界面每帧调用一次。
pub fn take_blank_tap() -> bool {
    BLANK_TAP.swap(false, Ordering::AcqRel)
}

/// 原生窗口子类里 promoted mouse（触摸提升出的鼠标消息）使用的保留 id。
pub const NATIVE_MOUSE_ID: u64 = u64::MAX - 1;
/// 原生触摸消息阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeTouchPhase {
    Start,
    Move,
    End,
    Cancel,
}

/// 原生路径的一路触摸状态机。`WM_TOUCH` 与系统提升出的鼠标消息各自独立一份：
/// 单指触摸会同时产生两路消息，任何一路起点/坐标异常都不能覆盖或阻断另一路
/// （多指触摸通常不会被提升成鼠标，这正是 0.6.81 下双指反而能触发的原因）。
struct NativeSession {
    tracker: Tracker,
    tracked: u64,
    origin_inside: bool,
    last_ms: u64,
}

impl NativeSession {
    const fn new() -> Self {
        Self { tracker: Tracker::new(), tracked: NO_TOUCH, origin_inside: false, last_ms: 0 }
    }

    fn reset(&mut self) {
        self.tracker.cancel();
        self.tracked = NO_TOUCH;
        self.origin_inside = false;
    }
}

/// 上一根手指抬起事件丢失后，超过这个间隔就允许新手势重新开始（毫秒）。
const NATIVE_STALE_MS: u64 = 180;
static NATIVE_TOUCH: Mutex<NativeSession> = Mutex::new(NativeSession::new());
static NATIVE_MOUSE: Mutex<NativeSession> = Mutex::new(NativeSession::new());
static NATIVE_TAP: AtomicBool = AtomicBool::new(false);

/// 原生层直接喂入的触摸轨迹（窗口客户区逻辑坐标，物理像素 / ppp）。
///
/// 与 egui 触摸状态机相互独立：`WM_TOUCH` 用触点 id，触摸提升出的鼠标消息用
/// [`NATIVE_MOUSE_ID`]，两路分别跟踪同一根手指；只要某一路起点 `start_inside`
/// 在岛仔命中区内、抬起时仍是短距离短时间的轻点就置一次 `NativeTap`。
/// 返回 true 表示这次事件新触发了轻点。
pub fn native_touch(id: u64, phase: NativeTouchPhase, x: f32, y: f32, start_inside: bool) -> bool {
    let at = now();
    let now_ms = millis(at);
    let slot = if id == NATIVE_MOUSE_ID { &NATIVE_MOUSE } else { &NATIVE_TOUCH };
    let mut session = slot.lock().unwrap_or_else(|e| e.into_inner());
    match phase {
        NativeTouchPhase::Start => {
            if session.tracked != NO_TOUCH {
                if now_ms.saturating_sub(session.last_ms) < NATIVE_STALE_MS {
                    // 同一路来源同时按下的第二根手指（或系统重复下发）忽略；
                    // 另一路来源有自己独立的状态机，不会互相抢起点。
                    return false;
                }
                // 上一根手指的抬起事件丢了（窗口隐藏、裁切等），按新手势重新开始。
                session.reset();
            }
            session.tracked = id;
            session.last_ms = now_ms;
            session.origin_inside = start_inside;
            session.tracker.begin((x, y), at);
            false
        }
        NativeTouchPhase::Move => {
            if session.tracked != id {
                return false;
            }
            session.last_ms = now_ms;
            // 拖动中只更新轨迹（供上滑/翻页判定标记 fired），不再用滑动展开岛仔。
            let _ = session.tracker.feed((x, y), at);
            false
        }
        NativeTouchPhase::End => {
            if session.tracked != id {
                return false;
            }
            session.last_ms = now_ms;
            let gesture = session.tracker.end((x, y), at);
            let inside = session.origin_inside;
            session.tracked = NO_TOUCH;
            session.origin_inside = false;
            if matches!(gesture, Some(Gesture::Tap(..))) && inside {
                NATIVE_TAP.store(true, Ordering::Release);
                return true;
            }
            false
        }
        NativeTouchPhase::Cancel => {
            if session.tracked != id {
                return false;
            }
            session.reset();
            false
        }
    }
}

/// 取走原生层识别出的轻点，主循环每帧调用一次。
pub fn take_native_tap() -> bool {
    NATIVE_TAP.swap(false, Ordering::AcqRel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downward_drag_no_longer_expands_island() {
        let mut tracker = Tracker::new();
        tracker.begin((100.0, 10.0), 0.0);
        assert_eq!(tracker.feed((100.0, 20.0), 0.04), None, "下滑不再触发任何展开手势");
        assert_eq!(tracker.feed((100.0, 46.0), 0.10), None, "超过旧阈值也不展开");
        assert_eq!(tracker.end((100.0, 80.0), 0.24), None, "松手也不会补发手势");
    }

    #[test]
    fn swiping_up_reports_collapse_for_the_app_to_decide() {
        let mut tracker = Tracker::new();
        tracker.begin((100.0, 60.0), 0.0);
        assert_eq!(tracker.feed((98.0, 44.0), 0.10), None, "上滑不到阈值不触发，避免点按抖动误收回");
        assert_eq!(tracker.feed((98.0, 30.0), 0.12), Some(Gesture::Collapse), "上滑超过阈值交给界面：仅展开时收回");
        assert_eq!(tracker.feed((98.0, 0.0), 0.20), None, "一次触摸只触发一次");
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 90.0), 0.0);
        assert_eq!(tracker.feed((160.0, 60.0), 0.10), None, "斜向拖动不算上滑收回");
    }

    #[test]
    fn horizontal_swipes_step_pages_in_content_direction() {
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 40.0), 0.0);
        assert_eq!(tracker.feed((150.0, 42.0), 0.10), Some(Gesture::NextPage), "向左滑出下一页");
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 40.0), 0.0);
        assert_eq!(tracker.feed((250.0, 40.0), 0.10), Some(Gesture::PrevPage), "向右滑回上一页");
    }

    #[test]
    fn diagonal_and_slow_drags_do_not_switch_pages() {
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 40.0), 0.0);
        assert_eq!(tracker.feed((150.0, 80.0), 0.10), None, "斜向拖动不翻页");
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 40.0), 0.0);
        assert_eq!(tracker.feed((140.0, 40.0), 1.20), None, "慢慢横拖不翻页");
    }

    #[test]
    fn short_still_touch_is_a_tap_for_dismiss() {
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 60.0), 0.0);
        assert_eq!(tracker.end((203.0, 61.5), 0.09), Some(Gesture::Tap(203.0, 61.5)), "轻点只有微小抖动也能识别");
        let mut tracker = Tracker::new();
        tracker.begin((0.0, 0.0), 0.0);
        assert_eq!(tracker.end((0.0, 4.0), 1.20), None, "长按不动不算点按");
        let mut tracker = Tracker::new();
        tracker.begin((0.0, 0.0), 0.0);
        assert_eq!(tracker.end((0.0, 40.0), 1.50), None, "超过一秒的慢拖不展开也不算点按");
        let mut tracker = Tracker::new();
        tracker.begin((0.0, 0.0), 0.0);
        tracker.cancel();
        assert!(!tracker.active());
        assert_eq!(tracker.feed((0.0, 60.0), 0.10), None);
    }

    #[test]
    fn tap_requires_short_time_and_small_motion() {
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 60.0), 0.0);
        assert_eq!(tracker.end((206.0, 66.0), 0.12), Some(Gesture::Tap(206.0, 66.0)), "容差内的小抖动仍算轻点");
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 60.0), 0.0);
        assert_eq!(tracker.end((214.0, 60.0), 0.12), None, "拖动超过点按容差不算轻点");
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 60.0), 0.0);
        assert_eq!(tracker.end((200.0, 62.0), 0.50), None, "长按超过点按时限不算轻点");
        let mut tracker = Tracker::new();
        tracker.begin((200.0, 60.0), 0.0);
        assert_eq!(tracker.feed((200.0, 30.0), 0.05), Some(Gesture::Collapse), "按住后上滑仍是收回，不会补判为轻点");
        assert_eq!(tracker.end((200.0, 30.0), 0.10), None);
    }

    fn reset_native_sessions() {
        for slot in [&NATIVE_TOUCH, &NATIVE_MOUSE] {
            slot.lock().unwrap_or_else(|e| e.into_inner()).reset();
        }
        let _ = take_native_tap();
    }

    #[test]
    fn native_tap_keeps_wm_touch_and_mouse_sessions_independent() {
        // 只重置原生状态，避免影响界面测试使用的 TRACKER / BLANK_TAP。
        reset_native_sessions();
        // 1. 显示区域外起手，轻点不触发。
        assert!(!native_touch(7, NativeTouchPhase::Start, 30.0, 10.0, false));
        assert!(!native_touch(7, NativeTouchPhase::End, 30.0, 10.0, false));
        assert!(!take_native_tap());

        // 2. promoted mouse 的异常起点不能污染 WM_TOUCH 轨迹（单指会同时产生两路消息）。
        assert!(!native_touch(NATIVE_MOUSE_ID, NativeTouchPhase::Start, 10.0, 10.0, false));
        assert!(!native_touch(9, NativeTouchPhase::Start, 200.0, 10.0, true), "WM_TOUCH 自己起手成功");
        assert!(!native_touch(NATIVE_MOUSE_ID, NativeTouchPhase::Move, 10.0, 60.0, false));
        assert!(!native_touch(9, NativeTouchPhase::Move, 202.0, 12.0, true), "移动中不触发轻点");
        assert!(!native_touch(NATIVE_MOUSE_ID, NativeTouchPhase::End, 10.0, 60.0, false));
        assert!(native_touch(9, NativeTouchPhase::End, 203.0, 12.0, true), "WM_TOUCH 独立识别轻点");
        assert!(take_native_tap());
        assert!(!take_native_tap(), "取走一次后不重复触发");

        // 3. 单指 WM_TOUCH 没有中间 Move 时，promoted mouse 单独也能识别轻点。
        reset_native_sessions();
        assert!(!native_touch(10, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(!native_touch(NATIVE_MOUSE_ID, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(native_touch(NATIVE_MOUSE_ID, NativeTouchPhase::End, 202.0, 11.0, true), "触摸提升鼠标的兜底轨迹识别轻点");
        assert!(take_native_tap());
        assert!(native_touch(10, NativeTouchPhase::End, 202.0, 11.0, true), "WM_TOUCH 没有中间 Move 时在抬起也识别轻点");
        let _ = take_native_tap();

        // 4. 同一路来源同时按下的第二根手指忽略；第一根手指仍能正常触发。
        reset_native_sessions();
        assert!(!native_touch(11, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(!native_touch(12, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(!native_touch(12, NativeTouchPhase::End, 200.0, 10.0, true), "第二根手指忽略");
        assert!(native_touch(11, NativeTouchPhase::End, 201.0, 10.0, true), "第一根手指触发轻点");
        assert!(take_native_tap());
        assert!(!native_touch(12, NativeTouchPhase::End, 200.0, 10.0, true));

        // 5. 下滑、横向拖动和超时按住都不触发轻点（滑动展开已彻底移除）。
        reset_native_sessions();
        assert!(!native_touch(13, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(!native_touch(13, NativeTouchPhase::Move, 200.0, 40.0, true));
        assert!(!native_touch(13, NativeTouchPhase::End, 200.0, 40.0, true));
        assert!(!native_touch(14, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(!native_touch(14, NativeTouchPhase::Move, 240.0, 20.0, true));
        assert!(!native_touch(14, NativeTouchPhase::End, 240.0, 20.0, true));
        assert!(!native_touch(15, NativeTouchPhase::Start, 200.0, 10.0, true));
        std::thread::sleep(std::time::Duration::from_millis(370));
        assert!(!native_touch(15, NativeTouchPhase::End, 200.0, 10.0, true), "超过点按时限的长按不算轻点");
        assert!(!take_native_tap());

        // 6. 抬起事件丢失后短时间（不是 1.5 秒）就能开始下一次轻点。
        reset_native_sessions();
        assert!(!native_touch(16, NativeTouchPhase::Start, 200.0, 10.0, true));
        std::thread::sleep(std::time::Duration::from_millis(NATIVE_STALE_MS + 5));
        assert!(!native_touch(17, NativeTouchPhase::Start, 200.0, 10.0, true));
        assert!(native_touch(17, NativeTouchPhase::End, 201.0, 10.0, true), "丢失抬起后新手势可重新开始");
        assert!(take_native_tap());
        reset_native_sessions();
    }

    #[test]
    fn stale_point_only_matches_the_finger_lift() {
        // 直接摆位，不走 `finish`，免得和并行运行的界面测试抢全局状态。
        STALE_X.store(120.0f32.to_bits(), Ordering::Relaxed);
        STALE_Y.store(40.0f32.to_bits(), Ordering::Relaxed);
        STALE.store(true, Ordering::Relaxed);
        assert!(stale_point(121.0, 41.0), "松手后光标停在原处");
        assert!(!stale_point(160.0, 40.0), "光标真的动了就不算残留");
        assert!(!stale_point(120.0, 40.0), "标记用过一次就清掉");
    }
}
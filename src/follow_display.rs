//! 「跟随鼠标」：岛体跟着光标所在的屏幕走。
//!
//! 光标在另一块屏幕停够 [`DWELL`] 才换屏，路过不算。换屏分三段：
//! 先按极简外形收成细线（刘海缩回屏幕边缘，胶囊缩成小胶囊），细线淡出后整窗移到新屏幕，
//! 在新屏幕淡入后再弹回原来的大小。岛展开、拖动、显示通知或正在编辑时不换屏。
//! 光标所在的屏幕被全屏程序占用时，岛体照样换过去，由外壳在那块屏幕上隐藏；
//! 从隐藏的屏幕离开时岛体本来就看不见，跳过停留和收缩，直接在光标所在的屏幕淡入。
//! 停靠边和水平位置沿用设置里的相对值，在新屏幕上落在同一个相对位置。

/// 存进 `display_id` 的取值，表示岛体跟随鼠标所在的屏幕。
pub const FOLLOW_CURSOR: &str = "follow-cursor";
/// 光标在新屏幕停留多久后换屏（秒）。
pub const DWELL: f64 = 0.45;
/// 细线淡出、淡入各用的时间（秒）。
pub const FADE: f64 = 0.09;
/// 收成细线最多等待的时间，弹簧还没停稳也开始淡出（秒）。
pub const SHRINK_LIMIT: f64 = 0.35;
/// 淡入后弹回原大小时使用换屏专用弹簧的时长（秒）。
pub const GROW: f64 = 0.6;

#[derive(Clone, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    /// 正在收成细线；`fading` 是开始淡出的时刻。
    Leaving { to: String, since: f64, fading: Option<f64> },
    /// 已经换到新屏幕，正在淡入。
    Arriving { since: f64 },
}

#[derive(Debug, Default)]
pub struct Follow {
    active: Option<String>,
    candidate: Option<(String, f64)>,
    phase: Phase,
    grown_at: Option<f64>,
}

impl Follow {
    /// 岛体当前所在的屏幕；还没见到光标时为 None。
    pub fn active(&self) -> Option<&str> { self.active.as_deref() }

    /// 拖动岛体换屏时直接改到目标屏幕，并放弃进行中的换屏。
    pub fn set_active(&mut self, id: String) {
        self.active = (!id.is_empty()).then_some(id);
        self.candidate = None;
        self.phase = Phase::Idle;
    }

    /// 收成细线、淡出淡入期间，岛体按极简外形绘制且不响应悬停。
    pub fn minimal(&self) -> bool { self.phase != Phase::Idle }

    /// 岛体整体不透明度。
    pub fn alpha(&self, t: f64) -> f32 {
        let fade = |since: f64| ((t - since) / FADE).clamp(0.0, 1.0) as f32;
        match self.phase {
            Phase::Leaving { fading: Some(since), .. } => 1.0 - fade(since),
            Phase::Arriving { since } => fade(since),
            _ => 1.0,
        }
    }

    /// 刚换到新屏幕，岛体正在弹回原大小。
    pub fn growing(&self, t: f64) -> bool { self.grown_at.is_some_and(|at| t - at < GROW) }

    /// 每帧推进一次。`cursor` 是光标所在的屏幕，`can_leave` 表示岛体处于收起的空闲状态，
    /// `shrunk` 表示外形已经收成细线，`hidden` 表示岛体在当前屏幕被全屏程序隐藏。
    /// 返回值是下一次需要检查的等待秒数，0 表示动画进行中。
    pub fn step(&mut self, cursor: Option<&str>, t: f64, can_leave: bool, shrunk: bool, hidden: bool) -> Option<f64> {
        let Some(active) = self.active.clone() else {
            // 启动或刚开启跟随时直接落在光标所在的屏幕，不播放换屏动画。
            self.active = cursor.map(str::to_owned);
            return None;
        };
        if hidden && !matches!(self.phase, Phase::Arriving { .. }) {
            if let Some(cursor) = cursor.filter(|id| *id != active) {
                self.active = Some(cursor.to_owned());
                self.candidate = None;
                self.phase = Phase::Arriving { since: t };
                return Some(0.0);
            }
        }
        match self.phase.clone() {
            Phase::Idle => {
                let Some(cursor) = cursor.filter(|id| *id != active) else {
                    self.candidate = None;
                    return None;
                };
                let since = match &self.candidate {
                    Some((id, since)) if id == cursor => *since,
                    _ => {
                        self.candidate = Some((cursor.to_owned(), t));
                        t
                    }
                };
                if t < since + DWELL { return Some(since + DWELL - t); }
                // 停够了但岛体正忙，等它收起后的下一帧再走。
                if !can_leave { return None; }
                self.candidate = None;
                self.phase = Phase::Leaving { to: cursor.to_owned(), since: t, fading: None };
                Some(0.0)
            }
            Phase::Leaving { to, since, fading: None } => {
                // 还没开始淡出：光标回到原屏幕、离开所有屏幕或岛体要显示通知时，原地长回去。
                match cursor.filter(|_| can_leave) {
                    Some(cursor) if cursor != active => {
                        let to = if cursor == to { to } else { cursor.to_owned() };
                        let fading = (shrunk || t >= since + SHRINK_LIMIT).then_some(t);
                        self.phase = Phase::Leaving { to, since, fading };
                    }
                    _ => self.phase = Phase::Idle,
                }
                Some(0.0)
            }
            Phase::Leaving { to, fading: Some(fading), .. } => {
                if t >= fading + FADE {
                    self.active = Some(to);
                    self.phase = Phase::Arriving { since: t };
                }
                Some(0.0)
            }
            Phase::Arriving { since } => {
                if t >= since + FADE {
                    self.phase = Phase::Idle;
                    self.grown_at = Some(t);
                }
                Some(0.0)
            }
        }
    }
}

/// 光标换到另一块屏幕时唤醒界面。岛体静止时界面不会逐帧刷新，靠它及时开始计时。
#[cfg(windows)]
pub struct CursorWake {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(windows)]
impl CursorWake {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        use std::sync::atomic::Ordering;
        use windows::Win32::{Foundation::POINT, Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL}, UI::WindowsAndMessaging::GetCursorPos};
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            let mut last = None;
            while !stopped.load(Ordering::Relaxed) {
                let mut point = POINT::default();
                if unsafe { GetCursorPos(&mut point) }.is_ok() {
                    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.0 as isize;
                    if last.is_some_and(|last| last != monitor) { wake(); }
                    last = Some(monitor);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        Self { stop }
    }
}

#[cfg(windows)]
impl Drop for CursorWake {
    fn drop(&mut self) { self.stop.store(true, std::sync::atomic::Ordering::Relaxed); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(on: &str) -> Follow {
        let mut follow = Follow::default();
        follow.step(Some(on), 0.0, true, false, false);
        follow
    }

    /// 从 `t` 开始逐帧推进到换屏完成，返回完成时刻。
    fn run_handoff(follow: &mut Follow, to: &str, mut t: f64) -> f64 {
        while follow.minimal() || follow.active() != Some(to) {
            follow.step(Some(to), t, true, true, false);
            t += 0.01;
            assert!(t < 10.0, "换屏没有结束");
        }
        t
    }

    #[test]
    fn first_cursor_sets_the_display_without_animation() {
        let follow = started("b");
        assert_eq!(follow.active(), Some("b"));
        assert!(!follow.minimal());
        assert_eq!(follow.alpha(0.0), 1.0);
    }

    #[test]
    fn passing_through_another_display_does_not_move_the_island() {
        let mut follow = started("a");
        assert!(follow.step(Some("b"), 1.0, true, false, false).is_some_and(|wait| (wait - DWELL).abs() < 1e-9));
        assert!(!follow.minimal());
        assert_eq!(follow.step(Some("a"), 1.0 + DWELL * 0.8, true, false, false), None);
        assert!(follow.step(Some("b"), 1.0 + DWELL * 1.2, true, false, false).is_some_and(|wait| (wait - DWELL).abs() < 1e-9));
        assert!(!follow.minimal());
    }

    #[test]
    fn dwell_then_shrink_fade_move_and_fade_in() {
        let mut follow = started("a");
        follow.step(Some("b"), 1.0, true, false, false);
        follow.step(Some("b"), 1.0 + DWELL, true, false, false);
        assert!(follow.minimal());
        assert_eq!(follow.active(), Some("a"));
        assert_eq!(follow.alpha(1.0 + DWELL), 1.0, "先收成细线，还没淡出");

        let shrunk_at = 1.6;
        follow.step(Some("b"), shrunk_at, true, true, false);
        assert!((follow.alpha(shrunk_at + FADE / 2.0) - 0.5).abs() < 1e-4);
        follow.step(Some("b"), shrunk_at + FADE, true, true, false);
        assert_eq!(follow.active(), Some("b"), "淡出后才换屏");
        assert_eq!(follow.alpha(shrunk_at + FADE), 0.0);

        let arrived = shrunk_at + FADE;
        follow.step(Some("b"), arrived + FADE, true, true, false);
        assert!(!follow.minimal());
        assert_eq!(follow.alpha(arrived + FADE), 1.0);
        assert!(follow.growing(arrived + FADE + GROW / 2.0));
        assert!(!follow.growing(arrived + FADE + GROW));
    }

    #[test]
    fn busy_island_waits_until_it_can_leave() {
        let mut follow = started("a");
        follow.step(Some("b"), 1.0, false, false, false);
        assert_eq!(follow.step(Some("b"), 1.0 + DWELL, false, false, false), None);
        assert!(!follow.minimal());
        follow.step(Some("b"), 5.0, true, false, false);
        assert!(follow.minimal(), "收起后立即出发，不再重新计时");
    }

    #[test]
    fn returning_before_the_fade_grows_back_in_place() {
        let mut follow = started("a");
        follow.step(Some("b"), 1.0, true, false, false);
        follow.step(Some("b"), 1.0 + DWELL, true, false, false);
        follow.step(Some("a"), 1.6, true, false, false);
        assert!(!follow.minimal());
        assert_eq!(follow.active(), Some("a"));
    }

    #[test]
    fn notice_during_the_shrink_cancels_the_move() {
        let mut follow = started("a");
        follow.step(Some("b"), 1.0, true, false, false);
        follow.step(Some("b"), 1.0 + DWELL, true, false, false);
        follow.step(Some("b"), 1.6, false, false, false);
        assert!(!follow.minimal());
        assert_eq!(follow.active(), Some("a"));
    }

    #[test]
    fn slow_shrink_still_fades_after_the_limit_and_follows_a_new_target() {
        let mut follow = started("a");
        follow.step(Some("b"), 1.0, true, false, false);
        let leave = 1.0 + DWELL;
        follow.step(Some("b"), leave, true, false, false);
        follow.step(Some("c"), leave + SHRINK_LIMIT, true, false, false);
        assert!(follow.alpha(leave + SHRINK_LIMIT + FADE / 2.0) < 1.0);
        let done = run_handoff(&mut follow, "c", leave + SHRINK_LIMIT);
        assert_eq!(follow.active(), Some("c"));
        assert!(done - leave < SHRINK_LIMIT + 2.0 * FADE + 0.05);
    }

    #[test]
    fn hidden_island_skips_the_dwell_and_appears_on_the_cursor_display() {
        let mut follow = started("a");
        assert_eq!(follow.step(Some("b"), 1.0, false, false, true), Some(0.0));
        assert_eq!(follow.active(), Some("b"), "原屏隐藏时不等停留，也不在原屏收细线");
        assert_eq!(follow.alpha(1.0), 0.0, "从透明开始在新屏淡入");
        follow.step(Some("b"), 1.0 + FADE, true, false, false);
        assert!(!follow.minimal());
        assert_eq!(follow.alpha(1.0 + FADE), 1.0);
        assert!(follow.growing(1.0 + FADE + GROW / 2.0), "淡入后弹回原大小");
        assert_eq!(follow.step(Some("b"), 3.0, true, false, true), None, "光标就在隐藏的屏幕上时原地不动");
    }

    #[test]
    fn dragging_to_another_display_takes_over() {
        let mut follow = started("a");
        follow.step(Some("b"), 1.0, true, false, false);
        follow.step(Some("b"), 1.0 + DWELL, true, false, false);
        follow.set_active("b".into());
        assert!(!follow.minimal());
        assert_eq!(follow.active(), Some("b"));
        assert_eq!(follow.step(Some("b"), 3.0, true, false, false), None);
    }
}

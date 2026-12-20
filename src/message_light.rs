//! 消息提醒的「沿光」：两束细光从岛体朝屏幕内的一侧中点分开，沿轮廓滑到屏幕边后熄灭。
//!
//! 每条消息只播放一次，没有常驻动画。光带由逐顶点着色的网格构成，不依赖 GPU 模糊；
//! 亮芯画在轮廓内侧，部分显卡会裁掉轮廓外的柔光，裁掉后主体仍然完整。

use crate::{
    anim::{clamp01, lerp, smoothstep},
    extras::{Alert, AlertSource},
    messenger::Messenger,
    model::Dock,
    shape::{self, EdgeMap},
};
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Vec2};
use std::f32::consts::{FRAC_PI_2, PI};

const DURATION: f64 = 1.55;
const START: f32 = 0.08;
const TRAVEL: f32 = 0.95;
const INTENSITY: f32 = 1.35;
/// 上一次亮光后这段时间内再来消息，只轻轻亮一下。
const FOLLOW_UP: f64 = 6.0;
const FOLLOW_UP_STRENGTH: f32 = 0.45;
/// 轮廓外柔光的宽度，窗口区域要为它留出空间。
pub(crate) const REACH: f32 = 15.0;
/// （离轮廓的距离，亮度）：正数在岛外。
const GLOW: [(f32, f32); 9] = [
    (REACH, 0.0), (10.0, 0.05), (6.0, 0.14), (3.0, 0.22), (0.0, 0.28),
    (-1.5, 0.34), (-4.0, 0.19), (-7.0, 0.05), (-9.5, 0.0),
];
const CORE_WIDTH: f32 = 1.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arrival { First, FollowUp }

#[derive(Clone, Copy, Debug)]
struct Play { at: f64, color: [u8; 3], strength: f32 }

#[derive(Debug, Default)]
pub(crate) struct MessageLight {
    play: Option<Play>,
    seen: Option<f64>,
    last: Option<f64>,
}

fn accent(source: Option<Messenger>) -> [u8; 3] {
    match source {
        Some(Messenger::Wechat) => [70, 203, 123],
        Some(Messenger::Qq) => [62, 172, 248],
        Some(Messenger::WeCom) => [54, 140, 246],
        Some(Messenger::Feishu) => [64, 128, 255],
        Some(Messenger::DingTalk) => [40, 158, 255],
        None => [190, 208, 255],
    }
}

fn is_message(alert: &Alert) -> bool {
    match &alert.source {
        AlertSource::Messenger(_) | AlertSource::External(_) | AlertSource::MailCode(..) => true,
        AlertSource::Internal => alert.title == "新邮件",
        #[cfg(windows)]
        AlertSource::Plugin { .. } => false,
    }
}

impl MessageLight {
    /// 把当前横幅记为已处理，它不会触发亮光。
    pub(crate) fn skip(&mut self, at: f64) { self.seen = Some(at); }

    pub(crate) fn stop(&mut self) { self.play = None; }

    /// 新消息横幅出现时亮一次。`allowed` 为假时直接记为已处理，之后不补播。
    pub(crate) fn observe(&mut self, notice: Option<&Alert>, t: f64, allowed: bool) -> Option<Arrival> {
        let notice = notice.filter(|alert| is_message(alert))?;
        if self.seen == Some(notice.at) { return None; }
        self.seen = Some(notice.at);
        if !allowed { return None; }
        let follow_up = self.last.is_some_and(|last| t - last < FOLLOW_UP);
        self.last = Some(t);
        let strength = if follow_up { FOLLOW_UP_STRENGTH } else { 1.0 };
        self.play = Some(Play { at: t, color: accent(notice.messenger()), strength });
        Some(if follow_up { Arrival::FollowUp } else { Arrival::First })
    }

    pub(crate) fn active(&self, t: f64) -> bool {
        self.play.is_some_and(|play| (0.0..DURATION).contains(&(t - play.at)))
    }

    /// `opacity` 在岛体展开时淡出；`moving` 为假时只整体亮起再熄灭。
    pub(crate) fn mesh(&self, t: f64, form: Form, light_skin: bool, opacity: f32, moving: bool, feather: f32) -> Option<Mesh> {
        let play = self.play.filter(|_| self.active(t) && opacity > 0.01)?;
        let mesh = build(&form, play, (t - play.at) as f32, light_skin, opacity, moving, feather);
        // 起亮前和熄灭后可能只剩顶点，没有达到亮度门槛的三角形。
        (!mesh.indices.is_empty()).then_some(mesh)
    }
}

/// 岛体这一帧的外形；`shoulder` 为空表示胶囊。
pub(crate) struct Form {
    pub rect: Rect,
    pub dock: Dock,
    pub radius: f32,
    pub shoulder: Option<(f32, f32)>,
}

struct Edge { pos: Pos2, normal: Vec2, along: f32 }

impl Form {
    /// 贴顶坐标系里的轮廓，按固定间距重新采样。`along` 是到底部中点的带符号路程。
    fn edges(&self) -> (EdgeMap, Rect, Vec<Edge>, f32) {
        let (map, frame) = EdgeMap::of(self.rect, self.dock);
        let corners = match self.shoulder {
            Some((flare, flare_h)) => shape::outline(frame, flare, flare_h, self.radius),
            None => pill_outline(frame, self.radius),
        };
        let mut points: Vec<(Pos2, f32)> = Vec::new();
        let mut length = 0.0;
        for pair in corners.windows(2) {
            let distance = pair[0].distance(pair[1]);
            if distance < 1e-4 { continue; }
            let steps = (distance / 2.0).ceil() as usize;
            for step in 0..steps {
                let k = step as f32 / steps as f32;
                points.push((pair[0].lerp(pair[1], k), length + distance * k));
            }
            length += distance;
        }
        if let Some(&last) = corners.last() { points.push((last, length)); }
        let end = points.len().saturating_sub(1);
        let edges = (0..points.len()).map(|i| {
            let d = (points[(i + 1).min(end)].0 - points[i.saturating_sub(1)].0).normalized();
            Edge { pos: points[i].0, normal: Vec2::new(d.y, -d.x), along: points[i].1 - length * 0.5 }
        }).collect();
        (map, frame, edges, length * 0.5)
    }
}

/// 从顶边中点出发，顺时针绕回顶边中点。
fn pill_outline(rect: Rect, radius: f32) -> Vec<Pos2> {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5).max(0.0);
    let inner = rect.shrink(r);
    let mut points = vec![rect.center_top()];
    for (center, from) in [
        (inner.right_top(), -FRAC_PI_2), (inner.right_bottom(), 0.0),
        (inner.left_bottom(), FRAC_PI_2), (inner.left_top(), PI),
    ] {
        points.extend((0..=12).map(|i| center + Vec2::angled(from + FRAC_PI_2 * i as f32 / 12.0) * r));
    }
    points.push(rect.center_top());
    points
}

fn brightness(t: f32, along: f32, depth: f32, half: f32, moving: bool) -> f32 {
    if !moving {
        return 0.5 * smoothstep(0.0, 0.25, t) * (1.0 - smoothstep(0.5, 1.4, t)) * smoothstep(0.2, 1.0, depth);
    }
    let u = clamp01((t - START) / TRAVEL);
    let eased = if u < 0.5 { 2.0 * u * u } else { 1.0 - 2.0 * (1.0 - u) * (1.0 - u) };
    let behind = eased * (half + 70.0) - along.abs();
    let beam = if behind < 0.0 { (-behind * behind / 190.0).exp() } else { (-behind / 52.0).exp() };
    let beam = beam * smoothstep(START, 0.20, t) * (1.0 - smoothstep(0.95, 1.12, t));
    // 光走过的地方留一层很淡的余光，随后熄灭。
    let rest = 0.2 * smoothstep(0.1, 0.5, t) * (1.0 - smoothstep(0.8, 1.5, t))
        * smoothstep(0.1, 1.0, depth) * smoothstep(0.0, 12.0, behind);
    beam + rest
}

fn build(form: &Form, play: Play, t: f32, light_skin: bool, opacity: f32, moving: bool, feather: f32) -> Mesh {
    let (map, frame, edges, half) = form.edges();
    let power: Vec<f32> = edges.iter().map(|edge| {
        let depth = (edge.pos.y - frame.top()) / frame.height().max(1.0);
        clamp01(brightness(t, edge.along, depth, half, moving) * play.strength * INTENSITY) * opacity
    }).collect();
    let tint = |v: f32, alpha: f32, white: f32| {
        // 浅色岛体上白光看不见，改用略深的来源色。
        let (white, shade) = if light_skin { (0.0, 0.82) } else { (v * v * white, 1.0) };
        // 直接按显示空间预乘。egui 的换算会让低透明度的颜色偏亮，柔光会发白。
        let a = v * alpha;
        let [r, g, b] = play.color.map(|c| (lerp(c as f32 * shade, 255.0, white) * a).round() as u8);
        Color32::from_rgba_premultiplied(r, g, b, (255.0 * a).round() as u8)
    };
    let mut mesh = Mesh::default();
    let mut strip = |rings: &[(f32, f32)], white: f32| {
        let base = mesh.vertices.len() as u32;
        let n = rings.len() as u32;
        for (edge, &v) in edges.iter().zip(&power) {
            // 肩部向内凹，柔光贴近屏幕边时收窄，避免网格自己交叠。
            let room = form.shoulder.map_or(1.0, |(_, flare_h)| clamp01((edge.pos.y - frame.top()) / (flare_h * 2.0).max(0.1)));
            for &(offset, alpha) in rings {
                let offset = if offset > feather { offset * room } else { offset };
                mesh.colored_vertex(map.apply(edge.pos + edge.normal * offset), tint(v, alpha, white));
            }
        }
        for i in 0..edges.len().saturating_sub(1) {
            if power[i] < 0.004 && power[i + 1] < 0.004 { continue; }
            let a = base + i as u32 * n;
            for ring in 0..n - 1 {
                let (p, q) = (a + ring, a + n + ring);
                mesh.add_triangle(p, p + 1, q);
                mesh.add_triangle(q, p + 1, q + 1);
            }
        }
    };
    strip(&GLOW, 0.3);
    strip(&[(feather, 0.0), (0.0, 1.0), (-CORE_WIDTH, 1.0), (-CORE_WIDTH - feather, 0.0)], 0.85);
    mesh
}

/// 光带所在的屏幕范围，用来放宽窗口区域。
pub(crate) fn bounds(rect: Rect) -> Rect { rect.expand(REACH + 6.0) }

pub(crate) fn paint(painter: &egui::Painter, mesh: Mesh) { painter.add(egui::Shape::mesh(mesh)); }

#[cfg(test)]
mod tests {
    use super::*;

    fn form(dock: Dock, pill: bool) -> Form {
        let size = if dock.is_side() { Vec2::new(44.0, 334.0) } else { Vec2::new(334.0, 44.0) };
        Form { rect: Rect::from_min_size(Pos2::new(300.0, 200.0), size), dock, radius: 12.5, shoulder: (!pill).then_some((5.0, 8.0)) }
    }

    #[test]
    fn invisible_frames_never_submit_an_empty_index_buffer() {
        for moving in [false, true] {
            for strength in [1.0, FOLLOW_UP_STRENGTH] {
                let play = Play { at: 0.0, color: accent(Some(Messenger::Wechat)), strength };
                let light = MessageLight { play: Some(play), ..Default::default() };
                for t in [0.0, 0.5, 1.54] {
                    let mesh = light.mesh(t, form(Dock::Top, false), false, 1.0, moving, 1.0);
                    if t == 0.5 {
                        assert!(!mesh.unwrap().indices.is_empty());
                    } else {
                        assert!(mesh.is_none(), "不可见帧仍提交网格，t={t}，移动={moving}");
                    }
                }
            }
        }
    }

    #[test]
    fn beam_starts_at_the_center_and_reaches_the_screen_edge() {
        let at = |t, along| brightness(t, along, 1.0, 200.0, true);
        assert!(at(0.22, 0.0) > 0.5 && at(0.22, 150.0) < 0.05);
        assert!(at(0.85, 190.0) > 0.5 && at(0.85, 0.0) < 0.3);
        assert_eq!(at(0.0, 0.0), 0.0);
        for along in [0.0, 100.0, 200.0] { assert!(at(DURATION as f32, along) < 0.001, "结束时必须完全熄灭"); }
    }

    #[test]
    fn light_is_symmetric_and_stays_within_reach_for_every_dock() {
        let play = Play { at: 0.0, color: accent(Some(Messenger::Wechat)), strength: 1.0 };
        for dock in [Dock::Top, Dock::Bottom, Dock::Left, Dock::Right] {
            for pill in [false, true] {
                let form = form(dock, pill);
                let (_, _, edges, half) = form.edges();
                assert!((edges[0].along + half).abs() < 0.01 && (edges.last().unwrap().along - half).abs() < 0.01);
                let mesh = build(&form, play, 0.5, false, 1.0, true, 0.8);
                assert!(mesh.is_valid() && !mesh.indices.is_empty());
                let limit = bounds(form.rect);
                assert!(mesh.vertices.iter().all(|v| v.pos.is_finite() && limit.contains(v.pos)), "{dock:?} 胶囊={pill}");
            }
        }
    }

    #[test]
    fn glow_never_folds_over_itself_at_the_shoulders() {
        for (size, shoulder, radius) in [(Vec2::new(334.0, 44.0), (5.0, 8.0), 12.5), (Vec2::new(195.0, 30.0), (5.0, 8.0), 12.5), (Vec2::new(419.0, 140.0), (17.6, 16.0), 33.0)] {
            let form = Form { rect: Rect::from_min_size(Pos2::new(300.0, 0.0), size), dock: Dock::Top, radius, shoulder: Some(shoulder) };
            let mesh = build(&form, Play { at: 0.0, color: accent(None), strength: 1.0 }, 0.85, false, 1.0, true, 0.8);
            for tri in mesh.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[tri[i] as usize].pos);
                let area = (b - a).x * (c - a).y - (b - a).y * (c - a).x;
                // 屏幕外的部分看不见；正常朝向的面积为负。
                if (a.y + b.y + c.y) / 3.0 < 0.0 { continue; }
                assert!(area < 0.5, "网格翻面：{a:?} {b:?} {c:?}，面积 {area}");
            }
        }
    }

    #[test]
    fn bright_core_is_inside_the_island() {
        for dock in [Dock::Top, Dock::Bottom, Dock::Left, Dock::Right] {
            let form = form(dock, true);
            let play = Play { at: 0.0, color: accent(None), strength: 1.0 };
            let mesh = build(&form, play, 0.5, false, 1.0, true, 0.8);
            assert!(mesh.vertices.iter().filter(|v| v.color.a() > 180).count() > 10);
            assert!(mesh.vertices.iter().filter(|v| v.color.a() > 180).all(|v| form.rect.expand(0.01).contains(v.pos)));
        }
    }
}

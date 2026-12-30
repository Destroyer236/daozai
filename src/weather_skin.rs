//! 落雪和细雨皮肤。雪积在下沿、雨落到下沿的水面，岛停靠在哪一边都一样。
//! 雪花和雨丝的位置按窗口坐标计算，岛体只决定露出哪一块，切页变高时不会重新排布。
//! 落雪在显卡可用时由透镜着色器绘制，这里的画法用于其余情况。
use crate::animated_skin::{halo_coverage, shade_body};
use crate::model::{Dock, Skin};
use eframe::egui::{self, pos2, vec2, Color32, Mesh, Pos2, Rect, Vec2};
use std::time::Duration;

/// 雨丝的倾斜程度：每下落一点，向左偏多少。
const SLANT: f32 = 0.17;
/// 天气铺满的范围，比任何停靠位置的画布都大。
const FIELD: Rect = Rect { min: Pos2 { x: -60.0, y: -60.0 }, max: Pos2 { x: 1180.0, y: 960.0 } };
/// 雪天的光：柔和的冷白，来自左上方。
const SUN: [f32; 3] = [0.750, 0.762, 0.783];
const SKY: [f32; 3] = [0.664, 0.753, 0.841];

/// 0 到 1 的随机数。相邻编号的结果互不相关，粒子才不会排成行。
fn noise(seed: u32) -> f32 {
    let mut v = seed.wrapping_add(0x9E37_79B9);
    v = (v ^ (v >> 16)).wrapping_mul(0x85EB_CA6B);
    v = (v ^ (v >> 13)).wrapping_mul(0xC2B2_AE35);
    ((v ^ (v >> 16)) >> 8) as f32 / 16_777_216.0
}

/// 贴着屏幕边缘的岛只有朝内的一侧看得见，光从那一侧进来。
fn sunlight(dock: Dock, pill: bool) -> Vec2 { vec2(-0.629, if dock == Dock::Top && !pill { 0.777 } else { -0.777 }) }

/// 落雪着色器的参数：0 是动画开关，1 由透镜写入，2 选中落雪，其余见着色器。
pub(crate) fn lens_params(motion: bool, dock: Dock, pill: bool) -> [f32; 32] {
    let mut params = [0.0; 32];
    params[0] = f32::from(u8::from(motion));
    params[2] = 1.0;
    let light = sunlight(dock, pill);
    params[3..5].copy_from_slice(&[light.x, light.y]);
    params[5..8].copy_from_slice(&SUN);
    params[8] = match dock { Dock::Top => 0.0, Dock::Bottom => 1.0, _ => 0.5 };
    params[9] = f32::from(u8::from(dock == Dock::Bottom && !pill));
    params[10..13].copy_from_slice(&SKY);
    params
}

/// 雨的刷新间隔：屏幕刷新间隔的整数倍，不低于每秒 60 帧，快屏也不会忽快忽慢。
pub(crate) fn frame_interval(screen: Duration) -> Duration {
    let frames = (Duration::from_nanos(16_900_000).as_secs_f64() / screen.as_secs_f64().max(0.001)).floor().max(1.0);
    screen.mul_f64(frames)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(painter: &egui::Painter, rect: Rect, radius: f32, notch: Option<(Dock, f32, f32)>, skin: Skin, time: f64, brightness: f32, feather: f32) {
    let floor = Floor::new(rect, radius, notch.map(|(dock, ..)| dock));
    // 展开后文字多，天气退到后面一些。
    let quiet = 1.0 - 0.45 * ((rect.height() - 40.0) / 100.0).clamp(0.0, 1.0);
    let mut mesh = Mesh::default();
    if skin == Skin::Snow {
        let toward = sunlight(notch.map_or(Dock::Left, |(dock, ..)| dock), notch.is_none());
        let sway = 0.03 * (time * 0.35).sin() as f32;
        let strength = brightness * if rect.height() > 60.0 { 62.0 } else { 92.0 };
        shade_body(painter, rect, radius, notch, feather, &|x, y| {
            let (u, v) = (x - 0.5 - 0.40 * toward.x - sway, y - 0.5 - 0.62 * toward.y);
            let pool = (-(u * u / 0.075 + v * v / 0.30)).exp();
            let bounce = 0.16 * (-((x - 0.5 + 0.42 * toward.x).powi(2) / 0.03 + (y - 0.5 + 0.55 * toward.y).powi(2) / 0.20)).exp();
            let edge = 0.30 * ((y - 0.5) * toward.y.signum() * 2.0).max(0.0).powi(8);
            let channel = |base: f32, i: usize| (base + 20.0 * SKY[i] * brightness + strength * SUN[i] * (pool + bounce + edge * pool.sqrt())).clamp(0.0, 255.0) as u8;
            Color32::from_rgb(channel(12.0, 0), channel(14.0, 1), channel(20.0, 2))
        });
        snowfall(&mut mesh, rect, radius, time);
        settled_snow(&mut mesh, &floor, brightness.max(0.7));
    } else {
        let mix = |top: [f32; 3], bottom: [f32; 3], t: f32| {
            let channel = |i: usize| (top[i] + (bottom[i] - top[i]) * t).round() as u8;
            Color32::from_rgb(channel(0), channel(1), channel(2))
        };
        shade_body(painter, rect, radius, notch, feather, &|x, y| {
            let haze = 0.12 * ((x * 4.0) - time as f32 * 0.18).sin();
            mix([11.0, 15.0, 22.0], [27.0, 43.0, 58.0], ((y - 0.1) / 0.9 + haze * y).clamp(0.0, 1.0).powf(1.4) * brightness.max(0.6))
        });
        water(&mut mesh, &floor, time, brightness.max(0.6));
        rainfall(&mut mesh, rect, radius, &floor, time, brightness * quiet);
    }
    if !mesh.is_empty() { painter.add(egui::Shape::mesh(mesh)); }
}

fn tint([r, g, b]: [u8; 3], alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// 岛体的下沿。左右圆角处向上收，雪和水面顺着这条线铺开。
struct Floor { left: f32, right: f32, bottom: f32, round_left: f32, round_right: f32 }

impl Floor {
    fn new(rect: Rect, radius: f32, dock: Option<Dock>) -> Self {
        // 贴着屏幕边的那一侧没有圆角。
        let (round_left, round_right) = match dock {
            Some(Dock::Bottom) => (0.0, 0.0),
            Some(Dock::Left) => (0.0, radius),
            Some(Dock::Right) => (radius, 0.0),
            _ => (radius, radius),
        };
        Self { left: rect.left(), right: rect.right(), bottom: rect.bottom(), round_left, round_right }
    }
    fn at(&self, x: f32) -> f32 {
        let lift = |inside: f32, radius: f32| if inside >= radius { 0.0 } else { radius - (radius * radius - (radius - inside.max(0.0)).powi(2)).max(0.0).sqrt() };
        self.bottom - lift(x - self.left, self.round_left).max(lift(self.right - x, self.round_right))
    }
    /// 从左到右逐点给出 `(x, 下沿, 到两端的距离占比)`。
    fn walk(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        let steps = ((self.right - self.left) / 2.0).ceil().max(4.0) as u32;
        (0..=steps).map(move |i| {
            let x = self.left + 0.6 + (self.right - self.left - 1.2) * i as f32 / steps as f32;
            (x, self.at(x) - 0.4)
        })
    }
}

/// 一条横向的带子，每个 x 给出从上到下的若干 `(y, 颜色)`。
fn ribbon<const N: usize>(mesh: &mut Mesh, columns: impl Iterator<Item = (f32, [(f32, Color32); N])>) {
    let base = mesh.vertices.len() as u32;
    let mut count = 0;
    for (x, rows) in columns {
        for (y, color) in rows { mesh.colored_vertex(pos2(x, y), color); }
        if count > 0 {
            for row in 0..N as u32 - 1 {
                let (a, b) = (base + (count - 1) * N as u32 + row, base + count * N as u32 + row);
                mesh.add_triangle(a, a + 1, b);
                mesh.add_triangle(a + 1, b + 1, b);
            }
        }
        count += 1;
    }
}

/// 中心亮、边缘淡出的圆点，近处的雪花因此像是虚焦。
fn soft_dot(mesh: &mut Mesh, center: Pos2, radius: Vec2, core: f32, color: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, color);
    const SIDES: u32 = 12;
    for i in 0..SIDES {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
        mesh.colored_vertex(center + vec2(cos, sin) * radius * core, color);
        mesh.colored_vertex(center + vec2(cos, sin) * radius, Color32::TRANSPARENT);
    }
    for i in 0..SIDES {
        let (a, b) = (base + 1 + i * 2, base + 1 + (i + 1) % SIDES * 2);
        mesh.add_triangle(base, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(a + 1, b + 1, b);
    }
}

/// 第 `index` 个粒子此刻的位置：纵向匀速落下，每落完一次换一个横向位置。
fn falling(seed: u32, speed: f32, time: f64) -> Pos2 {
    let travel = time * f64::from(speed) / f64::from(FIELD.height()) + f64::from(noise(seed));
    let round = travel.floor() as i64 as u32;
    pos2(FIELD.left() + noise(seed ^ round.wrapping_add(1).wrapping_mul(0x9E37_79B1)) * FIELD.width(), FIELD.top() + travel.fract() as f32 * FIELD.height())
}

fn snowfall(mesh: &mut Mesh, rect: Rect, radius: f32, time: f64) {
    for i in 0..(FIELD.area() / 700.0) as u32 {
        let seed = i * 6 + 1301;
        let mut center = falling(seed, 7.0 + 7.0 * noise(seed + 1), time);
        center.x += ((time * 0.6) as f32 + noise(seed + 2) * 6.3).sin() * 4.0;
        if !rect.contains(center) { continue; }
        let size = 0.5 + 0.8 * noise(seed + 4);
        let cover = halo_coverage(rect, radius, center, size + 0.6);
        if cover > 0.05 { soft_dot(mesh, center, Vec2::splat(size + 0.4), 0.5, tint([235, 243, 255], 0.5 * cover)); }
    }
}

/// 下沿的积雪，两层起伏，后面一层偏蓝。
fn settled_snow(mesh: &mut Mesh, floor: &Floor, tone: f32) {
    // 面板底部有页码点，积雪始终比它矮。
    let thick = ((floor.right - floor.left) * 0.03).clamp(1.6, 3.6);
    for (phase, scale, top, body) in [(0.0, 1.35, 0.34, 0.30), (2.4, 0.95, 0.96, 0.80)] {
        ribbon(mesh, floor.walk().map(|(x, ground)| {
            let u = x - floor.left;
            let wave = 0.5 + 0.30 * (u * 0.047 + phase).sin() + 0.20 * (u * 0.131 + phase * 1.7).sin();
            // 雪面大体是平的，圆角处自然收成一角。
            let surface = floor.bottom - thick * scale * (0.55 + 0.75 * wave);
            let end = ((x - floor.left).min(floor.right - x) / 5.0).clamp(0.0, 1.0);
            let surface = surface.min(ground - 0.9 * thick * end);
            (x, [(surface - 0.7, Color32::TRANSPARENT), (surface, tint([240, 246, 255], top * tone * end)), (ground.max(surface), tint([184, 204, 236], body * tone * end))])
        }));
    }
}

const WATER: f32 = 2.6;
/// 涟漪散开的时长，秒。
const RIPPLE: f32 = 0.5;

fn water(mesh: &mut Mesh, floor: &Floor, time: f64, tone: f32) {
    ribbon(mesh, floor.walk().map(|(x, ground)| {
        let u = f64::from(x - floor.left);
        let wave = (0.6 * (u * 0.09 + time * 1.3).sin() + 0.4 * (u * 0.21 - time * 1.9).sin()) as f32;
        let end = ((x - floor.left).min(floor.right - x) / 14.0).clamp(0.0, 1.0);
        let surface = ground - (WATER + 0.35 * wave) * end;
        let gleam = 0.24 + 0.16 * wave;
        (x, [(surface - 0.8, Color32::TRANSPARENT), (surface, tint([176, 212, 236], gleam * tone * end)), (ground.max(surface), tint([72, 116, 150], 0.20 * tone * end))])
    }));
}

/// 从透明的尾到亮的头，两侧向外淡出。
fn streak(mesh: &mut Mesh, head: Pos2, length: f32, width: f32, color: Color32) {
    let tail = head + vec2(SLANT, -1.0) * length;
    let side = vec2(width, 0.0);
    let base = mesh.vertices.len() as u32;
    for (pos, color) in [(tail, Color32::TRANSPARENT), (head - side, Color32::TRANSPARENT), (head, color), (head + side, Color32::TRANSPARENT), (head + vec2(-SLANT, 1.0) * width, Color32::TRANSPARENT)] { mesh.colored_vertex(pos, color); }
    for [a, b, c] in [[0, 1, 2], [0, 2, 3], [1, 4, 2], [2, 4, 3]] { mesh.add_triangle(base + a, base + b, base + c); }
}

fn rainfall(mesh: &mut Mesh, rect: Rect, radius: f32, floor: &Floor, time: f64, tone: f32) {
    // 每层：一条雨丝占的面积、速度、长度、粗细、亮度。远处的又细又慢，近处两层会溅起水花。
    for (layer, (area, speed, length, width, light)) in [
        (1000.0, 82.0, 9.0, 0.55, 0.30),
        (1500.0, 122.0, 14.0, 0.75, 0.46),
        (2900.0, 168.0, 20.0, 1.0, 0.66),
    ].into_iter().enumerate() {
        for i in 0..(FIELD.area() / area) as u32 {
            let seed = i * 5 + layer as u32 * 70_001 + 53;
            let speed = speed * (0.92 + 0.16 * noise(seed + 1));
            let start = falling(seed, speed, time);
            let head = pos2(start.x - SLANT * start.y, start.y);
            let land_x = start.x - SLANT * rect.bottom();
            if head.y < rect.top() || head.y - rect.bottom() > speed * RIPPLE || head.x.min(land_x) > rect.right() || head.x.max(land_x) < rect.left() { continue; }
            let ground = floor.at(land_x.clamp(rect.left(), rect.right())) - WATER * 0.7;
            if head.y < ground {
                let length = f32::min(length, head.y - rect.top());
                let middle = head + vec2(SLANT, -1.0) * length * 0.4;
                let alpha = light * tone * halo_coverage(rect, radius, middle, width);
                if alpha > 0.015 { streak(mesh, head, length, width, tint([190, 217, 240], alpha)); }
            } else if layer > 0 {
                let age = (head.y - ground) / speed / RIPPLE;
                let margin = (radius * 0.6).max(8.0);
                if age >= 1.0 || land_x < rect.left() + margin || land_x > rect.right() - margin { continue; }
                let near = layer == 2;
                splash(mesh, pos2(land_x, ground), age, if near { 0.95 } else { 0.55 }, tone.max(0.45) * if near { 0.70 } else { 0.38 }, seed);
            }
        }
    }
}

/// 雨滴落到水面：一圈扁的涟漪向外散开，几粒水珠弹起再落下。
fn splash(mesh: &mut Mesh, at: Pos2, age: f32, scale: f32, light: f32, seed: u32) {
    let fade = (1.0 - age).powi(2) * light;
    let reach = vec2(1.0 + 7.0 * age.sqrt(), 0.35 + 1.2 * age.sqrt()) * scale;
    let base = mesh.vertices.len() as u32;
    const SIDES: u32 = 16;
    for i in 0..SIDES {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
        let around = vec2(cos, sin);
        for (grow, alpha) in [(-0.55, 0.0), (0.0, fade), (0.55, 0.0)] { mesh.colored_vertex(at + around * (reach + Vec2::splat(grow)).max(Vec2::ZERO), tint([206, 230, 246], alpha)); }
    }
    for i in 0..SIDES {
        let (a, b) = (base + i * 3, base + (i + 1) % SIDES * 3);
        for row in 0..2 { mesh.add_triangle(a + row, a + row + 1, b + row); mesh.add_triangle(a + row + 1, b + row + 1, b + row); }
    }
    for drop in 0..3 {
        let side = (drop as f32 - 1.0) * 0.8 + noise(seed + 11 + drop) - 0.5;
        let height = (4.5 + 4.0 * noise(seed + 21 + drop)) * scale;
        let pos = at + vec2(side * 6.0 * age * scale, -height * 4.0 * age * (1.0 - age));
        soft_dot(mesh, pos, Vec2::splat(0.95 * scale + 0.25), 0.4, tint([222, 238, 250], light * (1.0 - age)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_follows_the_corners_that_are_actually_round() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(200.0, 100.0));
        let free = Floor::new(rect, 20.0, None);
        assert_eq!((free.at(110.0), free.at(10.0)), (120.0, 100.0));
        let taskbar = Floor::new(rect, 20.0, Some(Dock::Bottom));
        assert_eq!(taskbar.at(10.0), 120.0, "贴着屏幕下边时没有下圆角");
        let left = Floor::new(rect, 20.0, Some(Dock::Left));
        assert!(left.at(10.0) == 120.0 && left.at(210.0) == 100.0);
    }

    #[test]
    fn snow_and_water_rest_on_the_bottom_for_every_dock() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(180.0, 34.0));
        for dock in [None, Some(Dock::Top), Some(Dock::Bottom), Some(Dock::Left), Some(Dock::Right)] {
            let floor = Floor::new(rect, 15.0, dock);
            for snow in [true, false] {
                let mut mesh = Mesh::default();
                if snow { settled_snow(&mut mesh, &floor, 1.0); } else { water(&mut mesh, &floor, 3.0, 1.0); }
                let middle: Vec<_> = mesh.vertices.iter().filter(|v| (60.0..120.0).contains(&v.pos.x) && v.color.a() > 0).collect();
                assert!(!middle.is_empty() && middle.iter().all(|v| v.pos.y > 25.0 && v.pos.y <= 34.0), "{dock:?}");
            }
        }
    }

    #[test]
    fn weather_stays_put_when_the_island_changes_size() {
        let small = Rect::from_min_size(pos2(120.0, 0.0), vec2(419.0, 140.0));
        let tall = Rect::from_min_size(pos2(120.0, 0.0), vec2(419.0, 300.0));
        let points = |rect: Rect, snow: bool, time: f64| {
            let mut mesh = Mesh::default();
            if snow { snowfall(&mut mesh, rect, 26.0, time); } else { rainfall(&mut mesh, rect, 26.0, &Floor::new(rect, 26.0, None), time, 1.0); }
            mesh.vertices.iter().filter(|v| v.color.a() > 0 && v.pos.y < 100.0 && (160.0..500.0).contains(&v.pos.x)).map(|v| (v.pos.x.to_bits(), v.pos.y.to_bits())).collect::<std::collections::BTreeSet<_>>()
        };
        for snow in [true, false] {
            let (before, after) = (points(small, snow, 41.0), points(tall, snow, 41.0));
            assert!(before.len() > 8 && before == after, "{snow} {} {}", before.len(), after.len());
        }
        assert_ne!(points(small, false, 41.0), points(small, false, 41.02));
    }

    #[test]
    fn particles_spread_evenly_over_the_whole_field() {
        for time in [0.0, 7.3, 1200.0, 90_000.0] {
            let mut cells = [[0_u32; 4]; 4];
            for i in 0..1600 {
                let at = falling(i * 6 + 1301, 10.0, time);
                cells[(((at.y - FIELD.top()) / FIELD.height()) * 4.0).min(3.0) as usize][(((at.x - FIELD.left()) / FIELD.width()) * 4.0).min(3.0) as usize] += 1;
            }
            assert!(cells.iter().flatten().all(|count| (60..150).contains(count)), "{time}: {cells:?}");
        }
    }

    #[test]
    fn rain_moves_in_even_steps_on_any_screen() {
        for (hz, expected) in [(60.0, 60.0), (75.0, 75.0), (120.0, 60.0), (144.0, 72.0), (165.0, 82.5), (240.0, 60.0)] {
            let rate = 1.0 / frame_interval(Duration::from_secs_f64(1.0 / hz)).as_secs_f64();
            assert!((rate - expected).abs() < 0.2, "{hz}: {rate}");
        }
        // 每帧移动的距离小于雨丝长度，前后两帧首尾相接。
        assert!(168.0 * 1.08 / 60.0 < 9.0);
    }
}

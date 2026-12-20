//! 音乐歌词条声明式扩展（`music.bar` v1）：主题原生频谱线与收起态快捷切歌控件。
//!
//! 所有图形均以岛仔深色基准色（`theme::WHITE` / `theme::BLUE` / 半透明悬停圆底 /
//! `paint::glass_disc` / `ControlRole`）绘制，由 `skin_paint::map_color` 与 GPU 材质
//! 管线自动适配经典、奶油、毛玻璃浅/深、悬浮云及液态玻璃。

use crate::paint::{self, Card};
use crate::theme;
use eframe::egui::{self, Color32, Rect};
#[cfg(all(windows, feature = "sdk-material"))]
use crate::material::ControlRole;

/// 频谱显示样式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpectrumStyle {
    #[default]
    Bars,
    Wave,
    Mirror,
    Dots,
}

impl SpectrumStyle {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "bars" => Some(Self::Bars),
            "wave" => Some(Self::Wave),
            "mirror" => Some(Self::Mirror),
            "dots" => Some(Self::Dots),
            _ => None,
        }
    }
}

/// 频谱配色模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpectrumColor {
    #[default]
    Theme,
    Accent,
    Artwork,
    Custom([u8; 3]),
}

/// 收起态快捷切歌模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuickControls {
    Off,
    PrevNext,
    #[default]
    PrevPlayNext,
}

impl QuickControls {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "prev_next" => Some(Self::PrevNext),
            "prev_play_next" => Some(Self::PrevPlayNext),
            _ => None,
        }
    }
}

/// 快捷切歌按钮显示时机。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlsVisibility {
    #[default]
    Always,
    Hover,
}

impl ControlsVisibility {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "always" => Some(Self::Always),
            "hover" => Some(Self::Hover),
            _ => None,
        }
    }
}

/// 解析后的音乐歌词条扩展配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicBarConfig {
    pub style: SpectrumStyle,
    pub color: SpectrumColor,
    pub bars: u8,
    pub controls: QuickControls,
    pub visibility: ControlsVisibility,
}

impl Default for MusicBarConfig {
    fn default() -> Self {
        Self {
            style: SpectrumStyle::Bars,
            color: SpectrumColor::Theme,
            bars: 5,
            controls: QuickControls::PrevPlayNext,
            visibility: ControlsVisibility::Always,
        }
    }
}

/// 收起态歌词条触发的播放控制动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicBarAction {
    Prev,
    Toggle,
    Next,
}

/// 解析 `#RRGGBB` 十六进制颜色。
pub fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let hex = raw.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

impl MusicBarConfig {
    /// 快捷切歌按钮组宽度（逻辑像素）。
    pub fn controls_width(self) -> f32 {
        match self.controls {
            QuickControls::Off => 0.0,
            QuickControls::PrevNext => 38.0,
            QuickControls::PrevPlayNext => 56.0,
        }
    }

    /// 频谱显示区宽度（逻辑像素）。
    pub fn spectrum_width(self) -> f32 {
        let bars = self.bars.clamp(5, 9) as f32;
        match self.style {
            SpectrumStyle::Wave => 28.0,
            SpectrumStyle::Bars | SpectrumStyle::Mirror | SpectrumStyle::Dots => {
                if bars >= 8.0 { 30.0 } else { 24.0 }
            }
        }
    }

    /// 相对原生歌词条（已有约 22px 频谱位）需要额外拓宽的宽度。
    pub fn extra_bar_width(self) -> f32 {
        let spec_extra = (self.spectrum_width() - 22.0).max(0.0);
        match (self.controls, self.visibility) {
            (QuickControls::Off, _) => spec_extra,
            (_, ControlsVisibility::Always) => self.controls_width() + 6.0 + spec_extra,
            (_, ControlsVisibility::Hover) => spec_extra,
        }
    }

    /// 解析当前帧频谱渲染颜色（自动兼容皮肤换色）。
    pub fn resolve_color(self, artwork_tint: Option<Color32>) -> Color32 {
        match self.color {
            SpectrumColor::Theme => theme::WHITE,
            SpectrumColor::Accent => theme::BLUE,
            SpectrumColor::Artwork => artwork_tint.unwrap_or(theme::WHITE),
            SpectrumColor::Custom([r, g, b]) => Color32::from_rgb(r, g, b),
        }
    }
}

/// 绘制多风格频谱线（均使用主题友好矢量原语）。
pub fn draw_spectrum(
    c: &Card,
    cx: f32,
    cy: f32,
    time: f64,
    playing: bool,
    config: MusicBarConfig,
    artwork_tint: Option<Color32>,
) {
    let color = config.resolve_color(artwork_tint);
    let count = config.bars.clamp(5, 9) as usize;
    let width = config.spectrum_width();
    let t = time as f32;

    match config.style {
        SpectrumStyle::Bars => {
            let bar_w = if count >= 8 { 1.55 } else { 1.85 };
            let step = (width - bar_w) / (count.saturating_sub(1).max(1) as f32);
            let start_x = cx - width / 2.0;
            for i in 0..count {
                let u = i as f32 / (count.saturating_sub(1).max(1) as f32);
                let env = 0.62 + 0.38 * (u * std::f32::consts::PI).sin();
                let height = if playing {
                    let p1 = t * (4.8 + i as f32 * 0.65) + i as f32 * 1.45;
                    let p2 = t * (7.3 - i as f32 * 0.42) + i as f32 * 2.1;
                    let amp = (p1.sin() * 0.62 + p2.sin() * 0.38) * 0.5 + 0.5;
                    3.0 + amp * 9.6 * env
                } else {
                    3.0 + 1.2 * env
                };
                let x = start_x + i as f32 * step;
                c.fill(x, cy - height / 2.0, bar_w, height, bar_w / 2.0, color);
            }
        }
        SpectrumStyle::Wave => {
            const SAMPLES: usize = 21;
            let mut primary = [(0.0f32, 0.0f32); SAMPLES];
            let mut ghost = [(0.0f32, 0.0f32); SAMPLES];
            let half = width / 2.0;
            for (idx, (p_slot, g_slot)) in primary.iter_mut().zip(ghost.iter_mut()).enumerate() {
                let u = idx as f32 / ((SAMPLES - 1) as f32);
                let x = cx - half + u * width;
                let window = (u * std::f32::consts::PI).sin().powf(1.35);
                let (y1, y2) = if playing {
                    let freq = 2.4 + (count as f32 - 5.0) * 0.35;
                    let w1 = (u * std::f32::consts::TAU * freq - t * 6.4).sin();
                    let w2 = (u * std::f32::consts::TAU * (freq * 1.65) + t * 4.7).sin();
                    let amp1 = (w1 * 0.72 + w2 * 0.28) * 5.6 * window;
                    let amp2 = ((u * std::f32::consts::TAU * (freq * 0.9) - t * 4.2 + 1.1).sin()) * 4.2 * window;
                    (cy + amp1, cy + amp2)
                } else {
                    (cy, cy)
                };
                *p_slot = (x, y1);
                *g_slot = (x, y2);
            }
            if playing {
                c.path(&ghost, 1.05, paint::alpha(color, 0.36));
            }
            c.path(&primary, 1.5, color);
        }
        SpectrumStyle::Mirror => {
            let needle_w = if count >= 8 { 1.3 } else { 1.45 };
            let step = (width - needle_w) / (count.saturating_sub(1).max(1) as f32);
            let start_x = cx - width / 2.0;
            c.seg((start_x, cy), (start_x + width, cy), 0.9, paint::alpha(color, 0.26));
            for i in 0..count {
                let u = i as f32 / (count.saturating_sub(1).max(1) as f32);
                let env = 0.55 + 0.45 * (u * std::f32::consts::PI).sin();
                let half_h = if playing {
                    let p = t * (5.2 + i as f32 * 0.58) + i as f32 * 1.35;
                    let amp = p.sin() * 0.5 + 0.5;
                    1.6 + amp * 5.2 * env
                } else {
                    1.6
                };
                let x = start_x + i as f32 * step;
                c.fill(x, cy - half_h, needle_w, half_h * 2.0, needle_w / 2.0, color);
            }
        }
        SpectrumStyle::Dots => {
            let radius = if count >= 8 { 1.35 } else { 1.5 };
            let step = (width - radius * 2.0) / (count.saturating_sub(1).max(1) as f32);
            let start_x = cx - width / 2.0 + radius;
            for i in 0..count {
                let u = i as f32 / (count.saturating_sub(1).max(1) as f32);
                let env = 0.60 + 0.40 * (u * std::f32::consts::PI).sin();
                let dy = if playing {
                    let p = t * 5.6 - i as f32 * 0.85;
                    p.sin() * 4.4 * env
                } else {
                    0.0
                };
                let x = start_x + i as f32 * step;
                if playing && dy.abs() > 0.6 {
                    c.seg((x, cy), (x, cy + dy), 1.0, paint::alpha(color, 0.24));
                }
                c.circle(x, cy + dy, radius, color);
            }
        }
    }
}

/// 绘制紧凑型主题原生快捷切歌按钮（风格与展开音乐页 `pages.rs` 保持同源）。
///
/// 返回 `(触发的动作, 按钮组屏幕热区)`，调用方将热区登记进防误展开列表。
#[allow(clippy::too_many_arguments)]
pub fn draw_quick_controls(
    c: &Card,
    left_x: f32,
    cy: f32,
    mode: QuickControls,
    playing: bool,
    playing_t: f32,
    glassy: bool,
    glass_gpu: bool,
    glass_scale: impl Fn(&egui::Response, f32) -> f32,
) -> (Option<MusicBarAction>, Rect) {
    let mut action = None;
    let total_w = match mode {
        QuickControls::Off => return (None, Rect::NOTHING),
        QuickControls::PrevNext => 38.0,
        QuickControls::PrevPlayNext => 56.0,
    };
    let zone = c.rect(left_x - 2.0, cy - 12.0, total_w + 4.0, 24.0);
    let ic = theme::WHITE;
    let radius = if glassy { 8.5 } else { 9.0 };

    let draw_btn = |x: f32,
                    id: &str,
                    tip: &str,
                    #[cfg(all(windows, feature = "sdk-material"))] role: ControlRole|
     -> (egui::Response, Card<'_>) {
        let response = c
            .hit(x - 9.0, cy - 11.0, 18.0, 22.0, id)
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let (hover, pressed) = c.hover_t(&response);
        #[cfg(all(windows, feature = "sdk-material"))]
        if !glassy || glass_gpu {
            c.material_circle_with_role(&response, x, cy, radius, role);
        }
        let scale = if glassy {
            glass_scale(&response, pressed)
        } else {
            1.0 - 0.1 * pressed
        };
        let card = c.scaled(x, cy, scale);
        if glassy && !glass_gpu {
            paint::glass_disc(&card, x, cy, radius, 0.14 + hover * 0.68);
        } else if hover > 0.01 {
            let from = glass_gpu.then(|| paint::chrome_mark(c));
            c.faded(hover)
                .circle(x, cy, radius, Color32::from_white_alpha(if glass_gpu { 16 } else { 22 }));
            if let Some(from) = from {
                paint::chrome_since(c, from);
            }
        }
        (response, card)
    };

    match mode {
        QuickControls::Off => {}
        QuickControls::PrevNext => {
            let prev_x = left_x + 9.0;
            let next_x = left_x + 29.0;
            let (prev_r, prev_c) = draw_btn(
                prev_x,
                "lyric-bar-prev",
                crate::tr!("上一首", "Previous"),
                #[cfg(all(windows, feature = "sdk-material"))]
                ControlRole::Prev,
            );
            paint::skip(&prev_c.scaled(prev_x, cy, 0.58), prev_x, cy, -1.0, ic);
            if prev_r.clicked() {
                action = Some(MusicBarAction::Prev);
            }

            let (next_r, next_c) = draw_btn(
                next_x,
                "lyric-bar-next",
                crate::tr!("下一首", "Next"),
                #[cfg(all(windows, feature = "sdk-material"))]
                ControlRole::Next,
            );
            paint::skip(&next_c.scaled(next_x, cy, 0.58), next_x, cy, 1.0, ic);
            if next_r.clicked() {
                action = Some(MusicBarAction::Next);
            }
        }
        QuickControls::PrevPlayNext => {
            let prev_x = left_x + 9.0;
            let play_x = left_x + 28.0;
            let next_x = left_x + 47.0;

            let (prev_r, prev_c) = draw_btn(
                prev_x,
                "lyric-bar-prev",
                crate::tr!("上一首", "Previous"),
                #[cfg(all(windows, feature = "sdk-material"))]
                ControlRole::Prev,
            );
            paint::skip(&prev_c.scaled(prev_x, cy, 0.56), prev_x, cy, -1.0, ic);
            if prev_r.clicked() {
                action = Some(MusicBarAction::Prev);
            }

            let play_tip = if playing {
                crate::tr!("暂停", "Pause")
            } else {
                crate::tr!("播放", "Play")
            };
            let (play_r, play_c) = draw_btn(
                play_x,
                "lyric-bar-play",
                play_tip,
                #[cfg(all(windows, feature = "sdk-material"))]
                ControlRole::Play,
            );
            paint::play_pause(&play_c, play_x, cy, if glassy { 8.6 } else { 9.4 }, playing_t, ic);
            if play_r.clicked() {
                action = Some(MusicBarAction::Toggle);
            }

            let (next_r, next_c) = draw_btn(
                next_x,
                "lyric-bar-next",
                crate::tr!("下一首", "Next"),
                #[cfg(all(windows, feature = "sdk-material"))]
                ControlRole::Next,
            );
            paint::skip(&next_c.scaled(next_x, cy, 0.56), next_x, cy, 1.0, ic);
            if next_r.clicked() {
                action = Some(MusicBarAction::Next);
            }
        }
    }

    (action, zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_rgb_parser_accepts_valid_and_rejects_malformed() {
        assert_eq!(parse_hex_rgb("#3EACFA"), Some([0x3E, 0xAC, 0xFA]));
        assert_eq!(parse_hex_rgb("#00ff10"), Some([0x00, 0xFF, 0x10]));
        assert_eq!(parse_hex_rgb("3EACFA"), None);
        assert_eq!(parse_hex_rgb("#3EAC"), None);
        assert_eq!(parse_hex_rgb("#GGGGGG"), None);
    }

    #[test]
    fn width_calculations_respect_mode_and_visibility() {
        let always = MusicBarConfig {
            style: SpectrumStyle::Wave,
            color: SpectrumColor::Accent,
            bars: 7,
            controls: QuickControls::PrevPlayNext,
            visibility: ControlsVisibility::Always,
        };
        assert_eq!(always.controls_width(), 56.0);
        assert_eq!(always.spectrum_width(), 28.0);
        assert_eq!(always.extra_bar_width(), 68.0);

        let hover = MusicBarConfig {
            visibility: ControlsVisibility::Hover,
            ..always
        };
        assert_eq!(hover.extra_bar_width(), 6.0);

        let off = MusicBarConfig {
            controls: QuickControls::Off,
            style: SpectrumStyle::Bars,
            bars: 5,
            ..always
        };
        assert_eq!(off.controls_width(), 0.0);
        assert_eq!(off.extra_bar_width(), 2.0);
    }

    #[test]
    fn resolve_color_follows_theme_accent_artwork_and_custom() {
        let base = MusicBarConfig::default();
        assert_eq!(base.resolve_color(None), theme::WHITE);
        assert_eq!(
            MusicBarConfig { color: SpectrumColor::Accent, ..base }.resolve_color(None),
            theme::BLUE
        );
        let cover = Color32::from_rgb(220, 120, 90);
        assert_eq!(
            MusicBarConfig { color: SpectrumColor::Artwork, ..base }.resolve_color(Some(cover)),
            cover
        );
        assert_eq!(
            MusicBarConfig { color: SpectrumColor::Artwork, ..base }.resolve_color(None),
            theme::WHITE
        );
        assert_eq!(
            MusicBarConfig { color: SpectrumColor::Custom([10, 20, 30]), ..base }.resolve_color(None),
            Color32::from_rgb(10, 20, 30)
        );
    }

    #[test]
    fn draw_all_spectrum_styles_and_controls_smoke() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let card = Card::new(ui, egui::pos2(0.0, 0.0), Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 40.0)));
                for style in [SpectrumStyle::Bars, SpectrumStyle::Wave, SpectrumStyle::Mirror, SpectrumStyle::Dots] {
                    let cfg = MusicBarConfig {
                        style,
                        color: SpectrumColor::Accent,
                        bars: 7,
                        controls: QuickControls::PrevPlayNext,
                        visibility: ControlsVisibility::Always,
                    };
                    draw_spectrum(&card, 200.0, 15.0, 1.25, true, cfg, None);
                    draw_spectrum(&card, 200.0, 15.0, 1.25, false, cfg, None);
                }
                let (act, zone) = draw_quick_controls(&card, 100.0, 15.0, QuickControls::PrevPlayNext, true, 1.0, false, false, |_, _| 1.0);
                assert!(act.is_none());
                assert!(zone.width() > 50.0);
            });
        });
    }
}

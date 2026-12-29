//! 配色只在岛仔界面预览。歌词不进入脚本，应用和撤销由用户确认。
use super::*;
use crate::{
    lyrics::{LyricsLine, TimedSpan},
    lyrics_style::{self, StylePack},
};

use crate::model::Settings;

#[derive(Clone, Copy)]
pub(in crate::sdk_spike::local) struct LyricDisplay {
    collapsed: bool,
    player: bool,
    collapsed_style: bool,
    player_style: bool,
}
impl LyricDisplay {
    pub(in crate::sdk_spike::local) fn current(s: &Settings) -> Self {
        Self {
            collapsed: s.island_lyrics,
            player: s.lyrics_enabled,
            collapsed_style: s.island_lyric_style,
            player_style: s.expanded_lyric_style,
        }
    }
    pub(in crate::sdk_spike::local) fn choose(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(
                &mut self.collapsed,
                crate::tr!("收起时显示歌词", "Collapsed lyrics"),
            );
            ui.checkbox(
                &mut self.player,
                crate::tr!("播放页显示歌词", "Player lyrics"),
            );
        });
    }
    pub(in crate::sdk_spike::local) fn write(self, s: &mut Settings, apply: bool) {
        s.island_lyrics = self.collapsed;
        s.lyrics_enabled = self.player;
        s.island_lyric_style = apply || self.collapsed_style;
        s.expanded_lyric_style = apply || self.player_style;
    }
}

pub(super) struct Preview {
    pub(super) plugin_id: String,
    pub(super) created: std::time::Instant,
    revision: u64,
    opened: f64,
    raw: String,
    pack: StylePack,
    expanded: bool,
    display: Option<LyricDisplay>,
    previous: Option<LyricDisplay>,
    error: String,
}

impl Package {
    pub(super) fn legacy_lyrics_editor(&self) -> bool {
        #[cfg(windows)]
        if self.manifest.id == "senyu.lyrics-color" && self.manifest.version == "1.0.0" {
            return market::sha256(self.source.replace("\r\n", "\n").as_bytes())
                == "89cf91f1fcd1917907e5956e793e172ad42f38e2897aa7080d0e26445e53a0a5";
        }
        false
    }

    // 兼容已发布的离线调色器。只替换已知的导出按钮，其他复制操作保持原状。
    pub(in crate::sdk_spike::local) fn adapt_lyrics_editor(
        &self,
        canvas: &mut Canvas,
        status: &mut PluginStatus,
    ) {
        if !self.legacy_lyrics_editor() {
            return;
        }
        // 1.0.0 已实现色值的回车处理，但未返回对应动作，三个输入框因此不可见。
        if status.actions.is_empty() && status.fields.iter().any(|f| f.key == "base") {
            status.actions.push(crate::plugin_status::StatusAction {
                id: "hex".into(),
                label: crate::tr!("使用色值", "Use colors").into(),
                open: None,
                copy: None,
                interaction: None,
            });
        }
        for node in &mut canvas.nodes {
            if let Some(hover) = &mut node.hover {
                for text in &mut hover.details {
                    if text.contains("复制配色 JSON") {
                        *text = crate::tr!(
                            "调色后点「预览并应用」，确认后保存为个人配色。",
                            "Preview and apply to save your colors."
                        )
                        .into();
                    }
                }
            }
            if node.id.as_deref() != Some("copy") {
                continue;
            }
            let Kind::Group { group, .. } = &mut node.kind else {
                continue;
            };
            let Some(Hit::Copy(raw)) = group.first().and_then(|child| child.hit.as_ref()) else {
                continue;
            };
            let Ok(value) = serde_json::from_str(raw) else {
                continue;
            };
            if StylePack::decode(raw).is_err() {
                continue;
            }
            group[0].hit = Some(Hit::Lyrics(value));
            if let Some(hover) = &mut node.hover {
                hover.hint = Some(
                    crate::tr!(
                        "预览双页配色，可撤销或复制",
                        "Preview both styles, undo or copy"
                    )
                    .into(),
                );
            }
            if let Some(Node {
                kind: Kind::Text { text, .. },
                ..
            }) = group.get_mut(1)
            {
                *text = crate::tr!("预览并应用", "Preview and apply").into();
            }
        }
    }
}

pub(in crate::sdk_spike::local) fn preview_line(
    ui: &mut egui::Ui,
    pack: &StylePack,
    expanded: bool,
    sample: Option<(&LyricsLine, f32, f32)>,
) {
    let example;
    let (line, now, end) = if let Some(live) = sample
        .filter(|(l, _, _)| !l.text.is_empty() && l.text.len() <= lyrics_style::STYLED_TEXT_LIMIT)
    {
        live
    } else {
        let text = crate::tr!("在这里预览你的歌词配色", "Preview your lyric colors");
        let Some(mut fallback) = crate::lyrics::from_plain(text).lines.pop() else {
            return;
        };
        fallback.spans = text
            .char_indices()
            .enumerate()
            .map(|(i, (from, ch))| TimedSpan {
                from,
                to: from + ch.len_utf8(),
                start_ms: i as u32 * 280,
                end_ms: (i as u32 + 1) * 280,
            })
            .collect();
        let duration = fallback.spans.len() as f32 * 0.28;
        let cursor = ui.input(|i| i.time as f32) % duration;
        example = fallback;
        (&example, cursor, duration)
    };
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.), egui::Sense::hover());
    let card = Card::new(ui, rect.min, rect);
    card.painter
        .rect_filled(rect, 7., egui::Color32::from_rgb(24, 27, 36));
    let font = egui::FontId::proportional(if expanded { 16. } else { 13. });
    let ink = pack.active.unwrap_or(egui::Color32::WHITE);
    let (mut job, map) =
        lyrics_style::job(&line.text, font.clone(), ink, rect.width() - 12., |s| {
            ui.fonts(|f| f.layout_no_wrap(s.into(), font.clone(), ink).size().x)
        });
    job.wrap.max_rows = 1;
    let galley = ui.fonts(|f| f.layout_job(job));
    let pos = rect.center() - galley.size() * 0.5;
    if let Some(surface) = if expanded {
        &pack.expanded
    } else {
        &pack.island
    } {
        lyrics_style::draw(
            &card, pos, galley, &map, line, now, end, surface, ink, true, true,
        );
    } else {
        card.painter.galley(pos, galley, ink);
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
}

impl LocalPlugins {
    pub(in crate::sdk_spike::local) fn queue_lyrics_preview(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        revision: u64,
        style: &Value,
    ) -> bool {
        let Some(package) = self.records.get(id).and_then(|r| r.package.as_ref()) else {
            return false;
        };
        if !package.manifest.has_capability("lyrics.apply") && !package.legacy_lyrics_editor() {
            return false;
        }
        let raw = style.to_string();
        if raw.len() > 8192 {
            return false;
        }
        let Ok(pack) = StylePack::decode(&raw) else {
            return false;
        };
        self.interactions.lyrics = Some(Preview {
            plugin_id: id.to_owned(),
            revision,
            created: std::time::Instant::now(),
            opened: ctx.input(|i| i.time),
            expanded: pack.island.is_none(),
            pack,
            raw,
            display: None,
            previous: None,
            error: String::new(),
        });
        ctx.request_repaint();
        true
    }

    pub(crate) fn lyrics_preview_pending(&self) -> bool {
        self.interactions.lyrics.is_some()
    }

    pub(crate) fn draw_lyrics_preview(
        &mut self,
        card: &Card,
        id: &str,
        blocked: bool,
        sample: Option<(&LyricsLine, f32, f32)>,
        settings: &mut Settings,
    ) {
        let Some(mut p) = self.interactions.lyrics.take() else {
            return;
        };
        let ctx = card.ui.ctx();
        if blocked
            || p.plugin_id != id
            || p.created.elapsed().as_secs() >= 30
            || !matches!(self.status.get(id), Some(Ok((current, _))) if *current == p.revision)
            || !matches!(
                self.status_page(id),
                Some((_, Some(_), StatusHealth::Ready))
            )
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            return;
        }
        let can_choose = ctx.input(|i| i.time > p.opened);
        let applied = p.previous.is_some();
        let (close, apply, undo) = draw_island_prompt(card, "plugin-lyrics-preview", |ui, _| {
            crate::extras::settings_apply_style(ui);
            ui.spacing_mut().button_padding = egui::vec2(8., 4.);
            ui.horizontal(|ui| {
                ui.strong(if applied {
                    crate::tr!("已应用个人配色", "Applied")
                } else {
                    crate::tr!("歌词预览", "Lyrics preview")
                });
                if p.pack.island.is_some() && p.pack.expanded.is_some() {
                    ui.selectable_value(&mut p.expanded, false, crate::tr!("收起", "Island"));
                    ui.selectable_value(&mut p.expanded, true, crate::tr!("展开", "Expanded"));
                }
            });
            preview_line(ui, &p.pack, p.expanded, sample);
            if !p.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &p.error);
            } else if !applied {
                p.display
                    .get_or_insert_with(|| LyricDisplay::current(settings))
                    .choose(ui);
                ui.small(crate::tr!(
                    "应用后启用个人配色，原样式包保留。",
                    "Apply personal colors and keep the original style."
                ));
            }
            ui.horizontal(|ui| {
                let close = ui
                    .button(if applied {
                        crate::tr!("完成", "Done")
                    } else {
                        crate::tr!("取消", "Cancel")
                    })
                    .clicked();
                let label = if applied {
                    crate::tr!("撤销", "Undo")
                } else {
                    crate::tr!("应用到歌词", "Apply to lyrics")
                };
                let primary =
                    egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                        .fill(egui::Color32::from_rgb(106, 92, 185));
                let confirm = ui.add_enabled(can_choose, primary).clicked();
                if ui.small_button(crate::tr!("复制配色", "Copy")).clicked() {
                    ctx.copy_text(p.raw.clone());
                }
                (close, confirm && !applied, confirm && applied)
            })
            .inner
        })
        .unwrap_or_default();
        if close {
            return;
        }
        if apply || undo {
            let result = if apply {
                self.apply_personal_lyrics(&p.raw)
            } else {
                self.undo_lyrics()
            };
            match result {
                Ok(()) if undo => {
                    if let Some(previous) = p.previous {
                        previous.write(settings, false);
                    }
                    settings.save();
                    ctx.request_repaint();
                    return;
                }
                Ok(()) => {
                    let previous = LyricDisplay::current(settings);
                    p.display.unwrap_or(previous).write(settings, true);
                    p.previous = Some(previous);
                    settings.save();
                    p.error.clear();
                    p.created = std::time::Instant::now();
                }
                Err(e) => p.error = e.to_string(),
            }
            ctx.request_repaint();
        }
        self.interactions.lyrics = Some(p);
    }
}

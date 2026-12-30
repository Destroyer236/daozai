//! 外观包先展示实际资源。切换和撤销只影响用户正在预览的角色或歌词。
use super::super::{
    first_use_health::Phase,
    interactions::lyrics_prompt::{preview_line, LyricDisplay},
    pet_body,
};
use super::*;
use crate::extras::{
    settings_apply_style, settings_hint, settings_modal_frame, settings_modal_title,
};
use crate::model::Settings;

struct Previous {
    enabled: bool,
    selection: Selection,
    pet: bool,
    minimal: bool,
    display: LyricDisplay,
}

pub(in crate::sdk_spike::local) struct Trial {
    id: String,
    version: String,
    kind: Kind,
    previous: Option<Previous>,
    display: Option<LyricDisplay>,
    body: pet_body::Player,
    expressions: crate::pet_expressions::Expressions,
    error: String,
}

impl Trial {
    pub(super) fn apply(&mut self, host: &mut LocalPlugins, settings: &mut Settings) -> Result<()> {
        let record = host.installed(&self.id)?;
        if record.market_revoked
            || record.package.as_ref().unwrap().manifest.version != self.version
        {
            return Err(fail("插件已变更，请重新预览"));
        }
        if host.appearance.unreadable {
            host.reload_appearance()?;
        }
        let previous = Previous {
            enabled: record.enabled,
            selection: host.appearance.clone(),
            pet: settings.pet,
            minimal: settings.minimal,
            display: LyricDisplay::current(settings),
        };
        if !record.enabled {
            host.enable(&self.id, true)?;
        }
        let mut next = host.appearance.clone();
        if self.kind == Kind::Pet {
            next.pet_body = None;
        }
        *next.get(self.kind).unwrap() = Some(self.id.clone());
        if let Err(error) = host.save_appearance(next) {
            if !record.enabled {
                host.enable(&self.id, false)?;
            }
            return Err(error);
        }
        if self.kind == Kind::Lyrics {
            self.display
                .unwrap_or(previous.display)
                .write(settings, true);
        } else {
            settings.pet = true;
            settings.minimal = false;
        }
        self.previous = Some(previous);
        host.health.mark(&self.id, Phase::Ready);
        Ok(())
    }

    pub(super) fn undo(&mut self, host: &mut LocalPlugins, settings: &mut Settings) -> Result<()> {
        let Some(previous) = self.previous.as_ref() else {
            return Ok(());
        };
        let mut selection = host.appearance.clone();
        if self.kind == Kind::Lyrics {
            selection.lyrics = previous.selection.lyrics.clone();
        } else {
            selection.pet_body = previous.selection.pet_body.clone();
            selection.pet = previous.selection.pet.clone();
        }
        host.save_appearance(selection)?;
        if self.kind == Kind::Lyrics {
            previous.display.write(settings, false);
        } else {
            settings.pet = previous.pet;
            settings.minimal = previous.minimal;
        }
        if !previous.enabled {
            host.enable(&self.id, false)?;
        }
        self.previous = None;
        Ok(())
    }

    fn sample(
        &mut self,
        ui: &mut egui::Ui,
        pack: &Pack,
        settings: &Settings,
        timing: Option<bool>,
    ) {
        let age = ui.input(|i| i.time as f32);
        match pack {
            Pack::Lyrics(style) => {
                ui.small(crate::tr!("收起时", "Collapsed"));
                preview_line(ui, style, false, None);
                ui.small(crate::tr!("展开时", "Expanded"));
                preview_line(ui, style, true, None);
                settings_hint(
                    ui,
                    match timing {
                        Some(true) => crate::tr!(
                            "当前歌曲带分段时间，可跟随演唱进度变色。",
                            "The current track supports timed highlights."
                        ),
                        Some(false) => crate::tr!(
                            "当前歌曲只有逐行时间，按整句切换。",
                            "The current track has line timing only."
                        ),
                        None => crate::tr!(
                            "正在展示示例。歌曲带分段时间时可按演唱进度变色。",
                            "Sample preview. Timed highlights require segment timestamps."
                        ),
                    },
                );
                if self.previous.is_none() {
                    self.display
                        .get_or_insert_with(|| LyricDisplay::current(settings))
                        .choose(ui);
                }
            }
            Pack::PetBody(_) | Pack::Pet(_) => {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 88.),
                    egui::Sense::hover(),
                );
                let pill = egui::Rect::from_center_size(rect.center(), egui::vec2(200., 46.));
                ui.painter().rect_filled(pill, 23., egui::Color32::BLACK);
                let area = egui::Rect::from_center_size(pill.center(), egui::vec2(48., 30.));
                match pack {
                    Pack::PetBody(body) => {
                        self.body
                            .draw(body, ui.painter(), area, crate::pet::PetState::Awake, age);
                    }
                    Pack::Pet(sheets) => {
                        use crate::pet_expressions::Expression;
                        if let Some(clip) = Expression::ALL
                            .into_iter()
                            .find(|e| sheets[*e as usize].is_some())
                        {
                            self.expressions.set_sheets(Some(sheets.clone()));
                            self.expressions.play_at(clip, age % clip.duration());
                            self.expressions.draw(
                                &crate::paint::Card::new(ui, area.min, area),
                                24.,
                                None,
                            );
                        }
                    }
                    _ => {}
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(60));
                if settings.minimal {
                    settings_hint(
                        ui,
                        crate::tr!(
                            "换上角色会退出极简模式，收起岛仔时即可看到。",
                            "Showing this mascot leaves minimal mode."
                        ),
                    );
                } else {
                    settings_hint(
                        ui,
                        crate::tr!(
                            "换上后，收起岛仔就能看到它。",
                            "The mascot appears when the island is collapsed."
                        ),
                    );
                }
            }
            _ => {}
        }
    }
}

impl LocalPlugins {
    pub(in crate::sdk_spike::local) fn request_appearance_trial(&mut self, id: &str) {
        self.appearance_trial = self
            .records
            .get(id)
            .filter(|r| !r.market_revoked)
            .and_then(|r| {
                let m = &r.package.as_ref()?.manifest;
                let kind = m.appearance_kind()?;
                matches!(kind, Kind::Pet | Kind::PetBody | Kind::Lyrics).then(|| Trial {
                    id: id.to_owned(),
                    version: m.version.clone(),
                    kind,
                    previous: None,
                    display: None,
                    body: Default::default(),
                    expressions: Default::default(),
                    error: String::new(),
                })
            });
    }

    pub(crate) fn appearance_trial_pending(&self) -> bool {
        self.appearance_trial.is_some()
    }

    pub(crate) fn draw_appearance_trial(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        timing: Option<bool>,
    ) -> Option<bool> {
        let mut trial = self.appearance_trial.take()?;
        let package = self
            .records
            .get(&trial.id)
            .filter(|r| !r.market_revoked)?
            .package
            .as_ref()?;
        if package.manifest.version != trial.version {
            return None;
        }
        let pack = package.appearance.get()?;
        let lyrics = trial.kind == Kind::Lyrics;
        let applied = trial.previous.is_some();
        let mut close = false;
        let mut change = false;
        let modal = egui::Modal::new(egui::Id::new("plugin-appearance-preview"))
            .frame(settings_modal_frame(ctx))
            .show(ctx, |ui| {
                settings_apply_style(ui);
                ui.set_width(345.);
                close |= settings_modal_title(ui, &package.manifest.name);
                trial.sample(ui, pack, settings, timing);
                if !trial.error.is_empty() {
                    settings_hint(ui, &trial.error);
                }
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    if applied {
                        close |= ui.button(crate::tr!("完成", "Done")).clicked();
                        change = ui.button(crate::tr!("撤销", "Undo")).clicked();
                    } else {
                        let label = if lyrics {
                            crate::tr!("应用到歌词", "Apply to lyrics")
                        } else {
                            crate::tr!("换上并显示", "Use and show")
                        };
                        change = ui.button(label).clicked();
                        close |= ui.button(crate::tr!("取消", "Cancel")).clicked();
                    }
                });
            });
        if change {
            let result = if applied {
                trial.undo(self, settings)
            } else {
                trial.apply(self, settings)
            };
            match result {
                Ok(()) => {
                    trial.error.clear();
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                    if applied {
                        return None;
                    }
                }
                Err(error) => trial.error = error.to_string(),
            }
        } else if close || modal.should_close() {
            return applied.then_some(lyrics);
        }
        self.appearance_trial = Some(trial);
        None
    }
}

use super::super::upgrade::Need;
use super::*;
use crate::extras::{settings_modal_frame, settings_modal_title};

impl LocalPlugins {
    pub(super) fn upgrade_banner(&mut self, ui: &mut egui::Ui) {
        let running = self.upgrade.running();
        let n = if running {
            0
        } else {
            self.upgrade_offers().len()
        };
        let todo = self.upgrade_needs().len();
        if !running && !self.upgrade.open && !self.upgrade.failed.is_empty() {
            let offers = self.upgrade_offers();
            self.upgrade
                .failed
                .retain(|id, _| offers.iter().any(|o| &o.id == id));
        }
        if n == 0 && todo == 0 && !running {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.market_busy() || running,
                    market_button(ui, crate::tr!("插件升级中心", "Plugin updates")),
                )
                .clicked()
            {
                self.upgrade.open = true;
                self.upgrade.details = false;
            }
            let message = if running {
                let done = self.upgrade.completed();
                let total = self.upgrade.total;
                crate::tr!("正在升级 · {done}/{total}", "Updating · {done}/{total}";)
            } else if n > 0 && todo > 0 {
                crate::tr!("{n} 款可升级 · {todo} 款待确认", "{n} updates · {todo} to review";)
            } else if n > 0 {
                crate::tr!("{n} 款可升级", "{n} updates";)
            } else {
                crate::tr!("{todo} 款待确认", "{todo} to review";)
            };
            settings_hint(ui, &message);
        });
        ui.add_space(5.);
    }

    pub(super) fn upgrade_dialog(&mut self, ui: &mut egui::Ui) -> bool {
        if self.first_use.is_some() || self.market_file_update.is_some() {
            return false;
        }
        if self.upgrade.returning && !self.market_busy() {
            self.upgrade.returning = false;
            self.clear_resolved_upgrades();
            self.upgrade.open = true;
        }
        if !self.upgrade.open {
            return false;
        }
        market_browse_ui::close_detail(ui);
        let running = self.upgrade.running();
        let offers = if running {
            vec![]
        } else {
            self.upgrade_offers()
        };
        let needs = self.upgrade_needs();
        let n = offers.len();
        let mut close = false;
        let mut start = false;
        let mut retry = false;
        let mut follow = None;
        let modal = egui::Modal::new(egui::Id::new("plugin-upgrade-center"))
            .frame(settings_modal_frame(ui.ctx()));
        let modal = modal.show(ui.ctx(), |ui| {
            settings_apply_style(ui);
            ui.set_width(394.);
            close = settings_modal_title(ui, crate::tr!("插件升级中心", "Plugin updates"));
            if let Some(item) = self.upgrade.current.as_ref() {
                let total = self.upgrade.total;
                let count = self.upgrade.completed();
                ui.strong(crate::tr!("正在升级「{}」", "Updating {}";item.name));
                ui.add_space(6.);
                ui.add(
                    egui::ProgressBar::new(count as f32 / total as f32)
                        .fill(plugin_accent(ui))
                        .text(format!("{count} / {total}")),
                );
                settings_hint(ui, crate::tr!("可以收起窗口，升级会在后台继续。", "You can close this window. Updates will continue."));
                close |= ui.button(crate::tr!("收起", "Hide")).clicked();
                ui.ctx().request_repaint_after(Duration::from_millis(80));
                return;
            }
            let done = self.upgrade.installed;
            let failed = self.upgrade.failed.len();
            if self.upgrade.total > 0 {
                ui.strong(if failed > 0 {
                    crate::tr!("已升级 {done} 款，{failed} 款未完成", "{done} updated · {failed} unsuccessful";)
                } else if !needs.is_empty() {
                    crate::tr!("已升级 {done} 款 · {} 款待确认", "{done} updated · {} to review";needs.len())
                } else {
                    crate::tr!("已升级 {done} 款插件", "{done} plugins updated";)
                });
            } else if n > 0 {
                ui.strong(crate::tr!("已安装的插件中有 {n} 款可以升级", "Updates available for {n} installed plugins";));
            } else if needs.is_empty() {
                ui.strong(crate::tr!("插件已经是最新版本", "All plugins are up to date"));
            }
            if self.upgrade.total == 0 && n > 0 {
                settings_hint(ui, crate::tr!("保留设置、数据和开关。升级后只需处理授权或连接。", "Settings, data and switches are kept. New permissions and connections will be listed afterward."));
                self.upgrade.details ^= ui
                    .small_button(if self.upgrade.details {
                        crate::tr!("收起详情", "Hide details")
                    } else {
                        crate::tr!("查看详情", "See details")
                    })
                    .clicked();
            } else if done > 0 {
                settings_hint(ui, crate::tr!("原有设置、数据和开关已保留。", "Settings, data and switches have been kept."));
            }
            egui::ScrollArea::vertical()
                .max_height((ui.ctx().screen_rect().height() - 250.).clamp(100., 290.))
                .show(ui, |ui| {
                    if self.upgrade.details {
                        for item in &offers {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(&item.name).truncate());
                                ui.weak(format!("{} → {}", item.old, item.new));
                            });
                        }
                    }
                    if !needs.is_empty() {
                        ui.add_space(6.);
                        ui.strong(crate::tr!("需要你确认", "Needs your attention"));
                        for (id, kind) in &needs {
                            let Some(p) =
                                self.records.get(id).and_then(|r| r.package.as_ref())
                            else {
                                continue;
                            };
                            let label = match kind {
                                Need::Permission => crate::tr!("重新授权", "Review access"),
                                Need::Connect => crate::tr!("重新连接", "Reconnect"),
                                Need::Review => crate::tr!("确认文件权限", "Review file access"),
                            };
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), 28.),
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .push_id(id, |ui| {
                                                ui.add(market_button(ui, label))
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            follow = Some((id.clone(), *kind));
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(
                                                egui::Align::Center,
                                            ),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(&p.manifest.name)
                                                        .truncate(),
                                                )
                                                .on_hover_text(&p.manifest.name);
                                            },
                                        );
                                    },
                                );
                            });
                        }
                    }
                    if failed > 0 {
                        ui.add_space(6.);
                        ui.strong(crate::tr!("未完成的更新", "Unsuccessful updates"));
                        for (id, error) in &self.upgrade.failed {
                            let name = self
                                .records
                                .get(id)
                                .and_then(|r| r.package.as_ref())
                                .map_or(id, |p| &p.manifest.name);
                            settings_hint(ui, &format!("{name} · {error}"));
                        }
                    }
                });
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                if failed > 0 {
                    retry = ui
                        .add_enabled(
                            offers
                                .iter()
                                .any(|o| self.upgrade.failed.contains_key(&o.id)),
                            market_button(ui, crate::tr!("重试失败项", "Retry failed")),
                        )
                        .clicked();
                } else if n > 0 {
                    start = ui
                        .add_enabled(
                            !self.market_busy(),
                            market_button(ui, crate::tr!("一键升级全部", "Update all")),
                        )
                        .clicked();
                }
                close |= ui
                    .button(if n > 0 || !needs.is_empty() {
                        crate::tr!("稍后处理", "Later")
                    } else {
                        crate::tr!("完成", "Done")
                    })
                    .clicked();
            });
        });
        if close || modal.should_close() {
            self.dismiss_upgrade_offer();
        } else if start || retry {
            let items = offers
                .into_iter()
                .filter(|item| !retry || self.upgrade.failed.contains_key(&item.id))
                .collect();
            self.start_upgrades(items);
        } else if let Some((id, kind)) = follow {
            self.upgrade.open = false;
            self.upgrade.returning = true;
            if kind == Need::Review {
                if let Err(e) = self.market_action(self.records[&id].official_market, &id) {
                    self.notice = e.to_string();
                }
            } else {
                self.request_start(&id);
            }
            ui.ctx().request_repaint();
        }
        true
    }
}

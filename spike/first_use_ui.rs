//! 安装、再次打开和故障恢复共用一个入口。每一步重新检查当前插件和授权。
use super::first_use::Start;
use super::*;
use crate::extras::{settings_modal_frame, settings_modal_title};

impl LocalPlugins {
    pub(super) fn first_use_dialog(
        &mut self,
        ui: &mut egui::Ui,
        tasks: bool,
        calendar: bool,
        quota: bool,
    ) -> Option<SettingsNavigation> {
        if self.upgrade_dialog(ui) { return None; }
        if let Some(mut flow) = self.first_use.take() {
            let id = &flow.id;
            let record = self.records.get(id).filter(|r| !r.market_revoked)?;
            let m = &record.package.as_ref()?.manifest;
            if m.version != flow.version {
                return None;
            }
            market_browse_ui::close_detail(ui);
            if m.setup.as_ref().is_some_and(|s| s.should_ask(record, m)) {
                self.health.mark(id, first_use_health::Phase::Setup);
                if self.quick_setup(ui, id, &mut flow.import) {
                    self.first_use = Some(flow);
                }
                ui.ctx().request_repaint();
                return None;
            }
            let action = Self::start_for_record(record);
            if action == Start::Preview {
                if m.appearance_kind().is_some() {
                    self.request_appearance_trial(id);
                    return None;
                }
                #[cfg(feature = "sdk-material")]
                if self.request_material(ui, Some(id)) {
                    return Some(SettingsNavigation::Tab(owner_settings_tab("appearance")));
                }
                #[cfg(not(feature = "sdk-material"))]
                {
                    self.notice = crate::tr!(
                        "此版本不支持材质预览",
                        "Material preview is unavailable in this build"
                    )
                    .into();
                }
            } else {
                if matches!(action, Start::Connect | Start::Authorize)
                    && m.source_kind().is_some()
                    && !m.supports_codex_reader()
                {
                    self.health.mark(id, first_use_health::Phase::Access);
                    if !flow.awaiting_source {
                        self.open_source_dialog(ui, id);
                        flow.awaiting_source = true;
                    }
                    self.source_dialog(ui);
                    if self.source_grant(id).is_none()
                        || ui
                            .data(|d| d.get_temp::<SourceDialog>(egui::Id::new(SOURCE_DIALOG)))
                            .is_some_and(|d| !d.error.is_empty())
                    {
                        if ui
                            .data(|d| d.get_temp::<SourceDialog>(egui::Id::new(SOURCE_DIALOG)))
                            .is_some()
                        {
                            self.first_use = Some(flow);
                        } else {
                            self.notice = crate::tr!(
                                "已安装。需要时可在插件上点「连接」继续。",
                                "Installed. Resume setup from the plugin."
                            )
                            .into();
                        }
                        return None;
                    }
                    self.native.picker = Default::default();
                    ui.data_mut(|d| d.remove::<SourceDialog>(egui::Id::new(SOURCE_DIALOG)));
                } else if action == Start::Authorize {
                    let device = !record.device_use_granted
                        && m.events
                            .as_ref()
                            .is_some_and(|e| e.contains(&EventName::DeviceUse));
                    let codex = !record.codex_tasks_granted && m.has_capability("codex.tasks");
                    let key = egui::Id::new(("plugin-first-consent", id));
                    let mut use_reader = false;
                    let mut allow = false;
                    let mut close = false;
                    let modal = egui::Modal::new(key).frame(settings_modal_frame(ui.ctx())).show(ui.ctx(), |ui| {
                        settings_apply_style(ui);
                        ui.set_width(354.);
                        close |= settings_modal_title(ui, &m.name);
                        if device {
                            ui.strong(crate::tr!("允许查看摄像头和麦克风的占用情况？", "Allow access to camera and microphone activity?"));
                            settings_hint(ui, crate::tr!("只提供占用设备的应用和状态，不采集音视频。", "Only app names and device activity are shared. No audio or video."));
                        }
                        if codex {
                            ui.strong(crate::tr!("允许查看 Codex 任务？", "Allow access to Codex tasks?"));
                            settings_hint(ui, crate::tr!("共享本机 Codex 任务摘要。可随时在插件设置中撤销。", "Share local Codex task summaries. Revoke in plugin settings at any time."));
                            codex_connection::controls(ui, id, false);
                        }
                        ui.add_space(8.);
                        ui.horizontal(|ui| {
                            allow = ui.add(market_button(ui, crate::tr!("允许并打开", "Allow and open"))).clicked();
                            close |= ui.button(crate::tr!("暂不开启", "Later")).clicked();
                        });
                        if m.supports_codex_reader() {
                            ui.separator();
                            settings_hint(ui,crate::tr!("已在用 CodexBridge 可改选下方入口。仅读取本机 17863 端口的会话标识、项目、用量和额度，不同时共享任务订阅。","Already using CodexBridge? Use the local reader on port 17863 for session IDs, projects, usage and quota. Task subscription stays off."));
                            use_reader=ui.button(crate::tr!("使用已有统计助手","Use existing usage helper")).clicked();
                        }
                    });
                    if !allow && !use_reader {
                        if !close && !modal.should_close() {
                            self.first_use = Some(flow);
                        }
                        return None;
                    }
                    let grant = if device {
                        self.set_device_use_grant(id, true)
                    } else {
                        Ok(())
                    }
                    .and_then(|_| {
                        if use_reader {
                            self.set_source_grant(
                                id,
                                Some(SourceGrant::Loopback(codex_connection::READER.into())),
                            )
                        } else if codex {
                            self.set_codex_tasks_grant(id, true)
                        } else {
                            Ok(())
                        }
                    });
                    if let Err(e) = grant {
                        self.notice = e.to_string();
                        return None;
                    }
                }
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
                // 批量升级后留在同一窗口，方便继续处理下一个授权。
                if self.upgrade.returning { return None; }
                let focus = self
                    .records
                    .get(id)
                    .and_then(|r| r.package.as_ref()?.manifest.focus_field.clone());
                return match self.launch_plugin(id, tasks, calendar, quota) {
                    Ok(target) => {
                        if let (SettingsNavigation::OpenStatus(page), Some(key)) = (&target, focus)
                        {
                            ui.data_mut(|data| {
                                data.insert_temp(
                                    egui::Id::new(("plugin-open-focus", page, key)),
                                    std::time::Instant::now(),
                                )
                            });
                        }
                        Some(target)
                    }
                    Err(e) => {
                        self.notice = e.to_string();
                        None
                    }
                };
            }
        }
        self.source_dialog(ui);
        #[cfg(feature = "sdk-material")]
        {
            if self.confirm_material_permission(ui) {
                return Some(SettingsNavigation::Tab(owner_settings_tab("appearance")));
            }
            material_error(ui);
        }
        None
    }

    fn quick_setup(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        import: &mut import_once::Preview,
    ) -> bool {
        let record = &self.records[id];
        let m = &record.package.as_ref().unwrap().manifest;
        let setup = m.setup.as_ref().unwrap();
        let values = self
            .drafts
            .entry(id.to_owned())
            .or_insert_with(|| record.values.clone());
        let key = egui::Id::new(("setup", id, &m.version));
        let mut submit = false;
        let mut cancel = false;
        let modal = egui::Modal::new(key)
            .frame(settings_modal_frame(ui.ctx()))
            .show(ui.ctx(), |ui| {
                settings_apply_style(ui);
                ui.set_width(405.);
                cancel = settings_modal_title(ui, &m.name);
                if !setup.hint.is_empty() {
                    settings_hint(ui, &setup.hint);
                }
                egui::ScrollArea::vertical()
                    .max_height((ui.ctx().screen_rect().height() - 200.).max(130.))
                    .show(ui, |ui| {
                        if m.source_file_optional && record.source_grant().is_none() {
                            import.draw(ui, id);
                        }
                        if !setup.presets.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for preset in &setup.presets {
                                    let selected =
                                        preset.values.iter().all(|(k, v)| values.get(k) == Some(v));
                                    if ui.selectable_label(selected, &preset.label).clicked() {
                                        values.extend(preset.values.clone());
                                    }
                                }
                            });
                        }
                        for key in &setup.fields {
                            let Some(field) = m.settings.iter().find(|f| f.key == *key) else {
                                continue;
                            };
                            let value = values
                                .entry(key.clone())
                                .or_insert_with(|| field.default.clone());
                            script_settings_ui::suggestions(ui, m, key, value);
                            submit |= script_settings_ui::field_row(ui, id, field, value);
                        }
                    });
                if let Some(error) = ui.data(|d| d.get_temp::<String>(key.with("problem"))) {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.horizontal(|ui| {
                    let label = if import.choice().is_some() {
                        submit = false;
                        crate::tr!("确认导入并打开", "Import and open")
                    } else if m.source_kind().is_some()
                        && !m.source_file_optional
                        && !m.source_https_optional
                        && record.source_grant().is_none()
                    {
                        crate::tr!("继续授权", "Review access")
                    } else {
                        crate::tr!("保存并使用", "Save and use")
                    };
                    submit |= ui.add(market_button(ui, label)).clicked();
                    cancel |= ui.button(crate::tr!("稍后填写", "Later")).clicked();
                });
            });
        if cancel || modal.should_close() {
            ui.data_mut(|d| d.remove::<String>(key.with("problem")));
            self.notice = crate::tr!(
                "已保留本次填写内容，可从已安装列表继续。",
                "Draft kept for this session. Resume from Installed."
            )
            .into();
            return false;
        }
        if submit {
            let draft = values.clone();
            let mut updated = record.clone();
            if m.source_file_optional && record.source_grant().is_none() {
                updated.source_grant = import.choice();
            }
            match self.save_settings(id, draft, updated) {
                Ok(()) => {
                    self.drafts.remove(id);
                    self.notice.clear();
                    ui.data_mut(|d| d.remove::<String>(key.with("problem")));
                }
                Err(e) => ui.data_mut(|d| d.insert_temp(key.with("problem"), e.to_string())),
            }
        }
        true
    }

    fn launch_plugin(
        &mut self,
        id: &str,
        tasks: bool,
        calendar: bool,
        quota: bool,
    ) -> Result<SettingsNavigation> {
        use appearance_assets::Kind;
        let record = self.installed(id)?;
        let m = &record.package.as_ref().unwrap().manifest;
        if record.market_revoked
            || matches!(
                Self::start_for_record(&record),
                Start::Authorize | Start::Connect | Start::Preview
            )
        {
            return Err(fail("请先确认插件权限"));
        }
        if !record.enabled {
            self.enable(id, true)?;
        }
        self.notice = crate::tr!("已启用「{}」", "Enabled {}"; m.name).to_string();
        if m.owner == "status" && m.is_status_page() {
            if record.status_page_disabled {
                self.set_status_page_enabled(id, true)?;
            }
            if !matches!(self.status.get(id), Some(Ok(_))) {
                self.health.mark(id, first_use_health::Phase::Waiting);
            }
            return Ok(SettingsNavigation::OpenStatus(id.into()));
        }
        if let Some(kind) = m.appearance_kind().filter(|kind| *kind != Kind::Font) {
            self.select_appearance(kind, Some(id))?;
            self.health.mark(id, first_use_health::Phase::Ready);
            self.notice = crate::tr!("已应用「{}」", "Applied {}"; m.name).to_string();
            return Ok(SettingsNavigation::Tab(owner_settings_tab(
                if kind == Kind::Lyrics {
                    "music"
                } else {
                    "appearance"
                },
            )));
        }
        if m.owner == "mail" {
            return Ok(SettingsNavigation::Mail);
        }
        let on = match m.owner.as_str() {
            "tasks" => tasks,
            "calendar" => calendar,
            "quota" => quota,
            _ => true,
        };
        if !on {
            self.notice = crate::tr!(
                "插件已启用，请开启所属功能。",
                "Plugin enabled. Turn on the corresponding feature."
            )
            .into();
            return Ok(SettingsNavigation::Tab(owner_settings_tab(&m.owner)));
        }
        if m.owner != "status" && m.source_kind().is_none() {
            self.health.mark(id, first_use_health::Phase::Ready);
        }
        Ok(if m.has_settings_content() {
            SettingsNavigation::Plugin(id.into())
        } else {
            SettingsNavigation::Tab(owner_settings_tab(&m.owner))
        })
    }
}

impl SourceDialog {
    pub(super) fn native_controls(
        &mut self,
        ui: &mut egui::Ui,
        state: &mut native_source::State,
        provider: native_source::Provider,
        pinned: bool,
        authorized: bool,
    ) -> bool {
        use native_source::Provider;
        if !authorized {
            ui.strong(provider.label());
        }
        match provider {
            Provider::IpPure => {
                if self.choice.names.is_empty() {
                    self.choice.names.push("current".into());
                }
                ui.radio_value(
                    &mut self.choice.names[0],
                    "current".into(),
                    crate::tr!("检测当前网络", "Check this network"),
                );
                settings_hint(ui,crate::tr!("岛仔每分钟最多自动请求一次 my.ippure.com。网站能看到本次请求的出口 IP，插件只显示掩码、国家和网络风险等信息。","Queries my.ippure.com once per minute. The site sees the outgoing IP. The plugin gets a masked IP and network details."));
                ui.radio_value(
                    &mut self.choice.names[0],
                    "monitor".into(),
                    crate::tr!("连接已有的 IPPure 多线路监测", "Use existing local monitor"),
                );
                settings_hint(ui,crate::tr!("只读取 127.0.0.1:18766 的线路快照，可能包含完整 IP。岛仔不会变更代理设置。","Read the existing snapshot at 127.0.0.1:18766. It may include full IPs. Proxy settings stay unchanged."));
            }
            Provider::Creality => {
                settings_hint(ui,crate::tr!("仅向下列打印机的 9999 端口查询进度和温度。更换地址需重新授权。","Request progress and temperature only from port 9999 on the printers below. Address changes require approval."));
                egui::ScrollArea::vertical()
                    .max_height(120.)
                    .show(ui, |ui| {
                        for ip in &self.choice.names {
                            ui.label(ip);
                        }
                    });
                ui.checkbox(
                    &mut self.choice.preview,
                    crate::tr!("同时显示正在打印的文件名", "Also share the print file name"),
                );
            }
            Provider::Qoder | Provider::DeepSeek | Provider::Antigravity => {
                settings_hint(ui, crate::tr!("岛仔在本机读取最近 24 份任务记录。插件只会收到匿名会话编号、时间、进度、模型和用量，看不到问答内容、命令或路径。停用后停止读取。", "Reads up to 24 recent local sessions. Only anonymous status, timing, model and usage are shared. Disabling stops collection."));
            }
            Provider::Topbar => {
                settings_hint(ui, crate::tr!("随岛仔提供的菜单栏 2.0 会为最大化窗口预留顶部空间，停用后归还。不会创建登录启动项。若旧菜单栏正在运行，请先退出旧版。", "The bundled bar reserves desktop space while active. Quit any older copy before enabling it."));
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 63.),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(rect, 7., egui::Color32::from_rgb(61, 100, 139));
                let header = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 22.));
                ui.painter()
                    .rect_filled(header, 4., egui::Color32::from_rgb(31, 34, 40));
                ui.painter().rect_filled(
                    egui::Rect::from_center_size(header.center(), egui::vec2(68., 18.)),
                    8.,
                    egui::Color32::BLACK,
                );
                ui.painter().text(
                    header.left_center() + egui::vec2(8., 0.),
                    egui::Align2::LEFT_CENTER,
                    crate::tr!("文件   编辑   显示", "File   Edit   View"),
                    egui::FontId::proportional(12.),
                    egui::Color32::WHITE,
                );
                ui.painter().text(
                    header.right_center() - egui::vec2(8., 0.),
                    egui::Align2::RIGHT_CENTER,
                    "10:20",
                    egui::FontId::proportional(12.),
                    egui::Color32::WHITE,
                );
                ui.painter().text(
                    rect.center() + egui::vec2(0., 10.),
                    egui::Align2::CENTER_CENTER,
                    crate::tr!("桌面可用区域", "Desktop area"),
                    egui::FontId::proportional(13.),
                    egui::Color32::WHITE,
                );
            }
            Provider::Wechat => {
                state.wechat_controls(ui, &self.plugin, authorized);
                settings_hint(ui, crate::tr!("Windows 授权给岛仔读取通知。插件只接收下方会话的新提醒，不补发历史消息。",
                    "Windows grants notification access to Daozai. Only new alerts for this conversation reach the plugin."));
                self.choice.names.resize(1, String::new());
                let contact = &mut self.choice.names[0];
                ui.add(
                    egui::TextEdit::singleline(contact)
                        .desired_width(375.)
                        .char_limit(80)
                        .hint_text(crate::tr!(
                            "微信备注或会话名",
                            "WeChat contact or conversation name"
                        )),
                );
                state.picker.draw(ui, contact);
                ui.checkbox(
                    &mut self.choice.preview,
                    crate::tr!(
                        "允许预览最新一条通知正文",
                        "Allow preview of the latest notification"
                    ),
                );
                if self.choice.preview && !state.reveal_allowed {
                    settings_hint(
                        ui,
                        crate::tr!(
                            "岛仔的通知正文预览已关闭或当前处于保护状态，暂时只显示新消息提示。",
                            "Notification previews are disabled or protected."
                        ),
                    );
                }
            }
            Provider::Wireless => {
                settings_hint(ui, crate::tr!("只读取勾选的设备。查不到时，请在「无线设备」中确认接收器和电量支持。", "Only selected devices are shared. Check the receiver under Wireless if missing."));
                let mut names = state.device_names.clone();
                for name in &self.choice.names {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
                if names.is_empty() {
                    ui.label(crate::tr!("正在等待设备连接…", "Waiting for a device…"));
                }
                egui::ScrollArea::vertical()
                    .max_height(150.)
                    .show(ui, |ui| {
                        for name in names {
                            let mut selected = self.choice.names.contains(&name);
                            if ui.checkbox(&mut selected, &name).changed() {
                                if selected {
                                    self.choice.names.push(name);
                                } else {
                                    self.choice.names.retain(|n| n != &name);
                                }
                            }
                        }
                    });
            }
            Provider::Processes => {
                settings_hint(
                    ui,
                    crate::tr!(
                        "只读资源用量和进程编号。插件无法关闭应用，也拿不到路径或命令行。",
                        "Read resource usage and process IDs. No paths, command lines or controls."
                    ),
                );
            }
            Provider::ScreenTime => {
                settings_hint(ui, crate::tr!("从现在开始累计当天用时，记录保存在本机。锁屏或空闲时暂停，不记录窗口标题和网址。",
                    "Counts today’s usage locally, pausing on idle or lock. No window titles or URLs."));
            }
        }
        if pinned {
            ui.checkbox(
                &mut self.show_pinned,
                crate::tr!("同时显示在岛上", "Also show on the island"),
            );
        }
        let submit = if authorized {
            crate::tr!("重新连接", "Reconnect")
        } else {
            crate::tr!("允许并连接", "Allow and connect")
        };
        ui.add_enabled(self.choice.valid(provider), market_button(ui, submit))
            .clicked()
    }
}

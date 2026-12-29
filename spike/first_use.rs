//! 首次使用的入口和权限提示来自同一份清单。目录摘要只参与展示，不授予权限。
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Tier {
    Ready,
    Personal,
    Connect,
    Advanced,
    #[default]
    Unknown,
}

impl Tier {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Ready => crate::tr!("即装即用", "Ready to use"),
            Self::Personal => crate::tr!("确认偏好", "Choose preferences"),
            Self::Connect => crate::tr!("需要连接", "Connection needed"),
            Self::Advanced => crate::tr!("高级插件", "Advanced"),
            Self::Unknown => crate::tr!("待核验", "Pending verification"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Start {
    Open,
    Enable,
    Apply,
    Preview,
    Authorize,
    Connect,
}

impl Start {
    pub(super) fn install(self) -> &'static str {
        match self {
            Self::Open => crate::tr!("安装并打开", "Install & open"),
            Self::Enable => crate::tr!("安装并启用", "Install & enable"),
            Self::Apply => crate::tr!("安装并应用", "Install & apply"),
            Self::Preview => crate::tr!("安装并预览", "Install & preview"),
            Self::Authorize => crate::tr!("安装并授权", "Install & review"),
            Self::Connect => crate::tr!("安装并连接", "Install & connect"),
        }
    }

    pub(super) fn resume(self, enabled: bool) -> &'static str {
        match self {
            Self::Open if !enabled => crate::tr!("启用并打开", "Enable & open"),
            Self::Open => crate::tr!("打开", "Open"),
            Self::Enable if !enabled => crate::tr!("启用", "Enable"),
            Self::Enable => crate::tr!("前往设置", "Settings"),
            Self::Apply => crate::tr!("应用", "Apply"),
            Self::Preview => crate::tr!("预览", "Preview"),
            Self::Authorize => crate::tr!("授权", "Review access"),
            Self::Connect => crate::tr!("连接", "Connect"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Access {
    File,
    TokenUsage,
    OptionalFile,
    OptionalWeb,
    Local,
    OptionalCodexReader,
    Write,
    ReadWeb,
    PostWeb,
    Capture,
    Selection,
    Quota,
    Applications,
    Device,
    Tasks,
    Drop,
    Keyboard,
    Browser,
    Input,
    Notice,
    Lyrics,
    Native(native_source::Provider),
}

impl Access {
    fn label(self) -> &'static str {
        match self {
            Self::File => crate::tr!("读取所选文件", "Read the selected file"),
            Self::TokenUsage => crate::tr!(
                "读取 Token Monitor 用量汇总或所选快照",
                "Read Token Monitor usage or a selected snapshot"
            ),
            Self::OptionalFile => crate::tr!("可选读取所选文件", "Optional file access"),
            Self::OptionalCodexReader => crate::tr!(
                "或读取已有统计助手的本机数据",
                "Or read an existing local usage helper"
            ),
            Self::Local => crate::tr!("读取本机服务", "Read a local service"),
            Self::Write => crate::tr!("向本机服务提交操作", "Send local actions"),
            Self::OptionalWeb => crate::tr!("可选联网更新", "Optional online updates"),
            Self::ReadWeb => crate::tr!("联网读取", "Read online data"),
            Self::PostWeb => crate::tr!("点击后联网提交", "Submit online on click"),
            Self::Capture => crate::tr!(
                "读取岛体背后的屏幕画面",
                "Capture the screen behind the island"
            ),
            Self::Selection => crate::tr!("读取主动划选的文字", "Read selected text"),
            Self::Quota => crate::tr!("读取 AI 额度摘要", "Read quota summaries"),
            Self::Applications => crate::tr!("打开指定应用", "Open selected apps"),
            Self::Device => crate::tr!("查看摄像头和麦克风占用", "See camera and microphone usage"),
            Self::Tasks => crate::tr!("读取 Codex 任务状态", "Read Codex task status"),
            Self::Drop => crate::tr!("读取主动拖入的文件", "Read dropped files"),
            Self::Keyboard => crate::tr!("接收指定切页键", "Receive page shortcuts"),
            Self::Browser => crate::tr!("请求打开网页", "Request to open links"),
            Self::Input => crate::tr!("读取输入状态", "Read input state"),
            Self::Native(provider) => provider.label(),
            Self::Lyrics => crate::tr!("确认后保存个人配色", "Save colors after confirmation"),
            Self::Notice => crate::tr!("发送岛内提醒", "Show island alerts"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub(super) start: Start,
    pub(super) tier: Tier,
    pub(super) page: bool,
    pub(super) settings: bool,
    pub(super) lyrics: bool,
    access: Vec<Access>,
}

impl Profile {
    pub(super) fn from_package(package: &Package) -> Self {
        let profile = Self::from_manifest(&package.manifest);
        #[cfg(feature = "sdk-material")]
        if package.manifest.is_material()
            && matches!(
                crate::material::validate_plugin_shader(&package.source),
                Ok(false)
            )
        {
            let mut profile = profile;
            profile.access.retain(|a| *a != Access::Capture);
            return profile;
        }
        profile
    }

    pub(super) fn from_manifest(m: &Manifest) -> Self {
        use appearance_assets::Kind;
        let page = m.owner == "status" && m.is_status_page();
        let kind = Kind::of(m);
        let mut access = Vec::new();
        let (mut start, mut tier) = match m.source_kind() {
            Some(SourceKind::File) if m.id == token_usage::PLUGIN && !m.source_file_optional => {
                access.push(Access::TokenUsage);
                (Start::Connect, Tier::Connect)
            }
            Some(SourceKind::File) if !m.source_file_optional => {
                access.push(Access::File);
                (Start::Connect, Tier::Advanced)
            }
            Some(SourceKind::Native) => {
                let provider = m.provider().unwrap();
                access.push(Access::Native(provider));
                let connect = matches!(
                    provider,
                    native_source::Provider::Wechat | native_source::Provider::Wireless
                );
                (
                    if connect {
                        Start::Connect
                    } else {
                        Start::Authorize
                    },
                    Tier::Connect,
                )
            }
            Some(SourceKind::Loopback) => {
                access.push(if m.supports_codex_reader() {
                    Access::OptionalCodexReader
                } else {
                    Access::Local
                });
                if !m.write_sources.is_empty() {
                    access.push(Access::Write);
                }
                (Start::Connect, Tier::Advanced)
            }
            Some(SourceKind::Https) if m.source_https_optional => {
                access.push(Access::OptionalWeb);
                (Start::Open, Tier::Ready)
            }
            Some(SourceKind::Https) => {
                access.push(if m.https_post() {
                    Access::PostWeb
                } else {
                    Access::ReadWeb
                });
                let login = m
                    .network
                    .as_ref()
                    .is_some_and(|n| n.credential.is_some() || n.user_url);
                (
                    if login {
                        Start::Connect
                    } else {
                        Start::Authorize
                    },
                    Tier::Connect,
                )
            }
            _ if m.is_material() => {
                access.push(Access::Capture);
                (Start::Preview, Tier::Connect)
            }
            _ => {
                if m.source_file_optional {
                    access.push(Access::OptionalFile);
                }
                let action = match kind {
                    Some(Kind::Pet | Kind::PetBody | Kind::Lyrics) => Start::Preview,
                    Some(Kind::Font) => Start::Enable,
                    Some(_) => Start::Apply,
                    None if page => Start::Open,
                    None => Start::Enable,
                };
                (action, Tier::Ready)
            }
        };
        for (cap, scope) in [
            ("selection.read", Access::Selection),
            ("quota.read", Access::Quota),
            ("apps.launch", Access::Applications),
            ("file.drop", Access::Drop),
            ("codex.tasks", Access::Tasks),
            ("navigation.goto", Access::Keyboard),
            ("browser.open", Access::Browser),
            ("input.state", Access::Input),
            ("notice", Access::Notice),
            ("lyrics.apply", Access::Lyrics),
        ] {
            if m.has_capability(cap) {
                access.push(scope);
            }
        }
        if m.events
            .as_ref()
            .is_some_and(|e| e.contains(&EventName::DeviceUse))
        {
            access.push(Access::Device);
        }
        if access.contains(&Access::Device) || access.contains(&Access::Tasks) {
            start = Start::Authorize;
            tier = Tier::Connect;
        }
        if tier == Tier::Ready && m.setup.as_ref().is_some_and(|s| !s.automatic) {
            tier = Tier::Personal;
        }
        Self {
            start,
            tier,
            page,
            settings: ui::standalone_settings_page(m),
            lyrics: kind == Some(Kind::Lyrics),
            access,
        }
    }

    pub(super) fn permissions(&self) -> String {
        if self.access.is_empty() {
            crate::tr!("无需外部权限", "No external permissions required").to_owned()
        } else {
            self.access
                .iter()
                .map(|a| a.label())
                .collect::<Vec<_>>()
                .join(" · ")
        }
    }
}

pub(super) struct Request {
    pub(super) id: String,
    pub(super) version: String,
    pub(super) awaiting_source: bool,
    pub(super) import: import_once::Preview,
}

impl LocalPlugins {
    pub(super) fn request_start(&mut self, id: &str) {
        self.first_use = self.records.get(id).and_then(|r| {
            let m = &r.package.as_ref()?.manifest;
            use first_use_health::Phase;
            if !r.market_revoked {
                let phase = if m.setup.as_ref().is_some_and(|s| s.should_ask(r, m)) {
                    Phase::Setup
                } else if matches!(Self::start_for_record(r), Start::Connect | Start::Authorize) {
                    Phase::Access
                } else {
                    Phase::Waiting
                };
                self.health.begin(id, &m.version, phase);
            }
            (!r.market_revoked).then(|| Request {
                id: id.to_owned(),
                version: m.version.clone(),
                awaiting_source: false,
                import: Default::default(),
            })
        });
    }

    pub(super) fn start_for_record(record: &Record) -> Start {
        let manifest = &record.package.as_ref().unwrap().manifest;
        let profile = Profile::from_manifest(manifest);
        if matches!(profile.start, Start::Authorize | Start::Connect)
            && manifest.source_kind().is_some()
            && record.source_grant().is_some()
        {
            if profile.page {
                Start::Open
            } else {
                Start::Enable
            }
        } else if profile.start == Start::Authorize
            && (manifest.source_kind().is_none() || manifest.supports_codex_reader())
            && (!manifest.has_capability("codex.tasks") || record.codex_tasks_granted)
            && (!manifest
                .events
                .as_ref()
                .is_some_and(|e| e.contains(&EventName::DeviceUse))
                || record.device_use_granted)
        {
            Start::Open
        } else {
            profile.start
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_permissions_and_page_come_from_the_manifest() -> Result<()> {
        let m = Manifest::decode(include_str!("examples/canvas-demo/plugin.json"))?;
        let mut value = serde_json::to_value(&m)?;
        let p = Profile::from_manifest(&m);
        assert!(p.page);
        assert_eq!(p.start, Start::Open);
        value["permissions"] = serde_json::json!({"source.read":"loopback"});
        let scoped = Profile::from_manifest(&Manifest::decode(&value.to_string())?);
        assert!(scoped.access.contains(&Access::Local));
        assert_eq!(scoped.tier, Tier::Advanced);
        assert_eq!(scoped.start, Start::Connect);
        let m = Manifest::decode(include_str!("examples/payday/plugin.json"))?;
        assert!(!Profile::from_manifest(&m).page);
        Ok(())
    }
}

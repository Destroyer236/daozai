//! 每款插件只保存当前版本的首次结果和耗时。连接状态与最近成功时间只留在内存。
use super::*;
use crate::plugin_status::StatusState;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Phase {
    Installing,
    Setup,
    Access,
    Waiting,
    Ready,
    Connection,
    Invalid,
    Error,
}

#[derive(Serialize, Deserialize)]
struct First {
    version: String,
    started_ms: i64,
    elapsed_ms: Option<i64>,
    phase: Phase,
    recovered_from: Option<Phase>,
}

pub(super) struct Health {
    path: PathBuf,
    first: BTreeMap<String, First>,
    recent: BTreeMap<String, (Phase, Option<Instant>)>,
}

impl Health {
    pub(super) fn open(dir: &Path) -> Self {
        let path = dir.join("first-use.json");
        let first = bounded(&path, 256 * 1024)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            first,
            recent: BTreeMap::new(),
        }
    }

    fn persist(&self) {
        if let Ok(data) = serde_json::to_vec(&self.first) {
            if data.len() <= 256 * 1024 {
                let _ = crate::model::atomic_write(&self.path, &data);
            }
        }
    }

    pub(super) fn begin(&mut self, id: &str, version: &str, phase: Phase) {
        if self.first.get(id).is_some_and(|f| f.version == version) {
            if phase != Phase::Installing && self.first[id].elapsed_ms.is_none() {
                self.mark(id, phase);
            }
            return;
        }
        self.first.insert(
            id.into(),
            First {
                version: version.into(),
                started_ms: chrono::Utc::now().timestamp_millis(),
                elapsed_ms: None,
                phase,
                recovered_from: None,
            },
        );
        self.recent.remove(id);
        self.persist();
    }

    pub(super) fn clear_live(&mut self, id: &str) {
        self.recent.remove(id);
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.clear_live(id);
        if self.first.remove(id).is_some() {
            self.persist();
        }
    }

    pub(super) fn mark(&mut self, id: &str, phase: Phase) {
        let live = self.recent.entry(id.into()).or_insert((phase, None));
        live.0 = phase;
        if phase == Phase::Ready {
            live.1 = Some(Instant::now());
        }
        let Some(first) = self.first.get_mut(id) else {
            return;
        };
        if first.elapsed_ms.is_some() || first.phase == phase {
            return;
        }
        first.phase = phase;
        if phase == Phase::Ready {
            first.elapsed_ms = Some(
                chrono::Utc::now()
                    .timestamp_millis()
                    .saturating_sub(first.started_ms)
                    .max(0),
            );
        } else if matches!(phase, Phase::Error | Phase::Connection | Phase::Invalid) {
            first.recovered_from = Some(phase);
        }
        self.persist();
    }

    pub(super) fn output(
        &mut self,
        id: &str,
        r: &Record,
        result: &std::result::Result<Option<Output>, String>,
        matched: bool,
    ) {
        if !r.enabled || !self.first.contains_key(id) {
            return;
        }
        let Some(m) = r.package.as_ref().map(|p| &p.manifest) else {
            return;
        };
        let phase = if m.setup.as_ref().is_some_and(|s| s.should_ask(r, m)) {
            Phase::Setup
        } else if matches!(
            LocalPlugins::start_for_record(r),
            first_use::Start::Connect | first_use::Start::Authorize
        ) {
            Phase::Access
        } else {
            match result {
                Err(_) => Phase::Error,
                Ok(None) => Phase::Connection,
                Ok(Some(output)) => match output.status.as_ref().map(|s| s.state) {
                    Some(StatusState::Error) => Phase::Invalid,
                    _ if r.codex_tasks_granted && !matched => Phase::Waiting,
                    Some(StatusState::Offline) => Phase::Connection,
                    None if m.is_status_page() => Phase::Waiting,
                    _ if m.provider() == Some(native_source::Provider::Wechat) && !matched => {
                        Phase::Waiting
                    }
                    _ => Phase::Ready,
                },
            }
        };
        self.mark(id, phase);
    }

    fn line(
        &self,
        id: &str,
        r: &Record,
        fetch: Option<&source_https::FetchState>,
    ) -> Option<String> {
        let record = self.first.get(id)?;
        let m = &r.package.as_ref()?.manifest;
        if record.version != m.version {
            return None;
        }
        let (mut phase, last) = self.recent.get(id).copied().unwrap_or((record.phase, None));
        if m.setup.as_ref().is_some_and(|s| s.should_ask(r, m)) {
            phase = Phase::Setup;
        } else if matches!(
            LocalPlugins::start_for_record(r),
            first_use::Start::Connect | first_use::Start::Authorize
        ) {
            phase = Phase::Access;
        }
        // 重画和改设置可能只用了缓存。联网来源以实际请求时间为准。
        let age = if m.network.is_some() {
            fetch
                .and_then(|state| state.last_success.as_ref())
                .and_then(|at| {
                    chrono::Local::now()
                        .signed_duration_since(*at)
                        .to_std()
                        .ok()
                })
        } else {
            last.map(|at| at.elapsed())
        };
        let mut message = if !r.enabled && (record.elapsed_ms.is_some() || phase == Phase::Waiting)
        {
            crate::tr!("已停用", "Disabled")
        } else {
            match phase {
                Phase::Installing => crate::tr!("正在安装", "Installing"),
                Phase::Setup => crate::tr!("待完成首次设置", "Finish setup"),
                Phase::Access => crate::tr!("待确认访问范围", "Review access"),
                Phase::Waiting if m.provider() == Some(native_source::Provider::Wechat) => {
                    crate::tr!(
                        "等待新微信通知，可先测试显示",
                        "Waiting for a new WeChat alert. Try a sample."
                    )
                }
                Phase::Waiting if r.codex_tasks_granted => crate::tr!(
                    "等待本机 Codex 任务，请检查接入和 Hooks 信任",
                    "Waiting for a local Codex task. Check the connection and hook trust."
                ),
                Phase::Waiting => crate::tr!("正在准备首个结果", "Waiting for first result"),
                Phase::Ready if m.https_post() => crate::tr!(
                    "已可输入，确认后才发送",
                    "Ready for input. Confirm to send."
                ),
                Phase::Ready if m.source_https_optional && r.source_grant().is_none() => {
                    crate::tr!(
                        "离线内容已就绪，按需连接更新",
                        "Using offline content. Connect for updates."
                    )
                }
                Phase::Ready if matches!(r.source_grant(), Some(SourceGrant::TokenUsage)) => {
                    crate::tr!(
                        "已读取快照，统计时间见插件页",
                        "Snapshot read. See the plugin for its timestamp."
                    )
                }
                Phase::Ready if r.source_grant().is_some() && age.is_some() => {
                    crate::tr!("已收到数据", "Data received")
                }
                Phase::Ready => crate::tr!("已可使用", "Ready"),
                Phase::Connection => crate::tr!("连接未就绪", "Connection unavailable"),
                Phase::Invalid => crate::tr!("插件报告异常", "Plugin reported an error"),
                Phase::Error => crate::tr!("运行未完成，请重试", "Retry the plugin"),
            }
        }
        .to_owned();
        if let Some(ago) = age.filter(|_| {
            r.enabled
                && r.source_grant().is_some()
                && !m.https_post()
                && !matches!(r.source_grant(), Some(SourceGrant::TokenUsage))
                && m.provider() != Some(native_source::Provider::Wechat)
        }) {
            if ago < Duration::from_secs(60) {
                message.push_str(crate::tr!(" · 刚刚读取成功", " · Just read successfully"));
            } else {
                message.push_str(&crate::tr!(" · 上次读取成功在 {} 分钟前"," · Last read {} min ago";ago.as_secs()/60));
            }
        }
        if let Some(ms) = record.elapsed_ms {
            let seconds = ms as f64 / 1000.;
            message.push_str(&if seconds < 60. {
                crate::tr!(" · 首次可用 {:.1} 秒"," · First ready in {:.1}s";seconds)
            } else {
                crate::tr!(" · 首次可用 {} 分钟"," · First ready in {} min";ms/60000)
            });
        }
        Some(message)
    }
}

impl LocalPlugins {
    pub(super) fn guide_health(&self, id: &str) -> Option<String> {
        let record = self.records.get(id)?;
        let mut line = self.health.line(id, record, self.source_fetch.get(id))?;
        if let Some(reason) = self.offline_hints.get(id).cloned().or_else(|| {
            self.source_fetch
                .get(id)?
                .failures()
                .next()
                .map(|(_, reason)| reason.description())
        }) {
            line.push_str(" · ");
            line.push_str(&reason);
        }
        Some(line)
    }
}

#[cfg(test)]
#[test]
fn first_use_health_keeps_one_sanitized_result_per_version() {
    let root = std::env::temp_dir().join(format!(
        "daozai-onboarding-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    fs::create_dir_all(&root).unwrap();
    let mut health = Health::open(&root);
    let id = "demo.clock";
    health.begin(id, "1.0.0", Phase::Installing);
    health.mark(id, Phase::Connection);
    health.mark(id, Phase::Ready);
    let first = fs::read(&health.path).unwrap();
    health.mark(id, Phase::Error);
    assert_eq!(first, fs::read(&health.path).unwrap());
    let mut reload = Health::open(&root);
    assert_eq!(reload.first[id].recovered_from, Some(Phase::Connection));
    assert!(reload.first[id].elapsed_ms.is_some());
    assert!(reload.recent.is_empty());
    reload.begin(id, "1.1.0", Phase::Access);
    assert_eq!(reload.first.len(), 1);
    assert_eq!(reload.first[id].elapsed_ms, None);
    reload.remove(id);
    assert!(Health::open(&root).first.is_empty());
    fs::remove_file(reload.path).unwrap();
    fs::remove_dir(root).unwrap();
}

#[cfg(test)]
#[test]
fn first_use_health_uses_the_fetch_time_when_the_page_redraws_cached_values() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "daozai-source-age-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    let id = "example.gold-price";
    let mut host = LocalPlugins::open(root.clone());
    host.install(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples/gold-price/plugin.json"),
    )?;
    let grant = host.records[id].network().unwrap().grant("")?;
    host.set_source_grant(id, Some(grant))?;
    host.enable(id, true)?;
    let version = host.records[id]
        .package
        .as_ref()
        .unwrap()
        .manifest
        .version
        .clone();
    host.health.begin(id, &version, Phase::Waiting);
    host.source_fetch.entry(id.into()).or_default().last_success =
        Some(chrono::Local::now() - chrono::Duration::minutes(12));
    host.health.mark(id, Phase::Ready);
    let line = host.guide_health(id).unwrap();
    assert!(
        !line.contains("刚刚更新") && line.contains("12 分钟前"),
        "{line}"
    );
    host.health.mark(id, Phase::Connection);
    let line = host.guide_health(id).unwrap();
    assert!(
        line.contains("连接未就绪") && line.contains("12 分钟前"),
        "{line}"
    );
    drop(host);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(test)]
#[test]
fn first_use_codex_waits_for_an_actual_task_even_if_quota_is_available() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "daozai-first-codex-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    let id = "example.codex-tasks";
    let mut host = LocalPlugins::open(root.clone());
    host.install(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples/codex-tasks/plugin.json"),
    )?;
    host.set_codex_tasks_grant(id, true)?;
    host.enable(id, true)?;
    host.health.begin(id, "1.0.0", Phase::Waiting);
    let result = Ok(Some(serde_json::from_value(
        json!({"status":{"state":"idle","label":"Codex"}}),
    )?));
    host.health.output(id, &host.records[id], &result, false);
    assert!(host.guide_health(id).unwrap().contains("Codex"));
    assert!(host.health.first[id].elapsed_ms.is_none());
    host.health.output(id, &host.records[id], &result, true);
    assert!(host.health.first[id].elapsed_ms.is_some());
    drop(host);
    fs::remove_dir_all(root)?;
    Ok(())
}

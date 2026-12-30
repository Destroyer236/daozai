//! 只升级当前来源中已经安装的包。批次固定版本和摘要，授权仍由用户逐项确认。
use super::*;
use first_use::Start;
use std::collections::VecDeque;

#[derive(Clone)]
pub(super) struct Upgrade {
    pub id: String,
    pub name: String,
    pub old: String,
    pub new: String,
    official: bool,
    digest: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    seen: String,
    // 只记版本和需核对的包摘要，不保存授权、地址或密钥。
    pending: BTreeMap<String, String>,
    #[serde(default)]
    review: BTreeMap<String, String>,
}

#[derive(Default)]
pub(super) struct Center {
    saved: Saved,
    checking: bool,
    checked: bool,
    pub open: bool,
    pub details: bool,
    pub returning: bool,
    pub total: usize,
    pub installed: usize,
    pub failed: BTreeMap<String, String>,
    pub current: Option<Upgrade>,
    queue: VecDeque<Upgrade>,
}

impl Center {
    pub(super) fn running(&self) -> bool {
        self.current.is_some()
    }
    pub(super) fn completed(&self) -> usize {
        self.total
            .saturating_sub(self.queue.len() + usize::from(self.running()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Need {
    Permission,
    Connect,
    Review,
}

impl LocalPlugins {
    pub(super) fn restore_upgrade_center(&mut self) {
        self.upgrade.saved = bounded(&self.dir.join("plugin-upgrades.json"), 128 * 1024)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        self.upgrade.checked = self.upgrade.saved.seen == env!("CARGO_PKG_VERSION")
            || !self
                .records
                .values()
                .any(|r| r.from_market && r.official_market && r.package.is_some());
    }

    fn remember_upgrades(&mut self) {
        let saved = &self.upgrade.saved;
        if let Ok(bytes) = serde_json::to_vec(saved) {
            if crate::model::atomic_write(&self.dir.join("plugin-upgrades.json"), &bytes).is_err() {
                self.notice = crate::tr!(
                    "插件升级提醒未能保存，下次启动可能再次显示",
                    "Could not save this reminder. It may appear again."
                )
                .into();
            }
        }
    }

    pub(super) fn dismiss_upgrade_offer(&mut self) {
        self.upgrade.open = false;
        self.upgrade.details = false;
        if self.upgrade.running() {
            return;
        }
        self.upgrade.total = 0;
        self.upgrade.installed = 0;
        self.upgrade.failed.clear();
        if self.upgrade.saved.seen != env!("CARGO_PKG_VERSION") {
            self.upgrade.saved.seen = env!("CARGO_PKG_VERSION").into();
            self.remember_upgrades();
        }
    }

    // 每个本体版本只主动提醒一次。网络失败不记为已查，下一次启动仍可重试。
    pub(crate) fn plugin_upgrade_prompt(&mut self, safe: bool) -> bool {
        if self.upgrade.checked || crate::model::plugin_trial() {
            return false;
        }
        if !self.upgrade.checking {
            self.upgrade.checking = true;
            self.load_official_catalog(true);
        }
        if self.market_view_syncing(market_state::MarketView::Online)
            || !safe
            || self.market_busy()
            || self.first_use.is_some()
            || self.upgrade.open
        {
            return false;
        }
        // 基础目录或旧缓存仍可浏览。等本次兼容目录也校验成功，再记录本次提醒。
        if self.market_view_error(market_state::MarketView::Online).is_some()
            || !self.market_catalog(true).is_some_and(|catalog| catalog.upgrades_synced)
        {
            return false;
        }
        self.upgrade.checked = true;
        if self.upgrade_offers().is_empty() && self.upgrade_needs().is_empty() {
            self.dismiss_upgrade_offer();
            return false;
        }
        self.upgrade.open = true;
        true
    }

    fn upgrade_offer(&self, id: &str) -> Option<Upgrade> {
        let r = self.records.get(id)?;
        let old = &r.package.as_ref()?.manifest;
        let catalog = self.market_catalog(r.official_market)?;
        let entry = catalog.entries.iter().find(|e| e.id == id)?;
        if self.market_status(&catalog, entry) != market_state::MarketStatus::Update {
            return None;
        }
        Some(Upgrade {
            id: id.into(),
            name: old.name.clone(),
            old: old.version.clone(),
            new: entry.version.clone(),
            official: r.official_market,
            digest: entry.sha256.clone(),
        })
    }

    pub(super) fn upgrade_offers(&self) -> Vec<Upgrade> {
        // 有正式集市安装记录时，开发者本地目录不随正式升级一起安装。
        let official = self
            .records
            .values()
            .any(|r| r.from_market && r.official_market);
        self.records
            .iter()
            .filter(|(_, r)| r.from_market && r.official_market == official)
            .filter_map(|(id, _)| self.upgrade_offer(id))
            .filter(|offer| self.upgrade.saved.review.get(&offer.id) != Some(&offer.digest))
            .collect()
    }

    fn still_available(&self, item: &Upgrade) -> bool {
        self.upgrade_offer(&item.id).is_some_and(|available| {
            available.old == item.old
                && available.new == item.new
                && available.digest == item.digest
                && available.official == item.official
        })
    }

    fn need_after_upgrade(&self, id: &str, version: &str) -> Option<Need> {
        let r = self.records.get(id)?;
        let m = &r.package.as_ref()?.manifest;
        if !r.enabled || r.status_page_disabled || r.market_revoked || m.version != version {
            return None;
        }
        match Self::start_for_record(r) {
            Start::Authorize => Some(Need::Permission),
            Start::Connect => Some(Need::Connect),
            _ => None,
        }
    }

    pub(super) fn upgrade_needs(&self) -> Vec<(String, Need)> {
        let mut items = Vec::new();
        for (id, version) in &self.upgrade.saved.pending {
            if let Some(need) = self.need_after_upgrade(id, version) {
                items.push((id.clone(), need));
            }
        }
        for (id, digest) in &self.upgrade.saved.review {
            if self.upgrade_offer(id).is_some_and(|u| &u.digest == digest) {
                items.retain(|(key, _)| key != id);
                items.push((id.clone(), Need::Review));
            }
        }
        items
    }

    pub(super) fn clear_resolved_upgrades(&mut self) {
        let mut pending = std::mem::take(&mut self.upgrade.saved.pending);
        let before = pending.len();
        pending.retain(|id, v| self.need_after_upgrade(id, v).is_some());
        self.upgrade.saved.pending = pending;
        if self.upgrade.saved.pending.len() != before {
            self.remember_upgrades();
        }
    }

    pub(super) fn start_upgrades(&mut self, offers: Vec<Upgrade>) {
        if self.market_busy() || offers.is_empty() {
            return;
        }
        self.upgrade.open = true;
        self.upgrade.checked = true;
        self.upgrade.details = false;
        self.upgrade.total = offers.len();
        self.upgrade.installed = 0;
        self.upgrade.failed.clear();
        self.upgrade.queue = offers.into();
        self.notice.clear();
        self.next_upgrade();
    }

    fn next_upgrade(&mut self) {
        while let Some(item) = self.upgrade.queue.pop_front() {
            if !self.still_available(&item) {
                self.upgrade.failed.insert(
                    item.id,
                    crate::tr!(
                        "版本或来源已变化，请刷新集市",
                        "Version or source changed. Refresh the market."
                    )
                    .into(),
                );
                continue;
            }
            match self.market_action(item.official, &item.id) {
                Ok(()) => {
                    self.upgrade.current = Some(item);
                    return;
                }
                Err(error) => {
                    self.upgrade.failed.insert(item.id, error.to_string());
                }
            }
        }
        self.upgrade.saved.seen = env!("CARGO_PKG_VERSION").into();
        self.remember_upgrades();
        if !self.upgrade.open {
            let done = self.upgrade.installed;
            let failed = self.upgrade.failed.len();
            self.notice = if failed > 0 {
                crate::tr!("已升级 {done} 款，{failed} 款未完成，可在插件升级中心重试","{done} updated. Retry {failed} in Plugin updates.";)
            } else {
                crate::tr!("已升级 {done} 款插件，设置和数据已保留","{done} plugins updated. Settings and data were kept.";)
            };
        }
    }

    pub(super) fn finish_reviewed_upgrade(&mut self, id: &str) {
        self.upgrade.saved.review.remove(id);
        self.upgrade.installed += 1;
        if let Some(p) = self.records.get(id).and_then(|r| r.package.as_ref()) {
            let version = &p.manifest.version;
            if self.need_after_upgrade(id, version).is_some() {
                self.upgrade
                    .saved
                    .pending
                    .insert(id.into(), version.clone());
                self.request_start(id);
            }
        }
        self.remember_upgrades();
    }

    pub(super) fn batch_target_valid(&self) -> bool {
        self.upgrade
            .current
            .as_ref()
            .is_some_and(|u| self.still_available(u))
    }

    pub(super) fn batch_finished_item(
        &mut self,
        result: std::result::Result<bool, String>,
        review: bool,
    ) {
        let Some(item) = self.upgrade.current.take() else {
            return;
        };
        match result {
            Err(e) => {
                self.upgrade.failed.insert(item.id, e);
            }
            Ok(_) if review => {
                self.upgrade.saved.review.insert(item.id, item.digest);
                self.remember_upgrades();
            }
            Ok(needs_action) => {
                self.upgrade.installed += 1;
                self.upgrade.saved.review.remove(&item.id);
                self.upgrade.saved.pending.remove(&item.id);
                if needs_action && self.need_after_upgrade(&item.id, &item.new).is_some() {
                    self.upgrade.saved.pending.insert(item.id, item.new);
                    self.remember_upgrades();
                }
            }
        }
        self.next_upgrade();
    }
}

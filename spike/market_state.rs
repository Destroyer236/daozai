use super::{market, market_metrics, *};
use std::{cmp::Ordering, collections::BTreeSet, fs, io::Read, sync::Arc, thread::JoinHandle, time::Instant};

const FAVORITES_FILE: &str = "market-favorites.json";
const FAVORITES_LIMIT: u64 = 256 * 1024;
const MARKET_LISTINGS_FILE: &str = "market-listings.json";
const MARKET_LISTINGS_LIMIT: u64 = 256 * 1024;
const MARKET_LISTINGS_INTERVAL: Duration = Duration::from_secs(15 * 60);
const MARKET_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum MarketView {
    Online,
    Local,
}

impl MarketView {
    pub(super) fn is_online(self) -> bool {
        self != Self::Local
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarketStatus {
    Install,
    Update,
    Installed,
    OtherSource,
    Unavailable,
    Revoked,
}

pub(super) struct MarketJob {
    id: String,
    update: bool,
    cancelled: bool,
    start_after_install: bool,
    result: JoinHandle<(Option<String>, std::result::Result<PreparedMarketRecord, String>)>,
}

struct PreparedMarketRecord {
    record: Record,
    file_review_hash: Option<String>,
}

pub(super) struct PendingFileUpdate {
    id: String,
    record: Record,
    sha256: String,
}

#[derive(Clone)]
struct OfficialImage {
    png: CoverPng,
    profile: Option<first_use::Profile>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct MarketListings {
    known: BTreeSet<String>,
    unread: BTreeSet<String>,
}

#[derive(Default)]
pub(super) struct OfficialMarket {
    listings: Option<MarketListings>,
    catalog: Option<Arc<market::Catalog>>,
    last_sync_attempt: Option<Instant>,
    sync_job: Option<JoinHandle<std::result::Result<market::Catalog, String>>>,
    error: Option<String>,
    image_job: Option<(String, JoinHandle<Option<OfficialImage>>)>,
    images: BTreeMap<String, Option<OfficialImage>>,
    #[cfg(test)]
    test_index: Option<url::Url>,
}

impl LocalPlugins {
    fn saved_market_path(&self) -> Option<PathBuf> {
        let json = bounded(&self.dir.join("market-catalog.json"), 128 * 1024).ok()?;
        serde_json::from_str(&json).ok()
    }

    pub(super) fn restore_market_catalog(&mut self) {
        self.official_market.listings = bounded(&self.dir.join(MARKET_LISTINGS_FILE), MARKET_LISTINGS_LIMIT)
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok());
        self.market_catalog = if crate::model::plugin_trial(){
            market::Catalog::trial_path().and_then(|path| match market::Catalog::open(&path) {
                Ok(catalog)=>Some(Arc::new(catalog)),
                Err(error)=>{self.notice=error.to_string();None}
            })
        }else{
            self.saved_market_path().and_then(|path|market::Catalog::open(&path).ok()).map(Arc::new)
        };
        if let Some(catalog) = self.market_catalog.clone() {
            self.apply_market_revocations(&catalog);
        }
        let mut favorites: BTreeMap<String, String> =
            bounded(&self.dir.join(FAVORITES_FILE), FAVORITES_LIMIT)
                .ok()
                .and_then(|contents| serde_json::from_str(&contents).ok())
                .unwrap_or_default();
        favorites.retain(|id, name| {
            valid_id(id) && !name.trim().is_empty() && name.chars().count() <= 80
        });
        self.market_favorites = favorites;
    }

    pub(super) fn restore_official_revocations(&mut self) {
        #[cfg(not(test))]
        if self.records.values().any(|record| record.official_market && record.package.is_some()) {
            if let Ok(index) = market::official_index_url() {
                let path = market::official_cache_path(&self.dir, &index);
                if let Ok(catalog) = market::Catalog::restore_official(path, index) {
                    self.apply_market_revocations(&catalog);
                    self.official_market.catalog = Some(Arc::new(catalog));
                }
            }
        }
    }

    fn record_matches_market(&self, record: &Record, catalog: &market::Catalog) -> bool {
        record.from_market
            && record.official_market == catalog.is_official()
            && (record.origin == catalog.path
                || (record.official_market && market::is_legacy_preview_origin(
                    &self.dir, &record.origin, &catalog.path,
                )))
    }

    fn apply_market_revocations(&mut self, catalog: &market::Catalog) {
        for entry in &catalog.entries {
            let Some(mut record) = self.records.get(&entry.id).filter(|record| {
                self.record_matches_market(record, catalog)
                    && !record.market_revoked
                    && record.package.as_ref().is_some_and(|package| entry.revokes(&package.manifest.version))
            }).cloned() else {
                continue;
            };
            record.enabled = false;
            record.market_revoked = true;
            self.forget_view(&entry.id);
            if let Err(error) = self.put(&entry.id, record) {
                let record = self.records.get_mut(&entry.id).unwrap();
                record.enabled = false;
                record.market_revoked = true;
                self.cancel_market(&entry.id);
                self.refresh_page_shortcuts();
                self.sync_wireless();
                self.notice = format!("插件已停用，无法保存撤回状态：{error}");
            }
        }
    }

    pub(super) fn favorites(&self) -> &BTreeMap<String, String> {
        &self.market_favorites
    }

    pub(super) fn is_favorite(&self, id: &str) -> bool {
        self.market_favorites.contains_key(id)
    }

    pub(super) fn set_favorite(&mut self, entry: &market::Entry, saved: bool) -> Result<()> {
        if !saved {
            return self.remove_favorite(&entry.id);
        }
        if self.is_favorite(&entry.id) {
            return Ok(());
        }
        let mut favorites = self.market_favorites.clone();
        favorites.insert(entry.id.clone(), entry.name.clone());
        self.save_favorites(favorites)
    }

    pub(super) fn remove_favorite(&mut self, id: &str) -> Result<()> {
        if !self.is_favorite(id) {
            return Ok(());
        }
        let mut favorites = self.market_favorites.clone();
        favorites.remove(id);
        self.save_favorites(favorites)
    }

    fn save_favorites(&mut self, favorites: BTreeMap<String, String>) -> Result<()> {
        let contents = serde_json::to_vec(&favorites)?;
        if contents.len() as u64 > FAVORITES_LIMIT {
            return Err(fail("已达到本机收藏上限"));
        }
        crate::model::atomic_write(&self.dir.join(FAVORITES_FILE), &contents)?;
        self.market_favorites = favorites;
        self.sync_market_favorites();
        Ok(())
    }

    fn sync_market_favorites(&mut self) {
        let official_ids = self
            .official_market
            .catalog
            .iter()
            .filter(|catalog| catalog.is_official())
            .flat_map(|catalog| catalog.entries.iter().map(|entry| entry.id.as_str()));
        self.market_metrics
            .sync_favorites(&self.market_favorites, official_ids);
    }

    pub(super) fn market_view_counts(
        &self,
        view: MarketView,
        id: &str,
    ) -> Option<market_metrics::Counts> {
        self.view_metrics(view)?.counts(id)
    }

    pub(super) fn market_view_repaint_delay(&self, view: MarketView) -> Option<Duration> {
        self.view_metrics(view)?.repaint_delay()
    }

    fn view_metrics(&self, view: MarketView) -> Option<&market_metrics::MarketMetrics> {
        match view {
            MarketView::Online => Some(&self.market_metrics),
            MarketView::Local => None,
        }
    }

    pub(super) fn set_market_catalog(&mut self, path: &Path) -> Result<()> {
        if self.market_busy() {
            return Err(fail("请等待当前集市操作完成"));
        }
        let catalog = market::Catalog::open(path)?;
        crate::model::atomic_write(
            &self.dir.join("market-catalog.json"),
            &serde_json::to_vec(&catalog.path)?,
        )?;
        self.apply_market_revocations(&catalog);
        self.market_catalog = Some(Arc::new(catalog));
        Ok(())
    }

    pub(super) fn refresh_market_catalog(&mut self) -> Result<()> {
        if self.market_busy() {
            return Err(fail("请等待当前集市操作完成"));
        }
        let path = self
            .market_catalog
            .as_ref()
            .map(|catalog| catalog.path.clone())
            .or_else(|| self.saved_market_path())
            .ok_or_else(|| fail("请先选择测试集市目录"))?;
        let catalog = market::Catalog::open(&path)?;
        self.apply_market_revocations(&catalog);
        self.market_catalog = Some(Arc::new(catalog));
        Ok(())
    }

    pub(crate) fn poll_market_listings(&mut self) -> Duration {
        self.poll_market();
        if self.official_market.last_sync_attempt.is_none_or(|last| last.elapsed() >= MARKET_LISTINGS_INTERVAL) {
            self.load_official_catalog(self.official_market.last_sync_attempt.is_some());
        }
        if self.market_view_syncing(MarketView::Online) {
            Duration::from_millis(32)
        } else {
            self.official_market.last_sync_attempt
                .map_or(MARKET_LISTINGS_INTERVAL, |last| MARKET_LISTINGS_INTERVAL.saturating_sub(last.elapsed()))
        }
    }

    fn observe_market_listings(&mut self, catalog: &market::Catalog) {
        // 首次看到的正式目录建立基线，之后仅把第一次出现的插件加入未读。
        let has_baseline = self.official_market.listings.is_some();
        let mut next = self.official_market.listings.clone().unwrap_or_default();
        for entry in &catalog.entries {
            if next.known.insert(entry.id.clone()) && has_baseline && !entry.revokes(&entry.version) {
                next.unread.insert(entry.id.clone());
            }
        }
        next.unread.retain(|id| catalog.entries.iter().any(|entry| {
            entry.id == *id && !entry.revokes(&entry.version)
        }));
        if self.official_market.listings.as_ref() != Some(&next) {
            self.save_market_listings(next);
        }
    }

    fn save_market_listings(&mut self, listings: MarketListings) {
        let result = serde_json::to_vec(&listings).map_err(std::io::Error::from).and_then(|bytes| {
            crate::model::atomic_write(&self.dir.join(MARKET_LISTINGS_FILE), &bytes)
        });
        self.official_market.listings = Some(listings);
        if let Err(error) = result {
            self.notice = error.to_string();
        }
    }

    pub(super) fn unread_market_listings(&self) -> impl Iterator<Item = &market::Entry> {
        self.official_market.catalog.iter().flat_map(|catalog| &catalog.entries).filter(|entry| {
            self.official_market.listings.as_ref().is_some_and(|listings| listings.unread.contains(&entry.id))
        })
    }

    pub(super) fn mark_market_listings_read(&mut self) {
        if let Some(mut listings) = self.official_market.listings.clone() {
            listings.unread.clear();
            self.save_market_listings(listings);
        }
    }

    pub(super) fn ensure_official_catalog(&mut self) {
        self.load_official_catalog(false);
    }

    pub(super) fn load_official_catalog(&mut self, refresh: bool) {
        if crate::model::plugin_trial(){return;}
        let official = &mut self.official_market;
        if !official.can_load(refresh, Instant::now()) {
            return;
        }
        self.market_metrics.request_refresh(refresh);
        #[cfg(not(test))]
        let index = market::official_index_url().map(Some);
        #[cfg(test)]
        let index = Ok(official.test_index.clone());
        if !official.load(&self.dir, index, refresh) {
            return;
        }
        if let Some(catalog) = official.catalog.clone() {
            self.observe_market_listings(&catalog);
            self.apply_market_revocations(&catalog);
        }
        self.sync_market_favorites();
    }

    pub(super) fn load_market_view(&mut self, view: MarketView, refresh: bool) -> Result<()> {
        match view {
            MarketView::Online => self.load_official_catalog(refresh),
            MarketView::Local if refresh => self.refresh_market_catalog()?,
            MarketView::Local => {}
        }
        Ok(())
    }

    pub(super) fn market_view_syncing(&self, view: MarketView) -> bool {
        self.view_market(view)
            .is_some_and(|market| market.sync_job.is_some())
    }

    #[cfg(test)]
    pub(super) fn set_official_test_index(&mut self, index: url::Url) {
        self.official_market.test_index = Some(index);
    }

    pub(super) fn market_view_error(&self, view: MarketView) -> Option<&str> {
        self.view_market(view)?.error.as_deref()
    }

    fn view_market(&self, view: MarketView) -> Option<&OfficialMarket> {
        match view {
            MarketView::Online => Some(&self.official_market),
            MarketView::Local => None,
        }
    }

    pub(super) fn market_view_catalog(&self, view: MarketView) -> Option<Arc<market::Catalog>> {
        match self.view_market(view) {
            Some(market) => market.catalog.clone(),
            None => self.market_catalog.clone(),
        }
    }

    pub(super) fn market_catalog(&self, official: bool) -> Option<Arc<market::Catalog>> {
        self.market_view_catalog(if official { MarketView::Online } else { MarketView::Local })
    }

    pub(crate) fn release_market_images(&mut self) {
        self.official_market.images.clear();
        // 保留在途任务的单线程限流，窗口关掉后不再把返回的图片放回内存。
        if let Some((key, _)) = &mut self.official_market.image_job {
            key.clear();
        }
    }

    pub(super) fn official_cover(
        &mut self,
        catalog: &Arc<market::Catalog>,
        entry: &market::Entry,
    ) -> Option<std::result::Result<CoverPng, ()>> {
        self.official_image(&entry.sha256, catalog, entry, |catalog, entry| {
            let package = catalog.load(entry).ok()?;
            let profile = first_use::Profile::from_package(&package);
            Some(OfficialImage { png: package.cover?, profile: Some(profile) })
        })
        .map(|result| result.map(|image| image.png))
    }

    pub(super) fn official_profile(&self, entry: &market::Entry) -> Option<&first_use::Profile> {
        self.official_market.images.get(&entry.sha256)?.as_ref()?.profile.as_ref()
    }

    pub(super) fn official_avatar(
        &mut self,
        catalog: &Arc<market::Catalog>,
        entry: &market::Entry,
    ) -> Option<std::result::Result<CoverPng, ()>> {
        let Some(name) = entry.avatar_name().filter(|_| catalog.is_official()) else {
            return Some(Err(()));
        };
        self.official_image(name, catalog, entry, |catalog, entry| {
            let png = catalog.avatar_png(entry.avatar_name()?)?;
            Some(OfficialImage { png, profile: None })
        })
        .map(|result| result.map(|image| image.png))
    }

    fn official_image(
        &mut self,
        key: &str,
        catalog: &Arc<market::Catalog>,
        entry: &market::Entry,
        load: fn(&market::Catalog, &market::Entry) -> Option<OfficialImage>,
    ) -> Option<std::result::Result<OfficialImage, ()>> {
        let official = &mut self.official_market;
        if let Some(image) = official.images.get(key) {
            return Some(image.clone().ok_or(()));
        }
        if official.image_job.is_none() {
            let (catalog, entry) = (Arc::clone(catalog), entry.clone());
            official.image_job = Some((
                key.to_owned(),
                std::thread::spawn({
                    let key = key.to_owned();
                    move || {
                        let path = catalog.image_cache_path(&key);
                        cached_official_image(path.as_deref(), || load(&catalog, &entry))
                    }
                }),
            ));
        }
        None
    }

    pub(super) fn market_status(
        &self,
        catalog: &market::Catalog,
        entry: &market::Entry,
    ) -> MarketStatus {
        if entry.revokes(&entry.version) {
            return MarketStatus::Revoked;
        }
        let Some(record) = self.records.get(&entry.id) else {
            return MarketStatus::Install;
        };
        if !self.record_matches_market(record, catalog)
        {
            return MarketStatus::OtherSource;
        }
        let Some(package) = &record.package else {
            return MarketStatus::Install;
        };
        match market::compare_versions(&entry.version, &package.manifest.version) {
            Some(Ordering::Greater) => MarketStatus::Update,
            Some(Ordering::Equal) => MarketStatus::Installed,
            _ => MarketStatus::Unavailable,
        }
    }

    pub(super) fn market_busy(&self) -> bool {
        self.market_job.is_some() || self.market_file_update.is_some()
    }

    pub(super) fn market_job_id(&self) -> Option<&str> {
        self.market_job.as_ref().map(|job| job.id.as_str())
    }

    pub(super) fn market_pending(&self) -> bool {
        self.market_job.is_some() || self.official_market.busy() || self.market_metrics.busy()
    }

    pub(super) fn cancel_market(&mut self, id: &str) {
        if let Some(job) = self.market_job.as_mut().filter(|job| job.id == id) {
            job.cancelled = true;
        }
        if self.market_file_update.as_ref().is_some_and(|pending| pending.id == id) {
            self.market_file_update = None;
            self.notice = crate::tr!("插件状态已变化，请重新操作", "The plugin changed. Try again.").into();
        }
    }

    pub(super) fn market_file_update(&self) -> Option<(&str, &str)> {
        let manifest = &self.market_file_update.as_ref()?.record.package.as_ref()?.manifest;
        Some((&manifest.name, &manifest.version))
    }

    pub(super) fn resolve_market_file_update(&mut self, accept: bool) {
        let Some(mut pending) = self.market_file_update.take() else { return };
        if !accept {
            self.notice = crate::tr!("已取消更新，原版本和数据未变更。", "Update cancelled. The installed version and data are unchanged.").into();
            return;
        }
        let version = &pending.record.package.as_ref().unwrap().manifest.version;
        let still_offered = self.market_catalog(pending.record.official_market).is_some_and(|catalog| {
            catalog.path == pending.record.origin && catalog.entries.iter().any(|entry| {
                entry.id == pending.id && &entry.version == version
                    && entry.sha256 == pending.sha256 && !entry.revokes(version)
            })
        });
        if !still_offered {
            self.notice = crate::tr!("集市中的更新已变化，请重新检查。", "The market update changed. Check again.").into();
            return;
        }
        // Approval to install a package is not a grant to read any file.
        pending.record.source_grant = None;
        self.finish_market_record(&pending.id, true, Ok(pending.record), true);
    }

    pub(super) fn market_install_and_start(&mut self, official: bool, id: &str) -> Result<()> {
        self.market_action(official, id)?;
        if let Some(job) = self.market_job.as_mut().filter(|job| !job.update) {
            job.start_after_install = true;
            if let Some(catalog)=self.market_catalog(official){
                if let Some(entry)=catalog.entries.iter().find(|entry|entry.id==id){
                    self.health.begin(id,&entry.version,first_use_health::Phase::Installing);
                }
            }
        }
        Ok(())
    }

    pub(super) fn market_action(&mut self, official: bool, id: &str) -> Result<()> {
        if self.market_busy() {
            return Err(fail("请等待当前集市操作完成"));
        }
        let catalog = self
            .market_catalog(official)
            .ok_or_else(|| fail("集市目录尚未加载"))?;
        let entry = catalog
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| fail("集市没有这个插件"))?;
        let update = match self.market_status(&catalog, entry) {
            MarketStatus::Install => false,
            MarketStatus::Update => true,
            MarketStatus::Installed | MarketStatus::Unavailable => {
                return Err(fail("集市没有更高版本"));
            }
            MarketStatus::OtherSource => return Err(fail("请从原来源管理这个插件")),
            MarketStatus::Revoked => return Err(fail("此插件版本已撤回")),
        };
        let record = if let Some(record) = self.records.get(id) {
            record.clone()
        } else {
            if self.unreadable_record(id) {
                return Err(fail("已有无法读取的插件记录"));
            }
            new_market_record(&catalog.path, official)
        };
        let entry = entry.clone();
        self.market_job = Some(MarketJob {
            id: id.to_owned(),
            update,
            cancelled: false,
            start_after_install: false,
            result: std::thread::spawn(move || {
                let package = match catalog.load(&entry) {
                    Ok(package) => package,
                    Err(error) => return (None, Err(error.to_string())),
                };
                let version = catalog.is_official().then_some(entry.version);
                let mut record = record;
                record.presentation = entry.presentation.filter(|_| official);
                let adds_file_permission = record.package.as_ref().is_some_and(|old| {
                    adds_only_file_permission(&old.manifest, &package.manifest)
                });
                let result = prepare_record_with_file_review(record, package, &catalog.path, adds_file_permission)
                    .map(|record| PreparedMarketRecord {
                        record,
                        file_review_hash: adds_file_permission.then_some(entry.sha256),
                    })
                    .map_err(market_prepare_error);
                (version, result)
            }),
        });
        Ok(())
    }

    pub(super) fn poll_market(&mut self) {
        if self.official_market.poll() {
            if let Some(catalog) = self.official_market.catalog.clone() {
                self.observe_market_listings(&catalog);
                self.apply_market_revocations(&catalog);
            }
            self.sync_market_favorites();
        }
        if self.market_metrics.poll() {
            self.sync_market_favorites();
        }
        if !self
            .market_job
            .as_ref()
            .is_some_and(|job| job.result.is_finished())
        {
            return;
        }
        let job = self.market_job.take().unwrap();
        let (verified_version, result) = job
            .result
            .join()
            .unwrap_or_else(|_| (None, Err("集市校验线程退出".into())));
        if let Some(version) = verified_version {
            self.market_metrics.record_download(&job.id, version);
        }
        if self.upgrade.running() {
            if job.cancelled || !self.batch_target_valid() {
                let reason = crate::tr!("插件状态或版本已变化，请重新检查", "Package or version changed. Check again.");
                self.batch_finished_item(Err(reason.into()), false);
            } else if matches!(&result, Ok(p) if p.file_review_hash.is_some()) {
                // 新的文件读取声明需要单独确认，先继续其余更新。
                self.batch_finished_item(Ok(false), true);
            } else {
                self.finish_market_record(&job.id, true, result.map(|p| p.record), false);
            }
            return;
        }
        if job.cancelled {
            self.notice = "插件状态已变化，请重新操作".into();
            return;
        }
        match result {
            Ok(PreparedMarketRecord { record, file_review_hash: Some(sha256) }) => {
                self.market_file_update = Some(PendingFileUpdate { id: job.id.clone(), record, sha256 });
            }
            other => self.finish_market_record(
                &job.id,
                job.update,
                other.map(|prepared| prepared.record),
                false,
            ),
        }
        if job.start_after_install && !job.update {
            if self.records.get(&job.id).is_some_and(|r|r.package.is_some()){
                self.request_start(&job.id);
            }else{self.health.mark(&job.id,first_use_health::Phase::Error);}
        }
    }

    fn finish_market_record(
        &mut self,
        id: &str,
        update: bool,
        result: std::result::Result<Record, String>,
        new_file_permission: bool,
    ) {
        let mut needs_connection = false;
        let result = result.and_then(|mut record| {
            let version = &record.package.as_ref().unwrap().manifest.version;
            if self.market_catalog(record.official_market).is_some_and(|catalog| {
                catalog.path == record.origin && catalog.entries.iter().any(|entry| {
                    entry.id == id && entry.revokes(version)
                })
            }) {
                return Err("此插件版本已撤回".into());
            }
            // 撤回后更新时，等待用户重新启用材质。
            #[cfg(feature = "sdk-material")]
            if self.selected_material.as_deref() == Some(id)
                && self.records.get(id).is_some_and(|current| current.market_revoked)
            {
                self.activate_material(None, false).map_err(|error| error.to_string())?;
            }
            record.market_revoked = false;
            if let Some(current) = self.records.get(id) {
                needs_connection = reconcile_update(&mut record,current,new_file_permission);
            }
            self.put_source_update(id, record).map_err(|error| error.to_string())?;
            self.invalid.remove(id);
            self.forget_view(id);
            Ok(())
        });
        if self.upgrade.running() {
            self.batch_finished_item(result.map(|_| needs_connection), false);
            return;
        }
        if new_file_permission && self.upgrade.returning && result.is_ok() {
            self.finish_reviewed_upgrade(id);
            return;
        }
        self.notice = match result {
            Ok(()) if needs_connection => {
                self.request_start(id);
                "设置已保留。请确认新版插件的读取范围".into()
            }
            Ok(()) if update => "已更新，设置和数据已保留".into(),
            Ok(()) => "已安装。启用后开始运行".into(),
            Err(error) if update => format!("更新失败，原版本仍可用。{error}"),
            Err(error) => format!("安装失败。{error}"),
        };
    }
}

impl OfficialMarket {
    fn can_load(&self, refresh: bool, now: Instant) -> bool {
        self.sync_job.is_none()
            && (refresh || self.last_sync_attempt.is_none_or(|last| {
                now.saturating_duration_since(last) >= MARKET_REFRESH_INTERVAL
            }))
    }

    fn busy(&self) -> bool {
        self.sync_job.is_some() || self.image_job.is_some()
    }

    fn load(&mut self, dir: &Path, index: Result<Option<url::Url>>, refresh: bool) -> bool {
        let first_load = self.last_sync_attempt.is_none();
        self.last_sync_attempt = Some(Instant::now());
        let index = match index {
            Ok(Some(index)) => index,
            Ok(None) => return false,
            Err(error) => {
                self.error = Some(error.to_string());
                return false;
            }
        };
        let path = market::official_cache_path(dir, &index);
        if self.catalog.is_none() {
            self.catalog = market::Catalog::restore_official(path.clone(), index.clone())
                .ok()
                .map(Arc::new);
        }
        if first_load && !refresh && self.catalog.as_ref().is_some_and(|catalog| {
            catalog.recently_synced(MARKET_REFRESH_INTERVAL)
        }) {
            return true;
        }
        self.error = None;
        self.images.retain(|_, image| image.is_some());
        self.sync_job = Some(std::thread::spawn(move || {
            let catalog = market::Catalog::sync_official(path, index).map_err(|error| error.to_string())?;
            prune_official_images(&catalog);
            Ok(catalog)
        }));
        true
    }

    fn poll(&mut self) -> bool {
        let mut synced = false;
        if self
            .sync_job
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            let job = self.sync_job.take().unwrap();
            match job
                .join()
                .unwrap_or_else(|_| Err("同步集市时出现错误".into()))
            {
                Ok(catalog) => {
                    self.images.retain(|key, _| catalog.has_image(key));
                    self.catalog = Some(Arc::new(catalog));
                    synced = true;
                }
                Err(error) => self.error = Some(error),
            }
        }
        if self
            .image_job
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
        {
            let (key, job) = self.image_job.take().unwrap();
            if !key.is_empty() && self.catalog.as_ref().is_some_and(|catalog| catalog.has_image(&key)) {
                self.images.insert(key, job.join().unwrap_or(None));
            }
        }
        synced
    }
}

fn cached_official_image(
    path: Option<&Path>,
    load: impl FnOnce() -> Option<OfficialImage>,
) -> Option<OfficialImage> {
    if let Some(path) = path {
        let cached = (|| {
            // Windows canonical paths use a verbatim prefix. Normalize the parent only,
            // leaving the file itself for open_plain_file to validate.
            let file_path = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
            let file = super::cover::open_plain_file(&file_path, "集市图片缓存不是普通文件").ok()?;
            let mut bytes = Vec::new();
            file.take(super::cover::COVER_LIMIT + 1028).read_to_end(&mut bytes).ok()?;
            // 旧缓存只有材质标记，不能据此推断页面和权限。
            if bytes.pop()? != 2 { return None; }
            let high = bytes.pop()?;
            let size = u16::from_le_bytes([bytes.pop()?, high]) as usize;
            if size > 1024 { return None; }
            let start = bytes.len().checked_sub(size)?;
            let profile = serde_json::from_slice(&bytes[start..]).ok()?;
            bytes.truncate(start);
            Some(OfficialImage { png: CoverPng::decode(bytes).ok()?, profile })
        })();
        if cached.is_some() {
            return cached;
        }
    }
    let image = load()?;
    if let Some(path) = path {
        let mut bytes = image.png.bytes().to_vec();
        if let Ok(meta) = serde_json::to_vec(&image.profile) {
            bytes.extend_from_slice(&meta);
            bytes.extend_from_slice(&(meta.len() as u16).to_le_bytes());
            bytes.push(2);
            let _ = crate::model::atomic_write(path, &bytes);
        }
    }
    Some(image)
}

fn prune_official_images(catalog: &market::Catalog) {
    let Some(prefix) = catalog.image_cache_prefix() else { return };
    let Some(parent) = catalog.path.parent() else { return };
    let Ok(files) = fs::read_dir(parent) else { return };
    for file in files.flatten() {
        let name = file.file_name();
        let key = name.to_str().and_then(|name| name.strip_prefix(&prefix))
            .and_then(|name| name.strip_suffix(".cache"));
        if key.is_some_and(|key| market::valid_image_cache_key(key) && !catalog.has_image(key))
            && file.file_type().is_ok_and(|kind| kind.is_file())
        {
            let _ = fs::remove_file(file.path());
        }
    }
}

fn market_prepare_error(error: Box<dyn std::error::Error>) -> String {
    if error.is::<devtools::ScriptTimeout>() {
        crate::tr!("插件脚本检查超时。请重试。若仍失败，请反馈插件名称和版本。", "Plugin script validation timed out. Try again. If it persists, report the plugin name and version.").into()
    } else {
        error.to_string()
    }
}

#[cfg(all(test, windows))]
#[test]
fn input_status_component_upgrade_keeps_settings_and_enables_the_default_pin() -> Result<()> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!("daozai-input-upgrade-{}-{stamp}", std::process::id()));
    let mut host = LocalPlugins::open(dir.clone());
    let id = "daozai.input-status";
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples/input-status/plugin.json");
    let current = Package::read(&path)?;
    host.install(&path)?;
    let mut old = host.installed(id)?;
    let previous = &mut old.package.as_mut().unwrap().manifest;
    previous.version = "1.0.0".into();
    previous.owner = "status".into();
    previous.capabilities.extend(["status.page".into(), "status.canvas".into()]);
    old.enabled = true;
    old.values.insert("num".into(), "always".into());
    host.put(id, old.clone())?;
    host.set_pinned(id, false)?;
    let updated = prepare_record(old, current, &path)?;
    assert_eq!(updated.values["num"], "always");
    assert!(updated.enabled);
    host.put(id, updated)?;
    assert!(host.pinned_items().any(|(pinned, _)| pinned == id));
    assert!(host.status_pages().next().is_none());
    drop(host);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(test)]
#[test]
fn closing_settings_releases_market_images_even_if_a_load_finishes_late() -> Result<()> {
    let _guard = crate::ui_tests::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ctx = eframe::egui::Context::default();
    let mut app = crate::app::App::new(&ctx, crate::app::Options { fetch_lyrics: false, pet_idle: 1e9 });
    let dir = std::env::temp_dir().join(format!("daozai-market-close-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples/payday/plugin.json");
    market::pack(&sample, &dir.join("sample.zip"))?;
    market::submit(&dir.join("sample.zip"), &dir.join("catalog.json"))?;
    let catalog = market::Catalog::open(&dir.join("catalog.json"))?;
    let key = catalog.entries[0].sha256.clone();
    fs::remove_dir_all(dir)?;

    let image = OfficialImage {
        png: CoverPng::decode(include_bytes!("examples/canvas-demo/cover.png").to_vec())?,
        profile: None,
    };
    app.window_layout().open();
    let market = &mut app.plugins.official_market;
    market.catalog = Some(Arc::new(catalog));
    market.images.insert("avatar-test.png".into(), Some(image.clone()));
    let (send, receive) = std::sync::mpsc::channel();
    market.image_job = Some((key, std::thread::spawn(move || receive.recv().ok())));
    let _ = ctx.run(Default::default(), |ctx| app.settings_ui(ctx, false));
    let market = &mut app.plugins.official_market;
    let retained = market.images.len();
    send.send(image).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while market.image_job.is_some() {
        assert!(Instant::now() < deadline);
        market.poll();
        std::thread::yield_now();
    }
    assert_eq!((retained, market.images.len()), (0, 0));
    assert!(market.catalog.is_some());
    Ok(())
}

#[cfg(test)]
#[test]
fn market_disk_images_reuse_verified_png_and_retry_invalid_cache() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "daozai-market-image-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos(),
    ));
    fs::create_dir(&dir)?;
    let path = dir.canonicalize()?.join("cover.cache");
    let png = CoverPng::decode(include_bytes!("examples/canvas-demo/cover.png").to_vec())?;
    let m = Manifest::decode(include_str!("examples/canvas-demo/plugin.json"))?;
    let profile = first_use::Profile::from_manifest(&m);
    let image = OfficialImage { png: png.clone(), profile: Some(profile.clone()) };
    assert!(cached_official_image(Some(&path), || Some(image.clone())).is_some());
    let reused = cached_official_image(Some(&path), || panic!("valid cover should use disk cache")).unwrap();
    assert_eq!(reused.png.bytes(), png.bytes());
    assert_eq!(reused.profile, Some(profile));
    fs::write(&path, b"invalid")?;
    let fallback = cached_official_image(Some(&path), || Some(image)).unwrap();
    assert_eq!(fallback.png.bytes(), png.bytes());
    fs::remove_file(&path)?;
    fs::remove_dir(&dir)?;
    Ok(())
}

#[cfg(test)]
#[test]
fn legacy_preview_update_checks_current_revocations_and_saves_stable_origin() -> Result<()> {
    const ID: &str = "example.payday";
    let dir = std::env::temp_dir().join(format!("daozai-migrate-pending-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("spike/examples/payday/plugin.json");
    let mut host = LocalPlugins::open(dir.clone());
    host.install(&sample)?;
    let stable_url = market::official_index_url()?;
    let preview_url = url::Url::parse(&stable_url.as_str().replace("/stable/", "/preview/"))?;
    let stable = market::official_cache_path(&dir, &stable_url);
    let preview = market::official_cache_path(&dir, &preview_url);
    let archive = dir.join("fixture.zip");
    market::pack(&sample, &archive)?;
    market::submit(&archive, &stable)?;
    let catalog = market::Catalog::restore_official(stable.clone(), stable_url)?;

    let mut old = host.records[ID].clone();
    old.from_market = true;
    old.official_market = true;
    old.origin = preview.clone();
    old.enabled = true;
    old.package.as_mut().unwrap().manifest.version = "0.9.0".into();
    let mut results = Vec::new();
    for revoked in [true, false] {
        host.put(ID, old.clone())?;
        let candidate = prepare_record(old.clone(), Package::read(&sample)?, &stable)?;
        host.market_job = Some(MarketJob {
            id: ID.into(), update: true, cancelled: false, start_after_install: false,
            result: std::thread::spawn(move || (None, Ok(PreparedMarketRecord { record: candidate, file_review_hash: None }))),
        });
        let mut latest = catalog.clone();
        if revoked { latest.entries[0].revoked.insert("1.0.0".into()); }
        host.official_market.catalog = Some(Arc::new(latest));
        while host.market_busy() {
            host.poll_market();
            std::thread::yield_now();
        }
        let record = &LocalPlugins::open(dir.clone()).records[ID];
        assert!(record.enabled);
        results.push((record.package.as_ref().unwrap().manifest.version.clone(), record.origin.clone()));
    }
    fs::remove_dir_all(&dir)?;
    assert_eq!(results, [("0.9.0".into(), preview), ("1.0.0".into(), stable)]);
    Ok(())
}

#[cfg(test)]
#[test]
fn market_refresh_is_throttled_but_manually_refreshable() {
    let now = Instant::now();
    let mut market = OfficialMarket::default();
    assert!(market.can_load(false, now));
    market.last_sync_attempt = Some(now);
    assert!(!market.can_load(false, now + Duration::from_secs(1)));
    assert!(market.can_load(true, now));
    assert!(market.can_load(false, now + MARKET_REFRESH_INTERVAL));
}

#[cfg(test)]
#[test]
fn market_install_explains_real_script_timeout_without_masking_other_errors() {
    let run = |source: &str| {
        devtools::run_script(
            source.as_bytes(), "main.js", "{}".into(),
            "JSON.stringify(refresh(__input))", &mut Vec::new(),
        )
    };
    let timeout = run("function refresh() { while (true) {} }").unwrap_err();
    assert!(timeout.is::<devtools::ScriptTimeout>());
    assert_eq!(
        market_prepare_error(timeout),
        "插件脚本检查超时。请重试。若仍失败，请反馈插件名称和版本。"
    );

    let unrelated = run("function refresh() { throw new Error('interrupted'); }").unwrap_err();
    assert!(!unrelated.is::<devtools::ScriptTimeout>());
    assert!(market_prepare_error(unrelated).contains("main.js"));
    assert_eq!(market_prepare_error(fail("插件 ZIP 格式无效")), "插件 ZIP 格式无效");
}

fn new_market_record(path:&Path,official:bool)->Record{
    Record {
        origin: path.to_owned(),
        from_market: true,
        official_market: official,
        presentation: None,
        package: None,
        enabled: false,
        setup_done: false,
        values: Values::new(),
        storage: Value::Null,
        material_granted: false,
        source_grant: None,
        device_use_granted: false,
        codex_tasks_granted: false,
        selection_shortcut: None,
        quota_accounts: BTreeSet::new(),
        launch_apps: BTreeMap::new(),
        source_refresh_seconds: None,
        market_revoked: false,
        status_page_disabled: false,
        status_page_settings_hidden: false,
        notice_history: NoticeHistory::default(),
    }
}

// 校验时原插件仍可能刷新或被停用。升级和作者自检共用这一处授权与状态迁移。
fn reconcile_update(record: &mut Record, current: &Record, new_file_permission: bool) -> bool {
    record.storage = current.storage.clone();
    record.notice_history = current.notice_history.clone();
    record.enabled = current.enabled;
    let manifest=&record.package.as_ref().unwrap().manifest;
    let migration=current.package.as_ref().is_some_and(|p|migrates_legacy_source(&p.manifest,manifest));
    record.source_refresh_seconds = current.source_refresh_seconds;
    let changed=current.network().zip(record.network()).is_some_and(|(a,b)|!a.same_authorization(b));
    record.source_grant = if new_file_permission || migration || changed {None}
        else {current.source_grant().cloned()};
    if record.source_grant().is_none(){record.source_grant=None;}
    if migration || new_file_permission {
        record.source_refresh_seconds = None;
    }
    if migration {
        record.device_use_granted=false;
        record.codex_tasks_granted=false;
    }
    current.enabled && !current.status_page_disabled && (migration
        || current.source_grant().is_some() && record.source_grant().is_none()
        || manifest.setup.as_ref().is_some_and(|s|s.should_ask(record,manifest)))
}

pub(super) fn check_upgrade(previous:Option<Package>,package:Package,origin:&Path)->Result<()> {
    let blank=new_market_record(origin,false);
    let cold=prepare_record_with_file_review(blank.clone(),package.clone(),origin,false)?;
    if cold.enabled || cold.source_grant().is_some() || !cold.valid(&package.manifest.id){
        return Err(fail("首次安装记录或授权异常"));
    }
    if let Some(previous)=previous {
        let old_version=previous.manifest.version.clone();
        let mut old=prepare_record_with_file_review(blank,previous,origin,false)?;
        old.enabled=true;
        let previous=&old.package.as_ref().unwrap().manifest;
        let review=adds_only_file_permission(previous,&package.manifest);
        let migration=migrates_legacy_source(previous,&package.manifest);
        // 只构造本机模拟授权，不触碰真实文件、凭据或外部服务。
        if migration {
            old.source_grant=match previous.source_kind() {
                Some(SourceKind::File)=>Some(SourceGrant::File(PathBuf::from(r"C:\Example\snapshot.json"))),
                Some(SourceKind::Loopback) if !previous.loopback_bearer && previous.write_sources.is_empty()=>
                    Some(SourceGrant::Loopback("http://127.0.0.1:28921/status".into())),
                Some(SourceKind::Loopback)=>Some(SourceGrant::LoopbackActions{
                    url:"http://127.0.0.1:28921/status".into(),sources:previous.write_sources.clone(),bearer:previous.loopback_bearer}),
                _=>None
            };
            if old.source_grant().is_none(){return Err(fail("原版模拟权限与声明不符"));}
        }
        let mut updated=prepare_record_with_file_review(old.clone(),package.clone(),origin,review)
            .map_err(|e|fail(&format!("从 {old_version} 升级失败，{e}")))?;
        old.storage=serde_json::json!({"afterRefresh":1});
        let reconnect=reconcile_update(&mut updated,&old,review);
        if !updated.enabled || updated.source_grant.is_some() || !updated.valid(&package.manifest.id)
            || updated.storage!=old.storage || migration && !reconnect {
            return Err(fail("升级未正确保留设置与数据，或旧授权未清理"));
        }
        old.enabled=false;
        if reconcile_update(&mut updated,&old,review) || updated.enabled {
            return Err(fail("升级不应重启已停用的插件或要求连接"));
        }
    }
    Ok(())
}

#[cfg(test)]
fn prepare_record(record: Record, package: Package, origin: &Path) -> Result<Record> {
    prepare_record_with_file_review(record, package, origin, false)
}

fn adds_only_file_permission(old: &Manifest, new: &Manifest) -> bool {
    !old.permissions.contains_key(SOURCE_PERMISSION)
        && new.source_kind() == Some(SourceKind::File)
        && new.permissions.len() == old.permissions.len() + 1
        && old.permissions.iter().all(|(key, value)| new.permissions.get(key) == Some(value))
}

// 允许已审核的文件或回环插件迁移到宿主的只读来源。旧授权在保存时清理，新权限需单独确认。
fn migrates_legacy_source(old: &Manifest, new: &Manifest) -> bool {
    old.id == new.id && old.owner == "status" && new.owner == "status"
        && matches!(old.source_kind(), Some(SourceKind::Loopback | SourceKind::File))
        && (new.provider().is_some()
            || new.supports_codex_reader() && !old.supports_codex_reader()
            || old.id=="weread.info" && new.source_kind()==Some(SourceKind::Https)
                && new.network.as_ref().is_some_and(|n|n.reading(&new.id))
            || new.permissions.is_empty()
            && (new.declares_device_use() || new.has_capability("codex.tasks")))
}

fn prepare_record_with_file_review(
    mut record: Record,
    package: Package,
    origin: &Path,
    awaiting_file_review: bool,
) -> Result<Record> {
    let manifest = &package.manifest;
    if let Some(old) = &record.package {
        let old = &old.manifest;
        let lunar_relocation = old.is_retired_lunar_preview()
            && manifest.id == old.id
            && manifest.version == "1.0.1"
            && manifest.owner == "calendar";
        let input_relocation = old.id == "daozai.input-status" && old.id == manifest.id
            && old.version == "1.0.0" && old.owner == "status" && manifest.is_pinned_component();
        let migration = migrates_legacy_source(old, manifest);
        if old.runtime != manifest.runtime
            || (old.owner != manifest.owner && !lunar_relocation && !input_relocation)
            || (old.permissions != manifest.permissions && !migration
                && !(awaiting_file_review && adds_only_file_permission(old, manifest)))
            || old.data_version != manifest.data_version
            || old
                .capabilities
                .iter()
                .any(|capability| !manifest.capabilities.contains(capability)
                    && !(migration && capability == "timer" && manifest.declares_device_use())
                    && !(migration && matches!(capability.as_str(),"browser.open" | "apps.launch" | "selection.read"))
                    && !(input_relocation && matches!(capability.as_str(), "status.page" | "status.canvas")))
        {
            return Err(fail("新版本与已安装版本的能力、权限或数据格式不兼容"));
        }
        if !old.settings.iter().all(|previous| {
            manifest
                .settings
                .iter()
                .any(|field| field.key == previous.key && field.kind == previous.kind)
        }) {
            return Err(fail("新版本删除或更改了已设置的字段类型"));
        }
    }
    let mut values = package.settings_values(&record.values);
    if record
        .values
        .iter()
        .any(|(key, value)| values.get(key) != Some(value))
    {
        return Err(fail("新版本与已保存的设置不兼容"));
    }
    if let Some(old) = record.package.as_ref().filter(|_| manifest.setup.is_some()) {
        // 只清理已发布版本的占位值。保留用户的快递备注、旧自选和持仓。
        if manifest.id == "sunwenjun131483.express-tracker" || manifest.id == "sunwenjun131483.stock-tracker" {
            for field in &old.manifest.settings {
                if matches!(field.default.as_str(),"输入股票代码"|"输入运单号"|"备注（可选）")
                    && values.get(&field.key) == Some(&field.default)
                    && manifest.settings.iter().any(|new| new.key == field.key && new.default.is_empty()) {
                    values.insert(field.key.clone(),String::new());
                }
            }
            if manifest.id == "sunwenjun131483.stock-tracker" && values.get("codes").is_some_and(String::is_empty) {
                let codes = ["code1","code2","code3"].iter().filter_map(|k| values.get(*k))
                    .filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(",");
                values.insert("codes".into(),codes);
            }
        }
    }
    if manifest.runtime == "js" {
        package.render(
            &values,
            &record.storage,
            &chrono::Local::now().date_naive().to_string(),
        )?;
    }
    if record.package.is_some() && manifest.setup.as_ref().is_some_and(|s| s.problem(manifest,&values).is_none()) {
        record.setup_done = record.enabled || record.setup_done;
    }
    record.values = values;
    record.device_use_granted &= package.manifest.declares_device_use();
    record.codex_tasks_granted &= package.manifest.has_capability("codex.tasks");
    record.selection_shortcut = None;
    if !package.manifest.has_capability("quota.read") { record.quota_accounts.clear(); }
    record.launch_apps.clear();
    record.package = Some(package);
    record.origin = origin.to_path_buf();
    Ok(record)
}


#[test]
fn first_use_migrates_legacy_sources_without_inheriting_private_access() -> Result<()> {
    let mut old: Value = serde_json::from_str(include_str!("examples/canvas-demo/plugin.json"))?;
    old["permissions"] = serde_json::json!({"source.read":"loopback"});
    let mut new = old.clone();
    new["permissions"] = serde_json::json!({"source.read":"system.processes"});
    let old = Manifest::decode(&old.to_string())?;
    let native = Manifest::decode(&new.to_string())?;
    assert!(migrates_legacy_source(&old, &native));
    assert!(!migrates_legacy_source(&native, &old));
    new["permissions"] = serde_json::json!({"source.read":"notifications.wechat"});
    assert!(!migrates_legacy_source(&native, &Manifest::decode(&new.to_string())?));
    Ok(())
}

#[test]
#[ignore = "需要已审核的原版及新版安装包"]
fn first_use_reviewed_upgrades_keep_personal_values_and_drop_old_connections() -> Result<()> {
    let old_index=PathBuf::from(std::env::var_os("DAOZAI_REVIEWED_BASE").unwrap());
    let new_index=PathBuf::from(std::env::var_os("DAOZAI_REVIEWED_CATALOG").unwrap());
    assert_eq!(market::sha256(&fs::read(&old_index)?),"70f07ed164e59a883d98856b24ebda448df72a6853aa5412df93a7d76aa286bb");
    assert_eq!(market::sha256(&fs::read(&new_index)?),include_str!("trial_catalog.sha256").trim());
    let old_catalog=market::Catalog::open(&old_index)?;
    let new_catalog=market::Catalog::open(&new_index)?;
    for (id,key,value) in [
        ("sunwenjun131483.express-tracker","note1","收件点"),
        ("sunwenjun131483.stock-tracker","code1","sh600519"),
        ("daozai.live-pay","salary","7689"),
        ("class.schedule","semester_title","秋季课表"),
        ("fst.screen-time","work_start","09:25"),
        ("gwo.fanyi","model","custom-model"),
    ]{
        let load=|c:&market::Catalog|c.load(c.entries.iter().find(|e|e.id==id).unwrap());
        let mut current=prepare_record(new_market_record(&old_index,false),load(&old_catalog)?,&old_index)?;
        current.values.insert(key.into(),value.into());
        current.enabled=true;
        if current.source_kind()==Some(SourceKind::File){
            current.source_grant=Some(SourceGrant::File(PathBuf::from(r"C:\Example\fixture.json")));
        }
        assert!(current.valid(id),"{id}");
        let mut updated=prepare_record(current.clone(),load(&new_catalog)?,&new_index)?;
        current.storage=serde_json::json!({"latest":9});
        reconcile_update(&mut updated,&current,false);
        assert_eq!(updated.values[key],value,"{id}");
        assert_eq!(updated.storage,current.storage);
        if id=="class.schedule"{assert_eq!(updated.source_grant(),current.source_grant());}
        if id=="sunwenjun131483.stock-tracker"{assert_eq!(updated.values["codes"],value);}
        if id=="sunwenjun131483.express-tracker"{assert!(updated.values["nu1"].is_empty());}
        if id=="fst.screen-time"{assert!(updated.source_grant.is_none());}
    }
    Ok(())
}

#[cfg(test)]
#[path = "upgrade_tests.rs"]
mod upgrade_tests;

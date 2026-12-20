//! 无线电量增强的可选安装与版本校验。
use crate::updates::{self, Package};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use url::Url;

const REPOSITORY_PATH: &str = "/xiaotangtoken/xiaotang-daozai-plugins";
const MANIFEST_LIMIT: u64 = 1024;
const MAX_SIZE: u64 = 96 * 1024 * 1024;
const RECEIPT: &str = "component.json";
const CHOICE: &str = "enabled";
const TEST_FEED: &str = "wireless-battery-test.json";
const STANDALONE: &str = "standalone";
const PREVIOUS: &str = "previous.json";
// 旧正式版按随包版本分目录存放，独立更新可能比目录名更新。
const LEGACY_DIRS: &[&str] = &["1.19.2", "1.19.7", "1.19.10", "1.19.14", "1.19.16", "1.19.17"];
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub(crate) struct Component {
    directory: PathBuf,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    enabled: bool,
    work: Option<Arc<AtomicBool>>,
    active: Option<PathBuf>,
    // Some(None) is a verified legacy install without identifiable version metadata.
    verified_install: Option<Option<ComponentVersion>>,
    checking_cache: bool,
    error: Option<String>,
    update_result: Option<UpdateResult>,
    rollback: bool,
    has_cache: bool,
}

#[derive(Clone, Copy)]
enum UpdateResult {
    Current,
    Updated,
    Installed,
    Restored,
    Removed,
}

#[derive(Clone, Copy)]
enum Action {
    Load,
    Install,
    Update,
    Restore,
}

pub(crate) struct Status {
    pub enabled: bool,
    pub busy: bool,
    pub installed: bool,
    pub verified_install: Option<Option<ComponentVersion>>,
    pub error: Option<String>,
    pub rollback: bool,
    pub has_cache: bool,
    pub preview: bool,
    pub update_message: Option<&'static str>,
}

impl Component {
    pub(crate) fn load(directory: PathBuf) -> Self {
        let directory = std::path::absolute(&directory).unwrap_or(directory);
        let enabled = File::open(directory.join(CHOICE))
            .and_then(|file| {
                let mut choice = Vec::new();
                file.take(2).read_to_end(&mut choice)?;
                Ok(choice == b"1")
            })
            .unwrap_or(false);
        let has_cache = cache_dirs(&directory).any(|dir| dir.join(RECEIPT).is_file());
        let component = Self {
            directory,
            state: Arc::new(Mutex::new(State {
                enabled,
                has_cache,
                ..State::default()
            })),
        };
        if enabled {
            component.begin(Action::Load, || {});
        } else if has_cache {
            // Disabled components are never started or installed. Check an existing
            // cache off the UI thread so the installed version still shows.
            component.state.lock().unwrap_or_else(|e| e.into_inner()).checking_cache = true;
            let probe = component.clone();
            if std::thread::Builder::new()
                .name("daozai-battery-cache-version".into())
                .spawn(move || {
                    let result = local_install(&probe.directory, &AtomicBool::new(false));
                    let mut state = probe.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.checking_cache = false;
                    if !state.enabled && state.verified_install.is_none() {
                        state.verified_install = result.ok().map(|(_, version)| version);
                    }
                }).is_err() {
                component.state.lock().unwrap_or_else(|e| e.into_inner()).checking_cache = false;
            }
        }
        component
    }

    pub(crate) fn status(&self) -> Status {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        Status {
            enabled: state.enabled,
            busy: state.work.is_some() || state.checking_cache,
            installed: state.active.is_some(),
            verified_install: state.verified_install,
            error: state.error.clone(),
            rollback: state.rollback,
            has_cache: state.has_cache,
            preview: state.active.as_ref().is_some_and(|path| !path.starts_with(&self.directory)),
            update_message: state.update_result.map(|result| match result {
                UpdateResult::Current => crate::tr!("已是最新版", "Already up to date"),
                UpdateResult::Updated => crate::tr!("组件已更新", "Component updated"),
                UpdateResult::Installed => crate::tr!("组件已就绪", "Component ready"),
                UpdateResult::Restored => crate::tr!("已切换到上一版", "Previous version restored"),
                UpdateResult::Removed => crate::tr!("已卸载电量增强", "Battery component removed"),
            }),
        }
    }

    pub(super) fn executable(&self) -> Option<PathBuf> {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.active.clone().filter(|_| state.enabled)
    }

    pub(crate) fn set_enabled(
        &self,
        enabled: bool,
        download_usb: bool,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if enabled == state.enabled {
                return Ok(());
            }
            fs::create_dir_all(&self.directory)
                .and_then(|_| {
                    crate::model::atomic_write(
                        &self.directory.join(CHOICE),
                        if enabled { b"1" } else { b"0" },
                    )
                })
                .map_err(|_| "无法保存电量增强开关")?;
            state.enabled = enabled;
            state.error = None;
            state.update_result = None;
            if !enabled {
                if let Some(work) = state.work.take() {
                    work.store(true, Ordering::Relaxed);
                }
                state.active = None;
            }
        }
        if enabled {
            self.begin(if download_usb { Action::Install } else { Action::Load }, wake);
        }
        Ok(())
    }

    pub(crate) fn check_update(&self, wake: impl FnOnce() + Send + 'static) {
        self.begin(Action::Update, wake);
    }

    pub(crate) fn retry(&self, wake: impl FnOnce() + Send + 'static) {
        self.begin(Action::Install, wake);
    }

    pub(crate) fn rollback(&self, wake: impl FnOnce() + Send + 'static) {
        self.begin(Action::Restore, wake);
    }

    // 停用只停止采集。明确卸载时才清理组件自己的文件，不触碰兼容包或其他用户数据。
    pub(crate) fn uninstall(&self) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.enabled || state.work.is_some() || state.checking_cache {
            return Err("请先关闭电量增强，待采集停止后再卸载".into());
        }
        for dir in cache_dirs(&self.directory) {
            remove_cache(&dir).map_err(|_| "组件可能仍在使用，请稍后重试卸载".to_string())?;
        }
        state.verified_install = None;
        state.rollback = false;
        state.has_cache = false;
        state.error = None;
        state.update_result = Some(UpdateResult::Removed);
        Ok(())
    }

    fn cache_directory(&self) -> PathBuf {
        self.directory.join(STANDALONE)
    }

    fn begin(&self, action: Action, wake: impl FnOnce() + Send + 'static) {
        let work = {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if state.work.is_some() || !state.enabled {
                return;
            }
            let work = Arc::new(AtomicBool::new(false));
            state.work = Some(work.clone());
            state.error = None;
            state.update_result = None;
            work
        };
        let component = self.clone();
        let result = std::thread::Builder::new()
            .name("daozai-battery-component".into())
            .spawn(move || {
                let directory = component.cache_directory();
                let prepared = prepare_component(&component.directory, &work, action);
                {
                    let mut state = component
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    if state
                        .work
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, &work))
                    {
                        state.work = None;
                        let installed = prepared.and_then(|prepared| prepared.install(&directory));
                        match installed {
                            Ok((path, version)) => {
                                state.verified_install = Some(version);
                                state.has_cache |= path.starts_with(&component.directory);
                                state.rollback = path.parent() == Some(directory.as_path()) && directory.join(PREVIOUS).is_file();
                                if matches!(action, Action::Restore) {
                                    state.update_result = Some(UpdateResult::Restored);
                                } else if matches!(action, Action::Update) {
                                    state.update_result = Some(match &state.active {
                                        Some(active) if active == &path => UpdateResult::Current,
                                        Some(_) => UpdateResult::Updated,
                                        None => UpdateResult::Installed,
                                    });
                                }
                                state.active = Some(path);
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                }
                wake();
            });
        if result.is_err() {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.work = None;
            state.error = Some("无法启动组件安装任务".into());
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    size: u64,
    hash: String,
}

impl Receipt {
    fn package(self, url: String) -> Option<Package> {
        (self.size > 0
            && self.size <= MAX_SIZE
            && self.hash.len() == 64
            && self.hash.bytes().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| Package {
            url,
            size: self.size,
            hash: self.hash.to_ascii_lowercase(),
        })
    }
}

fn manifest_url() -> Url {
    Url::parse(&format!(
        "https://gitee.com{REPOSITORY_PATH}/raw/master/wireless-battery/component.json"
    ))
    .expect("固定的电量组件清单地址")
}

pub(crate) type ComponentVersion = [u32; 3];

fn component_version(value: &str) -> Option<ComponentVersion> {
    let mut parts = value.split('.');
    let mut version = [0; 3];
    for value in &mut version {
        let part = parts.next()?;
        *value = part.parse::<u32>().ok().filter(|value| value.to_string() == part)?;
    }
    parts.next().is_none().then_some(version)
}

fn read_manifest(reader: impl Read) -> Result<(ComponentVersion, Package), &'static str> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        version: String,
        size: u64,
        sha256: String,
    }

    const INVALID: &str = "电量组件发布信息无效";
    let mut bytes = Vec::new();
    reader
        .take(MANIFEST_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取电量组件发布信息")?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return Err(INVALID);
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let version = component_version(&manifest.version).ok_or(INVALID)?;
    let package = Receipt {
        size: manifest.size,
        hash: manifest.sha256,
    }
    .package(format!(
        "https://gitee.com{REPOSITORY_PATH}/releases/download/wireless-battery-v{}/daozai-halo.exe",
        manifest.version
    ))
    .ok_or(INVALID)?;
    Ok((version, package))
}

#[derive(Clone, Copy)]
enum Resource {
    Manifest,
    Asset,
}

fn https_on(url: &Url, host: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn numbered_file(path: &str, prefix: &str, suffix: &str) -> bool {
    path.strip_prefix(prefix)
        .and_then(|tail| tail.strip_suffix(suffix))
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

fn gitee_attachment(url: &Url) -> bool {
    https_on(url, "gitee.com")
        && url
            .path()
            .strip_prefix(REPOSITORY_PATH)
            .is_some_and(|path| numbered_file(path, "/attach_files/", "/download/daozai-halo.exe"))
}

fn redirect_target(resource: Resource, first: &Url, from: &Url, location: &str) -> Option<Url> {
    let target = from.join(location).ok()?;
    let trusted = match resource {
        Resource::Manifest => {
            from == first
                && https_on(&target, "raw.giteeusercontent.com")
                && target.path() == first.path()
                && target
                    .query_pairs()
                    .any(|(key, value)| key == "signature" && !value.is_empty())
        }
        Resource::Asset if from == first => gitee_attachment(&target),
        Resource::Asset => {
            gitee_attachment(from)
                && https_on(&target, "foruda.gitee.com")
                && numbered_file(target.path(), "/attach_file/", "/daozai-halo.exe")
        }
    };
    trusted.then_some(target)
}

fn request_component(
    agent: &ureq::Agent,
    first: &Url,
    resource: Resource,
    cancel: &AtomicBool,
) -> Result<ureq::Response, String> {
    const REDIRECT_ERROR: &str = "电量组件下载地址发生非预期跳转";
    let manifest = matches!(resource, Resource::Manifest);
    let network_error = if manifest {
        "无法获取电量组件，请检查网络后重试"
    } else {
        "无法下载电量组件，请重试"
    };
    let mut url = first.clone();
    // 发布附件最多经过仓库附件页和文件服务器两跳。
    for _ in 0..3 {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消下载".into());
        }
        let mut request = agent
            .get(url.as_str())
            .set("User-Agent", concat!("Daozai/", env!("CARGO_PKG_VERSION")))
            .set("Accept", "*/*");
        if manifest {
            request = request.set("Cache-Control", "no-cache");
        }
        let response = request.call().map_err(|error| match error {
            ureq::Error::Status(404, _) if manifest => "官方电量组件暂未发布",
            _ => network_error,
        })?;
        match response.status() {
            200 => return Ok(response),
            301 | 302 | 303 | 307 | 308 => {
                url = response
                    .header("Location")
                    .and_then(|location| redirect_target(resource, first, &url, location))
                    .ok_or(REDIRECT_ERROR)?;
            }
            _ => return Err(network_error.into()),
        }
    }
    Err(REDIRECT_ERROR.into())
}

fn binary_path(directory: &Path, package: &Package) -> PathBuf {
    directory.join(format!("daozai-halo-{}.exe", package.hash))
}

// Metadata is keyed to the verified executable hash. Keep the old strict
// receipt schema intact so older island builds can still use the same cache.
fn version_path(directory: &Path, hash: &str) -> PathBuf {
    directory.join(format!("version-{hash}.txt"))
}

fn legacy_version(hash: &str) -> Option<ComponentVersion> {
    // Released 1.19.5 asset, also used by the existing acceptance feed.
    if hash == "336fd22b64ebecf659d3ada65d94ae9d0a9e787fe607fecd6840a9350aa39b99" {
        return Some([1, 19, 5]);
    }
    match hash {
        "c05f2ec4adec357fca87af6825843f8485bc3f5790e6c2ef341c0944c0f9a4af" => Some([1, 19, 16]),
        "fb62a4297b5eb45bd3ce1c4966bd215b08153dd44bbd9ccea02a9d125c1739c7" => Some([1, 19, 17]),
        _ => None,
    }
}

fn real_directory(dir: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}

fn cache_dirs(root: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    std::iter::once(root.join(STANDALONE))
        .chain(std::iter::once(root.to_owned()))
        .chain(LEGACY_DIRS.iter().map(|name| root.join(name)))
        .filter(|dir| real_directory(root) && real_directory(dir))
}

type Installed = (PathBuf, Option<ComponentVersion>);

fn local_install(root: &Path, cancel: &AtomicBool) -> Result<Installed, String> {
    let mut best = None;
    for dir in cache_dirs(root) {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消安装".into());
        }
        if let Ok(found) = cached(&dir, cancel) {
            if dir == root.join(STANDALONE) {
                return Ok(found);
            }
            if best.as_ref().is_none_or(|old: &Installed| old.1 < found.1) {
                best = Some(found);
            }
        }
    }
    best.ok_or_else(|| "本机没有可用的电量增强组件，请联网下载".to_string())
}

fn managed_file(name: &str) -> bool {
    if matches!(name, RECEIPT | PREVIOUS) {
        return true;
    }
    name.strip_prefix("daozai-halo-")
        .and_then(|s| s.strip_suffix(".exe"))
        .or_else(|| name.strip_prefix("version-").and_then(|s| s.strip_suffix(".txt")))
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn remove_cache(directory: &Path) -> io::Result<()> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let file = entry?;
        if managed_file(&file.file_name().to_string_lossy()) && file.file_type()?.is_file() {
            paths.push(file.path());
        }
    }
    // 文件被占用时保留安装凭据，方便关闭采集后重试。
    paths.sort_by_key(|path| path.extension().is_none_or(|ext| ext != "exe"));
    for path in paths {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn cached(directory: &Path, cancel: &AtomicBool) -> Result<(PathBuf, Option<ComponentVersion>), String> {
    read_installation(directory, RECEIPT, cancel)
}

fn read_installation(directory: &Path, receipt_file: &str, cancel: &AtomicBool) -> Result<Installed, String> {
    let invalid = || "电量组件需要重新下载".to_owned();
    let receipt = File::open(directory.join(receipt_file)).map_err(|_| invalid())?;
    let package = serde_json::from_reader::<_, Receipt>(receipt.take(1024))
        .ok()
        .and_then(|receipt| receipt.package(String::new()))
        .ok_or_else(invalid)?;
    let path = binary_path(directory, &package);
    if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file() && meta.len() == package.size) {
        return Err(invalid());
    }
    let mut executable = File::open(&path).map_err(|_| invalid())?;
    updates::transfer(&mut executable, &mut io::sink(), &package, cancel, |_| {}).map_err(|_| invalid())?;
    let mut value = String::new();
    let version = File::open(version_path(directory, &package.hash))
        .ok()
        .and_then(|file| file.take(64).read_to_string(&mut value).ok())
        .and_then(|_| component_version(&value))
        .or_else(|| legacy_version(&package.hash));
    Ok((path, version))
}

fn download(
    directory: &Path,
    cancel: &AtomicBool,
    current: Option<ComponentVersion>,
) -> Result<Option<Prepared>, String> {
    let agent = updates::http_agent_builder()?.redirects(0).build();
    let response = request_component(&agent, &manifest_url(), Resource::Manifest, cancel)?;
    let (version, package) = read_manifest(response.into_reader())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消下载".into());
    }
    if current.is_some_and(|installed| version <= installed) {
        return Ok(None);
    }
    if let Ok((path, _)) = cached(directory, cancel) {
        if path == binary_path(directory, &package) {
            let mut prepared = Prepared::existing(path, Some(version));
            prepared.save_version_for = Some(package.hash);
            return Ok(Some(prepared));
        }
    }
    let asset_url = Url::parse(&package.url).map_err(|_| "电量组件下载地址无效")?;
    let response = request_component(&agent, &asset_url, Resource::Asset, cancel)?;
    prepare(directory, package, Some(version), cancel, response.into_reader()).map(Some)
}

fn receipt_for(path: &Path) -> Result<Receipt, String> {
    let hash = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("daozai-halo-"))
        .ok_or("无效的组件文件")?;
    Ok(Receipt {
        hash: hash.into(),
        size: fs::metadata(path).map_err(|_| "组件文件不存在")?.len(),
    })
}

fn save_receipt(path: &Path, receipt: &Receipt) -> Result<(), String> {
    let bytes = serde_json::to_vec(receipt).map_err(|_| "无法写入组件版本")?;
    crate::model::atomic_write(path, &bytes).map_err(|_| "无法保存电量组件版本".into())
}

fn prepare_restore(dir: &Path, cancel: &AtomicBool) -> Result<Prepared, String> {
    let (path, version) =
        read_installation(dir, PREVIOUS, cancel).map_err(|_| "上一版组件校验失败，已保留当前版本")?;
    let mut prepared = Prepared::existing(path, version);
    prepared.previous = Some(receipt_for(&cached(dir, cancel)?.0)?);
    Ok(prepared)
}

fn prepare_component(root: &Path, cancel: &AtomicBool, action: Action) -> Result<Prepared, String> {
    if let Some((path, version)) = test_component(cancel)? {
        return Ok(Prepared::existing(path, version));
    }
    let directory = root.join(STANDALONE);
    if !real_directory(root) || (fs::symlink_metadata(&directory).is_ok() && !real_directory(&directory)) {
        return Err("无法使用电量组件目录".into());
    }
    if matches!(action, Action::Restore) {
        return prepare_restore(&directory, cancel);
    }
    let local = local_install(root, cancel);
    if matches!(action, Action::Update) || (matches!(action, Action::Install) && local.is_err()) {
        if let Some(new) = download(&directory, cancel, local.as_ref().ok().and_then(|entry| entry.1))? {
            return Ok(new);
        }
    }
    let (path, version) = local?;
    if path.parent() == Some(directory.as_path()) {
        return Ok(Prepared::existing(path, version));
    }
    // 第一次迁移保留旧目录，便于用户切回旧版；空间不足时直接复用已校验的旧组件。
    let migrated = receipt_for(&path)
        .and_then(|r| r.package(String::new()).ok_or("组件信息无效".into()))
        .and_then(|package| {
            let input = File::open(&path).map_err(|_| "旧版组件无法读取")?;
            prepare(&directory, package, version, cancel, input)
        });
    migrated.or_else(|_| Ok(Prepared::existing(path, version)))
}

fn test_component(cancel: &AtomicBool) -> Result<Option<(PathBuf, Option<ComponentVersion>)>, String> {
    if option_env!("DAOZAI_TEST_BUILD").is_none() {
        return Ok(None);
    }
    let Some((package, path, mut file)) = preview_asset()? else {
        return Ok(None);
    };
    // 测试版直接使用独立的验收组件，正式组件缓存继续供正式版使用。
    updates::transfer(&mut file, &mut io::sink(), &package, cancel, |_| {})
        .map_err(|_| "本地验收组件校验失败".to_owned())?;
    Ok(Some((path, legacy_version(&package.hash))))
}

fn preview_asset() -> Result<Option<(Package, PathBuf, File)>, String> {
    // 本地验收源由测试版程序旁的文件指定，与插件导入的目录无关。
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Feed {
        artifact: PathBuf,
        package: Receipt,
    }
    let path = std::env::current_exe()
        .map_err(|_| "无法找到测试版程序")?
        .with_file_name(TEST_FEED);
    let feed = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取本地验收源".into()),
    };
    let feed: Feed = serde_json::from_reader(feed.take(4096)).map_err(|_| "本地验收源格式无效")?;
    if !feed.artifact.is_absolute()
        || feed.artifact.file_name().and_then(|name| name.to_str()) != Some("daozai-halo.exe")
    {
        return Err("本地验收组件路径无效".into());
    }
    let package = feed
        .package
        .package(String::new())
        .ok_or("本地验收组件校验信息无效")?;
    let file = File::open(&feed.artifact).map_err(|_| "无法读取本地验收组件")?;
    Ok(Some((package, feed.artifact, file)))
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Prepared {
    path: PathBuf,
    installation: Option<(Temporary, Receipt)>,
    previous: Option<Receipt>,
    version: Option<ComponentVersion>,
    save_version_for: Option<String>,
}

impl Prepared {
    fn existing(path: PathBuf, version: Option<ComponentVersion>) -> Self {
        Self {
            path,
            installation: None,
            previous: None,
            version,
            save_version_for: None,
        }
    }

    fn install(self, directory: &Path) -> Result<(PathBuf, Option<ComponentVersion>), String> {
        if let Some((staged, receipt)) = self.installation {
            crate::model::replace_file(&staged.0, &self.path).map_err(|_| "无法安装电量组件")?;
            if let Some(previous) = self.previous {
                save_receipt(&directory.join(PREVIOUS), &previous)?;
            }
            save_receipt(&directory.join(RECEIPT), &receipt)?;
        } else if let Some(current) = self.previous {
            save_receipt(&directory.join(RECEIPT), &receipt_for(&self.path)?)?;
            if save_receipt(&directory.join(PREVIOUS), &current).is_err() {
                let _ = fs::remove_file(directory.join(PREVIOUS));
            }
        }
        if let (Some(hash), Some([major, minor, patch])) = (self.save_version_for, self.version) {
            let value = format!("{major}.{minor}.{patch}");
            // Display metadata must not prevent a verified component from running.
            let _ = crate::model::atomic_write(&version_path(directory, &hash), value.as_bytes());
        }
        Ok((self.path, self.version))
    }
}

fn prepare(
    directory: &Path,
    package: Package,
    version: Option<ComponentVersion>,
    cancel: &AtomicBool,
    mut input: impl Read,
) -> Result<Prepared, String> {
    let path = binary_path(directory, &package);
    // 组件可能正在运行。相同版本经过校验后直接复用安全缓存。
    let mut previous = None;
    if let Ok((known, saved)) = cached(directory, cancel) {
        if known == path {
            let mut prepared = Prepared::existing(path, version.or(saved));
            prepared.save_version_for = Some(package.hash);
            return Ok(prepared);
        }
        previous = Some(receipt_for(&known)?);
    }
    fs::create_dir_all(directory).map_err(|_| "无法创建电量组件目录")?;
    let temporary = Temporary(directory.join(format!(
        ".download-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
    )));
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary.0)
        .map_err(|_| "无法写入电量组件目录")?;
    updates::transfer(&mut input, &mut output, &package, cancel, |_| {})
        .map_err(|_| "电量组件下载不完整或校验失败")?;
    output.sync_all().map_err(|_| "无法保存电量组件")?;
    Ok(Prepared {
        path,
        version,
        save_version_for: Some(package.hash.clone()),
        previous,
        installation: Some((
            temporary,
            Receipt {
                size: package.size,
                hash: package.hash,
            },
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture_dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "daozai-wireless-migration-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn fixture_install(dir: &Path, bytes: &[u8], version: ComponentVersion) -> PathBuf {
        let hash = ring::digest::digest(&ring::digest::SHA256, bytes)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let package = Package {
            url: String::new(),
            size: bytes.len() as u64,
            hash,
        };
        prepare(dir, package, Some(version), &AtomicBool::new(false), bytes)
            .unwrap()
            .install(dir)
            .unwrap()
            .0
    }

    #[test]
    fn wireless_offline_upgrade_uses_newest_verified_cache_and_preserves_settings() {
        let dir = fixture_dir();
        let old = fixture_install(&dir, b"old", [1, 19, 5]);
        let last = fixture_install(&dir.join("1.19.16"), b"last release", [1, 19, 16]);
        let newer = fixture_install(&dir.join("1.19.14"), b"independent update", [1, 19, 17]);
        fs::write(dir.join(CHOICE), b"1").unwrap();
        let app = Component::load(dir.clone());
        let start = std::time::Instant::now();
        while app.status().busy && start.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(app.status().verified_install, Some(Some([1, 19, 17])));
        let running = app.executable().unwrap();
        assert_eq!(fs::read(&running).unwrap(), b"independent update");
        assert!(old.exists() && last.exists() && newer.exists());
        assert!(app.uninstall().is_err());
        app.set_enabled(false, false, || {}).unwrap();
        fs::write(dir.join("keep.txt"), b"unrelated").unwrap();
        app.uninstall().unwrap();
        assert!(dir.join("keep.txt").exists());
        assert!(!old.exists() && !last.exists() && !newer.exists() && !running.exists());
        assert!(!Component::load(dir.clone()).status().enabled);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "需要提供 0.6.77 发行组件文件"]
    fn wireless_reuses_release_1_19_16_offline() {
        let bytes = fs::read(std::env::var_os("DAOZAI_LEGACY_HALO_FIXTURE").unwrap()).unwrap();
        let root = fixture_dir();
        let old = root.join("1.19.16");
        let path = fixture_install(&old, &bytes, [1, 19, 16]);
        let receipt = receipt_for(&path).unwrap();
        assert_eq!(legacy_version(&receipt.hash), Some([1, 19, 16]));
        fs::remove_file(version_path(&old, &receipt.hash)).unwrap();
        fs::write(root.join(CHOICE), b"1").unwrap();
        let app = Component::load(root.clone());
        let start = std::time::Instant::now();
        while app.status().busy && start.elapsed().as_secs() < 15 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(app.status().verified_install, Some(Some([1, 19, 16])));
        let migrated = app.executable().unwrap();
        assert_eq!(migrated.parent(), Some(app.cache_directory().as_path()));
        assert_eq!(fs::read(migrated).unwrap(), bytes);
        assert!(path.exists());
        app.set_enabled(false, false, || {}).unwrap();
        app.uninstall().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wireless_missing_cache_waits_for_a_manual_download() {
        let dir = fixture_dir();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(CHOICE), b"1").unwrap();
        let app = Component::load(dir.clone());
        let start = std::time::Instant::now();
        while app.status().busy && start.elapsed().as_secs() < 3 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.status().enabled && app.status().error.is_some());
        assert!(app.executable().is_none());
        assert!(!app.cache_directory().exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wireless_bad_legacy_file_never_launches_and_does_not_mask_working_cache() {
        let dir = fixture_dir();
        let good = fixture_install(&dir.join("1.19.10"), b"good", [1, 19, 10]);
        let bad = fixture_install(&dir.join("1.19.16"), b"okay", [1, 19, 16]);
        fs::write(&bad, b"fake").unwrap();
        let cancel = AtomicBool::new(false);
        let selected = local_install(&dir, &cancel).unwrap();
        assert_eq!(selected.0, good);
        assert!(bad.exists());
        fs::remove_file(good).unwrap();
        assert!(local_install(&dir, &cancel).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wireless_can_roll_back_to_last_verified_binary_and_reject_tampering() {
        let dir = fixture_dir();
        let cache = dir.join(STANDALONE);
        let first = fixture_install(&cache, b"first", [1, 19, 16]);
        let second = fixture_install(&cache, b"second", [1, 19, 17]);
        let cancel = AtomicBool::new(false);
        let app = Component::load(dir.clone());
        let wait = || {
            let start = std::time::Instant::now();
            while app.status().busy && start.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.status().busy);
        };
        wait();
        app.set_enabled(true, false, || {}).unwrap();
        wait();
        assert!(app.status().rollback);
        assert_eq!(app.executable().as_ref(), Some(&second));
        app.rollback(|| {});
        wait();
        assert_eq!(app.executable().as_ref(), Some(&first));
        assert_eq!(app.status().verified_install, Some(Some([1, 19, 16])));
        fs::write(&second, b"broken").unwrap();
        app.rollback(|| {});
        wait();
        assert!(app.status().error.is_some());
        assert_eq!(app.executable().as_ref(), Some(&first));
        assert_eq!(cached(&cache, &cancel).unwrap().0, first);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn airpods_enhancement_requires_both_plugin_and_enhancement_switches() {
        use super::super::compat::{Package, Store};
        let directory=std::env::temp_dir().join(format!(
            "daozai-airpods-enhancement-{}-{}",std::process::id(),NEXT_TEMP.fetch_add(1,Ordering::Relaxed),
        ));
        let component=Component::load(directory.clone());
        let store=Store::default().with_component(component.clone());
        assert!(!store.airpods_enabled());
        let (finished,ready)=std::sync::mpsc::channel();
        component.set_enabled(true,false,move||{let _=finished.send(());}).unwrap();
        ready.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
        assert!(!store.airpods_enabled());
        let pack=||Package::parse(br#"{"id":"daozai.wireless-receivers","api_version":1,"version":"1.0.3","receivers":[]}"#).unwrap();
        store.set(Some(pack()));
        assert!(store.airpods_enabled());
        store.set(None);
        assert!(!store.airpods_enabled());
        store.set(Some(pack()));
        component.set_enabled(false,false,||{}).unwrap();
        assert!(!store.airpods_enabled());
        remove_test_installation(&component);
    }

    #[test]
    fn optional_battery_validates_bounded_gitee_manifest() {
        let value = json!({
            "version": "1.19.1", "size": 30, "sha256": "A".repeat(64)
        });
        let parse = |value: &serde_json::Value| read_manifest(value.to_string().as_bytes());
        let (version, package) = parse(&value).unwrap();
        assert_eq!(version, [1, 19, 1]);
        assert_eq!(package.size, 30);
        assert_eq!(package.hash, "a".repeat(64));
        assert_eq!(
            package.url,
            "https://gitee.com/xiaotangtoken/xiaotang-daozai-plugins/releases/download/wireless-battery-v1.19.1/daozai-halo.exe"
        );
        for (field, invalid) in [
            ("version", json!("v1.19.1")),
            ("version", json!("1.19")),
            ("version", json!("1.19.1.0")),
            ("version", json!("1.19.01")),
            ("version", json!("1.19.1/other")),
            ("version", json!("1.19.4294967296")),
            ("sha256", json!("sha256:short")),
            ("sha256", json!("z".repeat(64))),
            ("size", json!(0)),
            ("size", json!(MAX_SIZE + 1)),
            ("url", json!("https://example.com/daozai-halo.exe")),
        ] {
            let mut changed = value.clone();
            changed[field] = invalid;
            assert!(parse(&changed).is_err(), "错误字段 {field}");
        }
        assert!(read_manifest(&b""[..]).is_err());
        assert!(read_manifest(&b"<html>Not Found</html>"[..]).is_err());
        let mut oversized = value.to_string().into_bytes();
        oversized.resize(MANIFEST_LIMIT as usize + 1, b' ');
        assert!(read_manifest(&oversized[..]).is_err());
    }

    #[test]
    fn optional_battery_only_accepts_expected_gitee_redirect_paths() {
        let feed = manifest_url();
        let signed = format!(
            "https://raw.giteeusercontent.com{}?signature=test",
            feed.path()
        );
        let raw = |from, target: &str| redirect_target(Resource::Manifest, &feed, from, target);
        let signed_url = raw(&feed, &signed).unwrap();
        assert_eq!(signed_url.as_str(), signed);
        assert!(raw(&signed_url, &signed).is_none());
        for unexpected in [
            signed.replace("https://", "http://"),
            signed.replace(".com/", ".com:444/"),
            signed.replace(".com/", ".com.example/"),
            signed.replace("://", "://user@"),
            signed.replace("/master/", "/other/"),
            signed.replace("signature=test", "signature="),
            format!("{signed}#fragment"),
        ] {
            assert!(raw(&feed, &unexpected).is_none(), "{unexpected}");
        }

        let release = Url::parse(&format!("https://gitee.com{REPOSITORY_PATH}/releases/download/wireless-battery-v1.19.1/daozai-halo.exe")).unwrap();
        let attach_path = format!("{REPOSITORY_PATH}/attach_files/123/download/daozai-halo.exe");
        let object = "https://foruda.gitee.com/attach_file/456/daozai-halo.exe?attname=daozai-halo.exe&token=test&ts=1";
        let next = |from, target: &str| redirect_target(Resource::Asset, &release, from, target);
        let attach = next(&release, &attach_path).unwrap();
        let final_url = next(&attach, object).unwrap();
        assert_eq!(final_url.as_str(), object);
        assert!(next(&release, object).is_none());
        assert!(next(&final_url, &attach_path).is_none());
        for unexpected in [
            attach_path.replace(REPOSITORY_PATH, "/another/repo"),
            attach_path.replace("/123/", "/abc/"),
            attach_path.replace("/123/", "/"),
            attach_path.replace("daozai-halo.exe", "other.exe"),
            format!("https://untrusted.example{attach_path}"),
        ] {
            assert!(next(&release, &unexpected).is_none(), "{unexpected}");
        }
        for unexpected in [
            object.replace("/456/", "/456/extra/"),
            object.replace("foruda.gitee.com", "gitee.com"),
            object.replace(".com/", ".com:444/"),
            object.replace("daozai-halo.exe?", "another.exe?"),
        ] {
            assert!(next(&attach, &unexpected).is_none(), "{unexpected}");
        }
    }

    #[test]
    fn optional_battery_requests_each_hop_without_account_credentials() {
        let release = Url::parse(&format!("https://gitee.com{REPOSITORY_PATH}/releases/download/wireless-battery-v1.19.1/daozai-halo.exe")).unwrap();
        let attachment = format!("{REPOSITORY_PATH}/attach_files/123/download/daozai-halo.exe");
        let object = "https://foruda.gitee.com/attach_file/456/daozai-halo.exe?token=fixture";
        let steps = [
            (release.to_string(), Some(attachment.clone())),
            (
                format!("https://gitee.com{attachment}"),
                Some(object.into()),
            ),
            (object.into(), None),
        ];
        let calls = Arc::new(AtomicU64::new(0));
        let seen = calls.clone();
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .middleware(move |request: ureq::Request, _: ureq::MiddlewareNext| {
                let (expected, location) = &steps[seen.fetch_add(1, Ordering::Relaxed) as usize];
                assert_eq!(request.url(), expected);
                assert!(request.header("Authorization").is_none());
                assert!(request.header("Cookie").is_none());
                match location {
                    Some(location) => {
                        format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\n\r\n").parse()
                    }
                    None => ureq::Response::new(200, "OK", "fixture"),
                }
            })
            .build();
        let cancel = AtomicBool::new(false);
        let response = request_component(&agent, &release, Resource::Asset, &cancel).unwrap();
        assert_eq!(response.into_string().unwrap(), "fixture");
        assert_eq!(calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn optional_battery_reports_missing_or_invalid_gitee_responses() {
        let feed = manifest_url();
        for (status, headers, hint) in [
            (404, "", "暂未发布"),
            (500, "", "无法获取"),
            (204, "", "无法获取"),
            (302, "", "跳转"),
            (
                302,
                "Location: https://untrusted.example/private\r\n",
                "跳转",
            ),
        ] {
            let expected = feed.to_string();
            let agent = ureq::AgentBuilder::new()
                .redirects(0)
                .middleware(move |request: ureq::Request, _: ureq::MiddlewareNext| {
                    assert_eq!(request.url(), expected.as_str());
                    assert_eq!(request.header("Cache-Control"), Some("no-cache"));
                    format!("HTTP/1.1 {status} Fixture\r\n{headers}\r\n").parse()
                })
                .build();
            let error =
                request_component(&agent, &feed, Resource::Manifest, &AtomicBool::new(false))
                    .unwrap_err();
            assert!(error.contains(hint), "{error}");
            assert!(!error.contains("untrusted.example"));
        }
    }

    #[test]
    fn optional_battery_default_creates_nothing_and_rejects_tampered_component() {
        let directory = std::env::temp_dir().join(format!(
            "daozai-optional-battery-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        ));
        let component = Component::load(directory.clone());
        assert!(!component.status().enabled);
        assert!(component.executable().is_none());
        assert!(!directory.exists());
        let bytes = b"component fixture";
        let package = || Package {
            url: String::new(),
            size: bytes.len() as u64,
            hash: ring::digest::digest(&ring::digest::SHA256, bytes)
                .as_ref()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        };
        let cancel = AtomicBool::new(false);
        assert!(prepare(&directory, package(), Some([2, 0, 1]), &cancel, &b"corrupted fixture"[..]).is_err());
        assert!(!directory.join(RECEIPT).exists());
        let (installed, version) = prepare(&directory, package(), Some([2, 0, 1]), &cancel, &bytes[..])
            .unwrap()
            .install(&directory)
            .unwrap();
        assert_eq!(version, Some([2, 0, 1]));
        assert_eq!(cached(&directory, &cancel).unwrap(), (installed.clone(), version));
        let metadata = version_path(&directory, &package().hash);
        fs::remove_file(&metadata).unwrap();
        assert_eq!(cached(&directory, &cancel).unwrap().1, None);
        // A check of the same validated bytes must restore missing display
        // metadata without rewriting the old-format receipt or executable.
        let restored = prepare(&directory, package(), version, &cancel, &b""[..]).unwrap();
        assert!(restored.installation.is_none());
        restored.install(&directory).unwrap();
        assert_eq!(cached(&directory, &cancel).unwrap().1, version);
        {
            let reloaded = Component::load(directory.clone());
            let started = std::time::Instant::now();
            while reloaded.status().busy && started.elapsed() < std::time::Duration::from_secs(2) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(reloaded.status().verified_install, Some(version));
            assert!(reloaded.executable().is_none());
        }
        fs::write(&installed, b"corrupted fixture").unwrap();
        assert!(cached(&directory, &cancel).is_err());
        assert!(component.executable().is_none());
        fs::remove_file(installed).unwrap();
        fs::remove_file(metadata).unwrap();
        fs::remove_file(directory.join(RECEIPT)).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    #[ignore = "需要在测试二进制旁配置本地验收组件"]
    fn optional_battery_preview_runs_only_after_opt_in() {
        assert!(option_env!("DAOZAI_TEST_BUILD").is_some());
        assert!(preview_asset().unwrap().is_some());
        verify_installation(std::time::Duration::from_secs(25));
    }

    #[test]
    #[ignore = "需要连接已公开发布电量组件的 Gitee 仓库"]
    fn optional_battery_gitee_installs_and_runs_only_after_opt_in() {
        assert!(
            option_env!("DAOZAI_TEST_BUILD").is_none(),
            "请使用正式构建参数"
        );
        verify_installation(std::time::Duration::from_secs(90));
    }

    fn install_for_test(download_timeout: std::time::Duration) -> (Component, PathBuf) {
        use std::sync::mpsc;
        let directory = std::env::temp_dir().join(format!(
            "daozai-battery-install-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        ));
        let component = Component::load(directory.clone());
        assert!(!directory.exists());
        let (finished, ready) = mpsc::channel();
        component
            .set_enabled(true, true, move || {
                let _ = finished.send(());
            })
            .unwrap();
        ready.recv_timeout(download_timeout).unwrap();
        let path = component
            .executable()
            .unwrap_or_else(|| panic!("{:?}", component.status().error));
        let cancel = AtomicBool::new(false);
        if let Some((preview, _)) = test_component(&cancel).unwrap() {
            assert_eq!(path, preview);
            assert!(!directory.join(RECEIPT).exists());
        } else {
            assert_eq!(cached(&component.cache_directory(), &cancel).unwrap().0, path);
            assert!(!directory.join(RECEIPT).exists());
        }
        (component, path)
    }

    #[test]
    #[ignore = "需要正式电量组件下载源或本地验收源"]
    fn optional_battery_manual_check_reports_latest() {
        use std::{sync::mpsc, time::Duration};
        let download_timeout = Duration::from_secs(90);
        let (component, path) = install_for_test(download_timeout);
        assert_eq!(component.status().update_message, None);
        let (finished, ready) = mpsc::channel();
        component.check_update(move || {
            let _ = finished.send(());
        });
        ready.recv_timeout(download_timeout).unwrap();
        let status = component.status();
        assert!(status.error.is_none(), "{:?}", status.error);
        assert_eq!(status.update_message, Some("已是最新版"));
        assert_eq!(component.executable().as_ref(), Some(&path));
        component.set_enabled(false, false, || {}).unwrap();
        assert_eq!(component.status().update_message, None);
        remove_test_installation(&component);
    }

    fn verify_installation(download_timeout: std::time::Duration) {
        use super::super::halo_worker::{Receiver, Worker};
        use std::time::{Duration, Instant};
        let (component, path) = install_for_test(download_timeout);
        let worker = Worker::spawn(path.clone()).unwrap();
        worker.set_targets(
            1,
            vec![Receiver {
                vid: 1,
                pid: 2,
                usb_instance: r"USB\VID_0001&PID_0002\DAOZAI-COMPONENT-PREVIEW".into(),
            }],
        );
        let deadline = Instant::now() + Duration::from_secs(25);
        let snapshot = loop {
            if let Some(snapshot) = worker.snapshot(Instant::now()) {
                break snapshot;
            }
            assert!(Instant::now() < deadline, "组件没有返回验收快照");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(snapshot.generation, 1);
        assert!(snapshot.devices.is_empty());
        component.set_enabled(false, false, || {}).unwrap();
        worker.shutdown().unwrap().join().unwrap();
        assert!(component.executable().is_none());
        assert!(
            !Component::load(component.directory.clone())
                .status()
                .enabled
        );
        remove_test_installation(&component);
    }

    fn remove_test_installation(component: &Component) {
        use std::time::Duration;
        let cache = component.cache_directory();
        if let Ok((path, _)) = cached(&cache, &AtomicBool::new(false)) {
            let hash = path.file_stem().unwrap().to_str().unwrap()
                .strip_prefix("daozai-halo-").unwrap();
            let metadata = version_path(&cache, hash);
            // 测试退出后 Windows 任务对象负责释放子进程的文件句柄。
            for _ in 0..20 {
                if fs::remove_file(&path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(!path.exists());
            fs::remove_file(cache.join(RECEIPT)).unwrap();
            if metadata.is_file() {
                fs::remove_file(metadata).unwrap();
            }
            if cache != component.directory {
                fs::remove_dir(&cache).unwrap();
            }
        }
        fs::remove_file(component.directory.join(CHOICE)).unwrap();
        fs::remove_dir(&component.directory).unwrap();
    }
}

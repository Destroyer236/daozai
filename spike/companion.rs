//! 已知的外部产品只允许预先约定的只读地址。安装包只下载、校验和定位，启动与登录由用户决定。
use super::*;
use eframe::egui;
use std::io::{self, Read, Write};
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Service {
    Bambu,
    Server,
    Magpie,
    Process,
}

pub(super) const CONTROL_ID: &str = "houdezaiwu.process-manager-control";
const CONTROL_URL: &str = "http://127.0.0.1:39778/procs";

fn process_pairing_text(bytes: &[u8]) -> Option<String> {
    let token = std::str::from_utf8(bytes).ok()?.trim();
    let secret = token.strip_prefix("dz2-")?;
    (secret.len() == 32
        && secret
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
    .then(|| token.to_owned())
}

pub(super) fn process_pairing_file(path: &Path) -> Option<String> {
    if path.file_name()?.to_str()? != "token.txt" {
        return None;
    }
    let data = source_read::read_local_bytes(path, &AtomicBool::new(false), 128).ok()?;
    process_pairing_text(&data)
}

// 拓竹助手也可能使用 39778。先发送不含凭据的健康查询，确认服务和协议，防止误发给其他产品。
pub(super) fn process_service_ready(
    raw: &str,
    get: impl FnOnce(&str) -> io::Result<String>,
) -> io::Result<()> {
    let (mut url, _) = source_read::loopback_url(raw).ok_or(io::ErrorKind::InvalidInput)?;
    if url.path() != "/procs" || url.query().is_some() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let port = url
        .port_or_known_default()
        .ok_or(io::ErrorKind::InvalidInput)?;
    url.set_path("/health");
    let response = get(url.as_str())?;
    let info: Value = serde_json::from_str(&response).map_err(|_| io::ErrorKind::InvalidData)?;
    if info["ok"] == true
        && info["app"] == "daozai-process-bridge"
        && info["write"] == true
        && info["writeProtocol"] == 2
        && info["port"] == port
        && info["instance"]
            .as_str()
            .is_some_and(|v| v.len() == 16 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

const BAMBU: &str = "http://127.0.0.1:39778/status";
const SERVER: &str = "http://127.0.0.1:17863/status";
const MAGPIE: &str = "http://127.0.0.1:3425/v1/magpie/quotas/cards";
const KEPT: &str = "http://127.0.0.1:3425/v1/magpie/quotas?kept=1";

struct Installer {
    name: &'static str,
    url: &'static str,
    bytes: usize,
    sha256: &'static str,
}

impl Service {
    pub(super) fn download_for(m: &Manifest) -> Option<Self> {
        if m.id == CONTROL_ID
            && m.loopback_bearer
            && m.source_kind() == Some(SourceKind::Loopback)
            && m.loopback_default_url.as_deref() == Some(CONTROL_URL)
            && m.write_sources.len() == 1
            && m.write_sources[0].key == "kill"
            && m.write_sources[0].path == "/kill"
        {
            return Some(Self::Process);
        }
        Self::for_manifest(m)
    }

    pub(super) fn for_manifest(m: &Manifest) -> Option<Self> {
        if m.source_kind() != Some(SourceKind::Loopback)
            || !m.write_sources.is_empty()
            || m.loopback_bearer
        {
            return None;
        }
        let service = match m.id.as_str() {
            "ou0826.bambu-print" => Self::Bambu,
            "zhongzhuojun.service" => Self::Server,
            "luongthimydieu.magpie-quota" => Self::Magpie,
            _ => return None,
        };
        if m.loopback_default_url
            .as_deref()
            .is_some_and(|url| url != service.url())
        {
            return None;
        }
        Some(service)
    }

    pub(super) fn url(self) -> &'static str {
        match self {
            Self::Bambu => BAMBU,
            Self::Server => SERVER,
            Self::Magpie => MAGPIE,
            Self::Process => CONTROL_URL,
        }
    }
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Bambu => "BambuMonitor 1.0.1+",
            Self::Server => crate::tr!("服务器连接助手", "Server monitor"),
            Self::Magpie => "magpie",
            Self::Process => crate::tr!("进程控制助手 2.1.1", "Process bridge 2.1.1"),
        }
    }
    fn help(self) -> &'static str {
        match self{
            Self::Bambu=>crate::tr!("在拓竹打印监控里连接打印机。岛仔根据运行信息识别 39778–39786 端口，只读打印状态和任务文件名。","Connect a printer in BambuMonitor. Detect its port (39778–39786) and read print status and job names."),
            Self::Server=>crate::tr!("在连接助手里添加主机并测试登录。岛仔只读取本机 17863 端口的状态和进程排行，不接收 SSH 密码。","Add a host in Server Monitor and test sign-in. Daozai reads metrics and process names on port 17863, never SSH passwords."),
            Self::Process=>crate::tr!("只查看用量可直接装「进程管理器」只读版。需要结束进程时，解压后运行 quick-start.cmd，确认 Node.js 安装提示，再选择同目录的 token.txt。结束进程可能丢失未保存的内容。","Use the read-only plugin for monitoring. For process control, extract and run quick-start.cmd, review the Node.js prompt and select token.txt. Unsaved work can be lost."),
            Self::Magpie=>crate::tr!("先打开 magpie。岛仔只读本机的额度缓存，自动兼容旧版，不会主动联网刷新。","Open magpie first. Only locally cached quotas are read, including on older versions. No upstream refresh is triggered."),
        }
    }
    fn site(self) -> &'static str {
        match self{
            Self::Bambu=>"https://github.com/ou0826/bambu-monitor/releases/tag/v1.0.1",
            Self::Server=>"https://github.com/zhongzhuojun/xiaotang-daozai-plugins/releases/tag/server-monitor-v1.4.4",
            Self::Magpie=>"https://github.com/yetone/magpie/releases",
            Self::Process=>"https://github.com/wings-of-liberty-zdy/daozai-process-bridge/tree/v2.1.1",
        }
    }
    fn installer(self) -> Option<Installer> {
        match self{
            Self::Bambu=>Some(Installer{
                name:"BambuMonitor-v1.0.1.zip",bytes:20998491,
                url:"https://github.com/ou0826/bambu-monitor/releases/download/v1.0.1/BambuMonitor-v1.0.1.zip",
                sha256:"347007c865114073d3cce862d6fb0eefb73002c0fc948b746405a2d7cba4350a",
            }),
            Self::Server=>Some(Installer{
                name:"server-monitor-helper-1.4.4-windows-x64.zip",bytes:32605,
                url:"https://github.com/zhongzhuojun/xiaotang-daozai-plugins/releases/download/server-monitor-v1.4.4/server-monitor-helper-1.4.4-windows-x64.zip",
                sha256:"a88f62b10e1949fb962c1b09c0a5011eaacf6cd0b34f433be9f075ca903af4b2",
            }),
            Self::Process=>Some(Installer{
                name:"daozai-process-bridge-2.1.1.zip",bytes:43611,
                url:"https://codeload.github.com/wings-of-liberty-zdy/daozai-process-bridge/zip/refs/tags/v2.1.1",
                sha256:"d12cb35ccc09fb359f5bc0d42999132b948c639f36f21f6381f64e6eda165bda",
            }),
            Self::Magpie=>Some(Installer{
                name:"magpie-0.1.8003-windows-amd64.exe",bytes:136820736,
                url:"https://github.com/yetone/magpie/releases/download/v0.1.8003/magpie-windows-amd64.exe",
                sha256:"61bf642ea8a09014dbb72382621720a5d411f2ada4718670e4767c08c8fea546",
            }),
        }
    }
    fn port(data: &[u8]) -> Option<u16> {
        let port = serde_json::from_slice::<Value>(data).ok()?["port"].as_u64()?;
        (39778..=39786).contains(&port).then_some(port as u16)
    }
    pub(super) fn read(self, cancel: &AtomicBool) -> io::Result<String> {
        let port = if self == Self::Bambu {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .map(|dir| dir.join("BambuMonitor").join("rt").join("bridge.json"))
                .and_then(|path| source_read::read_local_bytes(&path, cancel, 4096).ok())
                .and_then(|data| Self::port(&data))
        } else {
            None
        };
        self.query(port, |url| source_read::read_http(url, None, cancel))
    }
    fn query(
        self,
        port: Option<u16>,
        mut get: impl FnMut(&str) -> io::Result<String>,
    ) -> io::Result<String> {
        if self == Self::Process {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let address = match (self, port) {
            (Self::Bambu, Some(port @ 39778..=39786)) => format!("http://127.0.0.1:{port}/status"),
            _ => self.url().to_owned(),
        };
        let result = get(&address);
        let old = self == Self::Magpie
            && match &result {
                Err(error) => error.kind() == io::ErrorKind::NotFound,
                Ok(raw) => matches!(raw.trim(), "404 page not found" | "404 Not Found"),
            };
        let raw = if old { get(KEPT)? } else { result? };
        let doc: Value = serde_json::from_str(&raw).map_err(|_| io::ErrorKind::InvalidData)?;
        let valid = match self {
            Self::Bambu => doc["api"] == 1 && doc["status"].is_object(),
            Self::Server => {
                doc["version"] == 1 && (doc["devices"].is_array() || doc["issue"].is_string())
            }
            Self::Magpie => doc["data"].is_array(),
            Self::Process => false,
        };
        if valid {
            Ok(raw)
        } else {
            Err(io::ErrorKind::InvalidData.into())
        }
    }
    pub(super) fn problem(self, error: &io::Error) -> String {
        match error.kind() {
            io::ErrorKind::Other | io::ErrorKind::ConnectionRefused => {
                crate::tr!("请启动 {}，岛仔将自动重试","Start {}. Daozai will retry.";self.name())
            }
            io::ErrorKind::NotFound | io::ErrorKind::InvalidData => {
                crate::tr!("请更新 {} 或检查端口占用","Update {} or check for a port conflict";self.name())
            }
            _ => source_read::failure_hint(SourceKind::Loopback, error),
        }
    }
}

impl Installer {
    #[cfg(test)]
    fn check(&self, bytes: &[u8]) -> bool {
        self.copy_checked(bytes, io::sink(), &AtomicBool::new(false))
            .is_ok()
    }

    // 大型配套程序按块检查。大小和摘要均来自已核对的固定发布包。
    fn copy_checked(
        &self,
        mut input: impl Read,
        mut output: impl Write,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        let mut left = self.bytes;
        let mut block = [0; 32768];
        loop {
            source_read::check_cancelled(cancel)?;
            let count = input.read(&mut block)?;
            if count == 0 {
                break;
            }
            left = left
                .checked_sub(count)
                .ok_or_else(|| io::Error::other("安装包超出预期大小"))?;
            digest.update(&block[..count]);
            output.write_all(&block[..count])?;
        }
        let hex: String = digest
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if left != 0 || hex != self.sha256 {
            return Err(io::Error::other("安装包校验失败，未保存文件"));
        }
        Ok(())
    }
    fn cached(&self, path: &Path) -> bool {
        let cancel = AtomicBool::new(false);
        source_read::open_local_file(path, &cancel)
            .and_then(|f| self.copy_checked(f, io::sink(), &cancel))
            .is_ok()
    }
    fn fetch(&self, cancel: &AtomicBool, out: &mut fs::File) -> io::Result<()> {
        let agent = ureq::AgentBuilder::new()
            .try_proxy_from_env(true)
            .redirects(0)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build();
        let request = |url: &str| {
            agent
                .get(url)
                .set("Accept-Encoding", "identity")
                .call()
                .map_err(|_| io::Error::other("下载失败，请检查 GitHub 连接"))
        };
        let mut response = request(self.url)?;
        if (300..400).contains(&response.status()) {
            let location = response
                .header("Location")
                .and_then(|v| url::Url::parse(v).ok())
                .filter(|u| {
                    u.scheme() == "https"
                        && u.port().is_none()
                        && u.username().is_empty()
                        && u.password().is_none()
                        && matches!(
                            u.host_str(),
                            Some(
                                "release-assets.githubusercontent.com"
                                    | "objects.githubusercontent.com"
                            )
                        )
                })
                .ok_or_else(|| io::Error::other("下载重定向不受信任"))?;
            source_read::check_cancelled(cancel)?;
            response = request(location.as_str())?;
        }
        if response.status() != 200 {
            return Err(io::Error::other("下载地址已变更"));
        }
        self.copy_checked(response.into_reader(), out, cancel)
    }
    fn size_label(&self) -> String {
        if self.bytes < 1024 {
            format!("{} B", self.bytes)
        } else if self.bytes < 1_048_576 {
            format!("{:.1} KiB", self.bytes as f64 / 1024.)
        } else {
            format!("{:.1} MiB", self.bytes as f64 / 1048576.)
        }
    }
    fn prepare(&self, root: &Path, cancel: &AtomicBool) -> io::Result<PathBuf> {
        self.save(root, cancel, |out| self.fetch(cancel, out))
    }
    fn save(
        &self,
        root: &Path,
        cancel: &AtomicBool,
        fetch: impl FnOnce(&mut fs::File) -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        let dir = root.join("verified-downloads");
        fs::create_dir_all(&dir)?;
        component::plain(&dir, true)?;
        let path = dir.join(self.name);
        if self.cached(&path) {
            return Ok(path);
        }
        if path.try_exists()? {
            return Err(io::Error::other("同名文件校验失败，请先移走该文件"));
        }
        source_read::check_cancelled(cancel)?;
        // 使用独立临时文件，校验成功后才能以最终文件名出现，也不覆盖并发写入的文件。
        let part = dir.join(format!(
            ".{}-{}-{}.part",
            self.name,
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&part)?;
        let saved = (|| {
            let mut zone = part.as_os_str().to_owned();
            zone.push(":Zone.Identifier");
            fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")?;
            fetch(&mut file)?;
            file.sync_all()?;
            source_read::check_cancelled(cancel)?;
            fs::hard_link(&part, &path)
        })();
        drop(file);
        let _ = fs::remove_file(&part);
        saved?;
        Ok(path)
    }
}

enum Stage {
    Loading(mpsc::Receiver<io::Result<PathBuf>>, Arc<AtomicBool>),
    Ready(PathBuf),
    Failed(String),
}

#[derive(Default)]
pub(super) struct Downloads(BTreeMap<Service, Stage>);
impl Downloads {
    pub(super) fn remove(&mut self, service: Service, dir: &Path) {
        if let Some(Stage::Loading(_, cancel)) = self.0.remove(&service) {
            cancel.store(true, Ordering::Release);
        }
        if let Some(file) = service.installer() {
            let root = dir.join("verified-downloads");
            let path = root.join(file.name);
            if component::plain(&root, true).is_ok() && file.cached(&path) {
                let _ = fs::remove_file(path);
                let _ = fs::remove_dir(root);
            }
        }
    }
    pub(super) fn draw(&mut self, service: Service, ui: &mut egui::Ui, root: &Path) {
        ui.strong(service.name());
        ui.label(service.help());
        let mut start = false;
        let mut clear = false;
        ui.horizontal_wrapped(|ui| {
            if let Some(Stage::Loading(rx, _)) = self.0.get(&service) {
                let next = match rx.try_recv() {
                    Ok(Ok(path)) => Some(Stage::Ready(path)),
                    Ok(Err(error)) => Some(Stage::Failed(error.to_string())),
                    Err(mpsc::TryRecvError::Disconnected) => Some(Stage::Failed(
                        crate::tr!("下载已中断，请重试", "Download interrupted. Retry.").into(),
                    )),
                    Err(mpsc::TryRecvError::Empty) => None,
                };
                if let Some(stage) = next {
                    self.0.insert(service, stage);
                }
            }
            match self.0.get(&service) {
                Some(Stage::Loading(..)) => {
                    ui.spinner();
                    ui.label(crate::tr!("正在下载并核验", "Downloading and verifying"));
                    clear = ui.button(crate::tr!("取消下载", "Cancel")).clicked();
                    ui.ctx().request_repaint_after(Duration::from_millis(350));
                }
                Some(Stage::Ready(path)) => {
                    if ui
                        .button(crate::tr!(
                            "打开已校验安装包所在文件夹",
                            "Show verified package"
                        ))
                        .clicked()
                    {
                        if service.installer().is_some_and(|file| file.cached(path)) {
                            let mut command = std::process::Command::new("explorer.exe");
                            command.arg(format!("/select,{}", path.display()));
                            let _ = crate::child_process::spawn(&mut command);
                        } else {
                            self.0.insert(
                                service,
                                Stage::Failed(
                                    crate::tr!(
                                        "文件已变更或移走，请重新校验",
                                        "Package moved or changed. Verify again."
                                    )
                                    .into(),
                                ),
                            );
                        }
                    }
                    clear = ui
                        .button(crate::tr!("清理安装包", "Remove download"))
                        .clicked();
                }
                _ if service.installer().is_some() => {
                    start = ui
                        .button(crate::tr!("获取并校验安装包", "Download and verify"))
                        .clicked();
                }
                _ => {}
            }
            ui.hyperlink_to(crate::tr!("作者发布页", "Author release"), service.site());
        });
        if let Some(Stage::Failed(error)) = self.0.get(&service) {
            ui.label(error);
        }
        if let Some(file) = service.installer() {
            let instruction = if file.name.ends_with(".exe") {
                crate::tr!(
                    "请自行运行，岛仔不会自动启动",
                    "Open manually. Daozai never launches this installer."
                )
            } else {
                crate::tr!("需自行解压运行", "Extract and launch separately")
            };
            ui.small(format!(
                "{} · {} · {}",
                file.name,
                file.size_label(),
                instruction
            ));
            if start {
                let (tx, rx) = mpsc::channel();
                let dir = root.to_owned();
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = cancel.clone();
                let worker = std::thread::Builder::new()
                    .name("daozai-verified-download".into())
                    .spawn(move || {
                        let _ = tx.send(file.prepare(&dir, &stop));
                    });
                self.0.insert(
                    service,
                    if worker.is_ok() {
                        Stage::Loading(rx, cancel)
                    } else {
                        Stage::Failed("下载任务无法启动".into())
                    },
                );
            }
        }
        if clear {
            self.remove(service, root);
        }
    }
}

#[cfg(test)]
#[test]
fn first_use_companion_only_reads_known_cache_paths_and_verifies_schema() {
    let asset = Service::Magpie
        .installer()
        .expect("提供作者的 Windows 客户端");
    assert!(asset
        .url
        .starts_with("https://github.com/yetone/magpie/releases/download/"));
    assert!(!asset.check(b"MZuntrusted"));
    let mut calls = vec![];
    Service::Magpie
        .query(None, |url| {
            calls.push(url.to_owned());
            if url == MAGPIE {
                Err(io::ErrorKind::NotFound.into())
            } else {
                Ok(r#"{"data":[]}"#.into())
            }
        })
        .unwrap();
    assert_eq!(calls, [MAGPIE, KEPT]);
    assert!(Service::Magpie
        .query(None, |u| {
            assert_eq!(u, MAGPIE);
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .is_err());
    assert_eq!(
        Service::port(br#"{"port":39783,"url":"https://example.com"}"#),
        Some(39783)
    );
    assert_eq!(Service::port(br#"{"port":8080}"#), None);
    assert!(Service::Bambu
        .query(Some(39783), |url| {
            assert_eq!(url, "http://127.0.0.1:39783/status");
            Ok(r#"{"api":1,"status":{}}"#.into())
        })
        .is_ok());
    assert!(Service::Server.query(None, |_| Ok("{}".into())).is_err());
    assert!(!Service::Bambu
        .installer()
        .unwrap()
        .check(b"PK\x03\x04tampered"));
}

#[test]
fn first_use_control_needs_explicit_pairing_and_a_compatible_local_service() {
    let good = format!("dz2-{}", "a".repeat(32));
    assert_eq!(
        process_pairing_text(format!("{good}\r\n").as_bytes()).as_deref(),
        Some(good.as_str())
    );
    for bad in [
        "",
        "dz2-1",
        "dz1-123456",
        &format!("{good} extra"),
        &format!("{good}\n{good}"),
    ] {
        assert!(process_pairing_text(bad.as_bytes()).is_none());
    }
    let health = serde_json::json!({"app":"daozai-process-bridge","ok":true,"write":true,
        "writeProtocol":2,"instance":"0123456789abcdef","port":39778,"version":4});
    assert!(process_service_ready(CONTROL_URL, |url| {
        assert_eq!(url, "http://127.0.0.1:39778/health");
        Ok(health.to_string())
    })
    .is_ok());
    for (field, wrong) in [
        ("app", serde_json::json!("another-service")),
        ("port", serde_json::json!(80)),
        ("write", serde_json::json!(false)),
        ("writeProtocol", serde_json::json!(1)),
    ] {
        let mut invalid = health.clone();
        invalid[field] = wrong;
        assert!(process_service_ready(CONTROL_URL, |_| Ok(invalid.to_string())).is_err());
    }
    assert!(process_service_ready("http://example.org/procs", |_| panic!()).is_err());
    assert!(Service::Process.query(None, |_| panic!()).is_err());
}

#[test]
fn first_use_companion_stream_checks_end_size_contents_and_cancellation() {
    let data = vec![0x61; 65537];
    let file = Installer {
        name: "fixture.zip",
        url: "",
        bytes: data.len(),
        sha256: "008ffc88d3c96a9f307524eb361e47c5222a887fc45fa0c1fb8d429c5c23b430",
    };
    assert!(file.check(&data));
    assert!(!file.check(&data[..data.len() - 1]));
    let mut bad = data.clone();
    bad[32777] = 0;
    assert!(!file.check(&bad));
    let mut out = vec![];
    assert!(file
        .copy_checked(data.as_slice(), &mut out, &AtomicBool::new(true))
        .is_err());
    assert!(out.is_empty());
    bad.push(0);
    assert!(!file.check(&bad));
}

#[test]
fn first_use_companion_marks_downloads_and_does_not_leave_partial_files() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "daozai-checked-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    let file = Installer {
        name: "fixture.zip",
        url: "",
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };
    assert_eq!(file.size_label(), "3 B");
    assert_eq!(
        Installer {
            bytes: 55678,
            ..file
        }
        .size_label(),
        "54.4 KiB"
    );
    let cancel = AtomicBool::new(false);
    let root = dir.join("verified-downloads");
    assert!(file
        .save(&dir, &cancel, |out| file.copy_checked(
            b"err".as_slice(),
            out,
            &cancel
        ))
        .is_err());
    assert_eq!(fs::read_dir(&root)?.count(), 0);
    let saved = file.save(&dir, &cancel, |out| {
        file.copy_checked(b"abc".as_slice(), out, &cancel)
    })?;
    assert_eq!(saved, file.prepare(&dir, &cancel)?);
    assert_eq!(fs::read(&saved)?, b"abc");
    assert!(
        fs::read_to_string(format!("{}:Zone.Identifier", saved.display()))?.contains("ZoneId=3")
    );
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    fs::remove_file(saved)?;
    fs::remove_dir(root)?;
    fs::remove_dir(dir)?;
    Ok(())
}

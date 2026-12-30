//! 受审组件只接收固定参数和私有管道，不给插件进程句柄、端口、路径或命令行。
use super::*;
use serde_json::json;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TOPBAR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/daozai-topbar.exe"));
const HELP: &str = "顶部菜单栏\r\n在岛仔设置的独立功能中修改外观。在状态页点击关闭可恢复桌面空间。\r\n快捷文件夹与头像仅供当前菜单栏进程使用。\r\n";
const LICENSE: &str = include_str!("../vendor/daozai-topbar/LICENSE");
const DIR: &str = "managed-menu-2";
const BINARY: &str = "daozai-topbar.exe";

pub(super) fn plain(path: &Path, directory: bool) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & 0x400 != 0
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(io::Error::other("组件目录或文件无效"));
    }
    Ok(())
}

fn verified(path: &Path, expected: &[u8]) -> io::Result<fs::File> {
    plain(path, false)?;
    // 验证到进程创建完成之间禁止替换文件。
    let mut file = fs::OpenOptions::new().read(true).share_mode(1).open(path)?;
    if file.metadata()?.len() != expected.len() as u64 {
        return Err(io::Error::other("组件长度不匹配"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if market::sha256(&bytes) != market::sha256(expected) {
        return Err(io::Error::other("组件校验失败"));
    }
    Ok(file)
}

fn install(root: &Path) -> io::Result<(PathBuf, fs::File)> {
    let dir = root.join(DIR);
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    plain(&dir, true)?;
    for (name, data) in [
        ("Help.txt", HELP.as_bytes()),
        ("LICENSE.txt", LICENSE.as_bytes()),
        (BINARY, TOPBAR),
    ] {
        let path = dir.join(name);
        if verified(&path, data).is_err() {
            if fs::symlink_metadata(&path).is_ok() {
                plain(&path, false)?;
            }
            crate::model::atomic_write(&path, data)?;
        }
    }
    let exe = dir.join(BINARY);
    let file = verified(&exe, TOPBAR)?;
    Ok((exe, file))
}

fn remove_files(root: &Path) {
    let dir = root.join(DIR);
    if plain(&dir, true).is_err() {
        return;
    }
    for name in [BINARY, "Help.txt", "LICENSE.txt"] {
        let file = dir.join(name);
        if plain(&file, false).is_ok() {
            let _ = fs::remove_file(file);
        }
    }
    let _ = fs::remove_dir(dir);
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.0.stdin.take() {
            let _ = writeln!(stdin, "quit");
        }
        for _ in 0..40 {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(dir: &Path, requests: Receiver<String>, answers: &SyncSender<Value>) -> io::Result<()> {
    let (exe, guard) = install(dir)?;
    let mut child = Process(
        Command::new(&exe)
            .arg("--island")
            .arg(std::process::id().to_string())
            .current_dir(exe.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?,
    );
    drop(guard);
    let mut lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
    let mut next = || {
        lines
            .next()
            .transpose()?
            .ok_or_else(|| io::Error::other("组件未响应"))
    };
    let input = child.0.stdin.as_mut().unwrap();
    if next()? != "daozai-topbar/1" {
        return Err(io::Error::other("组件版本不符"));
    }
    writeln!(input, "probe")?;
    if next()? != "ok" {
        return Err(io::Error::other("组件握手失败"));
    }
    while let Ok(command) = requests.recv_timeout(Duration::from_secs(12)) {
        writeln!(input, "{command}")?;
        let line = next()?;
        if line.len() > 512 {
            return Err(io::Error::other("组件返回过长"));
        }
        let msg: Value = serde_json::from_str(&line)?;
        if answers.send(msg).is_err() {
            break;
        }
    }
    Ok(())
}

struct Session {
    requests: SyncSender<String>,
    answers: Receiver<Value>,
    finished: Arc<AtomicBool>,
}

impl Session {
    fn start(dir: PathBuf, ctx: eframe::egui::Context) -> Self {
        let (requests, rx) = mpsc::sync_channel(1);
        let (tx, answers) = mpsc::sync_channel(2);
        let finished = Arc::new(AtomicBool::new(false));
        let done = finished.clone();
        std::thread::spawn(move || {
            if let Err(error) = run(&dir, rx, &tx) {
                let code = match error.kind() {
                    io::ErrorKind::PermissionDenied => "permission",
                    io::ErrorKind::NotFound => "missing",
                    _ => "bar_failed",
                };
                let _ = tx.try_send(json!({"visible":false,"error":code}));
            }
            done.store(true, Ordering::Release);
            ctx.request_repaint();
        });
        Self {
            requests,
            answers,
            finished,
        }
    }
}

#[derive(Default)]
pub(super) struct Topbar {
    session: Option<Session>,
    stopping: Option<Arc<AtomicBool>>,
    next: Option<Instant>,
    last: Option<Value>,
    hidden: bool,
    loaded: bool,
    pending_remove: Option<Arc<AtomicBool>>,
    apply: bool,
    failed: bool,
    pub(super) size: u32,
    pub(super) minimal: bool,
}

impl Topbar {
    pub(super) fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            self.stopping = Some(session.finished);
        }
        self.next = None;
        self.last = None;
    }
    pub(super) fn reset(&mut self) {
        self.stop();
        self.hidden = false;
        self.loaded = false;
        self.failed = false;
    }
    pub(super) fn remove(&mut self, root: &Path) {
        self.reset();
        let dir = root.to_owned();
        let _ = fs::remove_file(dir.join("topbar-hidden.json"));
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pending_remove = Some(cancelled.clone());
        let done = self.stopping.clone();
        std::thread::spawn(move || {
            for _ in 0..70 {
                if cancelled.load(Ordering::Acquire) {
                    break;
                }
                if done.as_ref().is_none_or(|s| s.load(Ordering::Acquire)) {
                    remove_files(&dir);
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
    }

    fn restore(&mut self, root: &Path) {
        if self.loaded {
            return;
        }
        if let Some(cancelled) = self.pending_remove.take() {
            cancelled.store(true, Ordering::Release);
        }
        self.hidden = read_preference(&root.join("topbar-hidden.json"), 16).unwrap_or_default();
        self.loaded = true;
    }
    fn remember(&mut self, root: &Path, hidden: bool) -> bool {
        let bytes: &[u8] = if hidden { b"true" } else { b"false" };
        if crate::model::atomic_write(&root.join("topbar-hidden.json"), bytes).is_err() {
            return false;
        }
        self.hidden = hidden;
        true
    }

    pub(super) fn action(&mut self, root: &Path, action: &str) -> bool {
        self.restore(root);
        let hidden = match action {
            "toggle" => !self.hidden,
            "apply" | "repair" => false,
            _ => return false,
        };
        if !self.remember(root, hidden) {
            return false;
        }
        self.apply = action != "toggle";
        self.failed = false;
        self.next = None;
        if self.hidden || action == "repair" {
            self.stop();
        }
        true
    }

    fn config(&self, values: &Values, visible: bool) -> Value {
        let mut config = json!({"visible":visible && !self.hidden, "apply":self.apply, "minimal":self.minimal, "size":self.size.clamp(50,250)});
        for key in [
            "show_menus",
            "show_clock",
            "show_date",
            "show_battery",
            "show_radio_status",
            "show_control_center",
        ] {
            config[key] = json!(values.get(key).is_none_or(|s| s == "true"));
        }
        for (key, default) in [("bar_transparency", 30), ("bar_frost", 0)] {
            config[key] = json!(values
                .get(key)
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(default)
                .clamp(0, 100));
        }
        config["bar_style"] = json!(values
            .get("bar_style")
            .map(String::as_str)
            .filter(|v| matches!(*v, "glass_light" | "glass_dark" | "translucent"))
            .unwrap_or("default"));
        config["avatar_shape"] = json!(
            if values.get("avatar_shape").is_some_and(|v| v == "rounded") {
                "rounded"
            } else {
                "circle"
            }
        );
        config
    }

    pub(super) fn tick(
        &mut self,
        ctx: &eframe::egui::Context,
        root: &Path,
        values: &Values,
        visible: bool,
    ) -> bool {
        self.restore(root);
        if self.hidden || self.failed {
            return false;
        }
        if self
            .stopping
            .as_ref()
            .is_some_and(|done| !done.load(Ordering::Acquire))
        {
            ctx.request_repaint_after(Duration::from_millis(100));
            return false;
        }
        ctx.request_repaint_after(Duration::from_millis(650));
        let mut changed = false;
        let command = self.config(values, visible);
        let session = self
            .session
            .get_or_insert_with(|| Session::start(root.to_owned(), ctx.clone()));
        loop {
            match session.answers.try_recv() {
                Ok(answer) => {
                    if answer["hide"] == true {
                        self.hidden = true;
                        self.failed = !self.remember(root, true);
                        self.stop();
                        return true;
                    }
                    changed |= self.last.as_ref() != Some(&answer);
                    self.last = Some(answer);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.failed = true;
                    self.session = None;
                    return true;
                }
            }
        }
        if self.next.is_none_or(|t| Instant::now() >= t)
            && session.requests.try_send(command.to_string()).is_ok()
        {
            self.next = Some(Instant::now() + Duration::from_millis(650));
            self.apply = false;
        }
        changed
    }

    pub(super) fn snapshot(&self, values: &Values) -> Value {
        let mut data = self.config(values, false);
        data["enabled"] = json!(!self.hidden);
        data["version"] = json!(4);
        data["ok"] = json!(true);
        if let Some(last) = &self.last {
            for key in ["visible", "height", "error"] {
                data[key] = last[key].clone();
            }
        } else if !self.hidden {
            data["error"] = json!("starting");
        }
        if self.failed
            && data["error"]
                .as_str()
                .is_none_or(|s| s.is_empty() || s == "starting")
        {
            data["error"] = json!("bar_failed");
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_use_component_verifies_repairs_and_stops_without_changing_the_desktop() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "daozai-component-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        fs::create_dir(&root)?;
        let mut first = Topbar::default();
        assert!(first.action(&root, "toggle"));
        assert!(!first.action(&root, "unknown"));
        let mut restarted = Topbar::default();
        assert!(!restarted.tick(&Default::default(), &root, &Values::new(), true));
        assert!(restarted.hidden && restarted.session.is_none());
        assert!(restarted.action(&root, "toggle"));
        assert!(!restarted.hidden);
        fs::remove_file(root.join("topbar-hidden.json"))?;
        let (exe, handle) = install(&root)?;
        drop(handle);
        fs::write(&exe, b"invalid")?;
        assert!(verified(&exe, TOPBAR).is_err());
        let (requests, rx) = mpsc::channel();
        requests.send(json!({"visible":false}).to_string()).unwrap();
        drop(requests);
        let (tx, answers) = mpsc::sync_channel(1);
        run(&root, rx, &tx)?;
        assert_eq!(answers.recv().unwrap()["visible"], false);
        assert!(verified(&exe, TOPBAR).is_ok());
        remove_files(&root);
        assert!(!exe.exists());
        fs::remove_dir(root)?;
        Ok(())
    }
}

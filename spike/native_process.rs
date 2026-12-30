//! 进程资源用量在原有后台任务中读取。使用时长只累计前台应用名，忽略锁屏、空闲和睡眠时间。
use super::*;
use chrono::{Local, Timelike};
use std::sync::{Arc, Mutex};
use windows::Win32::{
    Foundation::{CloseHandle, FILETIME},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};

type Ticks = BTreeMap<(u32, u64), u64>;
pub(super) type Samples = Arc<Mutex<Option<(Instant, Ticks)>>>;

fn ticks(value: FILETIME) -> u64 {
    u64::from(value.dwHighDateTime) << 32 | u64::from(value.dwLowDateTime)
}

pub(super) fn sample(samples: &Samples) -> Option<Value> {
    let mut previous = samples.lock().ok()?;
    let now = Instant::now();
    let cpus = std::thread::available_parallelism().map_or(1, usize::from) as f64;
    let mut current = Ticks::new();
    let mut rows = vec![];
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe {
        GlobalMemoryStatusEx(&mut mem).ok()?;
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more && rows.len() < 640 {
            let pid = entry.th32ProcessID;
            let name = String::from_utf16_lossy(
                entry
                    .szExeFile
                    .split(|u| *u == 0)
                    .next()
                    .unwrap_or_default(),
            );
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let (mut start, mut kernel, mut user) = (
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                );
                let time = GetProcessTimes(
                    handle,
                    &mut start,
                    &mut FILETIME::default(),
                    &mut kernel,
                    &mut user,
                )
                .is_ok();
                let mut memory: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
                memory.cb = std::mem::size_of_val(&memory) as u32;
                let ok = K32GetProcessMemoryInfo(
                    handle.0,
                    (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    memory.cb,
                ) != 0;
                let _ = CloseHandle(handle);
                if time && ok {
                    let key = (pid, ticks(start));
                    let usage = ticks(kernel).saturating_add(ticks(user));
                    let cpu = previous.as_ref().and_then(|(before, values)| {
                        let delta = usage.checked_sub(*values.get(&key)?)? as f64;
                        let elapsed = now.saturating_duration_since(*before).as_secs_f64();
                        (elapsed > 0.01)
                            .then(|| (delta / (elapsed * 100_000.0 * cpus)).clamp(0., 100.))
                    });
                    current.insert(key, usage);
                    rows.push(json!({"pid":pid, "ppid":entry.th32ParentProcessID, "name":name.chars().take(64).collect::<String>(),
                        "memMB":memory.WorkingSetSize / 1048576, "cpuPct":cpu, "protected":pid <= 4}));
                }
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    if rows.is_empty() {
        return None;
    }
    *previous = Some((now, current));
    Some(
        json!({"at":chrono::Utc::now().timestamp_millis(),"procs":rows,
        "mem":{"totalMB":mem.ullTotalPhys / 1048576, "usedMB":mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys) / 1048576, "usedPct":mem.dwMemoryLoad}}),
    )
}

#[derive(Default, Serialize, Deserialize)]
struct Day {
    date: String,
    apps: BTreeMap<String, u32>,
    hours: BTreeMap<String, [u32; 24]>,
    switches: u32,
}

fn category(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "chrome" | "firefox" | "msedge" | "brave" | "vivaldi" => "browser",
        "weixin" | "wechat" | "dingtalk" | "qq" | "feishu" | "lark" | "slack" | "teams" => "comm",
        "code" | "devenv" | "idea64" | "cursor" | "codex" | "qoder" | "antigravity" => "code",
        "winword" | "powerpnt" | "excel" | "wps" | "onenote" | "et" => "work",
        "cloudmusic" | "qqmusic" | "steam" | "bilibili" | "vlc" => "fun",
        "explorer" | "taskmgr" | "notepad" | "calculatorapp" => "tool",
        _ => "other",
    }
}

fn foreground() -> Option<String> {
    let mut pid = 0;
    unsafe {
        let mut input = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            ..Default::default()
        };
        if !GetLastInputInfo(&mut input).as_bool()
            || (GetTickCount64() as u32).wrapping_sub(input.dwTime) > 90_000
        {
            return None;
        }
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
    }
    let path = crate::smtc::player_process::image_path(pid)?;
    let name = std::path::Path::new(&path).file_stem()?.to_str()?;
    Some(name.chars().take(64).collect())
}

#[derive(Default)]
pub(super) struct Activity {
    file: Option<PathBuf>,
    today: Day,
    last: Option<Instant>,
    saved: Option<Instant>,
    current: Option<String>,
    continuous: u32,
    failed: bool,
}

impl Activity {
    pub(super) fn open(dir: &Path, id: &str) -> Self {
        let path = dir.join(format!("{id}.activity"));
        let today: Day = read_preference(&path, 128 * 1024).unwrap_or_default();
        let mut state = Self::default();
        state.file = Some(path);
        state.today = today;
        state
    }

    fn save(&mut self) {
        if let Some(path) = &self.file {
            self.failed = serde_json::to_vec(&self.today)
                .ok()
                .is_none_or(|raw| crate::model::atomic_write(path, &raw).is_err());
            self.saved = Some(Instant::now());
        }
    }

    pub(super) fn tick(&mut self, visible: bool) {
        if !visible {
            self.last = None;
            self.current = None;
            self.continuous = 0;
            return;
        }
        let now = Instant::now();
        if self
            .last
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2))
        {
            return;
        }
        let date = Local::now();
        let elapsed = self
            .last
            .replace(now)
            .map_or(0, |t| now.duration_since(t).as_secs() as u32);
        let key = date.format("%Y-%m-%d").to_string();
        if key != self.today.date {
            self.today = Day {
                date: key,
                ..Default::default()
            };
            self.current = None;
            self.continuous = 0;
        }
        let current = foreground();
        if current != self.current {
            self.today.switches += u32::from(self.current.is_some() && current.is_some());
            self.current = current;
            self.continuous = 0;
        }
        if elapsed > 10 {
            self.continuous = 0;
            return;
        }
        if let Some(app) = &self.current {
            let group = category(app);
            if self.today.apps.len() < 256 || self.today.apps.contains_key(app) {
                *self.today.apps.entry(app.clone()).or_default() += elapsed;
            }
            self.today.hours.entry(group.into()).or_default()[date.hour() as usize] += elapsed;
            self.continuous += elapsed;
        }
        if self.saved.is_none_or(|t| t.elapsed().as_secs() >= 60) {
            self.save();
        }
    }

    pub(super) fn snapshot(&self) -> Value {
        let apps: Vec<_> = self
            .today
            .apps
            .iter()
            .map(|(name, seconds)| json!({"name":name,"category":category(name),"seconds":seconds}))
            .collect();
        let categories: Vec<_> = self.today.hours.iter().map(|(id,hourly)|
            json!({"id":id,"hourly":hourly,"seconds":hourly.iter().sum::<u32>()})).collect();
        let current = self
            .current
            .as_ref()
            .map(|name| json!({"name":name,"category":category(name),"seconds":self.continuous}));
        json!({"version":1, "day":Local::now().format("%Y-%m-%d").to_string(), "generatedAt":Local::now().timestamp_millis(),
            "totalSeconds":self.today.apps.values().sum::<u32>(), "current":current, "apps":apps, "categories":categories,
            "switches":self.today.switches, "saveFailed":self.failed})
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        if self.last.is_some() {
            self.save();
        }
    }
}

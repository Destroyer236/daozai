//! 本机任务进度。只访问固定目录中的会话格式，不向插件公开日志、命令、路径或原始会话编号。
use super::*;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;
use std::sync::Mutex;

const MAX_TAIL: u64 = 2 * 1024 * 1024;
const MAX_DECODED: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 24;
const MAX_ITEMS: usize = 4096;
type Cached = BTreeMap<PathBuf, (u64, i64, Task)>;

#[derive(Clone, Default)]
pub(in crate::sdk_spike::local) struct Scanner(Arc<Mutex<Cached>>);

#[derive(Default, Clone)]
struct Task {
    start: i64,
    updated: i64,
    state: &'static str,
    stage: &'static str,
    model: String,
    input: u64,
    output: u64,
    context: Option<u64>,
    window: u64,
    steps: u32,
    parent: Option<String>,
    hours: BTreeMap<i64, Usage>,
}

#[derive(Clone, Copy, Default, Serialize)]
struct Usage {
    t: u64,
    i: u64,
    o: u64,
    c: u64,
    cr: f64,
    r: u64,
}

impl Usage {
    fn add(&mut self, right: Usage) {
        self.t = self.t.saturating_add(right.t);
        self.i = self.i.saturating_add(right.i);
        self.o = self.o.saturating_add(right.o);
        self.c = self.c.saturating_add(right.c);
        self.cr += right.cr;
        self.r += right.r;
    }
}

fn qoder_stats(entries: &Cached, now: i64) -> Value {
    use chrono::{Datelike, Timelike};
    let current = chrono::DateTime::from_timestamp_millis(now)
        .unwrap()
        .with_timezone(&chrono::Local)
        .date_naive();
    let monday = current - chrono::Duration::days(current.weekday().num_days_from_monday().into());
    let month = current.with_day(1).unwrap();
    let days =
        (month.checked_add_months(chrono::Months::new(1)).unwrap() - month).num_days() as usize;
    let series = |start: chrono::NaiveDate, count: usize, hourly: bool| {
        let mut bars = vec![None::<Usage>; count];
        let mut total = Usage::default();
        let mut projects = Vec::new();
        for (path, (_, _, task)) in entries {
            let mut project = Usage::default();
            for (hour, usage) in &task.hours {
                let Some(ts) = chrono::DateTime::from_timestamp_millis(*hour * 3_600_000) else {
                    continue;
                };
                let local = ts.with_timezone(&chrono::Local);
                let d = (local.date_naive() - start).num_days();
                if d < 0 || d >= count as i64 || hourly && d != 0 {
                    continue;
                }
                let index = if hourly {
                    local.hour() as usize
                } else {
                    d as usize
                };
                bars[index].get_or_insert_default().add(*usage);
                project.add(*usage);
                total.add(*usage);
            }
            if project.r > 0 {
                let mut row = json!(project);
                row["name"] = json!(format!(
                    "会话 {}",
                    &alias(&path.file_stem().unwrap_or_default().to_string_lossy())[..5]
                ));
                projects.push(row);
            }
        }
        projects.sort_by_key(|p| std::cmp::Reverse(p["t"].as_u64()));
        json!({"key":start.to_string(),"bars":bars,"total":total,"projects":projects})
    };
    json!({"day":series(current,24,true),"week":series(monday,7,false),"month":series(month,days,false)})
}

fn number(v: &Value) -> u64 {
    v.as_u64().filter(|n| *n < 1_000_000_000_000).unwrap_or(0)
}

fn timestamp(v: &Value) -> Option<i64> {
    v.as_i64().filter(|t| *t > 0).or_else(|| {
        chrono::DateTime::parse_from_rfc3339(v.as_str()?)
            .ok()
            .map(|d| d.timestamp_millis())
    })
}

fn alias(id: &str) -> String {
    market::sha256(id.as_bytes())[..12].to_owned()
}

impl Task {
    fn model(&mut self, raw: &Value) {
        if let Some(s) = raw.as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 48
                && s.bytes().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b' ' | b'_' | b':')
                })
        }) {
            self.model = s.to_owned();
        }
    }
    fn ingest(&mut self, provider: Provider, row: Value) {
        let name = row["type"].as_str().unwrap_or_default();
        match provider {
            Provider::DeepSeek => {
                let data = &row["data"];
                let t = timestamp(&row["time"]).unwrap_or(self.updated);
                match name {
                    "session" => {
                        self.parent = row["parentSession"].as_str().map(alias);
                    }
                    "request/context" => {
                        self.model(&data["model"]);
                        self.window = number(&data["contextWindow"]);
                    }
                    "request/header" => self.model(&data["header"]["config"]["model"]),
                    "turn/start" => {
                        self.state = "running";
                        self.stage = "thinking";
                        self.start = t;
                        self.steps = 0;
                    }
                    "step/start" => {
                        self.steps += 1;
                        self.stage = "thinking";
                    }
                    "step/end" => self.stage = "background",
                    "assistant/message" => {
                        let usage = &data["usage"];
                        self.input =
                            number(&usage["inputTokens"]) + number(&usage["cacheReadTokens"]);
                        self.output = self.output.saturating_add(number(&usage["outputTokens"]));
                        self.stage = "generating";
                    }
                    "tool/call" => self.stage = "tool",
                    "turn/end" => {
                        self.state = "succeeded";
                        self.stage = "done";
                    }
                    "turn/error" => {
                        self.state = "error";
                        self.stage = "error";
                    }
                    _ => return,
                }
                self.updated = self.updated.max(t);
            }
            Provider::Antigravity => {
                let Some(t) = timestamp(&row["created_at"]) else {
                    return;
                };
                match name {
                    "USER_INPUT" => {
                        self.state = "running";
                        self.stage = "thinking";
                        self.start = t;
                        self.steps = 0;
                    }
                    "PLANNER_RESPONSE" | "GENERIC" => {
                        self.steps += 1;
                        self.model(&row["model"]);
                        self.input =
                            number(&row["input_tokens"]) + number(&row["cache_read_tokens"]);
                        self.output = self.output.saturating_add(number(&row["output_tokens"]));
                        let calls = row["tool_calls"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        if calls.iter().any(|call| call["name"] == "ask_question") {
                            self.state = "attention";
                            self.stage = "waiting";
                        } else if row["status"] == "ERROR" || row["status"] == "FAILED" {
                            self.state = "error";
                            self.stage = "error";
                        } else if row["status"] == "RUNNING"
                            || !calls.is_empty()
                            || name == "GENERIC"
                        {
                            self.state = "running";
                            self.stage = if calls.is_empty() {
                                "generating"
                            } else {
                                "tool"
                            };
                        } else if row["status"] == "DONE" || row["status"] == "COMPLETED" {
                            self.state = "done";
                            self.stage = "done";
                        } else {
                            self.state = "idle";
                            self.stage = "idle";
                        }
                    }
                    _ => return,
                }
                self.updated = self.updated.max(t);
            }
            Provider::Qoder => {
                let Some(t) = timestamp(&row["timestamp"]) else {
                    return;
                };
                let message = &row["message"];
                match name {
                    "user" if row["toolUseResult"].is_null() => {
                        self.state = "running";
                        self.stage = "thinking";
                        self.start = t;
                        self.steps = 0;
                    }
                    "assistant" => {
                        self.model(&message["model"]);
                        self.steps += 1;
                        let usage = &message["usage"];
                        let i = number(&usage["input_tokens"]);
                        let o = number(&usage["output_tokens"]);
                        self.input = self.input.saturating_add(i);
                        self.output = self.output.saturating_add(o);
                        if usage.is_object() && self.hours.len() < 800 {
                            self.hours.entry(t / 3_600_000).or_default().add(Usage {
                                t: i + o,
                                i,
                                o,
                                c: number(&usage["cache_read_input_tokens"]).min(i),
                                cr: usage["credits"]
                                    .as_f64()
                                    .filter(|n| (0.0..1e8).contains(n))
                                    .unwrap_or(0.),
                                r: 1,
                            });
                        }
                        if let Some(n) = usage["context_usage_ratio"].as_f64() {
                            self.context = Some((n.clamp(0., 1.) * 100.).round() as u64);
                        }
                        match message["stop_reason"].as_str() {
                            Some("end_turn" | "stop_sequence" | "max_tokens" | "refusal") => {
                                self.state = "completed";
                                self.stage = "done";
                            }
                            _ => {
                                self.state = "running";
                                self.stage = "generating";
                            }
                        }
                    }
                    _ => return,
                }
                self.updated = self.updated.max(t);
            }
            _ => {}
        }
    }

    fn export(&self, p: Provider, id: &str, now: i64) -> Value {
        let age = now.saturating_sub(self.updated);
        let running = self.state == "running";
        let state = if running
            && age
                > if p == Provider::Qoder {
                    1_800_000
                } else {
                    180_000
                } {
            if p == Provider::Qoder {
                "interrupted"
            } else {
                "idle"
            }
        } else {
            self.state
        };
        let end = if state == "running" {
            now
        } else {
            self.updated
        };
        let elapsed = if self.start > 0 {
            end.saturating_sub(self.start).max(0) / 1000
        } else {
            0
        };
        let context = self.context.or_else(|| {
            (self.window > 0).then(|| (self.input.saturating_mul(100) / self.window).min(100))
        });
        if p == Provider::Qoder {
            return json!({"id":id,"project":format!("Qoder · {}",&id[..5]),"status":state,
                "startedAt":self.start,"updatedAt":self.updated,"model":self.model,
                "completedAt":(state=="completed").then_some(self.updated),"usageAt":self.updated,
                "usage":{"inputTokens":self.input,"outputTokens":self.output,"totalTokens":self.input+self.output,
                    "contextRemainingPct":context.map(|v|100-v)}});
        }
        let provider = if p == Provider::Antigravity {
            "antigravity"
        } else {
            "deepseek"
        };
        json!({"provider":provider,"id":id,"title":format!("会话 {}",&id[..5]),
            "model":self.model,"state":state,"stage":if state=="idle"{"idle"}else{self.stage},
            "updatedAt":self.updated,"startedAt":self.start/1000,"elapsed":elapsed,
            "context":context,"tokens":{"input":self.input,"output":self.output},"subagents":[]})
    }
}

fn valid_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}

fn files(root: &Path, p: Provider) -> Vec<(i64, PathBuf, u64)> {
    let mut result = Vec::new();
    let mut dirs = vec![(root.to_owned(), 0)];
    let mut remaining = MAX_ITEMS;
    while let Some((dir, depth)) = dirs.pop() {
        if remaining == 0 {
            break;
        }
        if !valid_dir(&dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(remaining).flatten() {
            remaining = remaining.saturating_sub(1);
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
            if meta.is_dir() && depth < 4 {
                if p == Provider::Antigravity
                    && !match depth {
                        0 => true,
                        1 => entry.file_name() == ".system_generated",
                        2 => entry.file_name() == "logs",
                        _ => false,
                    }
                {
                    continue;
                }
                dirs.push((path, depth + 1));
            } else if meta.is_file()
                && match p {
                    Provider::Antigravity => depth == 3 && entry.file_name() == "transcript.jsonl",
                    Provider::DeepSeek => matches!(
                        path.extension().and_then(|v| v.to_str()),
                        Some("jsonl" | "zstd")
                    ),
                    Provider::Qoder => path.extension().is_some_and(|v| v == "jsonl"),
                    _ => false,
                }
            {
                if let Ok(time) = meta.modified() {
                    result.push((
                        chrono::DateTime::<chrono::Utc>::from(time).timestamp_millis(),
                        path,
                        meta.len(),
                    ));
                }
            }
        }
    }
    result.sort_by_key(|t| std::cmp::Reverse(t.0));
    result.truncate(MAX_FILES);
    result
}

fn parse(path: &Path, provider: Provider, len: u64, cancelled: &AtomicBool) -> io::Result<Task> {
    let mut file = source_read::open_local_file(path, cancelled)?;
    let mut task = Task::default();
    if len > MAX_TAIL {
        file.seek(SeekFrom::End(-(MAX_TAIL as i64)))?;
    }
    let mut bytes = Vec::new();
    file.take(MAX_TAIL).read_to_end(&mut bytes)?;
    let compressed = path.extension().is_some_and(|v| v == "zstd");
    let stream: Box<dyn Read> = if compressed {
        let offset = bytes
            .windows(4)
            .position(|b| b == [0x28, 0xb5, 0x2f, 0xfd])
            .ok_or_else(|| io::Error::other("无法识别压缩会话"))?;
        let mut decoder = zstd::stream::Decoder::new(&bytes[offset..])?;
        decoder.window_log_max(24)?;
        Box::new(decoder.take(MAX_DECODED))
    } else {
        Box::new(&bytes[..])
    };
    for line in BufReader::new(stream).split(b'\n') {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let Ok(raw) = line else {
            break;
        };
        if raw.len() > 1024 * 1024 {
            continue;
        }
        if let Ok(row) = serde_json::from_slice(&raw) {
            task.ingest(provider, row);
        }
    }
    Ok(task)
}

impl Scanner {
    pub(super) fn snapshot(&self, p: Provider, cancelled: &AtomicBool) -> Option<Value> {
        let home = PathBuf::from(std::env::var_os("USERPROFILE")?);
        let root = match p {
            Provider::Qoder => home.join(r".qoder-cn\projects"),
            Provider::DeepSeek => home.join(r".dsh\sessions"),
            Provider::Antigravity => home.join(r".gemini\antigravity\brain"),
            _ => return None,
        };
        self.scan(&root, p, cancelled)
    }

    fn scan(&self, root: &Path, p: Provider, cancelled: &AtomicBool) -> Option<Value> {
        let now = chrono::Utc::now().timestamp_millis();
        let mut cache = self.0.lock().ok()?;
        let mut next = Cached::new();
        let mut tasks = Vec::new();
        let mut errors = 0;
        let mut children = Vec::new();
        for (time, path, len) in files(root, p) {
            if cancelled.load(Ordering::Relaxed) {
                return None;
            }
            let task = if let Some((_, _, task)) = cache
                .get(&path)
                .filter(|(size, mtime, _)| *size == len && *mtime == time)
            {
                task.clone()
            } else {
                let Ok(task) = parse(&path, p, len, cancelled) else {
                    errors += 1;
                    continue;
                };
                task
            };
            if task.updated <= 0 || task.updated > now + 60_000 || task.state.is_empty() {
                errors += 1;
                continue;
            }
            let stem = if p == Provider::Antigravity {
                path.ancestors().nth(3)?.file_name()?
            } else {
                path.file_stem()?
            };
            let id = alias(&stem.to_string_lossy());
            let item = task.export(p, &id, now);
            if let Some(parent) = task.parent.clone() {
                children.push((parent, item));
            } else {
                tasks.push(item);
            }
            next.insert(path, (len, time, task));
        }
        *cache = next;
        for (parent, child) in children {
            if let Some(row) = tasks.iter_mut().find(|r| r["id"] == parent) {
                if let Some(list) = row["subagents"].as_array_mut() {
                    list.push(child);
                }
            } else {
                tasks.push(child);
            }
        }
        let message = if !valid_dir(root) {
            "未找到本机任务目录，请先运行对应工具并开始一次任务"
        } else if tasks.is_empty() && errors > 0 {
            "未识别到兼容的任务记录，请检查工具版本和读取权限"
        } else {
            ""
        };
        Some(if p == Provider::Qoder {
            json!({"schema":1,"bridgeVersion":"岛仔","observedAt":now,"error":message,"tasks":tasks,
                "stats":qoder_stats(&cache,now),"coverage":{"status":if message.is_empty(){"partial"}else{"unavailable"},
                    "filesRead":cache.len(),"reasons":["最近 24 个会话的本机记录，长会话仅统计最近片段"]}})
        } else {
            json!({"schema":if p==Provider::DeepSeek{"daozai.agent-progress/1"}else{"daozai.antigravity-monitor/1"},
                "textMode":"redacted","updatedAt":now,"error":message,"tasks":tasks})
        })
    }
}

#[test]
fn first_use_task_scanner_discards_user_text_and_keeps_tools_separate() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "daozai-task-scope-{}",
        chrono::Utc::now().timestamp_micros()
    ));
    fs::create_dir(&root)?;
    let now = chrono::Utc::now();
    let qoder = json!({"type":"assistant","timestamp":now.to_rfc3339(),
        "message":{"content":"private prompt", "model":"demo-one","stop_reason":"end_turn","usage":{"output_tokens":42}}});
    fs::write(root.join("private-session.jsonl"), qoder.to_string())?;
    let dsh = json!({"type":"turn/start","time":now.timestamp_millis(),"data":{"turn":1,"title":"private prompt"}});
    let zstd = zstd::stream::encode_all(dsh.to_string().as_bytes(), 1)?;
    fs::write(root.join("private-dsh.zstd"), zstd)?;
    let dir = root.join(r"private-room\.system_generated\logs");
    fs::create_dir_all(&dir)?;
    let ag = json!({"type":"PLANNER_RESPONSE","created_at":now.to_rfc3339(),"status":"DONE","content":"private prompt"});
    fs::write(dir.join("transcript.jsonl"), ag.to_string())?;
    for (p, state) in [
        (Provider::Qoder, "completed"),
        (Provider::DeepSeek, "running"),
        (Provider::Antigravity, "done"),
    ] {
        let data = Scanner::default()
            .scan(&root, p, &AtomicBool::new(false))
            .unwrap();
        assert!(!data.to_string().contains("private"));
        assert_eq!(data["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(
            data["tasks"][0][if p == Provider::Qoder {
                "status"
            } else {
                "state"
            }],
            state
        );
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

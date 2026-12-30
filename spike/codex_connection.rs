//! 必须由用户确认的 Codex 连接。只处理本机岛仔的固定事件，插件没有路径、命令或配置访问权。
use super::*;
use eframe::egui;
use std::io;

pub(super) const READER: &str = "http://127.0.0.1:17863/codex";
const EVENTS: [&str; 6] = [
    "UserPromptSubmit",
    "PermissionRequest",
    "PreModelRequest",
    "Stop",
    "Interrupt",
    "SessionEnd",
];
const INVALID: &str = "Codex 的 Hooks 配置格式异常，原文件已保留";
const CHANGED: &str = "Codex 配置已更改，请重新检查";
const UNSAFE_PATH: &str = "需要使用普通本机目录中的岛仔和 Codex";

#[derive(Clone)]
struct Review {
    path: PathBuf,
    command: String,
    original: Option<String>,
    add: usize,
    remove: usize,
}

// 输入已通过 JSON 解析。若往返之后成员总数减少，说明存在重名键，拒绝覆盖。
fn key_count(bytes: &[u8]) -> usize {
    let (mut quoted, mut escape, mut count) = (false, false, 0);
    for &c in bytes {
        if escape {
            escape = false;
            continue;
        }
        match c {
            b'\\' if quoted => escape = true,
            b'"' => quoted = !quoted,
            b':' if !quoted => count += 1,
            _ => (),
        }
    }
    count
}

fn read(path: &Path) -> io::Result<(Option<String>, Value)> {
    match source_read::read_local_bytes(path, &AtomicBool::new(false), 512 * 1024) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // 不单独创建 Codex 目录，未使用过 Codex 时请先打开客户端。
            component::plain(
                path.parent().ok_or_else(|| io::Error::other(UNSAFE_PATH))?,
                true,
            )?;
            Ok((None, json!({})))
        }
        Err(e) => Err(e),
        Ok(bytes) => {
            let raw = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
            let value =
                serde_json::from_slice::<Value>(raw).map_err(|_| io::Error::other(INVALID))?;
            if !value.is_object() || key_count(raw) != key_count(&serde_json::to_vec(&value)?) {
                return Err(io::Error::other(INVALID));
            }
            Ok((Some(market::sha256(&bytes)), value))
        }
    }
}

impl Review {
    fn current() -> io::Result<Self> {
        let home = std::env::var_os("CODEX_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".codex")))
            .ok_or_else(|| io::Error::other(UNSAFE_PATH))?;
        Self::read(&home.join("hooks.json"), &std::env::current_exe()?)
    }
    fn read(path: &Path, exe: &Path) -> io::Result<Self> {
        let invalid = || io::Error::other(UNSAFE_PATH);
        let program = exe.to_str().ok_or_else(invalid)?;
        if !source_read::is_file_path(exe)
            || !exe
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("daozai.exe"))
            || program.contains(['"', '%', '!', '&', '|', '<', '>', '^', '$', char::from(96)])
        {
            return Err(invalid());
        }
        let (original, mut value) = read(path)?;
        let mut review = Self {
            path: path.to_owned(),
            command: format!(r#""{program}" --codex-task-hook"#),
            original,
            add: 0,
            remove: 0,
        };
        (review.add, review.remove) = review.change(&mut value, None)?;
        Ok(review)
    }
    fn change(&self, value: &mut Value, connect: Option<bool>) -> io::Result<(usize, usize)> {
        let invalid = || io::Error::other(INVALID);
        let hooks = value
            .as_object_mut()
            .ok_or_else(invalid)?
            .entry("hooks")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(invalid)?;
        let ours = json!({"hooks":[{"type":"command","command":self.command,"timeout":3,"statusMessage":"岛仔 · 同步任务状态"}]});
        let (mut add, mut remove) = (0, 0);
        for event in EVENTS {
            if !hooks.contains_key(event) && connect == Some(false) {
                continue;
            }
            let list = hooks
                .entry(event)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or_else(invalid)?;
            let mut found = false;
            for item in list.iter() {
                let handlers = item
                    .get("hooks")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid)?;
                found |= handlers.iter().any(|h| {
                    h["type"] == "command"
                        && h.get("commandWindows").unwrap_or(&h["command"]).as_str()
                            == Some(self.command.as_str())
                });
            }
            if !found {
                add += 1;
                if connect == Some(true) {
                    list.push(ours.clone());
                }
            }
            let count = list.iter().filter(|item| **item == ours).count();
            remove += count;
            if connect == Some(false) && count > 0 {
                list.retain(|item| item != &ours);
                if list.is_empty() {
                    hooks.remove(event);
                }
            }
        }
        Ok((add, remove))
    }
    fn apply(&self, connect: bool) -> io::Result<()> {
        let (original, mut value) = read(&self.path)?;
        if original != self.original {
            return Err(io::Error::other(CHANGED));
        }
        let (add, remove) = self.change(&mut value, Some(connect))?;
        if (connect && add == 0) || (!connect && remove == 0) {
            return Ok(());
        }
        let mut bytes = serde_json::to_vec_pretty(&value)?;
        bytes.push(b'\n');
        if bytes.len() > 512 * 1024 {
            return Err(io::Error::other("配置文件过大，未更改"));
        }
        if original.is_none() {
            let pending = self.path.with_file_name(format!(
                ".daozai-hooks-{}-{}.tmp",
                std::process::id(),
                chrono::Utc::now().timestamp_micros()
            ));
            crate::model::atomic_write(&pending, &bytes)?;
            let result = fs::hard_link(&pending, &self.path);
            let _ = fs::remove_file(&pending);
            result
        } else {
            if read(&self.path)?.0 != original {
                return Err(io::Error::other(CHANGED));
            }
            crate::model::atomic_write(&self.path, &bytes)
        }
    }
}

pub(super) fn controls(ui: &mut egui::Ui, id: &str, disconnect_only: bool) {
    use crate::extras::settings_hint;
    let key = ui.id().with(("codex-connection", id, disconnect_only));
    let mut state = ui.data(|d| d.get_temp::<std::result::Result<Review, String>>(key));
    let label = if disconnect_only {
        crate::tr!("检查并撤回任务接入", "Review task disconnection")
    } else {
        crate::tr!("接入或检查 Codex", "Connect or check Codex")
    };
    if ui.button(label).clicked() {
        state = Some(Review::current().map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                crate::tr!(
                    "请先在本机打开一次 Codex",
                    "Open Codex on this computer first"
                )
                .to_string()
            } else {
                e.to_string()
            }
        }));
    }
    let mut change = None;
    let mut cancel = false;
    match &state {
        Some(Ok(plan)) => {
            if !disconnect_only && plan.add > 0 {
                settings_hint(
                    ui,
                    &crate::tr!("补齐 {} 项本机任务事件。Codex 调用当前岛仔接收事件，只记录任务标识、状态和时间。原有条目保留。", "Add {} local event hooks. Codex calls this copy of Daozai. Only IDs, status and times are recorded. Existing entries are kept.";plan.add),
                );
            } else if !disconnect_only {
                settings_hint(
                    ui,
                    crate::tr!(
                        "已配置。请在 Codex 中确认信任，然后开始本地任务。",
                        "Configured. Review trust in Codex and start a local task."
                    ),
                );
            }
            if plan.remove > 0 {
                settings_hint(
                    ui,
                    &crate::tr!("撤回会移除当前岛仔添加的 {} 项，影响其他共享此连接的插件。", "Removing {} hooks added by this copy affects all plugins sharing this connection.";plan.remove),
                );
            } else if disconnect_only || plan.add == 0 {
                settings_hint(
                    ui,
                    crate::tr!(
                        "没有可撤回的条目。手动添加的连接请在 Codex 管理。",
                        "No managed entries. Manage manual hooks in Codex."
                    ),
                );
            }
            if crate::model::plugin_trial() {
                settings_hint(ui,crate::tr!("确认后将更改这台电脑的 Codex 设置，退出体验时仍然生效。","Changes affect this computer’s Codex settings even after leaving the trial."));
            }
            ui.small(plan.path.display().to_string());
            ui.small(&plan.command);
            ui.horizontal_wrapped(|ui| {
                if !disconnect_only
                    && plan.add > 0
                    && ui
                        .button(crate::tr!("确认添加", "Confirm addition"))
                        .clicked()
                {
                    change = Some(true);
                }
                if plan.remove > 0
                    && ui
                        .button(crate::tr!("确认撤回", "Confirm removal"))
                        .clicked()
                {
                    change = Some(false);
                }
                cancel = ui.button(crate::tr!("收起", "Close")).clicked();
            });
            if let Some(connect) = change {
                let msg=match plan.apply(connect){
                    Err(e)=>e.to_string(),
                    Ok(()) if connect=>crate::tr!("已添加。重开 Codex，在设置的 Hooks 中核对并信任岛仔，或在命令行用 /hooks 确认。","Added. Reopen Codex and review the new hooks in Settings or with /hooks.").to_string(),
                    Ok(())=>crate::tr!("已撤回。重新打开 Codex 后生效。","Removed. Restart Codex to apply.").to_string()
                };
                state = Some(Err(msg));
            }
        }
        Some(Err(msg)) => {
            settings_hint(ui, msg);
        }
        None if !disconnect_only => settings_hint(
            ui,
            crate::tr!(
                "首次使用可检查本机 hooks.json，确认后才会修改。已有连接可直接授权。",
                "Check local hooks.json before making changes. Skip if already connected."
            ),
        ),
        None => {}
    }
    ui.data_mut(|d| {
        if let Some(value) = state.filter(|_| !cancel) {
            d.insert_temp(key, value);
        } else {
            d.remove::<std::result::Result<Review, String>>(key);
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_codex_merge_is_explicit_independent_and_reversible() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "island-hooks-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        fs::create_dir(&dir)?;
        let path = dir.join("hooks.json");
        let exe = Path::new(r"C:\Program Files\岛仔\daozai.exe");
        let empty = Review::read(&path, exe)?;
        assert!(!path.exists());
        let existing = json!({"other":"preserved","hooks":{"Other":[{}],"Stop":[{"hooks":[{"type":"command","command":"echo other"}]}]}});
        fs::write(&path, serde_json::to_vec(&existing)?)?;
        assert!(empty.apply(true).is_err());
        let before = fs::read(&path)?;
        let plan = Review::read(&path, exe)?;
        assert_eq!(plan.add, 6);
        assert_eq!(fs::read(&path)?, before);
        plan.apply(true)?;
        let read = || -> io::Result<Value> { Ok(serde_json::from_slice(&fs::read(&path)?)?) };
        let saved = read()?;
        assert_eq!(saved["hooks"]["Stop"][0], existing["hooks"]["Stop"][0]);
        assert_eq!(
            saved["hooks"]["Stop"][1]["hooks"][0]["command"],
            r#""C:\Program Files\岛仔\daozai.exe" --codex-task-hook"#
        );
        assert_eq!(saved["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"], 3);
        let check = Review::read(&path, exe)?;
        assert_eq!((check.add, check.remove), (0, 6));
        check.apply(true)?;
        assert_eq!(read()?, saved);
        check.apply(false)?;
        assert_eq!(read()?, existing);
        let mut manual = existing;
        manual["hooks"]["Stop"][0]["hooks"][0]["command"] =
            saved["hooks"]["Stop"][1]["hooks"][0]["command"].clone();
        fs::write(&path, serde_json::to_vec(&manual)?)?;
        assert_eq!(Review::read(&path, exe)?.add, 5);
        Review::read(&path, exe)?.apply(true)?;
        Review::read(&path, exe)?.apply(false)?;
        assert_eq!(read()?, manual);
        for invalid in [
            r#"{"hooks":0}"#,
            r#"{"hooks":{"Stop":false}}"#,
            r#"{"hooks":{},"hooks":{}}"#,
            "not JSON",
        ] {
            fs::write(&path, invalid)?;
            assert!(Review::read(&path, exe).is_err());
            assert_eq!(fs::read_to_string(&path)?, invalid);
        }
        fs::remove_file(&path)?;
        for bad in [
            r"C:\%PATH%\daozai.exe",
            r"C:\a&b\daozai.exe",
            r"\\server\folder\daozai.exe",
            r"C:\other.exe",
        ] {
            assert!(Review::read(&path, Path::new(bad)).is_err());
        }
        let new = Review::read(&path, exe)?;
        new.apply(true)?;
        assert_eq!(Review::read(&path, exe)?.remove, 6);
        fs::remove_file(&path)?;
        fs::remove_dir(&dir)?;
        Ok(())
    }
}

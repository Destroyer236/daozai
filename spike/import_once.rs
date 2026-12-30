//! 用户确认后只保存所选文件的内容快照。预览期间不触发脚本，也不保存源路径。
use super::*;
use eframe::egui;
use std::sync::Arc;

#[derive(Clone, Default)]
pub(super) struct Preview {
    copy: Option<(Arc<str>, String)>,
    error: String,
}

fn summary(id: &str, text: &str) -> std::result::Result<String, String> {
    if text.trim().is_empty() {
        return Err(crate::tr!("文件内容为空", "Empty file").into());
    }
    if id == "class.schedule" {
        let mut titles = Vec::new();
        let mut count = 0;
        let mut in_event = false;
        let mut end = false;
        for line in text.lines().map(str::trim) {
            match line {
                "BEGIN:VEVENT" => in_event = true,
                "END:VEVENT" if in_event => {
                    count += 1;
                    in_event = false;
                }
                "END:VCALENDAR" => end = true,
                _ if in_event && titles.len() < 3 => {
                    if let Some((key, value)) = line.split_once(':') {
                        if key.split(';').next() == Some("SUMMARY") && !value.is_empty() {
                            titles.push(
                                value
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .take(22)
                                    .collect::<String>(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        if !text.trim_start().starts_with("BEGIN:VCALENDAR")
            || count == 0
            || !end
            || in_event
            || titles.is_empty()
        {
            return Err(crate::tr!(
                "没有找到有效的课程，请选择带课程名称的 .ics 文件",
                "Choose an .ics file containing named events."
            )
            .into());
        }
        return Ok(
            crate::tr!("共 {count} 个日程，示例有 {}。导入后按学期筛选。","{count} events including {}. Filtered by term on import.";titles.join("、")),
        );
    }
    if id == "chentaoxing.credit-expiry-page" {
        let data: Value = serde_json::from_str(text).unwrap_or_default();
        let Some(rows) = data["report"]["platforms"]
            .as_array()
            .filter(|x| !x.is_empty())
        else {
            return Err(crate::tr!(
                "请选择带有平台余额的 credit-scope 看板文件",
                "Choose a credit-scope dashboard with balances."
            )
            .into());
        };
        let labels = rows
            .iter()
            .filter_map(|r| r["platform"].as_str())
            .take(3)
            .map(|name| {
                name.chars()
                    .filter(|c| !c.is_control())
                    .take(20)
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        if labels.is_empty() {
            return Err(crate::tr!("缺少平台名称", "Platform names are missing").into());
        }
        return Ok(
            crate::tr!("共 {} 个平台，包含 {}","{} platforms including {}";rows.len(),labels.join("、")),
        );
    }
    Ok(crate::tr!("将导入 {} 字节的本地文本","{} bytes of local text";text.len()))
}

impl Preview {
    fn select(&mut self, id: &str, path: &Path) -> std::result::Result<(), String> {
        let data = source_read::grant_file(path)?
            .read(&AtomicBool::new(false))
            .map_err(|e| source_read::failure_hint(SourceKind::File, &e).to_string())?;
        let hint = summary(id, &data)?;
        self.copy = Some((data.into(), hint));
        Ok(())
    }

    pub(super) fn choice(&self) -> Option<SourceGrant> {
        self.copy
            .as_ref()
            .map(|(data, _)| SourceGrant::Imported(data.clone()))
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui, id: &str) {
        let text = match id {
            "class.schedule" => crate::tr!("预览课表文件（.ics）", "Preview timetable (.ics)"),
            "chentaoxing.credit-expiry-page" => {
                crate::tr!("预览已有积分快照", "Preview rewards file")
            }
            _ => crate::tr!("选择文件预览", "Preview a file"),
        };
        if ui.button(text).clicked() {
            self.error.clear();
            match crate::system::pick_files_for(text, false) {
                Ok(paths) => {
                    if let Some(path) = paths.first() {
                        self.copy = None;
                        if let Err(error) = self.select(id, path) {
                            self.error = error;
                        }
                    }
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if let Some((_, hint)) = &self.copy {
            ui.label(hint);
            ui.small(crate::tr!("确认后插件可读取完整副本。副本保存在本机，不再读取原文件。","Confirm to share a local copy with the plugin. The original will not be read again."));
            if ui
                .small_button(crate::tr!("取消导入", "Discard file"))
                .clicked()
            {
                self.copy = None;
            }
        }
    }
}

#[cfg(test)]
#[test]
fn first_use_import_keeps_only_the_confirmed_bytes_and_never_the_file_path() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "daozai-import-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    fs::create_dir_all(&root)?;
    let file = root.join("不可外传的名字.ics");
    let id = "class.schedule";
    let data="BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20261228T090000\r\nSUMMARY:物理\r\nEND:VEVENT\r\nEND:VCALENDAR";
    fs::write(&file, data)?;
    let mut view = Preview::default();
    assert!(!summary(id, data)?.contains("DTSTART"));
    assert!(summary(id, "BEGIN:VCALENDAR\nEND:VCALENDAR").is_err());
    assert!(summary("chentaoxing.credit-expiry-page", "{}").is_err());
    view.select(id, &file)?;
    let selected = view.choice().unwrap();
    assert!(!serde_json::to_string(&selected)?.contains("不可外传"));
    fs::write(&file, "新内容")?;
    let cancel = AtomicBool::new(false);
    assert_eq!(selected.read(&cancel)?, data);
    assert_eq!(source_read::grant_file(&file)?.read(&cancel)?, "新内容");
    fs::remove_file(&file)?;
    assert_eq!(selected.read(&cancel)?, data);
    fs::remove_dir(&root)?;
    Ok(())
}

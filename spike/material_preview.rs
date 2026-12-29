//! 试用期间不覆盖用户保存的材质。只在明确选择重启后写入一次性记录。
use super::*;

const TRIAL_FILE: &str = "material-preview.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trial {
    id: String,
    shader: String,
    expires: i64,
    #[serde(skip)]
    until: Option<Instant>,
    #[serde(skip)]
    focus: bool,
}

pub(super) fn pending(dir: &Path) -> Option<Trial> {
    let text = bounded(&dir.join(TRIAL_FILE), 512).ok()?;
    let trial: Trial = serde_json::from_str(&text).ok()?;
    let left = trial.expires.saturating_sub(chrono::Utc::now().timestamp());
    (valid_id(&trial.id) && (1..=120).contains(&left)).then_some(trial)
}

impl LocalPlugins {
    pub(super) fn preview_capture_required(&self, id: &str) -> Result<bool> {
        let p = self
            .records
            .get(id)
            .and_then(Record::material_package)
            .ok_or_else(|| fail("材质不可用"))?;
        crate::material::validate_plugin_shader(&p.source)
            .map_err(|_| fail("材质无法通过渲染检查，请更新插件"))
    }

    pub(super) fn preview_material(&mut self, id: &str) -> Result<()> {
        self.preview_capture_required(id)?;
        let shader = market::sha256(
            self.records[id]
                .material_package()
                .unwrap()
                .source
                .as_bytes(),
        );
        self.material_trial = Some(Trial {
            id: id.into(),
            shader,
            expires: chrono::Utc::now().timestamp() + 120,
            until: None,
            focus: false,
        });
        Ok(())
    }

    pub(super) fn preview_material_id(&self) -> Option<&str> {
        let trial = self.material_trial.as_ref()?;
        self.records.get(&trial.id)?.material_package()?;
        Some(&trial.id)
    }

    pub fn stage_material_preview(&self) -> Result<()> {
        if let Some(trial) = &self.material_trial {
            crate::model::atomic_write(&self.dir.join(TRIAL_FILE), &serde_json::to_vec(trial)?)?;
        }
        Ok(())
    }

    pub(super) fn resume_material_trial(&mut self) {
        let path = self.dir.join(TRIAL_FILE);
        let Some(mut trial) = pending(&self.dir) else {
            return;
        };
        if fs::remove_file(path).is_err() {
            return;
        }
        if let Some(p) = self
            .records
            .get(&trial.id)
            .and_then(Record::material_package)
        {
            if market::sha256(p.source.as_bytes()) == trial.shader
                && self.preview_capture_required(&trial.id).is_ok()
            {
                trial.focus = true;
                self.material_trial = Some(trial);
            }
        }
    }

    pub fn cancel_material_preview(&mut self) -> bool {
        if self.material_trial.take().is_none() {
            return false;
        }
        let _ = fs::remove_file(self.dir.join(TRIAL_FILE));
        true
    }

    pub(super) fn preview_seconds(&self) -> Option<u64> {
        let end = self.material_trial.as_ref()?.until?;
        Some(
            end.saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil() as u64,
        )
    }

    pub(super) fn keep_material_preview(&mut self) -> Result<()> {
        let id = self
            .preview_material_id()
            .ok_or_else(|| fail("试用已结束"))?
            .to_owned();
        if self.preview_seconds().unwrap_or(0) == 0 {
            return Err(fail("请先在岛上预览"));
        }
        self.activate_material(Some(&id), true)?;
        self.health.mark(&id, first_use_health::Phase::Ready);
        Ok(())
    }

    pub(crate) fn poll_material_trial(&mut self, active: Option<&str>, now: Instant) -> bool {
        let Some(trial) = self.material_trial.as_mut() else {
            return false;
        };
        if active == Some(&trial.id) && trial.until.is_none() {
            trial.until = Some(now + Duration::from_secs(20));
        }
        if trial.until.is_some_and(|until| now >= until)
            || trial.expires <= chrono::Utc::now().timestamp()
        {
            self.cancel_material_preview();
            return false;
        }
        std::mem::take(&mut trial.focus)
    }

    pub(crate) fn previewing_material(&self) -> bool {
        self.material_trial.is_some()
    }
}

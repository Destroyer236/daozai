//! 保存用户选定的本机应用映射。脚本只能使用宿主签发的 ID。

use super::*;
#[cfg(windows)]
use eframe::egui;

#[cfg(windows)]
pub(super) const MAX_LAUNCH_APPS: usize = 24;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Grant {
    pub(super) target: PathBuf,
    pub(super) name: String,
}

#[cfg(windows)]
impl Grant {
    fn from_path(path: &Path) -> Result<Self> {
        let selected = source_read::open_local_file(path, &AtomicBool::new(false))?;
        let target = if extension(path, "lnk") { crate::system::shortcut_target(path)? } else { path.to_path_buf() };
        if !extension(&target, "exe") {
            return Err(fail("请选择本机 EXE 或指向本机 EXE 的无参数快捷方式"));
        }
        let _approved = source_read::open_local_file(&target, &AtomicBool::new(false))?;
        drop(selected);
        let name = path.file_stem().and_then(|name| name.to_str()).unwrap_or("应用")
            .chars().take(80).collect();
        Ok(Self { target, name })
    }

    pub(super) fn texture(&self, ctx: &egui::Context, key: &str) -> Option<(egui::TextureId, egui::Vec2)> {
        let cache = egui::Id::new(("approved-app-icon-large", key));
        if let Some(texture) = ctx.data(|data| data.get_temp::<Option<egui::TextureHandle>>(cache)) {
            return texture.map(|texture| (texture.id(), texture.size_vec2()));
        }
        let texture = source_read::open_local_file(&self.target, &AtomicBool::new(false)).ok()
            .and_then(|_approved| crate::icons::launcher_icon(&self.target))
            .map(|image| ctx.load_texture(key, image, egui::TextureOptions::LINEAR));
        ctx.data_mut(|data| data.insert_temp(cache, texture.clone()));
        texture.map(|texture| (texture.id(), texture.size_vec2()))
    }
}

#[cfg(windows)]
fn extension(path: &Path, expected: &str) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

#[cfg(windows)]
impl LocalPlugins {
    pub(crate) fn accepts_launch_app_drop(&self, plugin: &str) -> bool {
        self.records.get(plugin).is_some_and(|record| {
            record.enabled && !record.status_page_disabled && !record.market_revoked
                && record.package.as_ref().is_some_and(|package| {
                    package.manifest.is_status_page()
                        && package.manifest.has_capability("apps.launch")
                })
        })
    }

    /// 仅在当前插件页接收拖放，
    /// 其他格式留给已有的文件拖放处理。
    pub(crate) fn try_drop_launch_apps(&mut self, plugin: &str, paths: &[PathBuf]) -> Option<Result<()>> {
        if paths.is_empty() || !self.accepts_launch_app_drop(plugin) {
            return None;
        }
        if !paths.iter().all(|path| extension(path, "exe") || extension(path, "lnk")) {
            return if self.file_drop_spec(plugin).is_some() {
                None
            } else {
                Some(Err(fail("请拖入本机 EXE 或指向本机 EXE 的无参数快捷方式")))
            };
        }
        Some(self.update_launch_apps(plugin, paths.iter().map(PathBuf::as_path), None))
    }

    pub(super) fn set_launch_app(&mut self, plugin: &str, picked: Option<&Path>, remove: Option<&str>) -> Result<()> {
        self.update_launch_apps(plugin, picked.into_iter(), remove)
    }

    fn update_launch_apps<'a>(
        &mut self,
        plugin: &str,
        picked: impl ExactSizeIterator<Item = &'a Path>,
        remove: Option<&str>,
    ) -> Result<()> {
        use ring::rand::{SecureRandom, SystemRandom};
        use std::fmt::Write;

        let mut record = self.installed(plugin)?;
        if !record.package.as_ref().unwrap().manifest.has_capability("apps.launch") {
            return Err(fail("此插件未声明本机应用启动权限"));
        }
        if picked.len() > MAX_LAUNCH_APPS.saturating_sub(record.launch_apps.len()) {
            return Err(fail(&format!("同一插件最多可授权 {MAX_LAUNCH_APPS} 个本机应用")));
        }
        let random = SystemRandom::new();
        for path in picked {
            let grant = Grant::from_path(path)?;
            if record.launch_apps.values().any(|app| app.target == grant.target) {
                return Err(fail("已授权同一个本机应用"));
            }
            let mut bytes = [0; 16];
            random.fill(&mut bytes).map_err(|_| fail("无法生成应用授权 ID"))?;
            let mut key = String::with_capacity(32);
            for byte in bytes { write!(key, "{byte:02x}")?; }
            record.launch_apps.insert(key, grant);
        }
        if let Some(key) = remove {
            record.launch_apps.remove(key);
        }
        self.put(plugin, record)?;
        // 刷新期间保留原布局。
        if let Some(job) = self.jobs.get(plugin) {
            job.cancelled.store(true, Ordering::Release);
        }
        self.next.remove(plugin);
        Ok(())
    }

    pub(super) fn launch_granted_app(&self, plugin: &str, key: &str) -> Result<()> {
        let record = self.records.get(plugin).filter(|record| record.enabled && !record.market_revoked)
            .ok_or_else(|| fail("插件当前已停用"))?;
        if !record.package.as_ref().is_some_and(|package| package.manifest.has_capability("apps.launch")) {
            return Err(fail("插件当前未声明应用启动权限"));
        }
        let grant = record.launch_apps.get(key).filter(|grant| extension(&grant.target, "exe"))
            .ok_or_else(|| fail("本机应用授权已失效"))?;
        let _approved = source_read::open_local_file(&grant.target, &AtomicBool::new(false))?;
        let mut command = std::process::Command::new(&grant.target);
        command.current_dir(grant.target.parent().ok_or_else(|| fail("本机应用目录无效"))?);
        let null = std::process::Stdio::null;
        command.stdin(null()).stdout(null()).stderr(null()).spawn()?;
        Ok(())
    }
}

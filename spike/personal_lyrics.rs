//! 个人配色独立存放。只接收宿主能解析的样式，永远不写入作者的资源包。
use super::*;

pub(super) const PERSONAL: &str = "@personal";
const FILE: &str = "personal-lyrics.json";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    style: String,
    previous: Option<String>,
    previous_style: Option<String>,
}

#[derive(Clone)]
pub(super) struct Personal {
    saved: Saved,
    pub(super) pack: Pack,
}

impl Personal {
    fn parse(saved: Saved) -> Result<Self> {
        let pack = Pack::decode(Kind::Lyrics, &saved.style)?;
        if let Some(previous) = &saved.previous_style {
            Pack::decode(Kind::Lyrics, previous)?;
        }
        Ok(Self { saved, pack })
    }

    pub(super) fn read(dir: &std::path::Path) -> Option<Self> {
        let raw = super::super::bounded(&dir.join(FILE), 48 * 1024).ok()?;
        Self::parse(serde_json::from_str(&raw).ok()?).ok()
    }
}

impl LocalPlugins {
    pub(in crate::sdk_spike::local) fn apply_personal_lyrics(&mut self, style: &str) -> Result<()> {
        if self.appearance.unreadable {
            self.reload_appearance()?;
        }
        let previous = self.appearance_id(Kind::Lyrics).map(str::to_owned);
        let previous_style = if previous.as_deref() == Some(PERSONAL) {
            self.appearance
                .personal
                .as_ref()
                .map(|p| p.saved.style.clone())
        } else {
            None
        };
        self.save_personal_lyrics(Saved {
            style: style.into(),
            previous,
            previous_style,
        })
    }

    fn save_personal_lyrics(&mut self, saved: Saved) -> Result<()> {
        let personal = Personal::parse(saved)?;
        let path = self.dir.join(FILE);
        let data = serde_json::to_vec(&personal.saved)?;
        let active = self.appearance.lyrics.as_deref() == Some(PERSONAL);
        crate::model::atomic_write(&path, &data)
            .map_err(|e| super::super::plugin_file_error(&e))?;
        let mut selection = self.appearance.clone();
        selection.lyrics = Some(PERSONAL.to_owned());
        selection.personal = Some(personal);
        if active {
            self.appearance = selection;
            Ok(())
        } else {
            if let Err(error) = self.save_appearance(selection) {
                if let Some(previous) = &self.appearance.personal {
                    crate::model::atomic_write(&path, &serde_json::to_vec(&previous.saved)?)?;
                } else {
                    std::fs::remove_file(path)?;
                }
                return Err(error);
            }
            Ok(())
        }
    }

    pub(in crate::sdk_spike::local) fn undo_lyrics(&mut self) -> Result<()> {
        if self.appearance_id(Kind::Lyrics) != Some(PERSONAL) {
            return Err(fail("当前未使用个人配色"));
        }
        let saved = &self.appearance.personal.as_ref().unwrap().saved;
        if let Some(style) = &saved.previous_style {
            return self.save_personal_lyrics(Saved {
                style: style.clone(),
                previous: None,
                previous_style: None,
            });
        }
        let previous = saved
            .previous
            .clone()
            .filter(|id| self.appearance_package(id, Kind::Lyrics).is_some());
        self.select_appearance(Kind::Lyrics, previous.as_deref())
    }
}

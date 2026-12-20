//! 中文城市时区表和按城市搜索的时区选择列表，岛仔设置和插件设置共用。

use eframe::egui;
use std::sync::OnceLock;

pub(crate) struct TimezoneCity {
    pub city: &'static str,
    pub region: &'static str,
    pub zone: &'static str,
}

pub(crate) fn timezone_cities(query: &str) -> impl Iterator<Item = &'static TimezoneCity> {
    static CITIES: OnceLock<Vec<TimezoneCity>> = OnceLock::new();
    let entries = CITIES.get_or_init(|| {
        include_str!("plugin_timezone_cities.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut columns = line.split('\t');
                Some(TimezoneCity {
                    city: columns.next()?,
                    region: columns.next()?,
                    zone: columns.next()?,
                })
            })
            .collect()
    });
    let query = query.trim().to_ascii_lowercase();
    entries.iter().filter(move |city| {
        city.city.contains(&query)
            || city.region.contains(&query)
            || city.zone.to_ascii_lowercase().contains(&query)
    })
}

/// 时区代码对应的代表城市，例如 `Europe/London` 对应「伦敦」。
pub(crate) fn timezone_name(zone: &str) -> Option<&'static str> {
    timezone_cities("").find(|city| city.zone.eq_ignore_ascii_case(zone)).map(|city| city.city)
}

/// 下拉框里的搜索框和城市列表。选中城市时返回它，`selected` 是当前选中的时区代码。
pub(crate) fn timezone_search(ui: &mut egui::Ui, id: egui::Id, selected: &str) -> Option<&'static TimezoneCity> {
    let initial = ui.data(|data| data.get_temp::<String>(id));
    let first = initial.is_none();
    let mut query = initial.unwrap_or_default();
    let screen = ui.ctx().screen_rect();
    let search = ui.add(egui::TextEdit::singleline(&mut query)
        .hint_text(crate::tr!("搜索城市、国家或时区", "Search city, country or time zone"))
        .desired_width((screen.width() - 24.0).clamp(245.0, 350.0)));
    if first { search.request_focus(); }
    if first || search.changed() {
        ui.data_mut(|data| data.insert_temp(id, query.clone()));
    }
    let matches: Vec<_> = timezone_cities(&query).collect();
    if matches.is_empty() { ui.weak(crate::tr!("没有符合条件的时区", "No matching time zone")); }
    let row_height = ui.spacing().interact_size.y
        .max(ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().button_padding.y * 2.0);
    let mut choice = None;
    egui::ScrollArea::vertical().id_salt(id).max_height((screen.height() * 0.62).clamp(202.0, 420.0))
        .show_rows(ui, row_height, matches.len(), |ui, rows| {
            for &city in &matches[rows] {
                let label = format!("{} · {} · {}", city.city, city.region, city.zone);
                if ui.add(egui::Button::new(&label).selected(selected == city.zone).frame(false).truncate())
                    .on_hover_text(label).clicked() {
                    choice = Some(city);
                }
            }
        });
    if choice.is_some() { ui.data_mut(|data| data.remove::<String>(id)); }
    choice
}

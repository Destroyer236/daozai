use super::{fail, Field, Result, Values};
use crate::plugin_setting_catalog::{icon_path, setting_color};
use chrono::{DateTime, Local, Offset, Utc};
use chrono_tz::{OffsetComponents, Tz};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    pub(super) value: String,
    pub(super) label: String,
}

pub(super) fn valid_fields(fields: &[Field], material: bool) -> bool {
    valid_field_group(fields, material, false)
}

fn valid_field_group(fields: &[Field], material: bool, list_children: bool) -> bool {
    let mut keys = BTreeSet::new();
    fields.iter().all(|field| {
        (!material || field.kind == "number")
            && (list_children || !matches!(field.kind.as_str(), "icon" | "color"))
            && !field.label.trim().is_empty()
            && field.label.chars().count() <= 80
            && field.key.starts_with(|c: char| c.is_ascii_lowercase())
            && field.key.len() <= 40
            && field
                .key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            && keys.insert(&field.key)
            && valid_field(field, &field.default)
    })
}

pub(super) fn weekdays(value: &str) -> BTreeSet<u8> {
    value
        .split(',')
        .filter_map(|day| day.parse().ok())
        .collect()
}

/// 设置声明本身是否合法（比如 text 带了 min、list 缺 item），与具体值无关。
fn declaration_ok(field: &Field) -> bool {
    !(field.kind != "number" && [field.min, field.max, field.step].iter().any(Option::is_some)
        || field.kind != "number" && (field.unit.is_some() || field.precision.is_some())
        || field.kind != "choice" && field.choices.is_some()
        || field.kind != "list" && (field.item.is_some() || field.max_items.is_some())
        || field.kind != "text" && field.multiline.is_some())
}

pub(super) fn valid_field(field: &Field, value: &str) -> bool {
    if !declaration_ok(field) {
        return false;
    }
    match field.kind.as_str() {
        "text" => {
            (!value.trim().is_empty() || (field.default.is_empty() && value.is_empty()))
                && value.chars().count() <= 80
                && (field.multiline != Some(true)
                    || value.chars().all(|ch| ch == '\n' || !ch.is_control()))
        }
        "date" => chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .is_ok_and(|date| date.to_string() == value),
        "switch" => matches!(value, "true" | "false"),
        "choice" => field.choices.as_ref().is_some_and(|choices| {
            let mut values = BTreeSet::new();
            (2..=6).contains(&choices.len())
                && choices.iter().all(|choice| {
                    !choice.value.trim().is_empty()
                        && choice.value.chars().count() <= 80
                        && !choice.label.trim().is_empty()
                        && choice.label.chars().count() <= 80
                        && values.insert(choice.value.as_str())
                })
                && values.contains(value)
        }),
        "number" => {
            let (Some(min), Some(max), Some(step)) = (field.min, field.max, field.step) else {
                return false;
            };
            let width = max - min;
            width.is_finite()
                && step > 0.0
                && step <= width
                && field
                    .unit
                    .as_ref()
                    .is_none_or(|unit| unit.chars().count() <= 4)
                && field.precision.is_none_or(|precision| precision <= 3)
                && value
                    .parse::<f32>()
                    .is_ok_and(|number| number.is_finite() && (min..=max).contains(&number))
        }
        "time" => chrono::NaiveTime::parse_from_str(value, "%H:%M")
            .is_ok_and(|time| time.format("%H:%M").to_string() == value),
        "timezone" => value.parse::<Tz>().is_ok(),
        "icon" => icon_path(value).is_some(),
        "color" => setting_color(value).is_some(),
        "weekdays" => {
            value.is_empty() || {
                let mut days = BTreeSet::new();
                value.split(',').all(|day| {
                    matches!(day, "1" | "2" | "3" | "4" | "5" | "6" | "7") && days.insert(day)
                })
            }
        }
        "list" => {
            let (Some(fields), Some(max)) = (&field.item, field.max_items) else {
                return false;
            };
            (1..=20).contains(&max)
                && (1..=7).contains(&fields.len())
                && fields.iter().all(|child| {
                    matches!(
                        child.kind.as_str(),
                        "text" | "choice" | "number" | "date" | "time" | "switch" | "timezone"
                            | "icon" | "color"
                    )
                })
                && valid_field_group(fields, false, true)
                && serde_json::from_str::<Vec<Values>>(value).is_ok_and(|rows| {
                    rows.len() <= max
                        && rows.iter().all(|row| {
                            row.len() == fields.len()
                                && fields.iter().all(|child| {
                                    row.get(&child.key)
                                        .is_some_and(|item| valid_field(child, item))
                                })
                        })
                })
        }
        _ => false,
    }
}

/// 值不合规时的中文说明，保存报错和设置界面即时提示共用，避免只回一句通用提示。
pub(super) fn invalid_reason(field: &Field, value: &str) -> Option<String> {
    if !declaration_ok(field) {
        return Some("设置声明有误，请反馈给插件作者".to_owned());
    }
    if valid_field(field, value) {
        return None;
    }
    Some(match field.kind.as_str() {
        "text" => {
            if value.trim().is_empty() {
                "不能为空".to_owned()
            } else if value.chars().count() > 80 {
                format!("最多 80 个字符（当前 {} 个）", value.chars().count())
            } else {
                "含有不允许的控制字符".to_owned()
            }
        }
        "date" => "按 2026-01-01 这样的日期填写".to_owned(),
        "switch" => "只能是 true 或 false".to_owned(),
        "choice" => "请从选项里选一个".to_owned(),
        "number" => "数值超出允许范围".to_owned(),
        "time" => "按 08:30 这样的时间填写".to_owned(),
        "timezone" => "时区名称无法识别".to_owned(),
        "icon" => "图标路径无法识别".to_owned(),
        "color" => "颜色值无法识别".to_owned(),
        "weekdays" => "星期只能是 1 到 7".to_owned(),
        "list" => list_reason(field, value),
        _ => "格式不正确".to_owned(),
    })
}

fn list_reason(field: &Field, value: &str) -> String {
    let (Some(children), Some(max)) = (&field.item, field.max_items) else {
        return "列表设置不完整".to_owned();
    };
    let Ok(rows) = serde_json::from_str::<Vec<Values>>(value) else {
        return "列表内容已损坏，删掉有问题的行后重新添加".to_owned();
    };
    if rows.len() > max {
        return format!("最多 {max} 行（当前 {} 行）", rows.len());
    }
    for (index, row) in rows.iter().enumerate() {
        for child in children {
            let Some(item) = row.get(&child.key) else {
                return format!("第 {} 行缺少「{}」", index + 1, child.label);
            };
            if let Some(reason) = invalid_reason(child, item) {
                return format!("第 {} 行的「{}」{reason}", index + 1, child.label);
            }
        }
    }
    "列表内容不符合格式".to_owned()
}

/// 找到第一处不合规的设置，返回字段本身和说明。
pub(super) fn invalid_setting<'a>(fields: &'a [Field], values: &Values) -> Option<(&'a Field, String)> {
    fields.iter().find_map(|field| match values.get(&field.key) {
        Some(value) => invalid_reason(field, value).map(|reason| (field, reason)),
        None => Some((field, "没有填写".to_owned())),
    })
}

pub(super) fn time_input(
    input: &mut Value,
    now: DateTime<Utc>,
    zones: bool,
    fields: &[Field],
    settings: &Values,
) {
    let local = now.with_timezone(&Local);
    let offset = local.offset().local_minus_utc() / 60;
    input["now"] = json!(now.timestamp_millis());
    input["tz"] = json!({"offset_minutes": offset, "name": iana_time_zone::get_timezone()
        .unwrap_or_else(|_| local.offset().to_string())});
    if zones {
        let mut offsets = BTreeMap::new();
        let mut insert_zone = |name: &str| {
            if let Ok(tz) = name.parse::<Tz>() {
                let localized = now.with_timezone(&tz);
                let offset = localized.offset();
                offsets.insert(
                    name.to_owned(),
                    json!({
                        "offset_minutes": offset.fix().local_minus_utc() / 60,
                        "dst": offset.dst_offset().num_seconds() != 0,
                    }),
                );
            }
        };
        for field in fields {
            let Some(value) = settings.get(&field.key) else {
                continue;
            };
            if field.kind == "list" {
                if let Ok(rows) = serde_json::from_str::<Vec<Values>>(value) {
                    for row in rows {
                        row.values().for_each(|item| insert_zone(item));
                    }
                }
            } else {
                insert_zone(value);
            }
        }
        input["zones"] = json!(offsets);
    }
}

pub(super) fn next_delay(now: i64, requested: i64, interval: u32) -> Duration {
    Duration::from_secs(requested.saturating_sub(now).clamp(60, i64::from(interval)) as u64)
}

const STORAGE_LIMIT: usize = 256 * 1024;

pub(super) fn valid_storage(storage: &Value) -> bool {
    serde_json::to_vec(storage).is_ok_and(|bytes| bytes.len() <= STORAGE_LIMIT)
}

pub(super) fn split_output(raw: &str) -> Result<(Value, Value)> {
    const OUTPUT_LIMIT: usize = 16 * 1024;
    const CANVAS_OUTPUT_LIMIT: usize = 64 * 1024;
    if raw.len() > CANVAS_OUTPUT_LIMIT + STORAGE_LIMIT + 16 {
        return Err(fail("插件输出或私有存储超过大小限制（画布 64 KiB / 私有存储 256 KiB）"));
    }
    let mut output: Value = serde_json::from_str(raw)?;
    let storage = output
        .as_object_mut()
        .ok_or_else(|| fail("插件输出必须为对象"))?
        .remove("storage")
        .unwrap_or(Value::Null);
    if !valid_storage(&storage) {
        return Err(fail("私有存储已满，上限为 256 KiB"));
    }
    let canvas = !output["canvas"].is_null() || !output["pinned"]["canvas"].is_null();
    let limit = if canvas { CANVAS_OUTPUT_LIMIT } else { OUTPUT_LIMIT };
    if serde_json::to_vec(&output)?.len() > limit {
        return Err(fail(if canvas { "插件画面有误：插件输出超过 64 KiB" } else { "插件输出超过 16 KiB" }));
    }
    Ok((output, storage))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(key: &str, kind: &str, default: &str) -> Field {
        serde_json::from_value(json!({"key": key, "label": "备注", "type": kind, "default": default})).unwrap()
    }

    #[test]
    fn invalid_reason_explains_text_and_date() {
        let text = field("note", "text", "默认值");
        assert_eq!(invalid_reason(&text, "").as_deref(), Some("不能为空"));
        assert_eq!(invalid_reason(&text, &"长".repeat(81)).as_deref(), Some("最多 80 个字符（当前 81 个）"));
        assert!(invalid_reason(&text, "正常内容").is_none());
        let date = field("since", "date", "2026-01-01");
        assert_eq!(invalid_reason(&date, "2026-1-1").as_deref(), Some("按 2026-01-01 这样的日期填写"));
        assert!(invalid_reason(&date, "2026-01-01").is_none());
    }

    #[test]
    fn invalid_reason_names_the_broken_list_row() {
        let list: Field = serde_json::from_value(json!({
            "key": "links", "label": "站点", "type": "list", "maxItems": 8, "default": "[]",
            "item": [
                {"key": "name", "label": "名字", "type": "text", "default": "站点"},
                {"key": "url", "label": "网址", "type": "text", "default": "https://example.com"}
            ]
        })).unwrap();
        assert!(invalid_reason(&list, "[]").is_none());
        let rows = json!([
            {"name": "GitHub", "url": "https://github.com"},
            {"name": "很长的链接", "url": format!("https://example.com/{}", "a".repeat(90))}
        ]);
        assert_eq!(
            invalid_reason(&list, &rows.to_string()).as_deref(),
            Some("第 2 行的「网址」最多 80 个字符（当前 110 个）")
        );
        assert_eq!(
            invalid_reason(&list, &json!([{"name": "  ", "url": "https://a.com"}]).to_string()).as_deref(),
            Some("第 1 行的「名字」不能为空")
        );
    }

    #[test]
    fn invalid_setting_returns_the_first_broken_field() {
        let fields = [field("note", "text", "默认值"), field("since", "date", "2026-01-01")];
        let mut values = Values::new();
        values.insert("note".into(), String::new());
        values.insert("since".into(), "2026-01-01".into());
        assert!(invalid_setting(&fields, &values).is_some(), "空文本要报出来");
        values.insert("note".into(), "正常".into());
        assert!(invalid_setting(&fields, &values).is_none());
        values.remove("since");
        assert!(invalid_setting(&fields, &values).is_some(), "缺字段也要报出来");
    }
}

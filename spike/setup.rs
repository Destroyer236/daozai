//! 由宿主显示的首次使用表单。只引用已声明的普通设置，不接受脚本、URL 或密码控件。
use super::*;
use chrono::Datelike;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Preset {
    pub(super) label: String,
    pub(super) values: Values,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Setup {
    pub(super) fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) presets: Vec<Preset>,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub(super) automatic: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) required: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) advanced: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) hint: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    formats: BTreeMap<String, Format>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    initial: BTreeMap<String, Initial>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) suggestions: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) suggestion_labels: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Format {
    Tracking,
    Stock,
    StockList,
    WebsiteList,
    Host,
    Positive,
    Date,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Initial {
    Today,
    UtcToday,
    UtcWeekStart,
    Tomorrow,
    WeekStart,
    MonthStart,
    MonthEnd,
}

fn valid_stock(value: &str) -> bool {
    matches!(value.get(..2), Some("sh" | "sz" | "bj"))
        && value.len() == 8
        && value[2..].bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn stock_codes(raw: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    raw.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | '、'))
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .filter(|s| seen.insert(s.clone()))
        .collect()
}

fn valid_host(value: &str) -> bool {
    value.len() <= 80
        && value.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

pub(super) fn website_domain(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let full = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let url = url::Url::parse(&full).ok()?;
    let host = url.domain()?;
    let authority = full.split_once("://")?.1.split(['/', '?', '#']).next()?;
    (matches!(url.scheme(), "https" | "http")
        && authority.eq_ignore_ascii_case(host)
        && host.contains('.')
        && !host.ends_with(".localhost")
        && valid_host(host))
    .then(|| host.to_owned())
}

impl Format {
    fn problem(self, raw: &str) -> Option<&'static str> {
        match self {
            Self::Tracking
                if !(6..=40).contains(&raw.len())
                    || !raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || !raw.bytes().any(|b| b.is_ascii_digit()) =>
            {
                Some(crate::tr!(
                    "请填 6 至 40 位运单号，含数字，可带字母和短横线",
                    "Use 6–40 characters including digits, letters or hyphens"
                ))
            }
            Self::Stock if !valid_stock(raw) => Some(crate::tr!(
                "请选择市场并填写六位代码",
                "Choose a market and enter six digits"
            )),
            Self::StockList if !raw.split(',').all(valid_stock) => Some(crate::tr!(
                "请用逗号分隔股票代码，如 sh600519,sz000001",
                "Separate stock codes with commas, e.g. sh600519,sz000001"
            )),
            Self::Host if !valid_host(raw) => Some(crate::tr!(
                "请填写主机名或 IPv4 地址",
                "Enter a host name or IPv4 address"
            )),
            Self::WebsiteList
                if !serde_json::from_str::<Vec<Values>>(raw).is_ok_and(|rows| {
                    rows.iter()
                        .all(|row| row.get("url").and_then(|v| website_domain(v)).is_some())
                }) =>
            {
                Some(crate::tr!(
                    "请填写有效网址，如 example.org",
                    "Enter a website such as example.org"
                ))
            }
            Self::Positive if !raw.parse::<f64>().is_ok_and(|n| n.is_finite() && n > 0.) => {
                Some(crate::tr!("请填写大于零的数", "Enter a positive number"))
            }
            Self::Date
                if !chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                    .is_ok_and(|d| d.to_string() == raw) =>
            {
                Some(crate::tr!(
                    "请填写有效日期，如 2026-12-01",
                    "Enter a date such as 2026-12-01"
                ))
            }
            _ => None,
        }
    }
}

impl Setup {
    pub(super) fn valid(&self, manifest: &Manifest) -> bool {
        let mut seen = BTreeSet::new();
        let field = |key: &str| manifest.settings.iter().find(|f| f.key == key);
        manifest.runtime == "js"
            && manifest.has_capability("settings")
            && (1..=6).contains(&self.fields.len())
            && self.hint.chars().count() <= 100
            && !self.hint.chars().any(char::is_control)
            && self
                .fields
                .iter()
                .chain(&self.advanced)
                .all(|k| seen.insert(k) && field(k).is_some())
            && self.required.iter().collect::<BTreeSet<_>>().len() == self.required.len()
            && self.required.iter().all(|k| self.fields.contains(k))
            && (!self.automatic || self.required.is_empty())
            && self.presets.len() <= 4
            && self.presets.iter().all(|p| {
                !p.label.trim().is_empty()
                    && !p.label.chars().any(char::is_control)
                    && p.label.chars().count() <= 24
                    && !p.values.is_empty()
                    && p.values.iter().all(|(key, value)| {
                        self.fields.contains(key)
                            && field(key).is_some_and(|f| {
                                matches!(f.kind.as_str(), "time" | "weekdays" | "switch" | "choice")
                                    && valid_field(f, value)
                            })
                    })
            })
            && self.formats.iter().all(|(k, format)| {
                field(k).is_some_and(|f| {
                    (f.kind == "text" && *format != Format::WebsiteList
                        || (*format == Format::WebsiteList
                            && f.kind == "list"
                            && f.item.as_ref().is_some_and(|items| {
                                items.iter().any(|c| c.key == "url" && c.kind == "text")
                            }))
                        || (*format == Format::Positive && f.kind == "number")
                        || (*format == Format::Date && f.kind == "date"))
                        && (f.default.is_empty()
                            || format.problem(&f.default).is_none()
                            || *format == Format::Positive
                                && self.required.contains(k)
                                && f.default == "0")
                })
            })
            && self.initial.keys().all(|k| {
                field(k).is_some_and(|f| {
                    matches!(f.kind.as_str(), "date" | "text")
                        && self.formats.get(k).is_none_or(|v| *v == Format::Date)
                })
            })
            && self.suggestion_labels.iter().all(|(value, label)| {
                !label.trim().is_empty()
                    && label.chars().count() <= 24
                    && !label.chars().any(char::is_control)
                    && self
                        .suggestions
                        .values()
                        .any(|values| values.contains(value))
            })
            && self.suggestions.iter().all(|(k, values)| {
                field(k).is_some_and(|f| {
                    f.kind == "text"
                        && (1..=40).contains(&values.len())
                        && values.iter().all(|s| {
                            !s.is_empty()
                                && !s.chars().any(char::is_control)
                                && valid_field(f, s)
                                && self.formats.get(k).is_none_or(|v| v.problem(s).is_none())
                        })
                })
            })
    }

    pub(super) fn default_for(&self, key: &str) -> Option<String> {
        let now = chrono::Utc::now();
        let today = now.with_timezone(&chrono::Local).date_naive();
        Some(
            match self.initial.get(key)? {
                Initial::WeekStart => {
                    today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64)
                }
                Initial::MonthStart => today.with_day(1)?,
                Initial::MonthEnd => today
                    .with_day(1)?
                    .checked_add_months(chrono::Months::new(1))?
                    .pred_opt()?,
                Initial::Today => now.with_timezone(&chrono::Local).date_naive(),
                Initial::Tomorrow => now.with_timezone(&chrono::Local).date_naive().succ_opt()?,
                Initial::UtcToday => now.date_naive(),
                Initial::UtcWeekStart => now.date_naive() - chrono::Duration::days(6),
            }
            .to_string(),
        )
    }

    pub(super) fn websites(&self, key: &str) -> bool {
        self.formats.get(key) == Some(&Format::WebsiteList)
    }

    pub(super) fn stock_list(&self, key: &str) -> Option<bool> {
        match self.formats.get(key)? {
            Format::Stock => Some(false),
            Format::StockList => Some(true),
            _ => None,
        }
    }

    pub(super) fn normalize(&self, values: &mut Values) {
        for (k, format) in &self.formats {
            if let Some(s) = values.get_mut(k) {
                *s = match format {
                    Format::Stock => s.trim().to_ascii_lowercase(),
                    Format::StockList => stock_codes(s).join(","),
                    Format::Tracking => s.split_whitespace().collect(),
                    _ => s.trim().to_owned(),
                }
            }
        }
    }

    pub(super) fn problem(&self, m: &Manifest, values: &Values) -> Option<String> {
        #[cfg(windows)]
        if m.provider() == Some(native_source::Provider::Creality)
            && !native_source::printers::valid(values)
        {
            return Some(
                crate::tr!(
                    "请填写局域网打印机地址",
                    "Enter the printer’s local address"
                )
                .into(),
            );
        }
        for f in &m.settings {
            let value = values.get(&f.key).map(String::as_str).unwrap_or(&f.default);
            if value.trim().is_empty() || (f.kind == "list" && value.trim() == "[]") {
                if self.required.contains(&f.key) {
                    return Some(crate::tr!("请填写「{}」", "Complete {}"; f.label));
                }
                continue;
            }
            if let Some(reason) = self
                .formats
                .get(&f.key)
                .and_then(|format| format.problem(value))
            {
                return Some(format!("{} · {reason}", f.label));
            }
        }
        None
    }

    pub(super) fn should_ask(&self, record: &Record, manifest: &Manifest) -> bool {
        !self.automatic && !record.setup_done || self.problem(manifest, &record.values).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_use_templates_only_fill_declared_work_hours_and_keep_dates_current() -> Result<()> {
        let mut m: Value = serde_json::from_str(include_str!("examples/canvas-demo/plugin.json"))?;
        if !m["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("settings"))
        {
            m["capabilities"]
                .as_array_mut()
                .unwrap()
                .push(json!("settings"));
        }
        m["settings"] = json!([
            {"key":"date","type":"date","label":"日期","default":"2026-01-01"},
            {"key":"time","type":"time","label":"下班","default":"18:00"},
            {"key":"money","type":"number","label":"金额","default":"0","min":0,"max":50000,"step":1}
        ]);
        m["setup"] = json!({"fields":["time","date","money"],"initial":{"date":"monthEnd"},
            "required":["money"],"formats":{"money":"positive"},"presets":[{"label":"早班","values":{"time":"16:00"}}]});
        let manifest = Manifest::decode(&m.to_string())?;
        let form = manifest.setup.as_ref().unwrap();
        let end =
            chrono::NaiveDate::parse_from_str(&form.default_for("date").unwrap(), "%Y-%m-%d")?;
        assert_eq!(end.succ_opt().unwrap().day(), 1);
        assert!(form.problem(&manifest, &Values::new()).is_some());
        for bad in [
            json!({"time":"25:00"}),
            json!({"money":"10"}),
            json!({"url":"http://localhost"}),
        ] {
            m["setup"]["presets"][0]["values"] = bad;
            assert!(Manifest::decode(&m.to_string()).is_err());
        }
        Ok(())
    }

    #[test]
    fn first_use_website_preview_binds_to_the_real_domain() {
        assert_eq!(
            website_domain(" EXAMPLE.org/docs?q=1 ").as_deref(),
            Some("example.org")
        );
        for invalid in [
            "",
            "javascript:foo",
            "file:///C:/a",
            "http://127.0.0.1",
            "https://x.test@evil.test/",
            "https://x.test:8800",
            "https://example.org\\example.com",
            "example .org",
            "file://server.test",
        ] {
            assert_eq!(website_domain(invalid), None, "{invalid}");
        }
        assert!(Format::WebsiteList
            .problem(r#"[{"url":"file:///x"}]"#)
            .is_some());
        assert!(Format::WebsiteList
            .problem(r#"[{"url":"example.org"}]"#)
            .is_none());
    }

    #[test]
    fn first_use_setup_reuses_validated_fields_and_blocks_placeholder_requests() -> Result<()> {
        let mut m: Value = serde_json::from_str(include_str!("examples/canvas-demo/plugin.json"))?;
        if !m["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("settings"))
        {
            m["capabilities"]
                .as_array_mut()
                .unwrap()
                .push(json!("settings"));
        }
        m["settings"] = json!([{"key":"tracking","type":"text","label":"运单号","default":""}]);
        m["setup"] = json!({"fields":["tracking"],"required":["tracking"],"formats":{"tracking":"tracking"}});
        let manifest = Manifest::decode(&m.to_string())?;
        let setup = manifest.setup.as_ref().unwrap();
        let mut values = Values::new();
        for value in ["", "输入运单号", "----ab", "abcd", "123456?data"] {
            values.insert("tracking".into(), value.to_owned());
            assert!(setup.problem(&manifest, &values).is_some());
        }
        values.insert("tracking".into(), " SF 234 567 ".into());
        setup.normalize(&mut values);
        assert_eq!(&values["tracking"], "SF234567");
        assert!(setup.problem(&manifest, &values).is_none());
        for bad in [
            json!({"fields":["unknown"]}),
            json!({"fields":["tracking","tracking"]}),
            json!({"fields":["tracking"],"advanced":["tracking"]}),
            json!({"fields":["tracking"],"html":"no"}),
        ] {
            m["setup"] = bad;
            assert!(Manifest::decode(&m.to_string()).is_err());
        }
        assert!(valid_stock("sz000001") && !valid_stock("sh12345") && !valid_stock("ab123456"));
        m["setup"] = json!({"fields":["tracking"],"suggestions":{"tracking":["sz000001"]},
            "suggestionLabels":{"sz000001":"平安银行"}});
        assert!(Manifest::decode(&m.to_string()).is_ok());
        m["setup"]["suggestionLabels"]["other"] = json!("未声明的选项");
        assert!(Manifest::decode(&m.to_string()).is_err());
        let mut list = setup.clone();
        list.formats.insert("codes".into(), Format::StockList);
        values.insert(
            "codes".into(),
            " SH600519，sz000001；bj920001\nsh600519 ".into(),
        );
        list.normalize(&mut values);
        assert_eq!(values["codes"], "sh600519,sz000001,bj920001");
        Ok(())
    }
}

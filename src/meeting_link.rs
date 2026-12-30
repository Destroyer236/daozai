//! 从日程内容里识别线上会议的入会链接。
//!
//! 日历邀请可能来自陌生人，因此只接受常见会议服务的 https 入会地址，其他链接一律忽略。
//! 链接只在用户点击「加入会议」后交给默认浏览器。

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service { Tencent, Feishu, DingTalk, Teams, Zoom, Meet, Webex }

impl Service {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tencent => crate::tr!("腾讯会议", "Tencent Meeting"),
            Self::Feishu => crate::tr!("飞书会议", "Feishu"),
            Self::DingTalk => crate::tr!("钉钉会议", "DingTalk"),
            Self::Teams => "Teams",
            Self::Zoom => "Zoom",
            Self::Meet => "Google Meet",
            Self::Webex => "Webex",
        }
    }

    /// 按钮文字。中文与西文名称之间留一个空格。
    pub fn join_label(self) -> String {
        let name = self.label();
        if crate::locale::is_english() { format!("Join {name}") }
        else if name.is_ascii() { format!("加入 {name}") }
        else { format!("加入{name}") }
    }
}

/// 链接所属的会议服务。域名和入会路径都要对得上，帮助页、拨入号码和会议设置不算。
pub(crate) fn service(raw: &str) -> Option<Service> {
    let url = url::Url::parse(raw).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.port().is_some() { return None; }
    let host = url.host_str()?;
    let path = url.path();
    let under = |domain: &str| host == domain || host.strip_suffix(domain).is_some_and(|head| head.ends_with('.'));
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| path.len() > prefix.len() && path.starts_with(prefix));
    match host {
        "meeting.tencent.com" | "voovmeeting.com" | "www.voovmeeting.com" if starts(&["/dm/", "/dw/", "/s/", "/p/"]) => Some(Service::Tencent),
        "vc.feishu.cn" | "vc.larksuite.com" if starts(&["/j/"]) => Some(Service::Feishu),
        "meeting.dingtalk.com" if path.len() > 1 => Some(Service::DingTalk),
        "teams.microsoft.com" | "teams.live.com" if starts(&["/l/meetup-join/", "/meet/"]) => Some(Service::Teams),
        "meet.google.com" if path.len() > 1 => Some(Service::Meet),
        _ if (under("zoom.us") || under("zoom.com.cn")) && starts(&["/j/", "/w/", "/my/", "/s/"]) => Some(Service::Zoom),
        _ if under("webex.com") && (starts(&["/meet/"]) || path.ends_with("/j.php")) => Some(Service::Webex),
        _ => None,
    }
}

/// 取文本里第一个入会链接。
pub(crate) fn find(text: &str) -> Option<String> {
    static URL: OnceLock<regex::Regex> = OnceLock::new();
    let url = URL.get_or_init(|| regex::Regex::new(r#"(?i)https://[a-z0-9.-]+/[a-z0-9\-._~:/?#@!$&'*+,;=%]+"#).unwrap());
    url.find_iter(text).find_map(|hit| {
        // HTML 正文会把 & 写成 &amp;，句末标点不属于链接。
        let link = hit.as_str().replace("&amp;", "&");
        let link = link.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*']);
        service(link).map(|_| link.to_owned())
    })
}

/// 专门的会议字段优先，其次是地点，最后才是正文。
pub(crate) fn from_fields(fields: &[(String, String)]) -> Option<String> {
    const ORDER: [&str; 9] = ["X-GOOGLE-CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL", "X-MICROSOFT-ONLINEMEETINGCONFLINK",
        "X-MICROSOFT-ONLINEMEETINGEXTERNALLINK", "CONFERENCE", "URL", "LOCATION", "DESCRIPTION", "X-ALT-DESC"];
    ORDER.iter().find_map(|name| fields.iter().filter(|(key, _)| key == name)
        .find_map(|(_, value)| find(&crate::mail::ics_text(value))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_links_are_recognized_for_common_services() {
        for (link, expected) in [
            ("https://meeting.tencent.com/dm/AbC123", Service::Tencent),
            ("https://vc.feishu.cn/j/123456789", Service::Feishu),
            ("https://meeting.dingtalk.com/j/abc", Service::DingTalk),
            ("https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0?context=%7b%7d", Service::Teams),
            ("https://us02web.zoom.us/j/123?pwd=abc", Service::Zoom),
            ("https://meet.google.com/abc-defg-hij", Service::Meet),
            ("https://acme.webex.com/acme/j.php?MTID=m1", Service::Webex),
        ] { assert_eq!(service(link), Some(expected), "{link}"); }
    }

    #[test]
    fn lookalike_and_non_meeting_links_are_ignored() {
        for link in [
            "http://meeting.tencent.com/dm/a", "https://meeting.tencent.com.evil.com/dm/a", "https://evilzoom.us/j/1",
            "https://zoom.us/u/abc", "https://meeting.tencent.com/", "https://zoom.us@evil.com/j/1",
            "https://user@zoom.us/j/1", "https://zoom.us:8443/j/1", "https://teams.microsoft.com/meetingOptions/?x=1",
            "https://example.com/?next=https://zoom.us/j/1", "javascript:alert(1)",
        ] { assert_eq!(service(link), None, "{link}"); }
    }

    #[test]
    fn calendar_text_yields_the_join_link() {
        let ics = "BEGIN:VEVENT\nUID:a\nDTSTART:20261222T060000Z\nSUMMARY:评审\nLOCATION:3 号会议室\n\
            DESCRIPTION:帮助 https://support.zoom.us/hc\\n点击入会：https://meeting.tencent.com/dm/Ab\n Cd12。\\n会议号 123\nEND:VEVENT\n";
        assert_eq!(crate::mail::meetings_of(ics)[0].join.as_deref(), Some("https://meeting.tencent.com/dm/AbCd12"));
        let html = "BEGIN:VEVENT\nDTSTART:20261222T060000Z\nX-ALT-DESC;FMTTYPE=text/html:<a href=\"https://us02web.zoom.us/j/1?a=1&amp\\;pwd=x\">加入</a>\nEND:VEVENT\n";
        assert_eq!(crate::mail::meetings_of(html)[0].join.as_deref(), Some("https://us02web.zoom.us/j/1?a=1&pwd=x"));
        let plain = "BEGIN:VEVENT\nDTSTART:20261222T060000Z\nLOCATION:https://example.com/room\nEND:VEVENT\n";
        assert_eq!(crate::mail::meetings_of(plain)[0].join, None);
    }

    #[test]
    fn dedicated_conference_field_wins_over_description() {
        let ics = "BEGIN:VEVENT\nDTSTART:20261222T060000Z\nDESCRIPTION:https://zoom.us/j/1\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\nEND:VEVENT\n";
        assert_eq!(crate::mail::meetings_of(ics)[0].join.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
    }
}

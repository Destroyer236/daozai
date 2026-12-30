//! 账号入口由岛仔按实际请求范围识别。插件不能指派登录网址、接收凭据或改变登录目标。
use super::*;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::sdk_spike::local) enum Account {
    GitHub,
    Todoist,
    Mimo,
    WeRead,
}

impl Network {
    pub(in crate::sdk_spike::local) fn account(&self) -> Option<Account> {
        let credential = self.credential.as_ref()?;
        if self.user_url
            || self.user_post
            || self.allow_private
            || credential.exchange.is_some()
            || !credential.header.eq_ignore_ascii_case("authorization")
            || credential.prefix.as_deref() != Some("Bearer ")
        {
            return None;
        }
        let sources = self.sources.as_ref()?;
        if sources.is_empty() {
            return None;
        }
        let mut account = None;
        for source in sources {
            if !source.headers.is_empty() || source.credential.is_some() {
                return None;
            }
            let url = Url::parse(&source.url).ok()?;
            if url.scheme() != "https"
                || url.port().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return None;
            }
            let next = match (url.host_str()?, url.path()) {
                ("api.github.com", "/notifications" | "/user/repos") => Account::GitHub,
                ("api.todoist.com", "/api/v1/tasks/filter" | "/api/v1/tasks") => Account::Todoist,
                ("api.xiaomimimo.com", "/v1/platform/balance" | "/v1/platform/usage/daily") => {
                    Account::Mimo
                }
                ("i.weread.qq.com", "/api/agent/gateway") => Account::WeRead,
                _ => return None,
            };
            if account.is_some_and(|a| a != next) {
                return None;
            }
            account = Some(next);
        }
        account
    }
}

impl Account {
    pub(in crate::sdk_spike::local) fn link(self) -> (&'static str, &'static str) {
        match self {
            Self::GitHub => (
                crate::tr!(
                    "在 GitHub 创建通知令牌",
                    "Create a notification token on GitHub"
                ),
                "https://github.com/settings/tokens/new?scopes=notifications&description=Daozai",
            ),
            Self::Todoist => (
                crate::tr!("打开 Todoist 开发者设置", "Open Todoist developer settings"),
                "https://app.todoist.com/app/settings/integrations/developer",
            ),
            Self::Mimo => (
                crate::tr!("打开小米 MiMo 控制台", "Open Xiaomi MiMo"),
                "https://platform.xiaomimimo.com/",
            ),
            Self::WeRead => (
                crate::tr!("在微信读书获取密钥", "Get a WeRead key"),
                "https://weread.qq.com/r/weread-skills",
            ),
        }
    }
}

pub(in crate::sdk_spike::local) const TRANSLATION: [(&str, &str, &str, &str); 2] = [
    (
        "DeepSeek",
        "https://api.deepseek.com/chat/completions",
        "deepseek-flash",
        "https://platform.deepseek.com/api_keys",
    ),
    (
        "OpenAI",
        "https://api.openai.com/v1/chat/completions",
        "gpt-4.1-mini",
        "https://platform.openai.com/api-keys",
    ),
];

pub(in crate::sdk_spike::local) fn github_id() -> Option<&'static str> {
    option_env!("DAOZAI_GITHUB_CLIENT_ID").filter(|id| {
        (8..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    })
}

#[derive(Default)]
pub(in crate::sdk_spike::local) enum Login {
    #[default]
    Waiting,
    Code(String),
    Accepted(String),
    Error(&'static str),
}

pub(in crate::sdk_spike::local) type DeviceLogin = Arc<Mutex<Login>>;

fn oauth(path: &str, fields: &[(&str, &str)]) -> Result<Value, &'static str> {
    let response = https_agent(Instant::now() + TIMEOUT, false)
        .post(&format!("https://github.com/login/{path}"))
        .timeout(TIMEOUT)
        .set("Accept", "application/json")
        .set("Accept-Encoding", "identity")
        .send_form(fields)
        .map_err(|_| "无法连接 GitHub 登录服务，请检查网络或使用通知令牌")?;
    if response.status() != 200 {
        return Err("GitHub 暂时无法授权");
    }
    serde_json::from_reader(response.into_reader().take(16384))
        .map_err(|_| "无法识别 GitHub 登录响应")
}

fn github_token(reply: &Value) -> Result<Option<String>, &'static str> {
    match reply["error"].as_str() {
        Some("authorization_pending" | "slow_down") => return Ok(None),
        Some("access_denied") => return Err("已取消 GitHub 登录"),
        Some("expired_token") => return Err("登录码已失效，请重新登录"),
        Some(_) => return Err("GitHub 未完成登录，请重试或使用通知令牌"),
        None => {}
    }
    if reply["scope"].as_str() != Some("notifications") {
        return Err("GitHub 未返回约定的通知读取权限，请检查授权");
    }
    let token = reply["access_token"]
        .as_str()
        .filter(|s| validate_secret(s).is_ok())
        .ok_or("GitHub 未返回有效凭据")?;
    Ok(Some(token.into()))
}

pub(in crate::sdk_spike::local) fn github_login(client: &'static str) -> DeviceLogin {
    let state = Arc::new(Mutex::new(Login::Waiting));
    let handle = Arc::downgrade(&state);
    let run = move || -> Result<(), &'static str> {
        let data = oauth(
            "device/code",
            &[("client_id", client), ("scope", "notifications")],
        )?;
        let user = data["user_code"]
            .as_str()
            .filter(|s| {
                (6..=16).contains(&s.len())
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            .ok_or("未取得 GitHub 登录码，请使用通知令牌")?;
        let code = data["device_code"].as_str().ok_or("未取得设备码")?;
        let mut delay = data["interval"].as_u64().unwrap_or(5).clamp(5, 60);
        let end = Instant::now()
            + Duration::from_secs(data["expires_in"].as_u64().unwrap_or(900).min(900));
        let set = |login| {
            if let Some(state) = handle.upgrade() {
                if let Ok(mut lock) = state.lock() {
                    *lock = login;
                }
            }
        };
        set(Login::Code(user.into()));
        while handle.strong_count() != 0 {
            std::thread::sleep(Duration::from_secs(delay));
            if handle.strong_count() == 0 {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err("登录码已失效，请重新登录");
            }
            let reply = oauth(
                "oauth/access_token",
                &[
                    ("client_id", client),
                    ("device_code", code),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ],
            )?;
            if let Some(secret) = github_token(&reply)? {
                set(Login::Accepted(secret));
                return Ok(());
            }
            if reply["error"] == "slow_down" {
                delay = (delay + 5)
                    .max(reply["interval"].as_u64().unwrap_or(0))
                    .min(900);
            }
        }
        Ok(())
    };
    let result = Arc::downgrade(&state);
    if std::thread::Builder::new()
        .name("daozai-github-login".into())
        .spawn(move || {
            if let (Err(e), Some(state)) = (run(), result.upgrade()) {
                if let Ok(mut lock) = state.lock() {
                    *lock = Login::Error(e);
                }
            }
        })
        .is_err()
    {
        if let Ok(mut lock) = state.lock() {
            *lock = Login::Error("无法启动登录，请重试");
        }
    }
    state
}

#[cfg(test)]
#[test]
fn first_use_account_links_and_device_scope_are_bound_to_destinations() {
    use serde_json::json;
    let mut network:Network=serde_json::from_value(json!({
        "hosts":["api.github.com","example.com"],"sources":[{"key":"inbox","url":"https://api.github.com/notifications"}],
        "credential":{"label":"GitHub","header":"Authorization","prefix":"Bearer "}
    })).unwrap();
    assert!(matches!(network.account(), Some(Account::GitHub)));
    for url in [
        "https://example.com/notifications",
        "https://api.github.com/user",
        "https://api.github.com:8443/notifications",
    ] {
        network.sources.as_mut().unwrap()[0].url = url.into();
        assert!(network.account().is_none());
    }
    assert!(github_token(&json!({"error":"authorization_pending"}))
        .unwrap()
        .is_none());
    assert!(github_token(&json!({"scope":"repo","access_token":"sample"})).is_err());
    assert!(
        github_token(&json!({"scope":"notifications","access_token":"sample"}))
            .unwrap()
            .is_some()
    );
}

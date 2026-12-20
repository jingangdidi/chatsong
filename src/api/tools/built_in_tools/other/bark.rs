use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    error::MyError,
    parse_paras::PARAS,
    tools::{
        parse_tool_args,
        ArgFixSpec,
        built_in_tools::BuiltIn,
    },
};

// ============ 默认配置：bark 工具使用，也被 bark_notify() 复用 ============
/// 模型没给 title 时使用的默认标题
const DEFAULT_TITLE: &str = "chatsong";
/// 通知分组（Bark App 里按此分组归类）
const DEFAULT_GROUP: &str = "chatsong";
/// 通知级别：Active(默认,亮屏)、TimeSensitive(专注模式也显示)、Critical(静音也响铃)、Passive(仅列表)
const DEFAULT_LEVEL: Level = Level::Active;
/// 通知声音，None 使用系统默认；例如 Some("bell")、Some("alarm")、Some("silence")
const DEFAULT_SOUND: Option<&str> = None;
/// 通知图标，None 使用默认图标；可填 http(s) 图片地址或 Bark 服务端图标名，例如 Some("gold.png")
const DEFAULT_ICON: Option<&str> = Some("four-leaf-clover.png");
/// 重复发送次数（每 10 秒一次）
const DEFAULT_REPEAT: usize = 1;

// ============================ 其它限制 ============================
/// 重复发送的间隔秒数
const REPEAT_INTERVAL_SECS: u64 = 10;
/// 同一条通知最多重复发送次数
const MAX_REPEAT: usize = 10;
/// 单次请求超时秒数
const REQUEST_TIMEOUT_SECS: u64 = 30;
/// 正文最大字符数
///const MAX_BODY_CHARS: usize = 4096;
/// 标题最大字符数
const MAX_TITLE_CHARS: usize = 100;
/// 分组最大字符数
const MAX_GROUP_CHARS: usize = 100;
/// 声音名最大字符数
const MAX_SOUND_CHARS: usize = 100;
/// 图标地址最大字符数
const MAX_ICON_CHARS: usize = 512;

/// bark 的通知级别
/// https://bark.day.app/#/tutorial
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Level {
    #[serde(rename = "active")]
    Active, // 默认值，系统会立即亮屏显示通知
    #[serde(rename = "critical")]
    Critical, // 重要警告，在静音模式下也会响铃
    #[serde(rename = "timeSensitive")]
    TimeSensitive, // 时效性通知，可在专注状态下显示通知
    #[serde(rename = "passive")]
    Passive, // 仅将通知添加到通知列表，不会亮屏提醒
}

impl Level {
    /// 字符串转 Level（读配置/手写参数时方便）
    pub fn from_str(level: &str) -> Option<Self> {
        match level.trim() {
            "active" => Some(Self::Active),
            "critical" => Some(Self::Critical),
            "timeSensitive" => Some(Self::TimeSensitive),
            "passive" => Some(Self::Passive),
            _ => None,
        }
    }

    /// Level 转字符串
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Critical => "critical",
            Self::TimeSensitive => "timeSensitive",
            Self::Passive => "passive",
        }
    }
}

/// 模型传入的参数（bark 工具只暴露 body 和 title）
#[derive(Debug, Deserialize)]
struct Params {
    body: String,
    #[serde(default)]
    title: Option<String>,
}

/// 校验后的参数，run() 序列化为 JSON 交给 bark_notify_from_payload()
#[derive(Debug, Serialize, Deserialize)]
struct ValidParams {
    body: String,
    title: String,
}

/// 截断字符串，用于错误信息与审批提示
fn truncate(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push_str("...");
    }
    out
}

/// 校验并归一化 body / title（空 title 用 DEFAULT_TITLE 兜底）
fn check_text(body: &str, title: &str) -> Result<(String, String), MyError> {
    let body = body.trim().to_string();
    if body.is_empty() {
        return Err(MyError::OtherError{info: "bark body must not be empty".to_string()})
    }
    /*
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(MyError::OtherError{info: format!("bark body must be at most {MAX_BODY_CHARS} characters")})
    }
    */
    let title = title.trim().to_string();
    let title = if title.is_empty() { DEFAULT_TITLE.to_string() } else { title };
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(MyError::OtherError{info: format!("bark title must be at most {MAX_TITLE_CHARS} characters")})
    }
    Ok((body, title))
}

/// built-in tool: 通过 bark 向手机发送通知
pub struct Bark;

impl Bark {
    /// new
    pub fn new() -> Self {
        Bark
    }
}

impl BuiltIn for Bark {
    /// get tool name（长度必须 <= 26）
    fn name(&self) -> String {
        "bark".to_string()
    }

    /// get tool description
    fn description(&self) -> String {
        "Push a notification to the user's iPhone/iPad through the Bark app. Use it when the user asks to be notified on the phone, when a long-running task has finished, or when an important result must reach the user's phone quickly. Only the title and the notification body need to be provided; the Bark server address, group, level, sound, icon and repeat count are configured by the host. Returns a JSON summary of what was sent.".to_string()
    }

    /// get tool schema
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Notification title, at most 200 characters. Keep it short, e.g. the task name or a short summary. Default: chatsong."
                },
                "body": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Notification content, plain text, at most 4000 characters. Keep it short and readable on a phone screen."
                }
            },
            "required": ["body"],
            "additionalProperties": false
        })
    }

    /// run tool: 只做参数校验，真正的异步发送在 tools/mod.rs 的 try_call_tool() 中调用 bark_notify_from_payload()
    fn run(&self, args: &str) -> Result<(String, Option<String>), MyError> {
        if PARAS.bark_url.trim().is_empty() {
            return Err(MyError::OtherError{info: "no bark url configured, start chatsong with -B/--bark <bark url or device key>".to_string()})
        }

        //let params: Params = serde_json::from_str(args).map_err(|e| MyError::SerdeJsonFromStrError{error: e})?;
        let params: Params = parse_tool_args(args, ArgFixSpec{ array_fields: None, object_fields: None })?;

        let (body, title) = check_text(&params.body, params.title.as_deref().unwrap_or(""))?;
        let payload = serde_json::to_string(&ValidParams{ body, title }).map_err(|e| MyError::ToJsonStirngError{uuid: String::new(), error: e})?;

        Ok((payload, None))
    }

    /// get approval message
    fn get_approval(&self, _args: &str, _info: Option<String>, _is_en: bool) -> Result<Option<String>, MyError> {
        Ok(None)
    }
}

/// bark 请求体，字段含义见 https://bark.day.app/#/tutorial
#[derive(Serialize)]
struct BarkBody<'a> {
    body:  &'a str,
    title: &'a str,
    group: &'a str,
    level: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    sound: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon:  Option<&'a str>,
}

/// 返回给调用方的发送结果（不含 bark url，避免 device key 进入聊天记录）
#[derive(Debug, Serialize)]
struct BarkResult<'a> {
    success: bool,
    title: &'a str,
    body_chars: usize,
    group: &'a str,
    level: &'a str,
    repeat: usize,
    server_message: String,
}

// ============================ 可随处调用的发送函数 ============================

/// 底层发送函数：bark url 与全部参数都由调用方给出，可在任何地方直接调用（不依赖 bark 工具）。
/// - `url`: 带 device key 的 bark 地址，例如 `https://api.day.app/xxxxxxxx/`（`PARAS.bark_url` 就是这种格式）
/// - `group`: None 使用 DEFAULT_GROUP
/// - `level`: None 使用 DEFAULT_LEVEL
/// - `sound` / `icon`: None 表示不发这两个字段（使用 App 默认）
/// - `repeat`: 发送次数，0 或 1 都只发一次，最大 MAX_REPEAT，间隔 REPEAT_INTERVAL_SECS 秒
/// 返回发送结果 JSON 字符串
pub async fn bark_send(
    url: &str,
    body: &str,
    title: &str,
    group: Option<&str>,
    level: Option<Level>,
    sound: Option<&str>,
    icon: Option<&str>,
    repeat: usize,
) -> Result<String, MyError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(MyError::OtherError{info: "no bark url, please start chatsong with -B/--bark <bark url or device key>".to_string()})
    }

    let (body, title) = check_text(body, title)?;

    let group = match group.map(str::trim) {
        Some(g) if !g.is_empty() => g.to_string(),
        _ => DEFAULT_GROUP.to_string(),
    };
    if group.chars().count() > MAX_GROUP_CHARS {
        return Err(MyError::OtherError{info: format!("bark group must be at most {MAX_GROUP_CHARS} characters")})
    }

    let level = level.unwrap_or(DEFAULT_LEVEL);

    let sound = sound.map(str::trim).filter(|s| !s.is_empty());
    if let Some(s) = sound {
        if s.chars().count() > MAX_SOUND_CHARS {
            return Err(MyError::OtherError{info: format!("bark sound must be at most {MAX_SOUND_CHARS} characters")})
        }
    }

    let icon = icon.map(str::trim).filter(|s| !s.is_empty());
    if let Some(i) = icon {
        if i.chars().count() > MAX_ICON_CHARS {
            return Err(MyError::OtherError{info: format!("bark icon must be at most {MAX_ICON_CHARS} characters")})
        }
    }

    let repeat = repeat.clamp(1, MAX_REPEAT);

    let bark_body = BarkBody{
        body:  &body,
        title: &title,
        group: &group,
        level,
        sound,
        icon,
    };

    tracing::event!(tracing::Level::INFO, "send bark notification: title={}, group={}, level={}, repeat={}", title, group, level.as_str(), repeat);

    let client = reqwest::Client::new();
    let mut server_message = String::new();
    for i in 0..repeat {
        let resp = client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json; charset=utf-8")
            .json(&bark_body)
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .send()
            .await
            // 这里不要用 MyError::SendRequestError，它会打印含 device key 的 url，导致密钥进入聊天记录
            .map_err(|e| MyError::OtherError{info: format!("bark send request error: {}", e.without_url())})?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| MyError::OtherError{info: format!("bark response error: {}", e.without_url())})?;

        if !status.is_success() {
            return Err(MyError::OtherError{info: format!("bark API error {status}: {}", truncate(&text, 200))})
        }

        // bark 正常返回示例: {"code":200,"message":"success","timestamp":1690000000}
        server_message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(Value::as_str).map(|s| s.to_string()))
            .unwrap_or_else(|| truncate(&text, 200));

        if i + 1 < repeat {
            tokio::time::sleep(Duration::from_secs(REPEAT_INTERVAL_SECS)).await;
        }
    }

    let result = BarkResult{
        success: true,
        title: &title,
        body_chars: body.chars().count(),
        group: &group,
        level: level.as_str(),
        repeat,
        server_message,
    };
    serde_json::to_string_pretty(&result).map_err(|e| MyError::ToJsonStirngError{uuid: String::new(), error: e})
}

/// 使用 chatsong 启动参数里配置的 bark url（`-B/--bark`），其余参数自定义，可在任何地方调用。
pub async fn bark_notify_with(
    body: &str,
    title: &str,
    group: Option<&str>,
    level: Option<Level>,
    sound: Option<&str>,
    icon: Option<&str>,
    repeat: usize,
) -> Result<String, MyError> {
    bark_send(&PARAS.bark_url, body, title, group, level, sound, icon, repeat).await
}

/// 最常用的调用方式：使用配置好的 bark url + 默认 group/level/sound/icon/repeat，
/// 例如：`bark_notify("分析已完成，共 120 个样本", "分析完成").await?;`
pub async fn bark_notify(body: &str, title: &str) -> Result<String, MyError> {
    bark_send(
        &PARAS.bark_url,
        body,
        title,
        Some(DEFAULT_GROUP),
        Some(DEFAULT_LEVEL),
        DEFAULT_SOUND,
        DEFAULT_ICON,
        DEFAULT_REPEAT,
    ).await
}

/// bark 工具入口：payload 为 `Bark::run()` 返回的校验后的参数 JSON（只有 body 和 title）
pub async fn bark_notify_from_payload(payload: &str) -> Result<String, MyError> {
    let params: ValidParams = parse_tool_args(payload, ArgFixSpec{ array_fields: None, object_fields: None })?;
    bark_notify(&params.body, &params.title).await
}

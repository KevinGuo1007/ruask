use serde_json::Value;

use super::ModelError;
use crate::message::msg;

#[derive(Debug)]
pub(super) struct UnsupportedStreaming {
    pub status: Option<u16>,
}

impl std::fmt::Display for UnsupportedStreaming {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let error = match self.status {
            Some(status) => ModelError::request(msg!(
                "HTTP {status} (the service does not support streaming)",
                "HTTP {status}（服务明确不支持流式）"
            )),
            None => ModelError::incomplete(msg!(
                "error inside the stream (the service does not support streaming)",
                "流内错误（服务明确不支持流式）"
            )),
        };
        error.fmt(formatter)
    }
}

impl std::error::Error for UnsupportedStreaming {}

pub(super) fn stream_error(value: &Value) -> Box<dyn std::error::Error> {
    if stream_unsupported(value) {
        Box::new(UnsupportedStreaming { status: None })
    } else {
        let kind = failure_kind(value, None);
        ModelError::incomplete(msg!(
            "error inside the stream ({kind})",
            "流内错误（{kind}）"
        ))
        .into()
    }
}

// Gate retries on explicit capability evidence, never on a status code alone.
pub(super) fn stream_unsupported(value: &Value) -> bool {
    let error = value.get("error").unwrap_or(value);
    let code = error["code"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = error["type"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let message = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if [
        "auth",
        "permission",
        "rate",
        "quota",
        "timeout",
        "overload",
        "billing",
        "api_key",
    ]
    .iter()
    .any(|word| code.contains(word) || kind.contains(word))
        || [
            "api key",
            "authentication",
            "unauthorized",
            "quota",
            "rate limit",
            "timed out",
            "timeout",
            "invalid model",
            "unknown model",
            "model not found",
        ]
        .iter()
        .any(|word| message.contains(word))
    {
        return false;
    }
    let parameter = error["param"].as_str();
    if parameter.is_some_and(|parameter| parameter != "stream" && parameter != "streaming") {
        return false;
    }
    let words: Vec<_> = message
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|word| !word.is_empty())
        .collect();
    matches!(
        code.as_str(),
        "unsupported_streaming" | "streaming_not_supported" | "stream_not_supported"
    ) || (parameter.is_some() && code == "unsupported_parameter")
        || [
            &["stream", "is", "not", "supported"][..],
            &["streaming", "is", "not", "supported"][..],
            &["stream", "not", "supported"][..],
            &["streaming", "not", "supported"][..],
            &["does", "not", "support", "streaming"][..],
            &["unsupported", "streaming"][..],
            &["streaming", "unsupported"][..],
            &["streaming", "is", "unsupported"][..],
            &["unsupported", "parameter", "stream"][..],
        ]
        .iter()
        .any(|phrase| words.windows(phrase.len()).any(|words| words == *phrase))
}

pub(super) fn failure_kind(value: &Value, status: Option<u16>) -> String {
    let error = value.get("error").unwrap_or(value);
    let kind = format!(
        "{} {}",
        error["type"].as_str().unwrap_or_default(),
        error["code"].as_str().unwrap_or_default()
    );
    if matches!(status, Some(401)) || kind.contains("auth") || kind.contains("invalid_api_key") {
        msg!("authentication failed", "鉴权失败")
    } else if matches!(status, Some(403)) || kind.contains("permission") {
        msg!("permission denied", "权限不足")
    } else if matches!(status, Some(429)) || kind.contains("rate_limit") || kind.contains("quota") {
        msg!("rate limited or out of quota", "限流或额度不足")
    } else if matches!(status, Some(408 | 504)) || kind.contains("timeout") {
        msg!("request timed out", "请求超时")
    } else {
        msg!("service error", "服务请求错误")
    }
}

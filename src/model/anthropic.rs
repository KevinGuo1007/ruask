use std::error::Error;
use std::io::BufRead;

use serde_json::Value;

use crate::config::Config;
use crate::message::msg;
use crate::output::Lines;

use super::{ModelError, compatibility, sse};

pub(super) fn request(
    config: &Config,
    body: &Value,
    output: &mut Lines<impl std::io::Write>,
) -> Result<ureq::http::Response<ureq::Body>, Box<dyn Error>> {
    let url = format!("{}/messages", config.base_url.trim_end_matches('/'));
    let workspace = match std::env::var_os("ANTHROPIC_WORKSPACE_ID") {
        Some(workspace) => {
            let workspace = workspace.into_string().map_err(|_| {
                msg!(
                    "ANTHROPIC_WORKSPACE_ID must be valid Unicode text",
                    "ANTHROPIC_WORKSPACE_ID 必须是有效 Unicode 文本"
                )
            })?;
            if workspace.trim().is_empty() {
                return Err(msg!(
                    "ANTHROPIC_WORKSPACE_ID must not be blank; unset it if you do not need it",
                    "ANTHROPIC_WORKSPACE_ID 不能为空白；不需要时请取消设置"
                )
                .into());
            }
            Some(workspace)
        }
        None => None,
    };
    super::send(&url, output, || {
        let mut request = super::post(&url)
            .header("Authorization", format!("Bearer {}", config.api_key))
            .header("anthropic-version", "2026-10-21");
        if let Some(workspace) = &workspace {
            request = request.header("anthropic-workspace-id", workspace);
        }
        request.send_json(body)
    })
}

pub(super) fn read(
    reader: &mut impl BufRead,
    output: &mut Lines<impl std::io::Write>,
) -> Result<(), Box<dyn Error>> {
    let mut started = false;
    let mut block: Option<(u64, bool)> = None;
    let mut stopped = false;
    loop {
        let event = sse::read_event(reader)?;
        let chunk: Value = serde_json::from_str(&event.data).map_err(|_| {
            ModelError::incomplete(msg!(
                "invalid Anthropic stream event",
                "无效 Anthropic 流式事件"
            ))
        })?;
        if event.name != chunk["type"].as_str().unwrap_or_default() {
            return Err(ModelError::incomplete(msg!(
                "Anthropic event name and type differ",
                "Anthropic 事件名称与类型不一致"
            ))
            .into());
        }
        match event.name.as_str() {
            "error" => return Err(compatibility::stream_error(&chunk)),
            "message_start" => {
                if started || chunk["message"]["role"] != "assistant" {
                    return Err(ModelError::incomplete(msg!(
                        "invalid start of the Anthropic message",
                        "无效 Anthropic 消息开始"
                    ))
                    .into());
                }
                started = true;
            }
            "content_block_start" => {
                if !started || stopped || block.is_some() {
                    return Err(ModelError::incomplete(msg!(
                        "invalid start of an Anthropic content block",
                        "无效 Anthropic 内容块开始"
                    ))
                    .into());
                }
                let index = chunk["index"].as_u64().ok_or_else(|| {
                    ModelError::incomplete(msg!("a content block has no index", "内容块缺少索引"))
                })?;
                let is_text = chunk["content_block"]["type"] == "text";
                block = Some((index, is_text));
                if is_text {
                    output.push(chunk["content_block"]["text"].as_str().ok_or_else(|| {
                        ModelError::incomplete(msg!(
                            "a content block has no text",
                            "内容块缺少文本"
                        ))
                    })?)?;
                }
            }
            "content_block_delta" => {
                let (index, is_text) = block.ok_or_else(|| {
                    ModelError::incomplete(msg!(
                        "an Anthropic content block has no start",
                        "缺少 Anthropic 内容块开始"
                    ))
                })?;
                if chunk["index"].as_u64() != Some(index) {
                    return Err(ModelError::incomplete(msg!(
                        "Anthropic content block indexes differ",
                        "Anthropic 内容块索引不一致"
                    ))
                    .into());
                }
                if is_text && chunk["delta"]["type"] == "text_delta" {
                    output.push(chunk["delta"]["text"].as_str().ok_or_else(|| {
                        ModelError::incomplete(msg!("a text delta has no text", "正文增量缺少文本"))
                    })?)?;
                }
            }
            "content_block_stop" => {
                if block.map(|(index, _)| index) != chunk["index"].as_u64() || block.is_none() {
                    return Err(ModelError::incomplete(msg!(
                        "invalid end of an Anthropic content block",
                        "无效 Anthropic 内容块结束"
                    ))
                    .into());
                }
                block = None;
            }
            "message_delta" => {
                if !started || block.is_some() {
                    return Err(ModelError::incomplete(msg!(
                        "an Anthropic content block was not closed",
                        "Anthropic 内容块未结束"
                    ))
                    .into());
                }
                if !chunk["delta"]["stop_reason"].is_null() {
                    if !normal_stop(&chunk["delta"]["stop_reason"]) {
                        return Err(ModelError::incomplete(msg!(
                            "Anthropic did not finish normally (truncated or not a final answer)",
                            "Anthropic 未正常完成（截断或非最终回答）"
                        ))
                        .into());
                    }
                    stopped = true;
                }
            }
            "message_stop" => {
                if !started || !stopped || block.is_some() {
                    return Err(ModelError::incomplete(msg!(
                        "Anthropic gave no normal stop reason",
                        "Anthropic 缺少正常完成原因"
                    ))
                    .into());
                }
                return output.finish().map_err(Into::into);
            }
            _ => {}
        }
    }
}

pub(super) fn write_message(
    message: &Value,
    output: &mut Lines<impl std::io::Write>,
) -> Result<(), Box<dyn Error>> {
    if message["type"] != "message" || message["role"] != "assistant" {
        return Err(msg!("invalid Anthropic JSON answer", "无效 Anthropic JSON 回答").into());
    }
    for block in message["content"].as_array().ok_or_else(|| {
        msg!(
            "the Anthropic answer has no content blocks",
            "Anthropic 回答缺少内容块"
        )
    })? {
        if block["type"] == "text" {
            output.push(block["text"].as_str().ok_or_else(|| {
                msg!(
                    "an Anthropic text block has no text",
                    "Anthropic 文本块缺少文本"
                )
            })?)?;
        }
    }
    if !normal_stop(&message["stop_reason"]) {
        return Err(ModelError::incomplete(msg!(
            "Anthropic did not finish normally",
            "Anthropic 未正常完成"
        ))
        .into());
    }
    output.finish().map_err(Into::into)
}

fn normal_stop(reason: &Value) -> bool {
    matches!(reason.as_str(), Some("end_turn" | "stop_sequence"))
}

use super::provider::{
    AiCompletionRequest, AiCompletionResponse, AiMessage, AiMessageRole, AiProvider, ToolCall,
};
use super::security::redact_sensitive_text;
use crate::db::error::PyroError;
use serde_json::json;
use std::time::Instant;

pub struct AnthropicProvider {
    api_key: String,
    model: String,
    client: reqwest::Client,
}

impl AnthropicProvider {
    pub fn new(api_key: String, model: Option<String>) -> Self {
        let model_name = model.unwrap_or_else(|| "claude-3-5-sonnet-20241022".to_string());
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(45))
            .build()
            .unwrap_or_default();

        Self {
            api_key,
            model: model_name,
            client,
        }
    }
}

impl AiProvider for AnthropicProvider {
    fn name(&self) -> &str {
        "Anthropic"
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn complete<'a>(
        &'a self,
        req: &'a AiCompletionRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<AiCompletionResponse, PyroError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let start = Instant::now();
            let url = "https://api.anthropic.com/v1/messages";

            let messages = build_anthropic_messages(&req.messages);

            let mut body = json!({
                "model": self.model,
                "messages": messages,
                "max_tokens": req.max_tokens.unwrap_or(2048)
            });

            if let Some(ref sys) = req.system_prompt {
                body["system"] = json!(redact_sensitive_text(sys));
            }

            if let Some(temp) = req.temperature {
                body["temperature"] = json!(temp);
            }

            if !req.tools.is_empty() {
                let mut tools_arr = Vec::new();
                for t in &req.tools {
                    tools_arr.push(json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.parameters
                    }));
                }
                body["tools"] = json!(tools_arr);
            }

            let max_retries = 2;
            let mut last_error_msg = String::new();
            let mut resp_json_opt = None;

            for attempt in 0..=max_retries {
                let res_result = self
                    .client
                    .post(url)
                    .header("x-api-key", &self.api_key)
                    .header("anthropic-version", "2023-06-01")
                    .header("content-type", "application/json")
                    .json(&body)
                    .send()
                    .await;

                let res = match res_result {
                    Ok(r) => r,
                    Err(e) => {
                        let sanitized_err = redact_sensitive_text(&e.to_string());
                        last_error_msg =
                            crate::tr!("db.ai.anthropic._b1", sanitized_err = sanitized_err);
                        if attempt < max_retries {
                            tokio::time::sleep(std::time::Duration::from_millis(
                                1500 * (attempt as u64 + 1),
                            ))
                            .await;
                            continue;
                        }
                        return Err(PyroError::Ai(last_error_msg));
                    }
                };

                let status = res.status();
                if !status.is_success() {
                    let err_text = res
                        .text()
                        .await
                        .unwrap_or_else(|_| crate::tr!("db.common.unknownError").into());
                    let clean_err = redact_sensitive_text(&err_text);
                    let is_busy = status.as_u16() == 429
                        || status.as_u16() == 529
                        || status.as_u16() == 503
                        || status.as_u16() == 500
                        || clean_err.to_lowercase().contains("overloaded")
                        || clean_err.to_lowercase().contains("rate_limit")
                        || clean_err.to_lowercase().contains("busy");

                    if is_busy {
                        last_error_msg = crate::tr!(
                            "common.db_ai_anthropic___1",
                            status = status,
                            clean_err = clean_err
                        );
                    } else {
                        last_error_msg = crate::tr!(
                            "db.ai.anthropic.__2",
                            status = status,
                            clean_err = clean_err
                        );
                    }

                    if is_busy && attempt < max_retries {
                        tokio::time::sleep(std::time::Duration::from_millis(
                            1500 * (attempt as u64 + 1),
                        ))
                        .await;
                        continue;
                    }

                    return Err(PyroError::Ai(last_error_msg));
                }

                let parsed: Result<serde_json::Value, _> = res.json().await;
                match parsed {
                    Ok(j) => {
                        resp_json_opt = Some(j);
                        break;
                    }
                    Err(e) => {
                        return Err(PyroError::Ai(crate::tr!("db.ai.anthropic.__3", e = e)));
                    }
                }
            }

            let resp_json = resp_json_opt.ok_or(PyroError::Ai(last_error_msg))?;
            let latency_ms = start.elapsed().as_millis() as u64;

            let mut content_text = String::new();
            let mut tool_calls = Vec::new();
            let finish_reason = resp_json
                .get("stop_reason")
                .and_then(|r| r.as_str())
                .unwrap_or("end_turn")
                .to_string();

            if let Some(content_items) = resp_json.get("content").and_then(|c| c.as_array()) {
                for item in content_items {
                    let item_type = item.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    if item_type == "text" {
                        if let Some(txt) = item.get("text").and_then(|t| t.as_str()) {
                            content_text.push_str(txt);
                        }
                    } else if item_type == "tool_use" {
                        let id = item
                            .get("id")
                            .and_then(|i| i.as_str())
                            .unwrap_or("")
                            .to_string();
                        let name = item
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("")
                            .to_string();
                        let input = item.get("input").cloned().unwrap_or(json!({}));
                        tool_calls.push(ToolCall {
                            id,
                            name,
                            arguments: input,
                            thought_signature: None,
                            extra: None,
                        });
                    }
                }
            }

            let prompt_tokens = resp_json
                .get("usage")
                .and_then(|u| u.get("input_tokens"))
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);
            let completion_tokens = resp_json
                .get("usage")
                .and_then(|u| u.get("output_tokens"))
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);
            let total_tokens = match (prompt_tokens, completion_tokens) {
                (Some(p), Some(c)) => Some(p + c),
                _ => None,
            };

            Ok(AiCompletionResponse {
                content: content_text,
                tool_calls,
                finish_reason,
                prompt_tokens,
                completion_tokens,
                total_tokens,
                latency_ms,
                provider: "Anthropic".to_string(),
                model: self.model.clone(),
                extra_content: None,
            })
        })
    }
}

/// Builds Anthropic `messages`. Tool results are emitted only as `tool_result`
/// blocks (no duplicate text) and consecutive same-role messages are merged so
/// all `tool_result`s of a turn live in a single `user` message.
fn build_anthropic_messages(msgs: &[AiMessage]) -> Vec<serde_json::Value> {
    let mut out: Vec<(&'static str, Vec<serde_json::Value>)> = Vec::new();
    for msg in msgs {
        let role_str = match msg.role {
            AiMessageRole::Assistant => "assistant",
            _ => "user",
        };
        let mut content_arr = Vec::new();
        if let (AiMessageRole::Tool, Some(tid)) = (&msg.role, msg.tool_call_id.as_ref()) {
            content_arr.push(json!({
                "type": "tool_result",
                "tool_use_id": tid,
                "content": redact_sensitive_text(&msg.content)
            }));
        } else {
            if !msg.content.is_empty() {
                content_arr.push(json!({
                    "type": "text",
                    "text": redact_sensitive_text(&msg.content)
                }));
            }
            for tc in &msg.tool_calls {
                content_arr.push(json!({
                    "type": "tool_use",
                    "id": tc.id,
                    "name": tc.name,
                    "input": tc.arguments
                }));
            }
        }
        match out.last_mut() {
            Some((r, c)) if *r == role_str => c.extend(content_arr),
            _ => out.push((role_str, content_arr)),
        }
    }
    out.into_iter()
        .map(|(r, c)| json!({ "role": r, "content": c }))
        .collect()
}

#[cfg(test)]
mod tests_messages {
    use super::*;

    fn tool(id: &str, c: &str) -> AiMessage {
        let mut m = AiMessage::user(c);
        m.role = AiMessageRole::Tool;
        m.tool_call_id = Some(id.into());
        m
    }

    #[test]
    fn groups_tool_results_without_duplicate_text() {
        let msgs =
            build_anthropic_messages(&[AiMessage::user("hi"), tool("a", "r1"), tool("b", "r2")]);
        assert_eq!(msgs.len(), 1);
        let c = msgs[0]["content"].as_array().unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c[1]["type"], "tool_result");
        assert_eq!(c[2]["tool_use_id"], "b");
    }
}

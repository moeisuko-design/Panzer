use std::time::Duration;

use reqwest::Client;
use serde_json::{Value, json};

use crate::tools::{claude_tools_json, gemini_tools_json, openai_tools_json, parse_tool_call};
use crate::types::{
    AiChatMessage, AiConfig, AiError, AiProvider, AiResult, AiTestResult, WorkBoardContext,
    WorkToolAction,
};

const MAX_READER_INPUT_CHARS: usize = 14_000;
const REQUEST_TIMEOUT_SECS: u64 = 90;

pub struct AiClient {
    http: Client,
}

impl Default for AiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AiClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .user_agent("Meitnerium/0.1")
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .build()
            .expect("build reqwest AI client");
        Self { http }
    }

    /// Summarizes a Browser Web Reader section or full-page outline into crisp study notes.
    pub async fn summarize_web_content(
        &self,
        cfg: &AiConfig,
        title: &str,
        url: &str,
        content: &str,
    ) -> AiResult<String> {
        let trimmed: String = content.chars().take(MAX_READER_INPUT_CHARS).collect();
        if trimmed.trim().is_empty() {
            return Err(AiError::ParseError(
                "No readable text to summarize".to_string(),
            ));
        }

        let system = "You are a concise study assistant inside a lightweight student workspace. \
            Summarize the provided web content clearly in the SAME language as the source content \
            (use Thai if the source is Thai, English if English). \
            Format with: 1) A 1-2 sentence overview, 2) 3-6 concise bullet takeaways, \
            3) Key terms or formulas if present. Keep it tight, factual, and easy to paste onto a Post-it.";

        let user_prompt = format!("Title: {title}\nURL: {url}\n\nContent:\n{trimmed}");
        let history = [AiChatMessage {
            role: "user".to_string(),
            content: user_prompt,
        }];

        let (reply, _) = self.chat_with_tools(cfg, system, &history, false).await?;
        Ok(reply.trim().to_string())
    }

    /// Runs a study assistant turn on `.work`, enabling native tool calling to create
    /// Post-its, Checklists, Tables, Links, and Connectors directly on the active board.
    pub async fn chat_on_work_board(
        &self,
        cfg: &AiConfig,
        board_ctx: &WorkBoardContext,
        history: &[AiChatMessage],
        user_prompt: &str,
    ) -> AiResult<(String, Vec<WorkToolAction>)> {
        let system = format!(
            "You are a focused study assistant embedded inside a .work spatial board.\n\
             Reply in the same language as the user (Thai or English), concisely and helpfully.\n\
             When the user asks you to create notes, summaries, flashcards, checklists, study plans, \
             comparison tables, links, or connect concepts on the board, CALL the provided tools \
             (`create_post_it`, `create_checklist`, `create_table`, `create_link`, `connect_cards`) \
             directly instead of only writing plain text. You may call multiple tools in one turn.\n\n{}",
            board_ctx.to_prompt_block()
        );

        let mut messages: Vec<AiChatMessage> = history
            .iter()
            .rev()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        messages.push(AiChatMessage {
            role: "user".to_string(),
            content: user_prompt.trim().to_string(),
        });

        self.chat_with_tools(cfg, &system, &messages, true).await
    }

    /// Verifies connectivity and fetches available models when supported by the provider.
    pub async fn test_connection(&self, cfg: &AiConfig) -> AiResult<AiTestResult> {
        validate_endpoint(&cfg.endpoint)?;
        match cfg.provider {
            AiProvider::Ollama => {
                if looks_openai_compatible(&cfg.endpoint) {
                    self.test_openai_compatible(cfg).await
                } else {
                    let url = format!("{}/api/tags", cfg.endpoint.trim_end_matches('/'));
                    let resp = self
                        .http
                        .get(&url)
                        .send()
                        .await
                        .map_err(|e| AiError::Http(format!("Cannot reach Ollama at {url}: {e}")))?;
                    let status = resp.status();
                    if !status.is_success() {
                        let text = resp.text().await.unwrap_or_default();
                        return Err(AiError::ProviderError {
                            provider: "Ollama".to_string(),
                            status: status.as_u16(),
                            message: truncate_err(&text),
                        });
                    }
                    let json: Value = resp
                        .json()
                        .await
                        .map_err(|e| AiError::ParseError(e.to_string()))?;
                    let models: Vec<String> = json
                        .get("models")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|m| m.get("name").and_then(Value::as_str))
                                .map(ToString::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let msg = if models.is_empty() {
                        "Connected to Ollama, but 0 models installed (run `ollama pull llama3.2`)."
                            .to_string()
                    } else {
                        format!("Connected to Ollama ({} models available).", models.len())
                    };
                    Ok(AiTestResult {
                        ok: true,
                        message: msg,
                        models,
                    })
                }
            }
            AiProvider::OpenAi => self.test_openai_compatible(cfg).await,
            AiProvider::Gemini => {
                let key = cfg.require_api_key()?;
                let base = cfg.endpoint.trim_end_matches('/');
                let url = format!("{base}/v1beta/models");
                let resp = self
                    .http
                    .get(&url)
                    .header("x-goog-api-key", key)
                    .send()
                    .await
                    .map_err(|e| AiError::Http(e.to_string()))?;
                let status = resp.status();
                if !status.is_success() {
                    let text = resp.text().await.unwrap_or_default();
                    return Err(AiError::ProviderError {
                        provider: "Gemini".to_string(),
                        status: status.as_u16(),
                        message: truncate_err(&text),
                    });
                }
                let json: Value = resp
                    .json()
                    .await
                    .map_err(|e| AiError::ParseError(e.to_string()))?;
                let models: Vec<String> = json
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| m.get("name").and_then(Value::as_str))
                            .map(|s| s.strip_prefix("models/").unwrap_or(s))
                            .filter(|s| s.contains("gemini"))
                            .take(12)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(AiTestResult {
                    ok: true,
                    message: format!("Connected to Gemini ({} models listed).", models.len()),
                    models,
                })
            }
            AiProvider::Claude => {
                let key = cfg.require_api_key()?;
                let base = cfg.endpoint.trim_end_matches('/');
                let url = format!("{base}/v1/models");
                let resp = self
                    .http
                    .get(&url)
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01")
                    .send()
                    .await
                    .map_err(|e| AiError::Http(e.to_string()))?;
                let status = resp.status();
                if !status.is_success() {
                    let text = resp.text().await.unwrap_or_default();
                    return Err(AiError::ProviderError {
                        provider: "Claude".to_string(),
                        status: status.as_u16(),
                        message: truncate_err(&text),
                    });
                }
                let json: Value = resp
                    .json()
                    .await
                    .map_err(|e| AiError::ParseError(e.to_string()))?;
                let models: Vec<String> = json
                    .get("data")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| m.get("id").and_then(Value::as_str))
                            .take(12)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(AiTestResult {
                    ok: true,
                    message: format!("Connected to Claude ({} models listed).", models.len()),
                    models,
                })
            }
        }
    }

    async fn test_openai_compatible(&self, cfg: &AiConfig) -> AiResult<AiTestResult> {
        let base = cfg.endpoint.trim_end_matches('/');
        let url = if base.ends_with("/chat/completions") {
            base.trim_end_matches("/chat/completions").to_string() + "/models"
        } else {
            format!("{base}/models")
        };
        let mut req = self.http.get(&url);
        if let Some(key) = cfg.api_key.as_deref() {
            req = req.bearer_auth(key);
        } else if cfg.provider.requires_api_key() {
            let _ = cfg.require_api_key()?;
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::ProviderError {
                provider: cfg.provider.display_name().to_string(),
                status: status.as_u16(),
                message: truncate_err(&text),
            });
        }
        let json: Value = resp
            .json()
            .await
            .map_err(|e| AiError::ParseError(e.to_string()))?;
        let models: Vec<String> = json
            .get("data")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m.get("id").and_then(Value::as_str))
                    .take(15)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(AiTestResult {
            ok: true,
            message: format!(
                "Connected to {} ({} models listed).",
                cfg.provider.display_name(),
                models.len()
            ),
            models,
        })
    }

    pub async fn chat_with_tools(
        &self,
        cfg: &AiConfig,
        system: &str,
        history: &[AiChatMessage],
        enable_work_tools: bool,
    ) -> AiResult<(String, Vec<WorkToolAction>)> {
        validate_endpoint(&cfg.endpoint)?;
        match cfg.provider {
            AiProvider::Ollama => {
                if looks_openai_compatible(&cfg.endpoint) {
                    self.call_openai_chat(cfg, system, history, enable_work_tools)
                        .await
                } else {
                    self.call_ollama_chat(cfg, system, history, enable_work_tools)
                        .await
                }
            }
            AiProvider::OpenAi => {
                let _ = cfg.require_api_key()?;
                self.call_openai_chat(cfg, system, history, enable_work_tools)
                    .await
            }
            AiProvider::Gemini => {
                let _ = cfg.require_api_key()?;
                self.call_gemini_chat(cfg, system, history, enable_work_tools)
                    .await
            }
            AiProvider::Claude => {
                let _ = cfg.require_api_key()?;
                self.call_claude_chat(cfg, system, history, enable_work_tools)
                    .await
            }
        }
    }

    async fn call_ollama_chat(
        &self,
        cfg: &AiConfig,
        system: &str,
        history: &[AiChatMessage],
        enable_work_tools: bool,
    ) -> AiResult<(String, Vec<WorkToolAction>)> {
        let url = format!("{}/api/chat", cfg.endpoint.trim_end_matches('/'));
        let payload = build_ollama_payload(&cfg.model, system, history, enable_work_tools);
        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| AiError::Http(format!("Cannot reach Ollama at {url}: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let err_text = resp.text().await.unwrap_or_default();
            // Graceful fallback for local models that do not advertise native tool calling
            if enable_work_tools
                && status.as_u16() == 400
                && err_text.to_ascii_lowercase().contains("tool")
            {
                let fallback = build_ollama_payload(&cfg.model, system, history, false);
                let retry = self
                    .http
                    .post(&url)
                    .json(&fallback)
                    .send()
                    .await
                    .map_err(|e| AiError::Http(e.to_string()))?;
                if retry.status().is_success() {
                    let body: Value = retry
                        .json()
                        .await
                        .map_err(|e| AiError::ParseError(e.to_string()))?;
                    return parse_ollama_response(&body);
                }
            }
            return Err(AiError::ProviderError {
                provider: "Ollama".to_string(),
                status: status.as_u16(),
                message: truncate_err(&err_text),
            });
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| AiError::ParseError(e.to_string()))?;
        parse_ollama_response(&body)
    }

    async fn call_openai_chat(
        &self,
        cfg: &AiConfig,
        system: &str,
        history: &[AiChatMessage],
        enable_work_tools: bool,
    ) -> AiResult<(String, Vec<WorkToolAction>)> {
        let base = cfg.endpoint.trim_end_matches('/');
        let url = if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        };
        let payload = build_openai_payload(&cfg.model, system, history, enable_work_tools);
        let mut req = self.http.post(&url).json(&payload);
        if let Some(key) = cfg.api_key.as_deref() {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::ProviderError {
                provider: cfg.provider.display_name().to_string(),
                status: status.as_u16(),
                message: truncate_err(&text),
            });
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| AiError::ParseError(e.to_string()))?;
        parse_openai_response(&body)
    }

    async fn call_gemini_chat(
        &self,
        cfg: &AiConfig,
        system: &str,
        history: &[AiChatMessage],
        enable_work_tools: bool,
    ) -> AiResult<(String, Vec<WorkToolAction>)> {
        let key = cfg.require_api_key()?;
        let base = cfg.endpoint.trim_end_matches('/');
        let model = cfg.model.trim_start_matches("models/");
        let url = format!("{base}/v1beta/models/{model}:generateContent");
        let payload = build_gemini_payload(system, history, enable_work_tools);
        let resp = self
            .http
            .post(&url)
            .header("x-goog-api-key", key)
            .json(&payload)
            .send()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::ProviderError {
                provider: "Gemini".to_string(),
                status: status.as_u16(),
                message: truncate_err(&text),
            });
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| AiError::ParseError(e.to_string()))?;
        parse_gemini_response(&body)
    }

    async fn call_claude_chat(
        &self,
        cfg: &AiConfig,
        system: &str,
        history: &[AiChatMessage],
        enable_work_tools: bool,
    ) -> AiResult<(String, Vec<WorkToolAction>)> {
        let key = cfg.require_api_key()?;
        let base = cfg.endpoint.trim_end_matches('/');
        let url = if base.ends_with("/v1/messages") {
            base.to_string()
        } else {
            format!("{base}/v1/messages")
        };
        let payload = build_claude_payload(&cfg.model, system, history, enable_work_tools);
        let resp = self
            .http
            .post(&url)
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .json(&payload)
            .send()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::ProviderError {
                provider: "Claude".to_string(),
                status: status.as_u16(),
                message: truncate_err(&text),
            });
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| AiError::ParseError(e.to_string()))?;
        parse_claude_response(&body)
    }
}

pub(crate) fn build_ollama_payload(
    model: &str,
    system: &str,
    history: &[AiChatMessage],
    enable_tools: bool,
) -> Value {
    let mut msgs = Vec::with_capacity(history.len() + 1);
    msgs.push(json!({ "role": "system", "content": system }));
    for m in history {
        msgs.push(json!({ "role": normalize_role(&m.role), "content": m.content }));
    }
    let mut body = json!({
        "model": model,
        "messages": msgs,
        "stream": false,
    });
    if enable_tools {
        body["tools"] = openai_tools_json();
    }
    body
}

pub(crate) fn parse_ollama_response(body: &Value) -> AiResult<(String, Vec<WorkToolAction>)> {
    let msg = body
        .get("message")
        .ok_or_else(|| AiError::ParseError("missing `message` field in Ollama response".into()))?;
    let reply = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut actions = Vec::new();
    if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            if let Some(func) = call.get("function")
                && let Some(name) = func.get("name").and_then(Value::as_str)
                && let Some(args) = func.get("arguments")
                && let Some(action) = parse_tool_call(name, args)
            {
                actions.push(action);
            }
        }
    }
    Ok((reply, actions))
}

pub(crate) fn build_openai_payload(
    model: &str,
    system: &str,
    history: &[AiChatMessage],
    enable_tools: bool,
) -> Value {
    let mut msgs = Vec::with_capacity(history.len() + 1);
    msgs.push(json!({ "role": "system", "content": system }));
    for m in history {
        msgs.push(json!({ "role": normalize_role(&m.role), "content": m.content }));
    }
    let mut body = json!({
        "model": model,
        "messages": msgs,
    });
    if enable_tools {
        body["tools"] = openai_tools_json();
        body["tool_choice"] = json!("auto");
    }
    body
}

pub(crate) fn parse_openai_response(body: &Value) -> AiResult<(String, Vec<WorkToolAction>)> {
    let msg = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("message"))
        .ok_or_else(|| AiError::ParseError("missing `choices[0].message` in OpenAI response".into()))?;

    let reply = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut actions = Vec::new();
    if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            if let Some(func) = call.get("function")
                && let Some(name) = func.get("name").and_then(Value::as_str)
                && let Some(args) = func.get("arguments")
                && let Some(action) = parse_tool_call(name, args)
            {
                actions.push(action);
            }
        }
    }
    Ok((reply, actions))
}

pub(crate) fn build_gemini_payload(
    system: &str,
    history: &[AiChatMessage],
    enable_tools: bool,
) -> Value {
    let contents: Vec<Value> = history
        .iter()
        .map(|m| {
            let role = if m.role.eq_ignore_ascii_case("assistant") {
                "model"
            } else {
                "user"
            };
            json!({
                "role": role,
                "parts": [{ "text": m.content }]
            })
        })
        .collect();

    let mut body = json!({
        "systemInstruction": { "parts": [{ "text": system }] },
        "contents": contents,
    });
    if enable_tools {
        body["tools"] = gemini_tools_json();
    }
    body
}

pub(crate) fn parse_gemini_response(body: &Value) -> AiResult<(String, Vec<WorkToolAction>)> {
    let parts = body
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::ParseError("missing `candidates[0].content.parts` in Gemini response".into()))?;

    let mut texts = Vec::new();
    let mut actions = Vec::new();
    for part in parts {
        if let Some(t) = part.get("text").and_then(Value::as_str) {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                texts.push(trimmed.to_string());
            }
        }
        if let Some(fc) = part.get("functionCall")
            && let Some(name) = fc.get("name").and_then(Value::as_str)
            && let Some(args) = fc.get("args")
            && let Some(action) = parse_tool_call(name, args)
        {
            actions.push(action);
        }
    }
    Ok((texts.join("\n\n"), actions))
}

pub(crate) fn build_claude_payload(
    model: &str,
    system: &str,
    history: &[AiChatMessage],
    enable_tools: bool,
) -> Value {
    let messages: Vec<Value> = history
        .iter()
        .map(|m| json!({ "role": normalize_role(&m.role), "content": m.content }))
        .collect();
    let mut body = json!({
        "model": model,
        "max_tokens": 1600,
        "system": system,
        "messages": messages,
    });
    if enable_tools {
        body["tools"] = claude_tools_json();
    }
    body
}

pub(crate) fn parse_claude_response(body: &Value) -> AiResult<(String, Vec<WorkToolAction>)> {
    let blocks = body
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::ParseError("missing `content` array in Claude response".into()))?;

    let mut texts = Vec::new();
    let mut actions = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = block.get("text").and_then(Value::as_str) {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        texts.push(trimmed.to_string());
                    }
                }
            }
            Some("tool_use") => {
                if let Some(name) = block.get("name").and_then(Value::as_str)
                    && let Some(input) = block.get("input")
                    && let Some(action) = parse_tool_call(name, input)
                {
                    actions.push(action);
                }
            }
            _ => {}
        }
    }
    Ok((texts.join("\n\n"), actions))
}

fn normalize_role(role: &str) -> &'static str {
    if role.eq_ignore_ascii_case("assistant") {
        "assistant"
    } else {
        "user"
    }
}

fn validate_endpoint(endpoint: &str) -> AiResult<()> {
    let lower = endpoint.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Ok(())
    } else {
        Err(AiError::InvalidEndpoint(endpoint.to_string()))
    }
}

fn looks_openai_compatible(endpoint: &str) -> bool {
    let lower = endpoint.trim_end_matches('/').to_ascii_lowercase();
    lower.ends_with("/v1") || lower.ends_with("/chat/completions")
}

fn truncate_err(raw: &str) -> String {
    let clean = raw.trim();
    if clean.chars().count() > 280 {
        let short: String = clean.chars().take(280).collect();
        format!("{short}...")
    } else {
        clean.to_string()
    }
}

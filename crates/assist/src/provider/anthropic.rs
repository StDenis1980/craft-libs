//! Anthropic Messages API (`POST /v1/messages`) with tool use and streaming, over raw HTTP.
//!
//! Raw HTTP rather than an SDK: the crate is synchronous (no async runtime in the apps' engine
//! layer), speaks two providers through one transport, and keeps the dependency tree of craft-ai.

use std::sync::Arc;

use craft_ai_core::SecretString;
use serde_json::{Map, Value, json};

use super::sse::SseReader;
use super::{Cancel, ChatProvider, Check, Header, Transport, join_url, map_transport};
use crate::error::{AssistError, ErrorKind};
use crate::message::{ChatReply, ChatRequest, Delta, Message, Part, Role, Stop, ToolCall, Usage};

/// API version header sent with every request.
pub const API_VERSION: &str = "2026-10-21";
/// The default API root.
pub const ENDPOINT: &str = "https://api.anthropic.com/v1";
/// Output limit when the request names none (the API requires one).
pub const DEFAULT_MAX_TOKENS: u32 = 16_000;
const PROVIDER: &str = "anthropic";

/// An Anthropic Messages endpoint.
pub struct Anthropic {
    /// API root, such as `https://api.anthropic.com/v1`.
    pub endpoint: String,
    /// The API key, sent as `x-api-key`.
    pub key: SecretString,
    /// Model id, such as `claude-opus-5-6`.
    pub model: String,
    /// Ask for a streamed answer.
    pub stream: bool,
    transport: Arc<dyn Transport>,
}

impl Anthropic {
    /// A provider over `transport`.
    pub fn new(endpoint: impl Into<String>, key: SecretString, model: impl Into<String>, transport: Arc<dyn Transport>) -> Self {
        Self { endpoint: endpoint.into(), key, model: model.into(), stream: true, transport }
    }

    fn headers(&self) -> Vec<Header> {
        vec![("x-api-key".into(), self.key.expose().to_string()), ("anthropic-version".into(), API_VERSION.into())]
    }
}

/// The request body for `request`.
pub fn request_body(model: &str, request: &ChatRequest, stream: bool) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    body.insert("max_tokens".into(), json!(request.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS)));
    if !request.system.is_empty() {
        body.insert("system".into(), json!(request.system));
    }
    let messages: Vec<Value> = request.messages.iter().filter_map(message_json).collect();
    body.insert("messages".into(), Value::Array(messages));
    if !request.tools.is_empty() {
        let tools: Vec<Value> =
            request.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.schema})).collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    if stream {
        body.insert("stream".into(), json!(true));
    }
    Value::Object(body)
}

fn message_json(m: &Message) -> Option<Value> {
    let role = match m.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let mut content = Vec::new();
    for p in &m.parts {
        match p {
            Part::Text { text } if !text.is_empty() => content.push(json!({"type": "text", "text": text})),
            Part::Text { .. } => {}
            Part::ToolCall(c) => {
                // The input must be an object; a malformed one was already answered with an error.
                let input = c.parsed_arguments().unwrap_or_else(|_| json!({}));
                content.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": input}));
            }
            Part::ToolResult { id, content: text, is_error, .. } => {
                content.push(json!({"type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error}));
            }
            Part::Opaque { provider, block } if provider == PROVIDER => content.push(block.clone()),
            Part::Opaque { .. } => {}
        }
    }
    if content.is_empty() { None } else { Some(json!({"role": role, "content": content})) }
}

#[derive(Debug)]
enum Block {
    Text(String),
    Tool {
        id: String,
        name: String,
        json: String,
    },
    /// Thinking or redacted thinking, kept whole so it goes back unchanged.
    Keep(Value),
}

/// Builds a reply out of a streamed answer, event by event.
#[derive(Debug, Default)]
pub struct StreamState {
    blocks: Vec<Block>,
    stop: Option<String>,
    refusal: Option<String>,
    usage: Usage,
    error: Option<(String, String)>,
}

impl StreamState {
    /// Folds one event in. Returns false when the stream is over.
    pub fn event(&mut self, data: &str, on_delta: &mut dyn FnMut(Delta)) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return true;
        };
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                if let Some(u) = v.pointer("/message/usage") {
                    self.usage.input_tokens = input_tokens(u);
                }
            }
            "content_block_start" => self.block_start(&v, on_delta),
            "content_block_delta" => self.block_delta(&v, on_delta),
            "message_delta" => {
                if let Some(s) = v.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop = Some(s.to_string());
                }
                if let Some(e) = v.pointer("/delta/stop_details/explanation").and_then(Value::as_str) {
                    self.refusal = Some(e.to_string());
                }
                if let Some(o) = v.pointer("/usage/output_tokens").and_then(Value::as_u64) {
                    self.usage.output_tokens = o;
                }
            }
            "message_stop" => return false,
            "error" => {
                let kind = v.pointer("/error/type").and_then(Value::as_str).unwrap_or("error").to_string();
                let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("").to_string();
                self.error = Some((kind, msg));
                return false;
            }
            _ => {}
        }
        true
    }

    fn block_start(&mut self, v: &Value, on_delta: &mut dyn FnMut(Delta)) {
        let Some(b) = v.get("content_block") else {
            return;
        };
        let block = match b.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => Block::Text(b.get("text").and_then(Value::as_str).unwrap_or("").to_string()),
            "tool_use" => {
                let name = b.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                on_delta(Delta::ToolStarted(name.clone()));
                Block::Tool { id: b.get("id").and_then(Value::as_str).unwrap_or("").to_string(), name, json: String::new() }
            }
            _ => Block::Keep(b.clone()),
        };
        self.blocks.push(block);
    }

    fn block_delta(&mut self, v: &Value, on_delta: &mut dyn FnMut(Delta)) {
        let index = v.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
        let at = index.filter(|i| *i < self.blocks.len()).unwrap_or(self.blocks.len().saturating_sub(1));
        let Some(block) = self.blocks.get_mut(at) else {
            return;
        };
        let Some(d) = v.get("delta") else {
            return;
        };
        let piece = |key: &str| d.get(key).and_then(Value::as_str).unwrap_or("");
        match (block, d.get("type").and_then(Value::as_str).unwrap_or("")) {
            (Block::Text(t), "text_delta") => {
                t.push_str(piece("text"));
                on_delta(Delta::Text(piece("text").to_string()));
            }
            (Block::Tool { json, .. }, "input_json_delta") => json.push_str(piece("partial_json")),
            (Block::Keep(b), "thinking_delta") => append_field(b, "thinking", piece("thinking")),
            (Block::Keep(b), "signature_delta") => append_field(b, "signature", piece("signature")),
            _ => {}
        }
    }

    /// The finished reply.
    pub fn finish(self) -> Result<ChatReply, AssistError> {
        if let Some((kind, msg)) = self.error {
            let k = match kind.as_str() {
                "authentication_error" | "permission_error" => ErrorKind::Auth,
                "not_found_error" => ErrorKind::NotFound,
                "rate_limit_error" | "billing_error" => ErrorKind::RateLimited,
                "overloaded_error" | "api_error" => ErrorKind::Unavailable,
                _ => ErrorKind::BadRequest,
            };
            return Err(AssistError::new(k, msg));
        }
        let parts = self
            .blocks
            .into_iter()
            .filter_map(|b| match b {
                Block::Text(text) if text.is_empty() => None,
                Block::Text(text) => Some(Part::Text { text }),
                Block::Tool { id, name, json } => Some(Part::ToolCall(ToolCall { id, name, arguments: json })),
                Block::Keep(block) => Some(Part::Opaque { provider: PROVIDER.into(), block }),
            })
            .collect();
        Ok(reply(parts, self.stop.as_deref(), self.refusal, self.usage))
    }
}

fn append_field(block: &mut Value, key: &str, piece: &str) {
    if let Some(obj) = block.as_object_mut() {
        let current = obj.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        obj.insert(key.to_string(), Value::String(current + piece));
    }
}

fn input_tokens(u: &Value) -> u64 {
    ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]
        .iter()
        .filter_map(|k| u.get(*k).and_then(Value::as_u64))
        .fold(0u64, u64::saturating_add)
}

fn reply(parts: Vec<Part>, stop: Option<&str>, refusal: Option<String>, usage: Usage) -> ChatReply {
    let has_calls = parts.iter().any(|p| matches!(p, Part::ToolCall(_)));
    let stop = match stop {
        Some("tool_use") => Stop::ToolUse,
        Some("end_turn") | Some("stop_sequence") | None => {
            if has_calls {
                Stop::ToolUse
            } else {
                Stop::EndTurn
            }
        }
        Some("max_tokens") => Stop::Length,
        Some("refusal") => Stop::Refused(refusal.unwrap_or_default()),
        Some(other) => Stop::Other(other.to_string()),
    };
    ChatReply { message: Message { role: Role::Assistant, parts }, stop, usage }
}

/// Reads a non-streamed answer.
pub fn parse_reply(v: &Value) -> Result<ChatReply, AssistError> {
    let content = v.get("content").and_then(Value::as_array).ok_or_else(|| AssistError::new(ErrorKind::BadResponse, "no content in the answer"))?;
    let parts = content
        .iter()
        .filter_map(|b| match b.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => b.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()).map(Part::text),
            "tool_use" => Some(Part::ToolCall(ToolCall {
                id: b.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                name: b.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                arguments: b.get("input").map(Value::to_string).unwrap_or_default(),
            })),
            _ => Some(Part::Opaque { provider: PROVIDER.into(), block: b.clone() }),
        })
        .collect();
    let usage = v
        .get("usage")
        .map(|u| Usage { input_tokens: input_tokens(u), output_tokens: u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) })
        .unwrap_or_default();
    let refusal = v.pointer("/stop_details/explanation").and_then(Value::as_str).map(str::to_string);
    Ok(reply(parts, v.get("stop_reason").and_then(Value::as_str), refusal, usage))
}

impl ChatProvider for Anthropic {
    fn label(&self) -> String {
        format!("Anthropic · {}", self.model)
    }

    fn is_local(&self) -> bool {
        crate::settings::is_loopback(&self.endpoint)
    }

    fn chat(&self, request: &ChatRequest, on_delta: &mut dyn FnMut(Delta), cancel: &Cancel) -> Result<ChatReply, AssistError> {
        if self.key.is_empty() {
            return Err(AssistError::new(ErrorKind::MissingKey, ""));
        }
        if self.model.trim().is_empty() {
            return Err(AssistError::new(ErrorKind::NotConfigured, "the connection has no model"));
        }
        let url = join_url(&self.endpoint, "messages");
        let body = request_body(&self.model, request, self.stream);
        let secrets = [&self.key];
        if !self.stream {
            let v = self.transport.post_json(&url, &self.headers(), &body).map_err(|e| map_transport(e, &secrets))?;
            return parse_reply(&v);
        }
        let mut sse = SseReader::default();
        let mut state = StreamState::default();
        let mut stopped = false;
        let mut on_line = |line: &str| {
            if cancel.is_stopped() {
                stopped = true;
                return false;
            }
            match sse.line(line) {
                Some(ev) => state.event(&ev.data, on_delta),
                None => true,
            }
        };
        self.transport.post_lines(&url, &self.headers(), &body, &mut on_line).map_err(|e| map_transport(e, &secrets))?;
        if stopped || cancel.is_stopped() {
            return Err(AssistError::cancelled());
        }
        state.finish()
    }

    fn check(&self) -> Result<Check, AssistError> {
        if self.key.is_empty() {
            return Err(AssistError::new(ErrorKind::MissingKey, ""));
        }
        let v = self.transport.get_json(&join_url(&self.endpoint, "models"), &self.headers()).map_err(|e| map_transport(e, &[&self.key]))?;
        Ok(Check { models: super::openai::model_ids(&v) })
    }
}

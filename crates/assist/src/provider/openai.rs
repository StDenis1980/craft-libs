//! OpenAI-compatible `/chat/completions` with tool calls: OpenAI, Mistral, OpenRouter, Google's
//! OpenAI-compatible endpoint, Ollama, LM Studio and any server that speaks the same format.

use std::sync::Arc;

use craft_ai_core::SecretString;
use serde_json::{Map, Value, json};

use super::sse::SseReader;
use super::{Cancel, ChatProvider, Check, Header, Transport, join_url, map_transport};
use crate::error::{AssistError, ErrorKind};
use crate::message::{ChatReply, ChatRequest, Delta, Message, Part, Role, Stop, ToolCall, Usage};

/// An OpenAI-compatible chat endpoint.
pub struct OpenAiCompat {
    /// API root, such as `https://api.mistral.ai/v1`.
    pub endpoint: String,
    /// Bearer key; `None` for open local servers.
    pub key: Option<SecretString>,
    /// Model id sent with every request.
    pub model: String,
    /// Name shown in the status chip.
    pub name: String,
    /// Ask for a streamed answer. Off for servers that cannot stream tool calls.
    pub stream: bool,
    /// True when the endpoint is loopback.
    pub local: bool,
    transport: Arc<dyn Transport>,
}

impl OpenAiCompat {
    /// A provider over `transport`.
    pub fn new(endpoint: impl Into<String>, key: Option<SecretString>, model: impl Into<String>, transport: Arc<dyn Transport>) -> Self {
        let endpoint = endpoint.into();
        let local = crate::settings::is_loopback(&endpoint);
        Self { name: "OpenAI-compatible".into(), endpoint, key, model: model.into(), stream: true, local, transport }
    }

    fn headers(&self) -> Vec<Header> {
        let mut h = Vec::new();
        if let Some(k) = self.key.as_ref().filter(|k| !k.is_empty()) {
            h.push(("Authorization".to_string(), format!("Bearer {}", k.expose())));
        }
        h
    }

    fn secrets(&self) -> Vec<&SecretString> {
        self.key.iter().collect()
    }
}

/// The request body for `request`.
pub fn request_body(model: &str, request: &ChatRequest, stream: bool) -> Value {
    let mut messages = Vec::new();
    if !request.system.is_empty() {
        messages.push(json!({"role": "system", "content": request.system}));
    }
    for m in &request.messages {
        push_message(&mut messages, m);
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    body.insert("messages".into(), Value::Array(messages));
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.schema}}))
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    if let Some(max) = request.max_tokens {
        body.insert("max_tokens".into(), json!(max));
    }
    if stream {
        body.insert("stream".into(), json!(true));
    }
    Value::Object(body)
}

fn push_message(out: &mut Vec<Value>, m: &Message) {
    match m.role {
        Role::Assistant => {
            let text = m.text();
            let calls: Vec<Value> = m
                .tool_calls()
                .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": if c.arguments.trim().is_empty() { "{}" } else { c.arguments.as_str() }}}))
                .collect();
            let mut msg = Map::new();
            msg.insert("role".into(), json!("assistant"));
            msg.insert("content".into(), if text.is_empty() && !calls.is_empty() { Value::Null } else { json!(text) });
            if !calls.is_empty() {
                msg.insert("tool_calls".into(), Value::Array(calls));
            }
            out.push(Value::Object(msg));
        }
        Role::User => {
            // Tool results become `tool` messages, in order, before any user text.
            let mut text = String::new();
            for p in &m.parts {
                match p {
                    Part::ToolResult { id, name, content, is_error } => {
                        let content = if *is_error { format!("Error: {content}") } else { content.clone() };
                        out.push(json!({"role": "tool", "tool_call_id": id, "name": name, "content": content}));
                    }
                    Part::Text { text: t } => text.push_str(t),
                    Part::ToolCall(_) | Part::Opaque { .. } => {}
                }
            }
            if !text.is_empty() {
                out.push(json!({"role": "user", "content": text}));
            }
        }
    }
}

/// Builds a reply out of a streamed answer, chunk by chunk.
#[derive(Debug, Default)]
pub struct StreamState {
    text: String,
    calls: Vec<ToolCall>,
    finish: Option<String>,
    usage: Usage,
    error: Option<String>,
}

impl StreamState {
    /// Folds one `data:` payload in. Returns false at `[DONE]`.
    pub fn chunk(&mut self, data: &str, on_delta: &mut dyn FnMut(Delta)) -> bool {
        let data = data.trim();
        if data == "[DONE]" {
            return false;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return true;
        };
        if let Some(m) = super::provider_message(data).filter(|_| v.get("error").is_some()) {
            self.error = Some(m);
            return false;
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            self.usage = usage_of(u);
        }
        let Some(choice) = v.pointer("/choices/0") else {
            return true;
        };
        if let Some(f) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = Some(f.to_string());
        }
        let Some(delta) = choice.get("delta") else {
            return true;
        };
        if let Some(t) = delta.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            on_delta(Delta::Text(t.to_string()));
        }
        for tc in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            self.call_delta(tc, on_delta);
        }
        true
    }

    fn call_delta(&mut self, tc: &Value, on_delta: &mut dyn FnMut(Delta)) {
        let id = tc.get("id").and_then(Value::as_str).filter(|i| !i.is_empty());
        let at = match tc.get("index").and_then(Value::as_u64) {
            // Servers that send an index say which call a piece belongs to.
            Some(i) => usize::try_from(i).unwrap_or(usize::MAX).min(self.calls.len()),
            // Without one, a new id starts a call and anything else continues the last.
            None => match (id, self.calls.last()) {
                (Some(id), Some(last)) if last.id == id || last.id.is_empty() => self.calls.len() - 1,
                (None, Some(_)) => self.calls.len() - 1,
                _ => self.calls.len(),
            },
        };
        if at == self.calls.len() {
            self.calls.push(ToolCall { id: String::new(), name: String::new(), arguments: String::new() });
        }
        let Some(call) = self.calls.get_mut(at) else {
            return;
        };
        if let Some(id) = id {
            call.id = id.to_string();
        }
        if let Some(name) = tc.pointer("/function/name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            // The name comes whole in the first piece; a server that repeats it is not doubled.
            if call.name.is_empty() {
                call.name = name.to_string();
                on_delta(Delta::ToolStarted(name.to_string()));
            }
        }
        if let Some(args) = tc.pointer("/function/arguments").and_then(Value::as_str) {
            call.arguments.push_str(args);
        }
    }

    /// The finished reply.
    pub fn finish(self) -> Result<ChatReply, AssistError> {
        if let Some(e) = self.error {
            let kind = if super::mentions_tools_unsupported(&e) { ErrorKind::ToolsUnsupported } else { ErrorKind::BadRequest };
            return Err(AssistError::new(kind, e));
        }
        Ok(assemble(self.text, self.calls, self.finish.as_deref(), self.usage))
    }
}

fn assemble(text: String, calls: Vec<ToolCall>, finish: Option<&str>, usage: Usage) -> ChatReply {
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(Part::Text { text });
    }
    let has_calls = !calls.is_empty();
    for (i, mut c) in calls.into_iter().enumerate() {
        if c.id.is_empty() {
            c.id = format!("call_{i}");
        }
        parts.push(Part::ToolCall(c));
    }
    let stop = match finish {
        _ if has_calls => Stop::ToolUse,
        Some("stop") | None => Stop::EndTurn,
        Some("length") => Stop::Length,
        Some("content_filter") => Stop::Refused(String::new()),
        Some(other) => Stop::Other(other.to_string()),
    };
    ChatReply { message: Message { role: Role::Assistant, parts }, stop, usage }
}

fn usage_of(u: &Value) -> Usage {
    Usage {
        input_tokens: u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0),
        output_tokens: u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0),
    }
}

/// Reads a non-streamed answer.
pub fn parse_reply(v: &Value) -> Result<ChatReply, AssistError> {
    let msg = v.pointer("/choices/0/message").ok_or_else(|| AssistError::new(ErrorKind::BadResponse, "no choices[0].message"))?;
    let text = msg.get("content").and_then(Value::as_str).unwrap_or("").to_string();
    let calls = msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| ToolCall {
            id: c.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            name: c.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string(),
            arguments: match c.pointer("/function/arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            },
        })
        .collect();
    let finish = v.pointer("/choices/0/finish_reason").and_then(Value::as_str);
    Ok(assemble(text, calls, finish, v.get("usage").map(usage_of).unwrap_or_default()))
}

impl ChatProvider for OpenAiCompat {
    fn label(&self) -> String {
        if self.model.is_empty() { self.name.clone() } else { format!("{} · {}", self.name, self.model) }
    }

    fn is_local(&self) -> bool {
        self.local
    }

    fn chat(&self, request: &ChatRequest, on_delta: &mut dyn FnMut(Delta), cancel: &Cancel) -> Result<ChatReply, AssistError> {
        if self.endpoint.trim().is_empty() || self.model.trim().is_empty() {
            return Err(AssistError::new(ErrorKind::NotConfigured, "the connection has no address or model"));
        }
        let url = join_url(&self.endpoint, "chat/completions");
        let body = request_body(&self.model, request, self.stream);
        let secrets = self.secrets();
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
                Some(ev) => state.chunk(&ev.data, on_delta),
                None => true,
            }
        };
        self.transport.post_lines(&url, &self.headers(), &body, &mut on_line).map_err(|e| map_transport(e, &secrets))?;
        if stopped || cancel.is_stopped() {
            return Err(AssistError::cancelled());
        }
        if let Some(ev) = sse.flush() {
            state.chunk(&ev.data, &mut |_| {});
        }
        state.finish()
    }

    fn check(&self) -> Result<Check, AssistError> {
        if self.endpoint.trim().is_empty() {
            return Err(AssistError::new(ErrorKind::NotConfigured, "the connection has no address"));
        }
        let v = self.transport.get_json(&join_url(&self.endpoint, "models"), &self.headers()).map_err(|e| map_transport(e, &self.secrets()))?;
        Ok(Check { models: model_ids(&v) })
    }
}

/// The `data[].id` (or `models[].name`, as Ollama's native list) of a model listing.
pub(crate) fn model_ids(v: &Value) -> Vec<String> {
    let list = v.get("data").or_else(|| v.get("models")).and_then(Value::as_array);
    let mut ids: Vec<String> =
        list.into_iter().flatten().filter_map(|m| m.get("id").or_else(|| m.get("name")).and_then(Value::as_str).map(str::to_string)).collect();
    ids.sort();
    ids.dedup();
    ids
}

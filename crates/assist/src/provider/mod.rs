//! Chat providers: one trait, two wire formats (OpenAI-compatible chat completions and Anthropic
//! Messages), a scripted provider for tests, and the HTTP transport they share.
//!
//! The adapters are pure over a [`Transport`], so their request building and stream parsing are
//! tested without a network; [`http::UreqTransport`] is the real one on native targets.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::error::{AssistError, ErrorKind, clip};
use crate::message::{ChatReply, ChatRequest, Delta};

pub mod anthropic;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
pub mod openai;
pub mod scripted;
pub mod sse;

/// A stop request shared between the UI and a running provider call.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A fresh, unset flag.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the run to stop.
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether a stop was asked for.
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What a connection check learned. Never sends document text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Check {
    /// Model ids the endpoint lists (may be empty when it lists none).
    pub models: Vec<String>,
}

/// An AI chat backend that can call tools.
pub trait ChatProvider: Send + Sync {
    /// Short label for the status chip, such as "Mistral · mistral-large-latest".
    fn label(&self) -> String;
    /// True when the text stays on this machine (a loopback server).
    fn is_local(&self) -> bool;
    /// One model turn. Streams text through `on_delta` when the provider streams, returns the
    /// whole assistant message. Stops early with [`ErrorKind::Cancelled`] once `cancel` is set.
    fn chat(&self, request: &ChatRequest, on_delta: &mut dyn FnMut(Delta), cancel: &Cancel) -> Result<ChatReply, AssistError>;
    /// A handshake that lists models. Sends no document text.
    fn check(&self) -> Result<Check, AssistError>;
}

/// An HTTP header, name and value.
pub type Header = (String, String);

/// The HTTP the adapters need. Implementations map transport failures to [`ErrorKind::Network`]
/// and return HTTP error statuses as [`HttpError`] so the adapter can read the provider's message.
pub trait Transport: Send + Sync {
    /// POST `body` as JSON and return the JSON answer.
    fn post_json(&self, url: &str, headers: &[Header], body: &Value) -> Result<Value, TransportError>;
    /// POST `body` as JSON and feed the answer's lines to `on_line` as they arrive, without the
    /// line ending. `on_line` returns false to stop reading.
    fn post_lines(&self, url: &str, headers: &[Header], body: &Value, on_line: &mut dyn FnMut(&str) -> bool) -> Result<(), TransportError>;
    /// GET and return the JSON answer.
    fn get_json(&self, url: &str, headers: &[Header]) -> Result<Value, TransportError>;
}

/// An HTTP error status with the body the server sent (cut to a few kilobytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError {
    /// The status code.
    pub status: u16,
    /// The response body as text.
    pub body: String,
}

/// Why a transport call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// The server answered with an error status.
    Status(HttpError),
    /// The request never got an answer (DNS, TLS, timeout, reset).
    Network(String),
    /// The answer was not the JSON expected.
    Body(String),
}

/// Maps a transport failure to an [`AssistError`], reading the provider's own error message out
/// of an error body. `secrets` are scrubbed from every message.
pub(crate) fn map_transport(err: TransportError, secrets: &[&craft_ai_core::SecretString]) -> AssistError {
    let scrub = |s: &str| craft_ai_core::secret::redact(s, secrets);
    match err {
        TransportError::Network(m) => AssistError::new(ErrorKind::Network, scrub(&m)),
        TransportError::Body(m) => AssistError::new(ErrorKind::BadResponse, scrub(&m)),
        TransportError::Status(HttpError { status, body }) => {
            let detail = provider_message(&body).unwrap_or_else(|| clip(body.trim(), 300));
            let detail = scrub(&detail);
            let kind = match status {
                401 | 403 => ErrorKind::Auth,
                404 => ErrorKind::NotFound,
                402 | 429 => ErrorKind::RateLimited,
                400 | 422 if mentions_tools_unsupported(&detail) => ErrorKind::ToolsUnsupported,
                400..=499 => ErrorKind::BadRequest,
                _ => ErrorKind::Unavailable,
            };
            AssistError::new(kind, format!("(HTTP {status}) {detail}"))
        }
    }
}

/// The `error.message` (or `message`, or a string `error`) of a provider's JSON error body.
pub(crate) fn provider_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let m =
        v.pointer("/error/message").or_else(|| v.get("message")).or_else(|| v.get("error").filter(|e| e.is_string())).or_else(|| v.get("detail"))?;
    let text = match m {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    Some(clip(text.trim(), 300))
}

/// Whether a provider's error says the model cannot use tools.
pub(crate) fn mentions_tools_unsupported(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    (m.contains("tool") || m.contains("function"))
        && (m.contains("not support") || m.contains("unsupported") || m.contains("does not support") || m.contains("not available"))
}

/// Joins a base URL and a path with one slash.
pub(crate) fn join_url(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim().trim_end_matches('/'), path.trim_start_matches('/'))
}

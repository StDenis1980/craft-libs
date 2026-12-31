//! The app-facing entry point: settings, keys and transport together, with the checks every
//! request passes before anything leaves the machine.

use std::sync::Arc;

use crate::tools::Tools;
use serde_json::json;

use crate::agent::{AppInfo, Ask, Limits, Run, RunConfig};
use crate::error::{AssistError, ErrorKind};
use crate::message::{ChatRequest, Message, ToolSpec, Usage};
use crate::provider::{Cancel, ChatProvider, Check, Transport};
use crate::settings::{AssistSettings, ConnectionConfig, KeyStore, ToolSupport, current_month};
use crate::tools::Policy;

/// The assistant of one app process.
pub struct Assistant {
    /// The settings; the app saves them after changing them.
    pub settings: AssistSettings,
    keys: Arc<dyn KeyStore>,
    transport: Arc<dyn Transport>,
}

impl Assistant {
    /// An assistant over `settings`, keys from `keys`, HTTP through `transport`.
    pub fn new(settings: AssistSettings, keys: Arc<dyn KeyStore>, transport: Arc<dyn Transport>) -> Self {
        Self { settings, keys, transport }
    }

    /// An assistant with the real HTTPS transport.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_https(settings: AssistSettings, keys: Arc<dyn KeyStore>) -> Self {
        Self::new(settings, keys, Arc::new(crate::provider::http::UreqTransport::new()))
    }

    /// The key store, for the settings page.
    pub fn keys(&self) -> &dyn KeyStore {
        self.keys.as_ref()
    }

    /// The connection a request would use, after every check that needs no network: the
    /// assistant is on, a connection is chosen and valid, the person agreed to send text to it,
    /// and the monthly limit is not reached.
    pub fn ready(&self) -> Result<&ConnectionConfig, AssistError> {
        if !self.settings.enabled {
            return Err(AssistError::new(ErrorKind::NotConfigured, "turn the assistant on in Settings › AI"));
        }
        let conn = self.settings.active_connection().ok_or_else(|| AssistError::new(ErrorKind::NotConfigured, "choose a connection"))?;
        conn.validate()?;
        if self.settings.needs_consent(conn) {
            return Err(AssistError::new(ErrorKind::ConsentNeeded, conn.label.clone()));
        }
        if self.settings.over_limit(&current_month()) {
            return Err(AssistError::new(ErrorKind::Limit, "the monthly limit set in Settings › AI is reached"));
        }
        Ok(conn)
    }

    /// The provider for `conn`, with its key from the store.
    pub fn provider_for(&self, conn: &ConnectionConfig) -> Result<Arc<dyn ChatProvider>, AssistError> {
        let key = if conn.needs_key { self.keys.get(&conn.id)? } else { None };
        conn.provider(key, Arc::clone(&self.transport))
    }

    /// Starts a request on the active connection. The draft is the copy of the document the
    /// tools will run on (see [`crate::workspace::Workspace::draft`]).
    pub fn start(&self, app: AppInfo, policy: Policy, ask: &Ask, draft: &mut dyn Tools) -> Result<Run, AssistError> {
        let conn = self.ready()?;
        let provider = self.provider_for(conn)?;
        let config = RunConfig { provider, app, policy, limits: Limits::default(), text_only: conn.tools == ToolSupport::No };
        Ok(Run::new(config, ask, draft))
    }

    /// Adds a run's tokens to this month's ledger. The app saves the settings afterwards.
    pub fn record_usage(&mut self, usage: Usage) {
        self.settings.ledger.add(&current_month(), usage);
    }

    /// Lists the models of `conn`. Sends no document text.
    pub fn check(&self, conn: &ConnectionConfig) -> Result<Check, AssistError> {
        self.provider_for(conn)?.check()
    }

    /// A connection check that can run on another thread: it lists the models, takes the first
    /// one when `conn` names none, and asks that model to call a trivial tool. Sends one short
    /// fixed prompt and no document text.
    pub fn checker(&self, conn: &ConnectionConfig) -> Result<Checker, AssistError> {
        let key = if conn.needs_key { self.keys.get(&conn.id)? } else { None };
        let mut listing = conn.clone();
        if listing.model.trim().is_empty() {
            // Listing models needs no model; any name builds the provider.
            listing.model = "-".into();
        }
        listing.provider(key.clone(), Arc::clone(&self.transport))?;
        Ok(Checker { conn: conn.clone(), key, transport: Arc::clone(&self.transport) })
    }

    /// Asks the model of `conn` to call a trivial tool, to learn whether it can use the app's
    /// commands. Sends one short fixed prompt and no document text; it costs a few tokens.
    pub fn probe_tools(&self, conn: &ConnectionConfig) -> Result<bool, AssistError> {
        let provider = self.provider_for(conn)?;
        probe_tools(provider.as_ref())
    }
}

/// A connection check, made by [`Assistant::checker`], ready to run off the UI thread.
pub struct Checker {
    conn: ConnectionConfig,
    key: Option<craft_ai_core::SecretString>,
    transport: Arc<dyn Transport>,
}

/// What a connection check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// Model ids the endpoint lists.
    pub models: Vec<String>,
    /// The model checked: the connection's, or the first listed when it named none.
    pub model: String,
    /// Whether that model calls tools; `None` when there was no model to ask.
    pub tools: Option<bool>,
}

impl Checker {
    /// Runs the check. Blocks for two requests.
    pub fn run(self) -> Result<CheckReport, AssistError> {
        let mut conn = self.conn;
        let named = !conn.model.trim().is_empty();
        let listing = if named { conn.clone() } else { ConnectionConfig { model: "-".into(), ..conn.clone() } };
        let models = listing.provider(self.key.clone(), Arc::clone(&self.transport))?.check()?.models;
        if !named {
            conn.model = models.first().cloned().unwrap_or_default();
        }
        if conn.model.trim().is_empty() {
            return Ok(CheckReport { models, model: String::new(), tools: None });
        }
        let provider = conn.provider(self.key, self.transport)?;
        let tools = probe_tools(provider.as_ref())?;
        Ok(CheckReport { models, model: conn.model, tools: Some(tools) })
    }
}

/// Whether `provider`'s model calls a trivial `ping` tool when asked to. The answer is capped at
/// 256 tokens: a tool call needs a few dozen, and a slow local model that rambles instead would
/// otherwise keep the check (and the settings page's spinner) running for minutes.
pub fn probe_tools(provider: &dyn ChatProvider) -> Result<bool, AssistError> {
    let request = ChatRequest {
        system: "You are testing whether you can call tools. Call the tool when asked.".into(),
        messages: vec![Message::user("Call the ping tool once, with no arguments.")],
        tools: vec![ToolSpec {
            name: "ping".into(),
            description: "Answers pong. Call it when asked to ping.".into(),
            schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        }],
        max_tokens: Some(256),
    };
    match provider.chat(&request, &mut |_| {}, &Cancel::new()) {
        Ok(reply) => Ok(reply.message.tool_calls().any(|c| c.name == "ping")),
        Err(e) if e.kind == ErrorKind::ToolsUnsupported => Ok(false),
        Err(e) => Err(e),
    }
}

//! The app-facing entry point: settings, keys and transport together, with the checks every
//! request passes before anything leaves the machine.

use std::sync::Arc;

use craft_mcp_server::Tools;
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

    /// Asks the model of `conn` to call a trivial tool, to learn whether it can use the app's
    /// commands. Sends one short fixed prompt and no document text; it costs a few tokens.
    pub fn probe_tools(&self, conn: &ConnectionConfig) -> Result<bool, AssistError> {
        let provider = self.provider_for(conn)?;
        probe_tools(provider.as_ref())
    }
}

/// Whether `provider`'s model calls a trivial `ping` tool when asked to.
pub fn probe_tools(provider: &dyn ChatProvider) -> Result<bool, AssistError> {
    let request = ChatRequest {
        system: "You are testing whether you can call tools. Call the tool when asked.".into(),
        messages: vec![Message::user("Call the ping tool once, with no arguments.")],
        tools: vec![ToolSpec {
            name: "ping".into(),
            description: "Answers pong. Call it when asked to ping.".into(),
            schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        }],
        max_tokens: Some(1024),
    };
    match provider.chat(&request, &mut |_| {}, &Cancel::new()) {
        Ok(reply) => Ok(reply.message.tool_calls().any(|c| c.name == "ping")),
        Err(e) if e.kind == ErrorKind::ToolsUnsupported => Ok(false),
        Err(e) => Err(e),
    }
}

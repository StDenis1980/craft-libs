//! The assistant's settings, shared by every app: connections, the chosen one, consent per
//! provider, the monthly usage ledger, and where API keys live.
//!
//! Settings are one JSON file in the suite's config folder, so a connection set up in one app
//! works in all of them. Keys are never in it: a connection names its key by id, and a
//! [`KeyStore`] (the OS keychain in the apps) holds the value.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_ai_core::SecretString;
use craft_ai_core::endpoint::Endpoint;
use serde::{Deserialize, Serialize};

use crate::error::{AssistError, ErrorKind};
use crate::message::Usage;
use crate::provider::{ChatProvider, Transport};

/// Which wire format a connection speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKind {
    /// `/chat/completions` with tools: OpenAI, Mistral, OpenRouter, Google, Ollama, LM Studio….
    OpenAiCompatible,
    /// Anthropic Messages.
    Anthropic,
}

/// Whether the model may be given tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSupport {
    /// Not checked yet: try with tools, fall back to text only if the provider says it cannot.
    #[default]
    Unknown,
    /// The check showed the model calls tools.
    Yes,
    /// Text only.
    No,
}

/// A saved connection. Holds no secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    /// Stable id; also names the key in the key store.
    pub id: String,
    /// Name shown to the person.
    pub label: String,
    /// Wire format.
    pub kind: ApiKind,
    /// API root, such as `https://api.mistral.ai/v1`.
    pub endpoint: String,
    /// Model id.
    pub model: String,
    /// Whether a key is needed.
    pub needs_key: bool,
    /// Whether the model calls tools.
    #[serde(default)]
    pub tools: ToolSupport,
    /// Ask for streamed answers. Off for servers that cannot stream tool calls.
    #[serde(default = "yes")]
    pub stream: bool,
}

fn yes() -> bool {
    true
}

/// True when `endpoint` is a loopback address, so text stays on this machine. Anything that does
/// not parse counts as remote.
pub fn is_loopback(endpoint: &str) -> bool {
    Endpoint::parse(endpoint.trim()).is_ok_and(|e| e.is_loopback())
}

impl ConnectionConfig {
    /// True when the text stays on this machine.
    pub fn is_local(&self) -> bool {
        is_loopback(&self.endpoint)
    }

    /// Checks the address: `https`, or plain `http` only to loopback.
    pub fn validate(&self) -> Result<(), AssistError> {
        Endpoint::parse(self.endpoint.trim()).map(drop).map_err(|e| AssistError::new(ErrorKind::NotConfigured, format!("address: {e}")))?;
        if self.model.trim().is_empty() {
            return Err(AssistError::new(ErrorKind::NotConfigured, "choose a model"));
        }
        Ok(())
    }

    /// `scheme://host[:port]`, which consent is bound to.
    pub fn fingerprint(&self) -> String {
        Endpoint::parse(self.endpoint.trim()).map(|e| e.fingerprint()).unwrap_or_else(|_| self.endpoint.trim().to_string())
    }

    /// Builds the provider for this connection with its key (if it needs one).
    pub fn provider(&self, key: Option<SecretString>, transport: Arc<dyn Transport>) -> Result<Arc<dyn ChatProvider>, AssistError> {
        self.validate()?;
        let key = key.filter(|k| !k.is_empty());
        if self.needs_key && key.is_none() {
            return Err(AssistError::new(ErrorKind::MissingKey, ""));
        }
        Ok(match self.kind {
            ApiKind::OpenAiCompatible => {
                let mut p = crate::provider::openai::OpenAiCompat::new(self.endpoint.trim(), key, self.model.trim(), transport);
                p.name = self.label.clone();
                p.stream = self.stream;
                Arc::new(p)
            }
            ApiKind::Anthropic => {
                let key = key.ok_or_else(|| AssistError::new(ErrorKind::MissingKey, ""))?;
                let mut p = crate::provider::anthropic::Anthropic::new(self.endpoint.trim(), key, self.model.trim(), transport);
                p.stream = self.stream;
                Arc::new(p)
            }
        })
    }
}

/// A connection template for the setup page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    /// Stable key.
    pub key: &'static str,
    /// Name shown.
    pub name: &'static str,
    /// Wire format.
    pub kind: ApiKind,
    /// API root.
    pub endpoint: &'static str,
    /// Whether it needs a key.
    pub needs_key: bool,
    /// Model ids to offer before the check lists the real ones. Empty: pick after the check.
    pub models: &'static [&'static str],
    /// Where the person gets a key, or the program to install.
    pub help_url: &'static str,
}

/// The presets, European provider first, local servers last.
pub const PRESETS: &[Preset] = &[
    Preset {
        key: "mistral",
        name: "Mistral",
        kind: ApiKind::OpenAiCompatible,
        endpoint: "https://api.mistral.ai/v1",
        needs_key: true,
        models: &["mistral-large-latest", "mistral-medium-latest", "mistral-small-latest"],
        help_url: "https://console.mistral.ai/api-keys",
    },
    Preset {
        key: "openai",
        name: "OpenAI",
        kind: ApiKind::OpenAiCompatible,
        endpoint: "https://api.openai.com/v1",
        needs_key: true,
        models: &[],
        help_url: "https://platform.openai.com/api-keys",
    },
    Preset {
        key: "anthropic",
        name: "Anthropic",
        kind: ApiKind::Anthropic,
        endpoint: crate::provider::anthropic::ENDPOINT,
        needs_key: true,
        models: &["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"],
        help_url: "https://platform.claude.com/settings/keys",
    },
    Preset {
        key: "google",
        name: "Google Gemini",
        kind: ApiKind::OpenAiCompatible,
        endpoint: "https://generativelanguage.googleapis.com/v1beta/openai",
        needs_key: true,
        models: &[],
        help_url: "https://aistudio.google.com/apikey",
    },
    Preset {
        key: "openrouter",
        name: "OpenRouter",
        kind: ApiKind::OpenAiCompatible,
        endpoint: "https://openrouter.ai/api/v1",
        needs_key: true,
        models: &[],
        help_url: "https://openrouter.ai/keys",
    },
    Preset {
        key: "ollama",
        name: "Ollama",
        kind: ApiKind::OpenAiCompatible,
        endpoint: "http://127.0.0.1:11434/v1",
        needs_key: false,
        models: &[],
        help_url: "https://ollama.com/download",
    },
    Preset {
        key: "lmstudio",
        name: "LM Studio",
        kind: ApiKind::OpenAiCompatible,
        endpoint: "http://127.0.0.1:1234/v1",
        needs_key: false,
        models: &[],
        help_url: "https://lmstudio.ai",
    },
];

impl Preset {
    /// A connection from this preset with a fresh id.
    pub fn connection(&self, id: impl Into<String>) -> ConnectionConfig {
        ConnectionConfig {
            id: id.into(),
            label: self.name.to_string(),
            kind: self.kind,
            endpoint: self.endpoint.to_string(),
            model: self.models.first().copied().unwrap_or("").to_string(),
            needs_key: self.needs_key,
            tools: ToolSupport::Unknown,
            stream: true,
        }
    }
}

/// Tokens used in one calendar month.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLedger {
    /// `YYYY-MM` of the counts.
    pub month: String,
    /// Tokens counted this month.
    pub usage: Usage,
}

impl UsageLedger {
    /// Adds `usage` for `month` (`YYYY-MM`), starting over when the month changed.
    pub fn add(&mut self, month: &str, usage: Usage) {
        if self.month != month {
            self.month = month.to_string();
            self.usage = Usage::default();
        }
        self.usage.add(usage);
    }

    /// Tokens used in `month`.
    pub fn used(&self, month: &str) -> u64 {
        if self.month == month { self.usage.total() } else { 0 }
    }
}

/// The current month as `YYYY-MM`, local time.
pub fn current_month() -> String {
    chrono::Local::now().format("%Y-%m").to_string()
}

/// Everything the assistant remembers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistSettings {
    /// File format version.
    pub version: u32,
    /// The person turned the built-in assistant on.
    #[serde(default)]
    pub enabled: bool,
    /// Id of the connection in use.
    #[serde(default)]
    pub active: Option<String>,
    /// Saved connections.
    #[serde(default)]
    pub connections: Vec<ConnectionConfig>,
    /// Consent per connection id: the endpoint fingerprint the person agreed to send text to.
    #[serde(default)]
    pub consents: BTreeMap<String, String>,
    /// Apply small edits (grammar, formatting) without the proposal bar; still one undo step.
    #[serde(default)]
    pub apply_small_edits: bool,
    /// Monthly token limit, `None` for no limit.
    #[serde(default)]
    pub monthly_token_limit: Option<u64>,
    /// Tokens used this month.
    #[serde(default)]
    pub ledger: UsageLedger,
}

impl Default for AssistSettings {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: false,
            active: None,
            connections: Vec::new(),
            consents: BTreeMap::new(),
            apply_small_edits: false,
            monthly_token_limit: None,
            ledger: UsageLedger::default(),
        }
    }
}

impl AssistSettings {
    /// The connection in use.
    pub fn active_connection(&self) -> Option<&ConnectionConfig> {
        let id = self.active.as_deref()?;
        self.connections.iter().find(|c| c.id == id)
    }

    /// Whether sending text over `conn` needs the person's agreement first: it is remote and the
    /// person has not agreed to this address.
    pub fn needs_consent(&self, conn: &ConnectionConfig) -> bool {
        !conn.is_local() && self.consents.get(&conn.id) != Some(&conn.fingerprint())
    }

    /// Records the person's agreement for `conn` at its current address.
    pub fn grant_consent(&mut self, conn: &ConnectionConfig) {
        self.consents.insert(conn.id.clone(), conn.fingerprint());
    }

    /// Forgets the agreement for connection `id`.
    pub fn revoke_consent(&mut self, id: &str) {
        self.consents.remove(id);
    }

    /// Whether this month's usage has reached the limit.
    pub fn over_limit(&self, month: &str) -> bool {
        self.monthly_token_limit.is_some_and(|limit| self.ledger.used(month) >= limit)
    }

    /// Removes connection `id`, its consent, and makes another one active if it was. The caller
    /// deletes its key from the key store.
    pub fn remove_connection(&mut self, id: &str) {
        self.connections.retain(|c| c.id != id);
        self.consents.remove(id);
        if self.active.as_deref() == Some(id) {
            self.active = self.connections.first().map(|c| c.id.clone());
        }
    }

    /// A connection id not in use yet, from `base`.
    pub fn new_id(&self, base: &str) -> String {
        let base: String = base.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let base = if base.is_empty() { "connection".to_string() } else { base };
        if !self.connections.iter().any(|c| c.id == base) {
            return base;
        }
        (2u32..).map(|n| format!("{base}-{n}")).find(|id| !self.connections.iter().any(|c| &c.id == id)).unwrap_or(base)
    }

    /// Reads settings from JSON. A file from a newer version, or one that does not parse, gives
    /// an error; the caller then keeps defaults and does not overwrite the file.
    pub fn from_json(text: &str) -> Result<Self, AssistError> {
        let s: Self = serde_json::from_str(text).map_err(|e| AssistError::new(ErrorKind::Store, format!("settings: {e}")))?;
        if s.version > 1 {
            return Err(AssistError::new(ErrorKind::Store, "settings were written by a newer version"));
        }
        Ok(s)
    }

    /// The settings as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }
}

/// Where API keys are kept.
pub trait KeyStore: Send + Sync {
    /// The key of connection `id`, if one is stored.
    fn get(&self, id: &str) -> Result<Option<SecretString>, AssistError>;
    /// Stores the key of connection `id`.
    fn set(&self, id: &str, key: &SecretString) -> Result<(), AssistError>;
    /// Deletes the key of connection `id`; deleting a missing key is not an error.
    fn delete(&self, id: &str) -> Result<(), AssistError>;
}

/// Keys in memory only, for tests and a CLI given a key on the command line.
#[derive(Default)]
pub struct MemoryKeys(std::sync::Mutex<BTreeMap<String, SecretString>>);

impl MemoryKeys {
    fn map(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, SecretString>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl KeyStore for MemoryKeys {
    fn get(&self, id: &str) -> Result<Option<SecretString>, AssistError> {
        Ok(self.map().get(id).cloned())
    }
    fn set(&self, id: &str, key: &SecretString) -> Result<(), AssistError> {
        self.map().insert(id.to_string(), key.clone());
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<(), AssistError> {
        self.map().remove(id);
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod files {
    use std::path::{Path, PathBuf};

    use super::{AssistError, AssistSettings, ErrorKind};

    /// The suite's shared settings file: `<config dir>/craft-assist/settings.json`.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("craft-assist").join("settings.json"))
    }

    impl AssistSettings {
        /// Reads settings from `path`; a missing file gives defaults.
        pub fn load(path: &Path) -> Result<Self, AssistError> {
            match std::fs::read_to_string(path) {
                Ok(text) => Self::from_json(&text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
                Err(e) => Err(AssistError::new(ErrorKind::Store, e.to_string())),
            }
        }

        /// Writes settings to `path` atomically, readable by the owner only.
        pub fn save(&self, path: &Path) -> Result<(), AssistError> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| AssistError::new(ErrorKind::Store, e.to_string()))?;
            }
            craft_atomic::WriteOptions::default()
                .with_new_file_permissions(craft_atomic::NewFilePermissions::Private)
                .atomic_write(path, self.to_json().as_bytes())
                .map_err(|e| AssistError::new(ErrorKind::Store, e.to_string()))
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use files::default_path;

/// Keys in the OS keychain: Windows Credential Manager, the macOS Keychain, the Secret Service.
#[cfg(all(feature = "keyring", not(target_arch = "wasm32")))]
pub struct OsKeyring {
    service: String,
}

#[cfg(all(feature = "keyring", not(target_arch = "wasm32")))]
impl OsKeyring {
    /// The suite's keychain service, `craft-assist`, shared by every app.
    pub fn new() -> Self {
        Self { service: "craft-assist".into() }
    }

    fn entry(&self, id: &str) -> Result<keyring::Entry, AssistError> {
        keyring::Entry::new(&self.service, id).map_err(|e| AssistError::new(ErrorKind::Store, format!("keychain: {e}")))
    }
}

#[cfg(all(feature = "keyring", not(target_arch = "wasm32")))]
impl Default for OsKeyring {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(feature = "keyring", not(target_arch = "wasm32")))]
impl KeyStore for OsKeyring {
    fn get(&self, id: &str) -> Result<Option<SecretString>, AssistError> {
        match self.entry(id)?.get_password() {
            Ok(v) => Ok(Some(SecretString::new(v))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AssistError::new(ErrorKind::Store, format!("keychain: {e}"))),
        }
    }
    fn set(&self, id: &str, key: &SecretString) -> Result<(), AssistError> {
        self.entry(id)?.set_password(key.expose()).map_err(|e| AssistError::new(ErrorKind::Store, format!("keychain: {e}")))
    }
    fn delete(&self, id: &str) -> Result<(), AssistError> {
        match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AssistError::new(ErrorKind::Store, format!("keychain: {e}"))),
        }
    }
}

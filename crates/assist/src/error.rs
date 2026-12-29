//! The crate's error type. Every failure is a value the UI can show; nothing here panics.

use std::fmt;

/// What went wrong, in terms the person can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The assistant is off, or no connection is chosen. The UI routes to Settings › AI.
    NotConfigured,
    /// The connection needs a key and none is stored.
    MissingKey,
    /// Data would leave the machine and the person has not agreed for this connection yet.
    ConsentNeeded,
    /// The provider refused the key.
    Auth,
    /// The endpoint or the model does not exist.
    NotFound,
    /// Too many requests, or the account is out of credit.
    RateLimited,
    /// The provider is down or overloaded.
    Unavailable,
    /// The provider rejected the request as malformed.
    BadRequest,
    /// The model cannot call tools; the assistant can still work in text-only mode.
    ToolsUnsupported,
    /// DNS, TLS, connection or timeout.
    Network,
    /// The provider answered with something we could not read.
    BadResponse,
    /// The model declined the request.
    Refused,
    /// The answer was cut off (output limit reached).
    Incomplete,
    /// A step, tool-call or monthly limit was reached.
    Limit,
    /// The person stopped the run.
    Cancelled,
    /// Reading or writing settings or keys failed.
    Store,
    /// The app could not make a copy of the document or apply the proposal.
    Workspace,
}

/// A failure: its kind and a message that never contains a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistError {
    /// What kind of failure it is.
    pub kind: ErrorKind,
    /// Details, in English. Shown after the translated summary of the kind.
    pub message: String,
}

impl AssistError {
    /// A failure of `kind` with `message`.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    /// The person stopped the run.
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "stopped")
    }

    /// A short English summary of the kind, used as a translation key by the UI.
    pub fn summary(&self) -> &'static str {
        match self.kind {
            ErrorKind::NotConfigured => "The assistant is not set up yet.",
            ErrorKind::MissingKey => "This connection needs an API key.",
            ErrorKind::ConsentNeeded => "Allow sending text to this provider first.",
            ErrorKind::Auth => "The provider did not accept the API key.",
            ErrorKind::NotFound => "The provider does not know this model or address.",
            ErrorKind::RateLimited => "The provider asks to wait, or the account has no credit left.",
            ErrorKind::Unavailable => "The provider is unavailable right now.",
            ErrorKind::BadRequest => "The provider rejected the request.",
            ErrorKind::ToolsUnsupported => "This model cannot use the program's commands.",
            ErrorKind::Network => "Could not reach the provider.",
            ErrorKind::BadResponse => "The provider's answer could not be read.",
            ErrorKind::Refused => "The model declined this request.",
            ErrorKind::Incomplete => "The answer was cut off.",
            ErrorKind::Limit => "The assistant reached its limit for this task.",
            ErrorKind::Cancelled => "Stopped.",
            ErrorKind::Store => "Could not save the assistant settings.",
            ErrorKind::Workspace => "The document could not be prepared or changed.",
        }
    }
}

impl fmt::Display for AssistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.message.is_empty() { f.write_str(self.summary()) } else { write!(f, "{} {}", self.summary(), self.message) }
    }
}

impl std::error::Error for AssistError {}

/// Cuts `text` to at most `max` bytes on a character boundary, marking the cut.
pub(crate) fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

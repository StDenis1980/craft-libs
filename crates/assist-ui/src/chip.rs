//! What the suite's shared "AI" status chip shows for the built-in assistant.

use craft_assist::{Assistant, Status};

/// The built-in assistant's part of the "AI" chip. The chip itself (and the outside assistant's
/// part) is drawn by the Settings › AI page's crate; this is the data it needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChipState {
    /// The person turned the built-in assistant on.
    pub enabled: bool,
    /// A request is running; the chip offers Stop.
    pub working: bool,
    /// A step waits for the person's answer.
    pub waiting: bool,
    /// The connection in use, for the chip's tooltip.
    pub connection: Option<String>,
    /// True when the text stays on this machine.
    pub local: bool,
}

impl ChipState {
    /// The chip state from the assistant and the status of the running request, if any.
    pub fn new(assistant: &Assistant, status: Option<&Status>) -> Self {
        let conn = assistant.settings.active_connection();
        Self {
            enabled: assistant.settings.enabled,
            working: matches!(status, Some(Status::Working { .. })),
            waiting: matches!(status, Some(Status::Approval(_))),
            connection: conn.map(|c| c.label.clone()),
            local: conn.is_some_and(|c| c.is_local()),
        }
    }
}

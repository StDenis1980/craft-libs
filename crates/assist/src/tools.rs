//! The app's tools as the assistant sees them, and what it may do with each without asking.
//!
//! Tools come from the app's MCP tool table ([`craft_mcp_server::Tools::list`]). Each definition
//! carries the annotations [`craft_mcp_server::tool`] derives from its [`Effect`], and the policy
//! is read from them: reading runs at once, editing runs on the draft (the copy of the document),
//! replacing the document or touching files asks the person first, and tools the app hides are
//! never offered.

use std::collections::BTreeSet;

pub use craft_mcp_server::Effect;
use serde_json::Value;

use crate::message::ToolSpec;

/// One tool the model may be offered.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolInfo {
    /// Name, description and argument schema.
    pub spec: ToolSpec,
    /// Human title, for the approval card.
    pub title: String,
    /// What the tool may do.
    pub effect: Effect,
}

/// The effect a tool definition's annotations declare. A definition without annotations is
/// treated as one that may touch files, so it always asks.
pub fn effect_of(def: &Value) -> Effect {
    let hint = |k: &str| def.pointer(&format!("/annotations/{k}")).and_then(Value::as_bool);
    match (hint("readOnlyHint"), hint("destructiveHint"), hint("openWorldHint")) {
        (Some(true), _, _) => Effect::ReadOnly,
        (_, Some(false), hint) if hint != Some(true) => Effect::Edits,
        (_, Some(true), Some(false)) => Effect::Replaces,
        _ => Effect::Files,
    }
}

/// Reads an MCP `tools/list` entry. `None` when it has no name.
pub fn tool_info(def: &Value) -> Option<ToolInfo> {
    let name = def.get("name").and_then(Value::as_str).filter(|n| !n.is_empty())?.to_string();
    let description = def.get("description").and_then(Value::as_str).unwrap_or("").to_string();
    let title = def.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or(&name).to_string();
    let schema = def.get("inputSchema").cloned().unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));
    Some(ToolInfo { spec: ToolSpec { name, description, schema }, title, effect: effect_of(def) })
}

/// What happens to one tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Run it now (on the draft).
    Run,
    /// Ask the person first.
    Ask,
    /// Never run it; tell the model why.
    Refuse(String),
}

/// The assistant's rules for the app's tools. The app fills it in its adapter.
#[derive(Clone, Debug, Default)]
pub struct Policy {
    /// Tools never offered to the model at all, such as sending mail, deleting or publishing:
    /// the assistant prepares, the person presses the button.
    pub hidden: BTreeSet<String>,
    /// Tools that ask every time even though their effect would not (for example a costly export).
    pub always_ask: BTreeSet<String>,
    /// Read-only tools that see only the selection. When the person has not added "whole
    /// document" to the context, only these read tools are offered, so the model sees no more
    /// than the context chips show.
    pub selection_reads: BTreeSet<String>,
}

impl Policy {
    /// Whether `tool` is offered to the model in this run.
    pub fn offers(&self, tool: &ToolInfo, whole_document: bool) -> bool {
        if self.hidden.contains(&tool.spec.name) {
            return false;
        }
        whole_document || tool.effect != Effect::ReadOnly || self.selection_reads.contains(&tool.spec.name)
    }

    /// What to do with a call of `tool`.
    pub fn decide(&self, tool: &ToolInfo) -> Decision {
        if self.hidden.contains(&tool.spec.name) {
            return Decision::Refuse("This action is not available to the assistant; the user does it themselves.".into());
        }
        if self.always_ask.contains(&tool.spec.name) {
            return Decision::Ask;
        }
        match tool.effect {
            Effect::ReadOnly | Effect::Edits => Decision::Run,
            Effect::Replaces | Effect::Files => Decision::Ask,
        }
    }
}

/// The text of an MCP tool result (`content[]` of type text), with images and other content
/// named but not sent, and whether it is an error.
pub fn result_text(result: &Value) -> (String, bool) {
    let is_error = result.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let mut out = String::new();
    for item in result.get("content").and_then(Value::as_array).into_iter().flatten() {
        if !out.is_empty() {
            out.push('\n');
        }
        match item.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => out.push_str(item.get("text").and_then(Value::as_str).unwrap_or("")),
            "image" => out.push_str("[an image was returned; it is shown to the user, not to you]"),
            other => out.push_str(&format!("[{other} content omitted]")),
        }
    }
    if out.is_empty() {
        if let Some(s) = result.get("structuredContent") {
            out = s.to_string();
        } else if result.get("content").is_none() {
            out = result.to_string();
        }
    }
    (out, is_error)
}

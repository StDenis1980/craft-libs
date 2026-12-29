//! The app's tools as the assistant sees them, and what it may do with each without asking.
//!
//! Tools come from the app's MCP tool table, through [`Tools`]: an app forwards its
//! `craft_mcp_server::Tools` with [`crate::mcp_tools!`]. Each definition carries the MCP
//! annotations (`readOnlyHint`, `destructiveHint`, `openWorldHint`), and the policy is read from
//! them: reading runs at once, editing runs on the draft (the copy of the document),
//! replacing the document or touching files asks the person first, and tools the app hides are
//! never offered.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::message::ToolSpec;

/// What a tool may do, read from its MCP annotations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Only looks.
    ReadOnly,
    /// Changes the document, undoably.
    Edits,
    /// Replaces the whole document.
    Replaces,
    /// May read, write or delete files.
    Files,
}

/// The tool table the assistant runs on: the app's MCP tools over the draft.
///
/// The same shape as `craft_mcp_server::Tools`, declared here so that craft-assist does not tie an
/// app to one craft-libs revision: an app forwards its own MCP table with [`crate::mcp_tools!`],
/// whatever revision of craft-mcp-server it pins.
pub trait Tools {
    /// The app's instructions for assistants.
    fn instructions(&self) -> String;
    /// Every tool's definition, as MCP `tools/list` serves it.
    fn list(&mut self) -> Vec<Value>;
    /// Runs tool `name`; failures are results with `isError: true`.
    fn call(&mut self, name: &str, args: &Value) -> Value;
    /// Checks `args` against tool `name` in `defs` before [`Tools::call`]. The default only
    /// requires a listed tool and an object; [`crate::mcp_tools!`] uses the MCP server's full check.
    fn check(&self, defs: &[Value], name: &str, args: &Value) -> Result<(), String> {
        if !defs.iter().any(|d| d["name"] == name) {
            return Err(format!("unknown tool `{name}`"));
        }
        if !args.is_object() {
            return Err(format!("{name}: arguments must be an object"));
        }
        Ok(())
    }
}

/// Implements [`Tools`] for a type that implements the app's `craft_mcp_server::Tools`, by
/// forwarding to it, with the MCP server's argument check:
///
/// ```ignore
/// craft_assist::mcp_tools!(DraftTools, craft_mcp_server);
/// ```
///
/// The second argument is the path the app knows craft-mcp-server by (it may be renamed).
#[macro_export]
macro_rules! mcp_tools {
    ($ty:ty, $($mcp:ident)::+) => {
        impl $crate::Tools for $ty {
            fn instructions(&self) -> ::std::string::String {
                <Self as $($mcp)::+::Tools>::instructions(self)
            }
            fn list(&mut self) -> ::std::vec::Vec<$crate::serde_json::Value> {
                <Self as $($mcp)::+::Tools>::list(self)
            }
            fn call(&mut self, name: &str, args: &$crate::serde_json::Value) -> $crate::serde_json::Value {
                <Self as $($mcp)::+::Tools>::call(self, name, args)
            }
            fn check(
                &self,
                defs: &[$crate::serde_json::Value],
                name: &str,
                args: &$crate::serde_json::Value,
            ) -> ::std::result::Result<(), ::std::string::String> {
                $($mcp)::+::check_arguments(defs, name, args)
            }
        }
    };
}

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

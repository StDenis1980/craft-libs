//! The conversation as the agent loop keeps it, independent of any provider's wire format.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who wrote a message. The system prompt is not a message; it travels in [`ChatRequest::system`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The person, or tool results sent back on their side.
    User,
    /// The model.
    Assistant,
}

/// A tool call the model made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// The provider's id for the call, echoed in the result.
    pub id: String,
    /// The tool's name.
    pub name: String,
    /// The arguments as the model wrote them: JSON text, possibly malformed.
    pub arguments: String,
}

impl ToolCall {
    /// The arguments parsed as a JSON object; an empty string counts as `{}`.
    pub fn parsed_arguments(&self) -> Result<Value, String> {
        let raw = self.arguments.trim();
        if raw.is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        match serde_json::from_str::<Value>(raw) {
            Ok(v @ Value::Object(_)) => Ok(v),
            Ok(_) => Err("the arguments must be a JSON object".into()),
            Err(e) => Err(format!("the arguments are not valid JSON ({e})")),
        }
    }
}

/// One piece of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// The model asked to run a tool.
    ToolCall(ToolCall),
    /// The result of a tool call, sent back on the user's side.
    ToolResult {
        /// The id of the call this answers.
        id: String,
        /// The tool's name (OpenAI-compatible servers do not need it; some local ones do).
        name: String,
        /// The result as text.
        content: String,
        /// True when the call failed or was refused.
        is_error: bool,
    },
    /// A provider-specific block that must be sent back unchanged, such as an Anthropic
    /// thinking block. Other providers skip it.
    Opaque {
        /// The provider family that produced it (`anthropic`).
        provider: String,
        /// The block as received.
        block: Value,
    },
}

impl Part {
    /// A text part.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// A message in the conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Who wrote it.
    pub role: Role,
    /// Its parts, in order.
    pub parts: Vec<Part>,
}

impl Message {
    /// A user message with one text part.
    pub fn user(text: impl Into<String>) -> Self {
        Self { role: Role::User, parts: vec![Part::text(text)] }
    }

    /// All text parts joined.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for p in &self.parts {
            if let Part::Text { text } = p {
                out.push_str(text);
            }
        }
        out
    }

    /// The tool calls in this message.
    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.parts.iter().filter_map(|p| match p {
            Part::ToolCall(c) => Some(c),
            _ => None,
        })
    }
}

/// A tool as the model sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// The tool's name.
    pub name: String,
    /// What it does.
    pub description: String,
    /// JSON Schema of its arguments (an object schema).
    pub schema: Value,
}

/// One request to a chat provider.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatRequest {
    /// The system prompt.
    pub system: String,
    /// The conversation so far.
    pub messages: Vec<Message>,
    /// The tools the model may call; empty for text-only.
    pub tools: Vec<ToolSpec>,
    /// Most output tokens, when a limit is wanted. `None` uses the provider's default (Anthropic
    /// requires a value; its adapter fills one in).
    pub max_tokens: Option<u32>,
}

/// Why the model stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It finished its answer.
    EndTurn,
    /// It wants tool results.
    ToolUse,
    /// It hit the output limit.
    Length,
    /// It declined; the text says why when the provider gives one.
    Refused(String),
    /// Something else the provider named.
    Other(String),
}

/// Tokens a provider counted. Zero when it reported none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Input tokens.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
}

impl Usage {
    /// Adds `other` to this, saturating.
    pub fn add(&mut self, other: Usage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
    }

    /// Input and output together.
    pub fn total(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

/// A provider's whole answer to one request.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatReply {
    /// The assistant message.
    pub message: Message,
    /// Why it stopped.
    pub stop: Stop,
    /// What it counted.
    pub usage: Usage,
}

/// Something that arrived while the answer streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delta {
    /// More answer text.
    Text(String),
    /// The model started a tool call with this name.
    ToolStarted(String),
}

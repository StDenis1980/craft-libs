//! craft-assist: the assistant built into the Craft apps.
//!
//! The person asks in the app ("make this more formal", "a formula for March sales"); the model
//! answers by calling the same tools the app's MCP server offers to outside assistants, on a copy
//! of the document; the person sees the result as a proposal and accepts it as one undo step.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`provider`] | [`ChatProvider`]: OpenAI-compatible and Anthropic chat with tool calls and streaming, a scripted provider for tests, the HTTP transport |
//! | [`agent`] | [`Run`]: the loop of model turns and tool calls, approvals, limits, cancellation |
//! | [`tools`] | the app's tools, their [`Effect`](tools::Effect) and the [`Policy`] for each |
//! | [`workspace`] | [`Workspace`] and [`Proposal`]: edits on a copy, accepted as one undo step |
//! | [`settings`] | connections, presets, consent, the monthly ledger, the [`KeyStore`] |
//! | [`session`] | [`Session`]: one request from start to proposal, for a panel or a CLI |
//! | [`assistant`] | [`Assistant`]: the checks every request passes, and the connection check |
//!
//! Nothing here depends on egui; the panel, prompt bar and settings section are craft-assist-ui.
//! No text is sent anywhere until the person has chosen a connection and, for a remote one,
//! agreed to send text to it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![warn(missing_docs)]

pub mod agent;
pub mod assistant;
pub mod error;
pub mod message;
pub mod provider;
pub mod session;
pub mod settings;
pub mod tools;
pub mod workspace;

pub use agent::{AppInfo, Approval, Ask, Chip, Limits, Outcome, Run, RunConfig, Status, ToolOutcome, ToolRecord, run_blocking};
pub use assistant::{Assistant, CheckReport, Checker};
pub use error::{AssistError, ErrorKind};
pub use message::{ChatReply, ChatRequest, Delta, Message, Part, Role, Stop, ToolCall, ToolSpec, Usage};
pub use provider::{Cancel, ChatProvider, Check};
#[doc(hidden)]
pub use serde_json;
pub use session::{Session, Update};
pub use settings::{ApiKind, AssistSettings, ConnectionConfig, KeyStore, MemoryKeys, PRESETS, Preset, ToolSupport};
pub use tools::{Effect, Policy, ToolInfo, Tools};
pub use workspace::{Change, Proposal, Workspace, undo_label};

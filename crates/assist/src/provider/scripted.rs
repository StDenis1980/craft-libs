//! A provider that plays back prepared replies, for tests of the agent loop and of app adapters.
//! No network.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use super::{Cancel, ChatProvider, Check};
use crate::error::AssistError;
use crate::message::{ChatReply, ChatRequest, Delta, Message, Part, Role, Stop, ToolCall, Usage};

/// One prepared turn.
#[derive(Clone, Debug)]
pub enum Turn {
    /// Answer with this reply (its text is streamed in one delta).
    Reply(ChatReply),
    /// Fail with this error.
    Fail(AssistError),
}

impl Turn {
    /// A final text answer.
    pub fn text(text: &str) -> Self {
        Self::Reply(ChatReply {
            message: Message { role: Role::Assistant, parts: vec![Part::text(text)] },
            stop: Stop::EndTurn,
            usage: Usage { input_tokens: 10, output_tokens: 5 },
        })
    }

    /// A turn that calls tools: `(name, arguments JSON)` pairs, with ids `call_1`, `call_2`, ….
    pub fn calls(calls: &[(&str, &str)]) -> Self {
        let parts = calls
            .iter()
            .enumerate()
            .map(|(i, (name, args))| {
                Part::ToolCall(ToolCall { id: format!("call_{}", i + 1), name: (*name).to_string(), arguments: (*args).to_string() })
            })
            .collect();
        Self::Reply(ChatReply {
            message: Message { role: Role::Assistant, parts },
            stop: Stop::ToolUse,
            usage: Usage { input_tokens: 10, output_tokens: 5 },
        })
    }
}

/// Plays [`Turn`]s in order and records every request it was sent.
#[derive(Debug, Default)]
pub struct ScriptedProvider {
    turns: Mutex<VecDeque<Turn>>,
    seen: Mutex<Vec<ChatRequest>>,
    local: bool,
}

impl ScriptedProvider {
    /// A provider that plays `turns`, then answers "done".
    pub fn new(turns: Vec<Turn>) -> Self {
        Self { turns: Mutex::new(turns.into()), seen: Mutex::new(Vec::new()), local: true }
    }

    /// Reports itself as a remote (cloud) provider.
    pub fn remote(mut self) -> Self {
        self.local = false;
        self
    }

    /// Every request received so far.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl ChatProvider for ScriptedProvider {
    fn label(&self) -> String {
        "Scripted".into()
    }

    fn is_local(&self) -> bool {
        self.local
    }

    fn chat(&self, request: &ChatRequest, on_delta: &mut dyn FnMut(Delta), cancel: &Cancel) -> Result<ChatReply, AssistError> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).push(request.clone());
        if cancel.is_stopped() {
            return Err(AssistError::cancelled());
        }
        let turn = self.turns.lock().unwrap_or_else(PoisonError::into_inner).pop_front().unwrap_or_else(|| Turn::text("done"));
        match turn {
            Turn::Reply(r) => {
                let text = r.message.text();
                if !text.is_empty() {
                    on_delta(Delta::Text(text));
                }
                Ok(r)
            }
            Turn::Fail(e) => Err(e),
        }
    }

    fn check(&self) -> Result<Check, AssistError> {
        Ok(Check { models: vec!["scripted".into()] })
    }
}

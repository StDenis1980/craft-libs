//! A tiny document with an MCP tool table, and a transport that replays recorded answers.

use std::sync::Mutex;

use craft_assist::provider::{Header, HttpError, Transport, TransportError};
use craft_assist::{Change, Workspace};
use craft_mcp_server::{Effect, Tools, object, string, text_result, tool};
use serde_json::{Value, json};

/// A document of paragraphs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doc {
    pub paragraphs: Vec<String>,
    pub sent_mail: bool,
}

impl Doc {
    pub fn new(paragraphs: &[&str]) -> Self {
        Self { paragraphs: paragraphs.iter().map(|p| p.to_string()).collect(), sent_mail: false }
    }
}

impl Tools for Doc {
    fn instructions(&self) -> String {
        "Paragraphs are numbered from 0.".into()
    }

    fn list(&mut self) -> Vec<Value> {
        vec![
            tool("read_document", "Read document", "Returns every paragraph.", object(json!({}), &[]), Effect::ReadOnly),
            tool("read_selection", "Read selection", "Returns the selected paragraph.", object(json!({}), &[]), Effect::ReadOnly),
            tool(
                "set_paragraph",
                "Set paragraph",
                "Replaces paragraph `index` with `text`.",
                object(json!({"index": {"type": "integer"}, "text": string("New text")}), &["index", "text"]),
                Effect::Edits,
            ),
            tool(
                "replace_document",
                "Replace document",
                "Replaces the whole document.",
                object(json!({"text": string("Text")}), &["text"]),
                Effect::Replaces,
            ),
            tool("send_mail", "Send mail", "Sends the document by mail.", object(json!({}), &[]), Effect::Edits),
            tool("explode", "Explode", "Panics.", object(json!({}), &[]), Effect::ReadOnly),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match name {
            "read_document" => text_result(self.paragraphs.join("\n"), false),
            "read_selection" => text_result(self.paragraphs.first().cloned().unwrap_or_default(), false),
            "set_paragraph" => {
                let i = args["index"].as_u64().unwrap_or(u64::MAX) as usize;
                match self.paragraphs.get_mut(i) {
                    Some(p) => {
                        *p = args["text"].as_str().unwrap_or("").to_string();
                        text_result("ok", false)
                    }
                    None => text_result("no such paragraph", true),
                }
            }
            "replace_document" => {
                self.paragraphs = vec![args["text"].as_str().unwrap_or("").to_string()];
                text_result("ok", false)
            }
            "send_mail" => {
                self.sent_mail = true;
                text_result("sent", false)
            }
            "explode" => panic!("tool bug"),
            _ => text_result("unknown", true),
        }
    }
}

craft_assist::mcp_tools!(Doc, craft_mcp_server);

/// The open document with an undo history.
#[derive(Default)]
pub struct Editor {
    pub doc: Doc,
    pub undo: Vec<(String, Doc)>,
}

impl Workspace for Editor {
    type Draft = Doc;

    fn draft(&mut self) -> Result<Doc, String> {
        Ok(self.doc.clone())
    }

    fn changes(&mut self, draft: &mut Doc) -> Vec<Change> {
        draft
            .paragraphs
            .iter()
            .enumerate()
            .filter(|(i, p)| self.doc.paragraphs.get(*i) != Some(*p))
            .map(|(i, _)| Change { summary: format!("Paragraph {i} changed"), location: Some(format!("p:{i}")) })
            .collect()
    }

    fn accept(&mut self, draft: Doc, label: &str) -> Result<(), String> {
        let before = std::mem::replace(&mut self.doc, draft);
        self.undo.push((label.to_string(), before));
        Ok(())
    }
}

/// Replays canned answers and records what was sent.
#[derive(Default)]
pub struct Recorded {
    pub lines: Vec<String>,
    pub json: Option<Value>,
    pub status: Option<HttpError>,
    pub sent: Mutex<Vec<(String, Vec<Header>, Value)>>,
}

impl Recorded {
    pub fn stream(text: &str) -> Self {
        Self { lines: text.lines().map(str::to_string).collect(), ..Self::default() }
    }

    pub fn error(status: u16, body: &str) -> Self {
        Self { status: Some(HttpError { status, body: body.into() }), ..Self::default() }
    }

    pub fn last_body(&self) -> Value {
        self.sent.lock().unwrap().last().map(|s| s.2.clone()).unwrap_or(Value::Null)
    }

    pub fn last_headers(&self) -> Vec<Header> {
        self.sent.lock().unwrap().last().map(|s| s.1.clone()).unwrap_or_default()
    }
}

impl Transport for Recorded {
    fn post_json(&self, url: &str, headers: &[Header], body: &Value) -> Result<Value, TransportError> {
        self.sent.lock().unwrap().push((url.into(), headers.to_vec(), body.clone()));
        if let Some(e) = &self.status {
            return Err(TransportError::Status(e.clone()));
        }
        self.json.clone().ok_or_else(|| TransportError::Body("no json".into()))
    }

    fn post_lines(&self, url: &str, headers: &[Header], body: &Value, on_line: &mut dyn FnMut(&str) -> bool) -> Result<(), TransportError> {
        self.sent.lock().unwrap().push((url.into(), headers.to_vec(), body.clone()));
        if let Some(e) = &self.status {
            return Err(TransportError::Status(e.clone()));
        }
        for l in &self.lines {
            if !on_line(l) {
                break;
            }
        }
        Ok(())
    }

    fn get_json(&self, url: &str, headers: &[Header]) -> Result<Value, TransportError> {
        self.sent.lock().unwrap().push((url.into(), headers.to_vec(), Value::Null));
        self.json.clone().ok_or_else(|| TransportError::Body("no json".into()))
    }
}

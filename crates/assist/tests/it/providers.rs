//! The two wire formats over a recorded transport.

use std::sync::Arc;

use craft_ai_core::SecretString;
use craft_assist::provider::anthropic::{self, Anthropic};
use craft_assist::provider::openai::{self, OpenAiCompat};
use craft_assist::{Cancel, ChatProvider, ChatRequest, ErrorKind, Message, Part, Role, Stop, ToolCall, ToolSpec};
use serde_json::json;

use crate::support::Recorded;

fn request() -> ChatRequest {
    ChatRequest {
        system: "be brief".into(),
        messages: vec![Message::user("hi")],
        tools: vec![ToolSpec { name: "set_paragraph".into(), description: "Sets".into(), schema: json!({"type": "object", "properties": {}}) }],
        max_tokens: None,
    }
}

fn key() -> SecretString {
    SecretString::new("sk-test-123456")
}

#[test]
fn openai_stream_assembles_split_tool_calls_and_text() {
    let lines = r#"data: {"choices":[{"delta":{"content":"Let me "}}]}

data: {"choices":[{"delta":{"content":"fix it."}}]}

data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","function":{"name":"set_paragraph","arguments":"{\"index\":"}}]}}]}

data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"read_document","arguments":""}}]}}]}

data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"0}"}}]}}]}

data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":12,"completion_tokens":7}}

data: [DONE]
"#;
    let t = Arc::new(Recorded::stream(lines));
    let p = OpenAiCompat::new("https://api.mistral.ai/v1/", Some(key()), "mistral-large-latest", t.clone());
    let mut streamed = String::new();
    let reply = p
        .chat(
            &request(),
            &mut |d| {
                if let craft_assist::Delta::Text(s) = d {
                    streamed.push_str(&s)
                }
            },
            &Cancel::new(),
        )
        .unwrap();

    assert_eq!(streamed, "Let me fix it.");
    assert_eq!(reply.stop, Stop::ToolUse);
    let calls: Vec<&ToolCall> = reply.message.tool_calls().collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].parsed_arguments().unwrap(), json!({"index": 0}));
    assert_eq!(calls[1].name, "read_document");
    assert!(reply.usage.output_tokens > 0);
    assert_eq!(t.sent.lock().unwrap()[0].0, "https://api.mistral.ai/v1/chat/completions");
}

#[test]
fn openai_request_puts_tool_results_after_the_calls_they_answer() {
    let mut req = request();
    req.messages.push(Message {
        role: Role::Assistant,
        parts: vec![Part::ToolCall(ToolCall { id: "c1".into(), name: "set_paragraph".into(), arguments: String::new() })],
    });
    req.messages.push(Message {
        role: Role::User,
        parts: vec![Part::ToolResult { id: "c1".into(), name: "set_paragraph".into(), content: "ok".into(), is_error: false }],
    });
    let body = openai::request_body("m", &req, true);
    let msgs = body["messages"].as_array().unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool"]);
    assert_eq!(msgs[2]["tool_calls"][0]["function"]["arguments"], "{}", "an empty argument string goes out as an empty object");
    assert_eq!(msgs[3]["tool_call_id"], "c1");
    assert!(body.get("temperature").is_none());
}

#[test]
fn http_errors_map_to_kinds_without_leaking_the_key() {
    let echo = r#"{"error":{"message":"Incorrect API key provided: sk-test-123456"}}"#;
    let p = OpenAiCompat::new("https://api.openai.com/v1", Some(key()), "m", Arc::new(Recorded::error(401, echo)));
    let e = p.chat(&request(), &mut |_| {}, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Auth);
    assert!(!e.to_string().contains("sk-test-123456"));

    let no_tools = r#"{"error":{"message":"registry.ollama.ai/library/gemma does not support tools"}}"#;
    let p = OpenAiCompat::new("http://127.0.0.1:11434/v1", None, "gemma", Arc::new(Recorded::error(400, no_tools)));
    assert_eq!(p.chat(&request(), &mut |_| {}, &Cancel::new()).unwrap_err().kind, ErrorKind::ToolsUnsupported);
    assert!(p.is_local());
}

const ANTHROPIC_STREAM: &str = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":30,"cache_read_input_tokens":5}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Plan the edit."}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig=="}}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Fixing."}}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"set_paragraph","input":{}}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"index\": 0, "}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"\"text\": \"Hola\"}"}}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":40}}

event: message_stop
data: {"type":"message_stop"}
"#;

#[test]
fn anthropic_stream_keeps_thinking_for_replay_and_assembles_tool_input() {
    let t = Arc::new(Recorded::stream(ANTHROPIC_STREAM));
    let p = Anthropic::new(anthropic::ENDPOINT, key(), "claude-opus-5-6", t.clone());
    let reply = p.chat(&request(), &mut |_| {}, &Cancel::new()).unwrap();

    assert_eq!(reply.stop, Stop::ToolUse);
    assert_eq!(reply.message.text(), "Fixing.");
    let call = reply.message.tool_calls().next().unwrap().clone();
    assert_eq!(call.parsed_arguments().unwrap(), json!({"index": 0, "text": "Hola"}));
    assert!(reply.usage.input_tokens >= 30);

    let headers = t.last_headers();
    assert!(headers.iter().any(|(k, v)| k == "anthropic-version" && v == anthropic::API_VERSION));
    assert!(headers.iter().any(|(k, _)| k == "x-api-key"));
    let first = t.last_body();
    assert!(first.get("temperature").is_none());
    assert!(first["max_tokens"].as_u64().is_some(), "the API requires an output limit");

    // The next request sends the thinking block back first and unchanged, then the result.
    let mut req = request();
    req.messages.push(reply.message);
    req.messages
        .push(Message { role: Role::User, parts: vec![Part::ToolResult { id: call.id, name: call.name, content: "ok".into(), is_error: false }] });
    let body = anthropic::request_body("claude-opus-5-6", &req, true);
    let assistant = &body["messages"][1]["content"];
    assert_eq!(assistant[0]["type"], "thinking");
    assert_eq!(assistant[0]["thinking"], "Plan the edit.");
    assert_eq!(assistant[0]["signature"], "sig==");
    assert_eq!(assistant[2]["type"], "tool_use");
    assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "toolu_1");
}

#[test]
fn anthropic_stream_errors_and_refusals_are_reported() {
    let overloaded = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
    let p = Anthropic::new(anthropic::ENDPOINT, key(), "claude-opus-5-6", Arc::new(Recorded::stream(overloaded)));
    assert_eq!(p.chat(&request(), &mut |_| {}, &Cancel::new()).unwrap_err().kind, ErrorKind::Unavailable);

    let refusal = "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"}}\n\ndata: {\"type\":\"message_stop\"}\n\n";
    let p = Anthropic::new(anthropic::ENDPOINT, key(), "claude-opus-5-6", Arc::new(Recorded::stream(refusal)));
    assert!(matches!(p.chat(&request(), &mut |_| {}, &Cancel::new()).unwrap().stop, Stop::Refused(_)));
}

#[test]
fn a_stop_during_the_stream_cancels_the_call() {
    let cancel = Cancel::new();
    cancel.stop();
    let p = Anthropic::new(anthropic::ENDPOINT, key(), "claude-opus-5-6", Arc::new(Recorded::stream(ANTHROPIC_STREAM)));
    assert_eq!(p.chat(&request(), &mut |_| {}, &cancel).unwrap_err().kind, ErrorKind::Cancelled);
}

#[test]
fn checks_list_models_without_sending_text() {
    let t = Arc::new(Recorded { json: Some(json!({"data": [{"id": "b"}, {"id": "a"}]})), ..Recorded::default() });
    let p = OpenAiCompat::new("http://localhost:1234/v1", None, "", t.clone());
    assert_eq!(p.check().unwrap().models, ["a", "b"]);
    assert!(t.sent.lock().unwrap()[0].2.is_null(), "a check sends no body");
}

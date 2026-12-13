//! MCP's JSON-RPC: one message per line, answered here unless it calls a
//! tool, which [`crate::server`] runs against the app.

use serde_json::{Value, json};

use crate::tools::{self, Tool};

/// The newest MCP revision natizap speaks, offered to clients asking for
/// one it does not know.
const LATEST: &str = "2025-06-18";
/// Every MCP revision natizap speaks: its tools mean the same in each.
const SPOKEN: [&str; 3] = [LATEST, "2025-03-26", "2024-11-05"];

/// The JSON-RPC codes MCP uses.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// What to do with one line from the client.
#[derive(Debug)]
pub(crate) enum Step {
    /// Write this line back.
    Answer(String),
    /// The client introduced itself as `client`: write `answer` back.
    Greet { answer: String, client: String },
    /// Run `tool`, then answer request `id` with what it gives.
    Run { id: Value, tool: Tool },
    /// A notification, or an answer to nothing natizap asked: no reply.
    Quiet,
}

/// Reads one line from the client.
pub(crate) fn step(line: &str) -> Step {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Step::Answer(error(&Value::Null, PARSE_ERROR, "not JSON"));
    };
    let Some(id) = message.get("id").cloned() else {
        return Step::Quiet;
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // An answer: natizap sends no requests, so there is none to match.
        if message.get("result").is_some() || message.get("error").is_some() {
            return Step::Quiet;
        }
        return Step::Answer(error(&id, INVALID_REQUEST, "no method"));
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => Step::Greet {
            answer: result(&id, &initialize(&params)),
            client: params
                .pointer("/clientInfo/name")
                .and_then(Value::as_str)
                .unwrap_or("An agent")
                .to_owned(),
        },
        "ping" => Step::Answer(result(&id, &json!({}))),
        "tools/list" => Step::Answer(result(&id, &json!({ "tools": tools::catalog() }))),
        "tools/call" => match Tool::parse(params) {
            Ok(tool) => Step::Run { id, tool },
            Err(why) => Step::Answer(error(&id, INVALID_PARAMS, &why)),
        },
        _ => Step::Answer(error(&id, METHOD_NOT_FOUND, method)),
    }
}

/// The answer to request `id` with a tool's `outcome`. A tool failing is
/// its result, not a protocol error, so the agent reads why.
pub(crate) fn tool_result(id: &Value, outcome: Result<Value, String>) -> String {
    let (text, failed) = match outcome {
        Ok(value) => (value.to_string(), false),
        Err(why) => (why, true),
    };
    result(
        id,
        &json!({
            "content": [{ "type": "text", "text": text }],
            "isError": failed,
        }),
    )
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|asked| SPOKEN.contains(asked))
        .unwrap_or(LATEST);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "natizap", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "The user's WhatsApp, through YAYAChats. Chats are named by the \
            `chat` id list_chats gives; a name or phone number works too when it is \
            unambiguous. Ask the user before sending a message they did not dictate.",
    })
}

fn result(id: &Value, result: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error(id: &Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(line: &str) -> Value {
        match step(line) {
            Step::Answer(reply) | Step::Greet { answer: reply, .. } => {
                serde_json::from_str(&reply).unwrap_or(Value::Null)
            }
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    #[test]
    fn agrees_on_a_revision_it_speaks_and_offers_its_newest_otherwise() {
        let known = answer(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"codex"}}}"#,
        );
        assert_eq!(known["result"]["protocolVersion"], "2025-03-26");
        let unknown = answer(
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        );
        assert_eq!(unknown["result"]["protocolVersion"], LATEST);
        assert_eq!(unknown["id"], 2);
        assert!(matches!(
            step(r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"clientInfo":{"name":"codex"}}}"#),
            Step::Greet { client, .. } if client == "codex"
        ));
    }

    #[test]
    fn notifications_and_answers_get_no_reply() {
        assert!(matches!(
            step(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Step::Quiet
        ));
        assert!(matches!(
            step(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#),
            Step::Quiet
        ));
    }

    #[test]
    fn a_tool_call_runs_and_unknown_tools_or_methods_are_refused() {
        assert!(matches!(
            step(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_chats"}}"#
            ),
            Step::Run { .. }
        ));
        let unknown_tool = answer(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"format_disk"}}"#,
        );
        assert_eq!(unknown_tool["error"]["code"], INVALID_PARAMS);
        let unknown_method = answer(r#"{"jsonrpc":"2.0","id":5,"method":"resources/list"}"#);
        assert_eq!(unknown_method["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(answer("not json")["error"]["code"], PARSE_ERROR);
    }

    #[test]
    fn a_failing_tool_answers_with_why() -> Result<(), serde_json::Error> {
        let reply: Value =
            serde_json::from_str(&tool_result(&json!(9), Err("no such chat".into())))?;
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(reply["result"]["content"][0]["text"], "no such chat");
        Ok(())
    }
}

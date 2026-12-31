//! The local HTTP bridge (fix511): the same five agent tools over
//! HTTP on this computer only, for scripts and AIs that cannot
//! speak MCP. Off until turned on in Settings -> Agents; every
//! request must carry the local token shown there. The listener
//! binds 127.0.0.1 only, so nothing off this computer can reach
//! it, and the tools obey the same access switches and journal
//! as a connected MCP agent.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

use crate::tools::Tool;

/// The port the bridge prefers; another free local port stands
/// in when it is taken, and Settings shows the real address.
pub(crate) const PREFERRED_PORT: u16 = 8765;

/// One tool call from the bridge, waiting for its answer.
pub(crate) struct HttpCall {
    pub tool: Tool,
    pub reply: std::sync::mpsc::Sender<Result<Value, String>>,
}

/// A running bridge listener; dropping it stops accepting.
#[derive(Debug)]
pub(crate) struct HttpBridge {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for HttpBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop so it sees the stop flag.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Starts listening on 127.0.0.1; calls go to `calls`, and only
/// requests carrying `token` (read fresh, so regenerating it
/// cuts old copies off at once) are served.
pub(crate) fn start(
    token: Arc<RwLock<String>>,
    calls: async_channel::Sender<HttpCall>,
) -> std::io::Result<HttpBridge> {
    let listener = TcpListener::bind(("127.0.0.1", PREFERRED_PORT))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    std::thread::Builder::new()
        .name("yayachats-http-bridge".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let (token, calls) = (Arc::clone(&token), calls.clone());
                std::thread::spawn(move || handle(stream, &token, &calls));
            }
        })?;
    Ok(HttpBridge { port, stop })
}

fn handle(stream: TcpStream, token: &RwLock<String>, calls: &async_channel::Sender<HttpCall>) {
    let mut stream = stream;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let Ok(clone) = stream.try_clone() else { return };
    let mut reader = BufReader::new(clone);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut length = 0_usize;
    let mut given = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if line.trim().is_empty() => break,
            Ok(_) => {
                if let Some((name, value)) = line.split_once(':') {
                    let value = value.trim();
                    match name.trim().to_ascii_lowercase().as_str() {
                        "content-length" => length = value.parse().unwrap_or(0),
                        "authorization" => {
                            given = value
                                .strip_prefix("Bearer ")
                                .unwrap_or(value)
                                .trim()
                                .to_owned();
                        }
                        "x-yaya-token" => given = value.to_owned(),
                        _ => {}
                    }
                }
            }
        }
    }
    if length > 1_000_000 {
        return answer(&mut stream, 413, &json!({"ok": false, "error": "body too large"}));
    }
    let mut body = vec![0_u8; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let expected = token.read().map(|token| token.clone()).unwrap_or_default();
    if expected.is_empty() || given != expected {
        return answer(
            &mut stream,
            401,
            &json!({"ok": false, "error": "missing or wrong token: copy it from Settings -> Agents"}),
        );
    }
    if method == "GET" && path == "/health" {
        return answer(
            &mut stream,
            200,
            &json!({"ok": true, "app": "YAYAChats", "tools": [
                "list_chats", "list_contacts", "read_messages",
                "search_messages", "send_message"
            ]}),
        );
    }
    if method != "POST" {
        return answer(&mut stream, 405, &json!({"ok": false, "error": "POST a tool call"}));
    }
    // POST /tools/<name> with the arguments as the body, or
    // POST /tools with {"name": ..., "arguments": {...}}.
    let params: Value = if let Some(name) = path.strip_prefix("/tools/") {
        let arguments: Value = if body.is_empty() {
            json!({})
        } else {
            match serde_json::from_slice(&body) {
                Ok(value) => value,
                Err(error) => {
                    return answer(
                        &mut stream,
                        400,
                        &json!({"ok": false, "error": format!("arguments are not JSON: {error}")}),
                    );
                }
            }
        };
        json!({"name": name, "arguments": arguments})
    } else if path == "/tools" {
        match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(error) => {
                return answer(
                    &mut stream,
                    400,
                    &json!({"ok": false, "error": format!("body is not JSON: {error}")}),
                );
            }
        }
    } else {
        return answer(&mut stream, 404, &json!({"ok": false, "error": "unknown path"}));
    };
    let tool = match Tool::parse(params) {
        Ok(tool) => tool,
        Err(error) => {
            return answer(&mut stream, 400, &json!({"ok": false, "error": error}));
        }
    };
    let (reply, answer_rx) = std::sync::mpsc::channel();
    if calls.send_blocking(HttpCall { tool, reply }).is_err() {
        return answer(&mut stream, 503, &json!({"ok": false, "error": "YAYAChats is closing"}));
    }
    match answer_rx.recv_timeout(std::time::Duration::from_secs(120)) {
        Ok(Ok(result)) => answer(&mut stream, 200, &json!({"ok": true, "result": result})),
        Ok(Err(error)) => answer(&mut stream, 400, &json!({"ok": false, "error": error})),
        Err(_) => answer(&mut stream, 504, &json!({"ok": false, "error": "tool call timed out"})),
    }
}

fn answer(stream: &mut TcpStream, status: u16, body: &Value) {
    let text = body.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Gateway Timeout",
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = stream.flush();
}

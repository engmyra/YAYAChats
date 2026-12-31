//! The MCP server inside the running natizap: one connection per `natizap
//! mcp`, each request answered as it comes, tool calls side by side.

use std::collections::HashMap;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use std::time::Instant;

use gpui::{AppContext as _, AsyncApp, Context, EventEmitter, SharedString, Task, WeakEntity};
use natizap_protocol::{ChatId, PersonName};
use natizap_ui::Tr as _;
use serde_json::Value;

use crate::access::Access;
use crate::activity::{Doing, Journal, LINGER, Progress, agent_name};
use crate::directory::{Chat, Message};
use crate::http::{HttpBridge, HttpCall};
use crate::rpc::{self, Step};
use crate::tools::Tool;

/// Serves agents connected through `natizap mcp`, asking the app with
/// [`AgentAsked`] for what their tool calls need, as far as the user's
/// [`Access`] lets them. Notifies observers when the access, the agents
/// connected or what they are doing change.
#[derive(Debug)]
pub struct McpServer {
    access: Access,
    /// Where the access is kept.
    path: PathBuf,
    /// What agents run to reach natizap, with `mcp`.
    executable: PathBuf,
    /// The agents connected, by connection, under the name each gave.
    connected: Vec<(u64, String)>,
    /// The connections made so far.
    connections: u64,
    /// What agents are doing and have just done.
    journal: Journal,
    /// The chats agents work in, each with its typing line, in the
    /// interface's language: worked out as the journal changes, where the
    /// translations can be read.
    at_work: HashMap<ChatId, SharedString>,
    /// The HTTP bridge's local token (fix511), kept in the
    /// same file as the access; shared with the listener so
    /// regenerating it cuts old copies off at once.
    http_token: Arc<std::sync::RwLock<String>>,
    /// The running bridge listener, while it is on.
    http_bridge: Option<HttpBridge>,
}

/// A tool call needs something from the app: answer it through the
/// [`Reply`] it carries.
#[derive(Debug)]
pub struct AgentAsked(pub Ask);

/// What a tool call needs from the app.
#[derive(Debug)]
pub enum Ask {
    /// Every chat, archived ones included, in the chat list's order.
    Chats(Reply<Vec<Chat>>),
    /// Everyone's names, by each address they are known under.
    Names(Reply<Arc<HashMap<ChatId, PersonName>>>),
    /// The newest `limit` messages filed under any of `chats`, oldest
    /// first: sent before the Unix second `before` when given, or, when
    /// `from` or `until` is given, sent at or after `from` and before
    /// `until` (either end open when missing, `before` then already
    /// folded into `until` by the tool).
    History {
        chats: Vec<ChatId>,
        before: Option<i64>,
        from: Option<i64>,
        until: Option<i64>,
        limit: usize,
        reply: Reply<Vec<Message>>,
    },
    /// The messages holding `query`, whatever its case, newest first, at
    /// most `limit`, in `chats` when given, else in every chat.
    Search {
        chats: Option<Vec<ChatId>>,
        query: String,
        limit: usize,
        reply: Reply<Vec<Message>>,
    },
    /// Send `text` to `chat`; the reply is WhatsApp's id for it, or why it
    /// was not sent.
    Send {
        chat: ChatId,
        text: String,
        reply: Reply<Result<String, String>>,
    },
}

/// Where the app answers an [`Ask`]; the first answer counts.
#[derive(Debug, Clone)]
pub struct Reply<T>(async_channel::Sender<T>);

impl<T> Reply<T> {
    /// Answers the tool call waiting for it.
    pub fn send(&self, answer: T) {
        // Fails when the tool call was dropped, as its agent went away.
        let _ = self.0.try_send(answer);
    }
}

impl EventEmitter<AgentAsked> for McpServer {}

impl McpServer {
    /// Serves agents as the access kept at `path` lets them; they reach
    /// natizap by running `executable mcp`.
    #[must_use]
    pub fn new(path: PathBuf, executable: PathBuf) -> Self {
        let kept = std::fs::read_to_string(&path).unwrap_or_default();
        let access = Access::parse(&kept);
        let token = kept
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim() == "token")
            .map(|(_, value)| value.trim().to_owned())
            .filter(|token| token.len() >= 16)
            .unwrap_or_else(new_token);
        Self {
            access,
            path,
            executable,
            connected: Vec::new(),
            connections: 0,
            journal: Journal::default(),
            at_work: HashMap::new(),
            http_token: Arc::new(std::sync::RwLock::new(token)),
            http_bridge: None,
        }
    }

    /// What agents may do.
    #[must_use]
    pub fn access(&self) -> Access {
        self.access
    }

    /// Changes what agents may do, at once for those connected, and keeps
    /// it.
    pub fn set_access(&mut self, access: Access, cx: &mut Context<Self>) {
        self.access = access;
        self.persist(cx);
        self.ensure_http(cx);
        cx.notify();
    }

    /// Keeps the access and the bridge token in their file.
    fn persist(&self, cx: &mut Context<Self>) {
        let token = self.http_token();
        let (path, text) = (
            self.path.clone(),
            format!("{}token={token}\n", self.access.format()),
        );
        cx.background_spawn(async move {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::error!(%error, "could not keep what agents may do");
            }
        })
        .detach();
    }

    /// The HTTP bridge's local token, as Settings shows it.
    #[must_use]
    pub fn http_token(&self) -> String {
        self.http_token
            .read()
            .map(|token| token.clone())
            .unwrap_or_default()
    }

    /// The bridge's address while it listens, for Settings.
    #[must_use]
    pub fn http_address(&self) -> Option<String> {
        self.http_bridge
            .as_ref()
            .map(|bridge| format!("http://127.0.0.1:{}", bridge.port))
    }

    /// A fresh bridge token: old copies stop working at once.
    pub fn regenerate_http_token(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut token) = self.http_token.write() {
            *token = new_token();
        }
        self.persist(cx);
        cx.notify();
    }

    /// Starts or stops the HTTP bridge to match the access
    /// (fix511). It serves only while agents are let in and
    /// the bridge switch is on; calls run through the same
    /// `run_tool` as MCP, so switches and journal hold.
    pub fn ensure_http(&mut self, cx: &mut Context<Self>) {
        let wanted = self.access.agents && self.access.http;
        if !wanted {
            self.http_bridge = None;
            return;
        }
        if self.http_bridge.is_some() {
            return;
        }
        let (calls_tx, calls) = async_channel::unbounded::<HttpCall>();
        match crate::http::start(Arc::clone(&self.http_token), calls_tx) {
            Ok(bridge) => {
                tracing::info!(port = bridge.port, "HTTP bridge listening on 127.0.0.1");
                self.http_bridge = Some(bridge);
                cx.spawn(async move |server, cx| {
                    while let Ok(call) = calls.recv().await {
                        let Ok(task) = server.update(cx, |server, cx| {
                            server.run_tool("HTTP bridge", call.tool, cx)
                        }) else {
                            break;
                        };
                        let outcome = task.await;
                        let _ = call.reply.send(outcome);
                    }
                })
                .detach();
            }
            Err(error) => {
                tracing::warn!(%error, "could not start the HTTP bridge");
            }
        }
    }

    /// The names of the agents connected now.
    pub fn connected(&self) -> impl Iterator<Item = &str> {
        self.connected.iter().map(|(_, name)| name.as_str())
    }

    /// What agents run to reach natizap, with `mcp`.
    #[must_use]
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// Runs one tool for `agent`, under the same access switches and
    /// journal as a connected MCP client. The settings tools panel uses
    /// this too, so pressing Run there cannot bypass either switch.
    pub(crate) fn run_tool(
        &mut self,
        agent: &str,
        tool: Tool,
        cx: &mut Context<Self>,
    ) -> Task<Result<Value, String>> {
        let access = self.access;
        let at = chrono::Local::now().timestamp();
        let activity = self.journal.begin(agent, tool.first_look(), at);
        self.journal_changed(cx);
        let asker = Asker {
            server: cx.weak_entity(),
            activity,
        };
        cx.spawn(async move |_, cx| {
            let outcome = match tool.refused(access) {
                Some(why) => Err(why.to_owned()),
                None => tool.run(&asker, cx).await,
            };
            let progress = match &outcome {
                Ok(ran) => Progress::Done(ran.summary),
                Err(why) => Progress::Failed(why.clone()),
            };
            asker.end(progress, cx);
            outcome.map(|ran| ran.value)
        })
    }

    /// Answers the agent at the other end of `stream` until it goes away.
    pub fn serve(&mut self, stream: TcpStream, cx: &mut Context<Self>) {
        let (lines, answers) = match connect(stream) {
            Ok(connection) => connection,
            Err(error) => {
                tracing::warn!(%error, "could not serve an agent");
                return;
            }
        };
        self.connections += 1;
        let connection = self.connections;
        cx.spawn(async move |server, cx| {
            // Agents name themselves when they connect; until then, this.
            let mut agent = "An agent".to_owned();
            while let Ok(line) = lines.recv().await {
                match rpc::step(&line) {
                    Step::Answer(answer) => {
                        if answers.send(answer).await.is_err() {
                            break;
                        }
                    }
                    Step::Greet { answer, client } => {
                        agent = agent_name(&client);
                        let _ = server.update(cx, |server, cx| {
                            server.connected.retain(|(id, _)| *id != connection);
                            server.connected.push((connection, agent.clone()));
                            cx.notify();
                        });
                        if answers.send(answer).await.is_err() {
                            break;
                        }
                    }
                    Step::Run { id, tool } => {
                        let agent = agent.clone();
                        let Ok(task) =
                            server.update(cx, |server, cx| server.run_tool(&agent, tool, cx))
                        else {
                            break;
                        };
                        let answers = answers.clone();
                        cx.spawn(async move |_| {
                            let outcome = task.await;
                            let _ = answers.send(rpc::tool_result(&id, outcome)).await;
                        })
                        .detach();
                    }
                    Step::Quiet => {}
                }
            }
            let _ = server.update(cx, |server, cx| {
                server.connected.retain(|(id, _)| *id != connection);
                cx.notify();
            });
        })
        .detach();
    }

    /// The latest tool calls, newest first.
    pub(crate) fn journal(&self) -> &Journal {
        &self.journal
    }

    /// The chats agents work in now or did a moment ago, each with what to
    /// say there, as a typing line: "Claude Code is reading…".
    #[must_use]
    pub fn at_work(&self) -> HashMap<ChatId, SharedString> {
        self.at_work.clone()
    }

    fn journal_changed(&mut self, cx: &mut Context<Self>) {
        self.at_work = self
            .journal
            .at_work(Instant::now(), |text| cx.tr(text))
            .into_iter()
            .map(|(chat, line)| (chat, line.into()))
            .collect();
        cx.notify();
    }
}

/// The lines the agent sends, and where to put the lines answering it,
/// each side on a thread of its own.
fn connect(
    stream: TcpStream,
) -> io::Result<(
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
)> {
    let reader = BufReader::new(stream.try_clone()?);
    let (lines_tx, lines) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("natizap-mcp-read".into())
        .spawn(move || {
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if lines_tx.send_blocking(line).is_err() {
                    break;
                }
            }
        })?;
    let (answers, outgoing) = async_channel::unbounded::<String>();
    std::thread::Builder::new()
        .name("natizap-mcp-write".into())
        .spawn(move || {
            let mut stream = stream;
            while let Ok(line) = outgoing.recv_blocking() {
                if writeln!(stream, "{line}").is_err() {
                    break;
                }
            }
        })?;
    Ok((lines, answers))
}

/// Asks the app for what a tool call needs, and waits for its answer.
#[derive(Debug, Clone)]
pub(crate) struct Asker {
    server: WeakEntity<McpServer>,
    /// The tool call's entry in the journal.
    activity: u64,
}

impl Asker {
    /// The call turned out to do `doing`, once what it named was found.
    pub(crate) fn clarify(&self, doing: Doing, cx: &mut AsyncApp) {
        let _ = self.server.update(cx, |server, cx| {
            server.journal.clarify(self.activity, doing);
            server.journal_changed(cx);
        });
    }

    fn end(&self, progress: Progress, cx: &mut AsyncApp) {
        let _ = self.server.update(cx, |server, cx| {
            server.journal.end(self.activity, progress);
            server.journal_changed(cx);
            // The chat stops saying the agent works there once it lingered.
            cx.spawn(async move |server, cx| {
                cx.background_executor().timer(LINGER).await;
                let _ = server.update(cx, McpServer::journal_changed);
            })
            .detach();
        });
    }

    async fn ask<T>(
        &self,
        cx: &mut AsyncApp,
        ask: impl FnOnce(Reply<T>) -> Ask,
    ) -> Result<T, String> {
        let (reply, answer) = async_channel::bounded(1);
        self.server
            .update(cx, |_, cx| cx.emit(AgentAsked(ask(Reply(reply)))))
            .map_err(|_| "YAYAChats is closing".to_owned())?;
        answer
            .recv()
            .await
            .map_err(|_| "YAYAChats could not answer".to_owned())
    }

    pub(crate) async fn chats(&self, cx: &mut AsyncApp) -> Result<Vec<Chat>, String> {
        self.ask(cx, Ask::Chats).await
    }

    pub(crate) async fn names(
        &self,
        cx: &mut AsyncApp,
    ) -> Result<Arc<HashMap<ChatId, PersonName>>, String> {
        self.ask(cx, Ask::Names).await
    }

    pub(crate) async fn history(
        &self,
        chats: Vec<ChatId>,
        before: Option<i64>,
        from: Option<i64>,
        until: Option<i64>,
        limit: usize,
        cx: &mut AsyncApp,
    ) -> Result<Vec<Message>, String> {
        self.ask(cx, |reply| Ask::History {
            chats,
            before,
            from,
            until,
            limit,
            reply,
        })
        .await
    }

    pub(crate) async fn search(
        &self,
        chats: Option<Vec<ChatId>>,
        query: String,
        limit: usize,
        cx: &mut AsyncApp,
    ) -> Result<Vec<Message>, String> {
        self.ask(cx, |reply| Ask::Search {
            chats,
            query,
            limit,
            reply,
        })
        .await
    }

    pub(crate) async fn send(
        &self,
        chat: ChatId,
        text: String,
        cx: &mut AsyncApp,
    ) -> Result<String, String> {
        self.ask(cx, |reply| Ask::Send { chat, text, reply })
            .await?
    }
}

/// A fresh local token for the HTTP bridge: 32 hex digits from
/// the clock, the process and a counter, hashed round by round.
/// It never leaves this computer except where the user copies
/// it, and regenerating it in Settings replaces it at once.
fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher as _, Hasher as _};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut state = RandomState::new().build_hasher();
    state.write_u64(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64),
    );
    state.write_u32(std::process::id());
    state.write_u64(COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
    let mut seed = state.finish();
    let mut token = String::with_capacity(32);
    for _ in 0..4 {
        // xorshift64*: each round gives eight more hex digits.
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        let round = seed.wrapping_mul(0x2545_F491_4F6C_DD1D);
        token.push_str(&format!("{:08x}", (round >> 32) as u32));
    }
    token
}

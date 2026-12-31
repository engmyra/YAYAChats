//! natizap as an MCP server: AI agents list chats and contacts, read and
//! search messages and send them, through the natizap already running.
//!
//! An MCP client starts `natizap mcp`, which [`relay`]s its standard input
//! and output to the running natizap; there [`McpServer`] speaks the
//! protocol and asks the app for what each tool needs with [`AgentAsked`].
//! [`AgentSettings`] lets agents in or keeps them out, and shows how to add
//! natizap to the agents people use most.

mod access;
mod activity;
mod activity_view;
mod directory;
mod http;
mod i18n;
mod relay;
mod rpc;
mod server;
mod settings;
mod setup;
mod tools;

pub use access::Access;
pub use activity_view::{AgentActivity, AgentChatOpened};
pub use directory::{Chat, Message};
pub use i18n::PT_BR;
pub use relay::relay;
pub use server::{AgentAsked, Ask, McpServer, Reply};
pub use settings::AgentSettings;

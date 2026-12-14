//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`. The
//! tools, their descriptions and what they answer stay in English: they
//! are read by agents, not people.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    // The settings page.
    ("No agent connected", "Nenhum agente conectado"),
    ("Connected now: {agents}", "Conectados agora: {agents}"),
    (
        "Add YAYAChats to an agent",
        "Adicionar o YAYAChats a um agente",
    ),
    ("Keep YAYAChats open", "Mantenha o YAYAChats aberto"),
    ("Copied", "Copiado"),
    ("Copy", "Copiar"),
    (
        "Let AI agents use YAYAChats",
        "Permitir que agentes de IA usem o YAYAChats",
    ),
    (
        "Agents can read chats and messages",
        "Agentes podem ler conversas e mensagens",
    ),
    (
        "Let agents send messages",
        "Permitir que agentes enviem mensagens",
    ),
    ("Off: agents read only", "Desligado: agentes só leem"),
    ("Run in a terminal:", "Execute em um terminal:"),
    (
        "Add to %APPDATA%\\Claude\\claude_desktop_config.json (Settings → Developer → Edit Config), \
         then restart Claude:",
        "Adicione a %APPDATA%\\Claude\\claude_desktop_config.json (Settings → Developer → Edit \
         Config) e reinicie o Claude:",
    ),
    (
        "Add to ~/Library/Application Support/Claude/claude_desktop_config.json (Settings → \
         Developer → Edit Config), then restart Claude:",
        "Adicione a ~/Library/Application Support/Claude/claude_desktop_config.json (Settings → \
         Developer → Edit Config) e reinicie o Claude:",
    ),
    (
        "Add to claude_desktop_config.json (Settings → Developer → Edit Config), then restart \
         Claude:",
        "Adicione a claude_desktop_config.json (Settings → Developer → Edit Config) e reinicie o \
         Claude:",
    ),
    (
        "Add to ~/.cursor/mcp.json:",
        "Adicione a ~/.cursor/mcp.json:",
    ),
    (
        "Run “MCP: Open User Configuration” from the command palette and add:",
        "Execute “MCP: Open User Configuration” na paleta de comandos e adicione:",
    ),
    // The activity badge and card.
    ("Agents", "Agentes"),
    ("Lately", "Recentes"),
    ("Working…", "Trabalhando…"),
    ("Idle", "Ocioso"),
    (
        "Nothing yet. What an agent reads or sends shows here as it happens.",
        "Nada ainda. O que um agente lê ou envia aparece aqui na hora.",
    ),
    ("{agent} · now", "{agent} · agora"),
    ("“{query}”", "“{query}”"),
    ("Looking through chats", "Vendo as conversas"),
    ("Looking through contacts", "Vendo os contatos"),
    ("Reading", "Lendo"),
    ("Searching for “{query}”", "Pesquisando “{query}”"),
    ("in {chat}", "em {chat}"),
    ("Sending to", "Enviando para"),
    ("{count} chat", "{count} conversa"),
    ("{count} chats", "{count} conversas"),
    ("{count} contact", "{count} contato"),
    ("{count} contacts", "{count} contatos"),
    ("{count} found", "{count} encontradas"),
    ("{count} message", "{count} mensagem"),
    ("{count} messages", "{count} mensagens"),
    ("Sent", "Enviada"),
    // What a chat says while an agent works in it.
    ("{agent} is looking…", "{agent} está procurando…"),
    ("{agent} is reading…", "{agent} está lendo…"),
    ("{agent} is searching…", "{agent} está pesquisando…"),
    ("{agent} is writing…", "{agent} está escrevendo…"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

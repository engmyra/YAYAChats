//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Immediately", "Imediatamente"),
    ("After 1 minute", "Depois de 1 minuto"),
    ("After 15 minutes", "Depois de 15 minutos"),
    ("After 1 hour", "Depois de 1 hora"),
    ("Password", "Senha"),
    ("YAYAChats is locked", "O YAYAChats está bloqueado"),
    (
        "Type your password to open your chats.",
        "Digite sua senha para abrir suas conversas.",
    ),
    ("Locked chats", "Conversas trancadas"),
    (
        "Type your password to open this locked chat.",
        "Digite sua senha para abrir esta conversa trancada.",
    ),
    ("Unlock", "Desbloquear"),
    ("Open", "Abrir"),
    ("Wrong password. Try again.", "Senha errada. Tente de novo."),
    ("Current password", "Senha atual"),
    ("New password", "Nova senha"),
    ("Repeat it", "Repita a senha"),
    ("Use at least 4 characters.", "Use pelo menos 4 caracteres."),
    ("The passwords do not match.", "As senhas não são iguais."),
    ("Wrong current password.", "A senha atual está errada."),
    ("Turn off", "Desativar"),
    ("Save", "Salvar"),
    (
        "Lock when YAYAChats is in the background",
        "Bloquear quando o YAYAChats estiver em segundo plano",
    ),
    (
        "Asked when YAYAChats opens, and to see locked chats.",
        "Pedida quando o YAYAChats abre e para ver as conversas trancadas.",
    ),
    ("Change password", "Trocar senha"),
    ("App lock", "Bloqueio do app"),
    (
        "Lock YAYAChats with a password",
        "Bloquear o YAYAChats com uma senha",
    ),
    (
        "Locks chats. Does not encrypt.",
        "Bloqueia conversas. Não criptografa.",
    ),
    ("Lock YAYAChats", "Bloquear o YAYAChats"),
    ("Privacy blur", "Desfoque de privacidade"),
    (
        "Blur chats until you hover them",
        "Desfocar conversas até passar o mouse",
    ),
    (
        "Hover to show. Ctrl+Shift+H toggles.",
        "Passe o mouse para mostrar. Ctrl+Shift+H alterna.",
    ),
    ("No blur", "Sem desfoque"),
    ("Names only", "Só nomes"),
    ("Names and previews", "Nomes e prévias"),
    ("Names, previews and messages", "Nomes, prévias e mensagens"),
    (
        "Blur chats; hang up in a call",
        "Desfocar conversas; desligar em chamada",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Communities", "Comunidades"),
    ("Announcements", "Avisos"),
    ("{count} members", "{count} membros"),
    ("Join", "Entrar"),
    ("Pin community", "Fixar comunidade"),
    ("Unpin community", "Desafixar comunidade"),
    ("Move up", "Mover para cima"),
    ("Move down", "Mover para baixo"),
    ("Collapse community", "Recolher comunidade"),
    ("Expand community", "Expandir comunidade"),
    ("1 group", "1 grupo"),
    ("{count} groups", "{count} grupos"),
    ("Joining…", "Entrando…"),
    (
        "You are not in any community yet.",
        "Você ainda não está em nenhuma comunidade.",
    ),
    (
        "Pick a group to open its chat",
        "Escolha um grupo para abrir a conversa",
    ),
    // Making a group.
    ("New group", "Novo grupo"),
    ("Group name", "Nome do grupo"),
    ("{count} people chosen", "{count} pessoas escolhidas"),
    ("Cancel", "Cancelar"),
    ("Create", "Criar"),
    ("Creating…", "Criando…"),
    ("Choose", "Escolher"),
    (
        "Could not make the group: {error}",
        "Não foi possível criar o grupo: {error}",
    ),
    (
        "That file is not a photo YAYAChats can read",
        "Esse arquivo não é uma foto que o YAYAChats consiga ler",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

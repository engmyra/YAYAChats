//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Favorites", "Favoritas"),
    ("Sticker with sound", "Figurinha com som"),
    (
        "No favorites yet. Click a sticker in a chat and add it to your favorites.",
        "Nenhuma favorita ainda. Clique em uma figurinha em uma conversa e adicione às favoritas.",
    ),
    (
        "Only your phone still has this one. Send it once from your phone, in any chat, to have it here.",
        "Só o seu celular ainda tem esta. Envie-a uma vez pelo celular, em qualquer conversa, para tê-la aqui.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Open YAYAChats", "Abrir o YAYAChats"),
    ("Quit YAYAChats", "Sair do YAYAChats"),
    (
        "Keep running in the tray (near the clock)",
        "Continuar rodando na bandeja (perto do relógio)",
    ),
    (
        "YAYAChats shows in the tray, and closing the window leaves it there, connected and notifying. Off, no tray icon shows and closing quits YAYAChats.",
        "O YAYAChats aparece na bandeja, e fechar a janela o deixa lá, conectado e notificando. Desligado, nenhum ícone aparece na bandeja e fechar encerra o YAYAChats.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

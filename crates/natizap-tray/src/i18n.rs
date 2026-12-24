//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Open YAYAChats", "Abrir o YAYAChats"),
    ("Quit YAYAChats", "Sair do YAYAChats"),
    (
        "Show in the tray (near the clock)",
        "Mostrar na bandeja (perto do relógio)",
    ),
    (
        "YAYAChats shows in the tray while it runs, so you can open it or exit from there. Closing the window hides YAYAChats in the tray and it keeps running. Off, no tray icon shows and closing exits YAYAChats.",
        "O YAYAChats aparece na bandeja enquanto está aberto, para você abri-lo ou sair por lá. Fechar a janela esconde o YAYAChats na bandeja e ele continua aberto. Desligado, nenhum ícone aparece na bandeja e fechar encerra o YAYAChats.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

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
        "YAYAChats shows in the tray while it runs, so you can open it or exit from there. Closing the window exits YAYAChats either way. Off, no tray icon shows.",
        "O YAYAChats aparece na bandeja enquanto está aberto, para você abri-lo ou sair por lá. Fechar a janela encerra o YAYAChats de qualquer forma. Desligado, nenhum ícone aparece na bandeja.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

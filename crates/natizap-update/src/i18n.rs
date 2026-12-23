//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    (
        "YAYAChats {version} is ready",
        "YAYAChats {version} está pronto",
    ),
    ("Restart to update", "Reiniciar para atualizar"),
    ("Installing the update…", "Instalando a atualização…"),
    (
        "YAYAChats {version} is out",
        "YAYAChats {version} disponível",
    ),
    ("Download", "Baixar"),
    ("Later", "Depois"),
    ("OK", "OK"),
    (
        "Update done — YAYAChats {version}",
        "Atualização concluída — YAYAChats {version}",
    ),
    ("Auto update", "Atualização automática"),
    (
        "YAYAChats looks for a new signed version, downloads it in the background, and installs it when you close YAYAChats or press Restart to update. After it starts again it says update done once. Off, nothing is looked for or downloaded.",
        "O YAYAChats procura uma nova versão assinada, baixa em segundo plano e instala ao fechar o YAYAChats ou ao pressionar Reiniciar para atualizar. Ao abrir de novo, avisa uma vez que a atualização foi concluída. Desligado, nada é procurado nem baixado.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

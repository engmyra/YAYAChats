//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Channels", "Canais"),
    (
        "Follow a channel: paste its link",
        "Seguir um canal: cole o link",
    ),
    (
        "That is not a channel link.",
        "Isso não é um link de canal.",
    ),
    (
        "No channel could be followed with that link.",
        "Não foi possível seguir um canal com esse link.",
    ),
    (
        "No channels yet. Paste a channel's link above to follow it.",
        "Nenhum canal ainda. Cole o link de um canal acima para segui-lo.",
    ),
    ("{count} followers", "{count} seguidores"),
    ("{count}K followers", "{count} mil seguidores"),
    ("{count}M followers", "{count} mi de seguidores"),
    ("This post was deleted", "Esta publicação foi apagada"),
    ("Edited", "Editada"),
    ("Mute updates", "Silenciar atualizações"),
    ("Unmute updates", "Ativar atualizações"),
    ("Unfollow", "Deixar de seguir"),
    ("Loading…", "Carregando…"),
    ("Download", "Baixar"),
    (
        "Download failed — tap to retry",
        "Falha ao baixar — toque para tentar de novo",
    ),
    ("pages", "páginas"),
    ("Save as…", "Salvar como…"),
    (
        "Download all ({count} remaining) to download folder",
        "Baixar tudo ({count} restantes) para a pasta de downloads",
    ),
    (
        "Save all ({count} downloaded) to…",
        "Salvar tudo ({count} baixados) em…",
    ),
    ("Save copies here", "Salvar cópias aqui"),
    (
        "Save as… to a folder you pick",
        "Salvar como… numa pasta que você escolher",
    ),
    (
        "Download to download folder",
        "Baixar para a pasta de downloads",
    ),
    ("Download all", "Baixar tudo"),
    ("Save all…", "Salvar tudo…"),
    ("Save all here", "Salvar tudo aqui"),
    ("Open file", "Abrir arquivo"),
    ("Show in folder", "Mostrar na pasta"),
    (
        "Download files automatically",
        "Baixar arquivos automaticamente",
    ),
    ("Default", "Padrão"),
    ("Always", "Sempre"),
    ("Never", "Nunca"),
    ("Open channel", "Abrir canal"),
    ("React", "Reagir"),
    ("Forward", "Encaminhar"),
    ("Copy text", "Copiar texto"),
    ("Copy channel link", "Copiar link do canal"),
    ("Copy image", "Copiar imagem"),
    ("Open in other app", "Abrir em outro aplicativo"),
    ("Zoom in", "Ampliar"),
    ("Zoom out", "Reduzir"),
    ("Reset zoom", "Redefinir zoom"),
    ("Close (Esc)", "Fechar (Esc)"),
    ("Previous (←)", "Anterior (←)"),
    ("Next (→)", "Próxima (→)"),
    ("{at} of {total}", "{at} de {total}"),
    ("{day} {month} {year}", "{day} de {month} de {year}"),
    (
        "Download channel media automatically",
        "Baixar mídia dos canais automaticamente",
    ),
    (
        "Off: download on press only",
        "Desligado: baixar só ao pressionar",
    ),
    ("On", "Ligado"),
    ("Off", "Desligado"),
    ("Earlier posts", "Publicações anteriores"),
    ("{count} photos", "{count} fotos"),
    (
        "Pick a channel to read it here",
        "Escolha um canal para ler aqui",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

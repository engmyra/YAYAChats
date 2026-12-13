//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("{when} · {count} updates", "{when} · {count} atualizações"),
    (
        "Tap to add a status update",
        "Toque para adicionar uma atualização de status",
    ),
    ("My status", "Meu status"),
    ("Status", "Status"),
    ("Add status", "Adicionar status"),
    ("Recent updates", "Atualizações recentes"),
    ("Viewed updates", "Atualizações vistas"),
    (
        "No status updates from your contacts in the last day.",
        "Nenhuma atualização de status dos seus contatos no último dia.",
    ),
    ("Today, {time}", "Hoje, {time}"),
    ("Yesterday, {time}", "Ontem, {time}"),
    ("Reply…", "Responder…"),
    ("Close (Esc)", "Fechar (Esc)"),
    ("Seen by {count}", "Visto por {count}"),
    (
        "Recording… press the microphone to send",
        "Gravando… aperte o microfone para enviar",
    ),
    ("Send voice reply", "Enviar resposta de voz"),
    ("Record a voice reply", "Gravar uma resposta de voz"),
    ("Type a status", "Digite um status"),
    ("Choose", "Escolher"),
    ("Write something to post", "Escreva algo para publicar"),
    ("Post a status", "Publicar um status"),
    ("Text", "Texto"),
    ("Photo or video", "Foto ou vídeo"),
    ("Posting…", "Publicando…"),
    ("Post", "Publicar"),
    (
        "Only photos and MP4 videos can be posted as a status.",
        "Só fotos e vídeos MP4 podem ser publicados como status.",
    ),
    (
        "Your contacts are not known yet.",
        "Seus contatos ainda não são conhecidos.",
    ),
    ("Saved statuses", "Status salvos"),
    (
        "Add to status saver favourites",
        "Adicionar aos favoritos do salvador de status",
    ),
    (
        "Remove from status saver favourites",
        "Remover dos favoritos do salvador de status",
    ),
    ("Save their statuses now", "Salvar os status dele agora"),
    ("Back to statuses", "Voltar aos status"),
    (
        "Copies kept in your download folder. They stay here after a status expires or is deleted.",
        "Cópias guardadas na sua pasta de downloads. Elas ficam aqui depois que um status expira ou é apagado.",
    ),
    (
        "Nothing saved yet. Open a status and press Save, or right-click a person in the status list.",
        "Nada salvo ainda. Abra um status e aperte Salvar, ou clique com o botão direito numa pessoa na lista de status.",
    ),
    ("Show in folder", "Mostrar na pasta"),
    ("Delete saved copy", "Apagar a cópia salva"),
    (
        "Save favourite contacts' statuses automatically",
        "Salvar os status dos contatos favoritos automaticamente",
    ),
    (
        "Status photos and videos already download in the background; saving only copies the file into your download folder, under your number, the contact's name, Status and the date. It does not mark a status as seen — only watching it does. A saved copy stays after the status expires (24 hours) or is deleted. Only statuses WhatsApp sends this account can be saved.",
        "Fotos e vídeos de status já baixam em segundo plano; salvar só copia o arquivo para a sua pasta de downloads, sob o seu número, o nome do contato, Status e a data. Isso não marca um status como visto — só assistir marca. Uma cópia salva fica depois que o status expira (24 horas) ou é apagado. Só status que o WhatsApp envia para esta conta podem ser salvos.",
    ),
    (
        "Copies go to {folder}. {count} saved so far; see them in the Status place's Saved statuses gallery.",
        "As cópias vão para {folder}. {count} salvas até agora; veja na galeria de status salvos do lugar Status.",
    ),
    ("Favourite contacts", "Contatos favoritos"),
    (
        "None yet. Right-click a person in the Status list to add them.",
        "Nenhum ainda. Clique com o botão direito numa pessoa na lista de status para adicionar.",
    ),
    ("Remove", "Remover"),
    (
        "Saved to your download folder",
        "Salvo na sua pasta de downloads",
    ),
    ("Saving…", "Salvando…"),
    (
        "Save status to download folder",
        "Salvar status na pasta de downloads",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

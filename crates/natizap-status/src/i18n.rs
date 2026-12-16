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
    ("Downloading…", "Baixando…"),
    ("Loading…", "Carregando…"),
    (
        "Could not download this video.",
        "Não foi possível baixar este vídeo.",
    ),
    ("Retry", "Tentar de novo"),
    ("Delete saved copy", "Apagar a cópia salva"),
    (
        "Save favourite contacts' statuses automatically",
        "Salvar os status dos contatos favoritos automaticamente",
    ),
    (
        "Saved copies stay after expiry. Not marked seen.",
        "Cópias salvas ficam após expirar. Não marca como visto.",
    ),
    ("{count} saved in {folder}", "{count} salvos em {folder}"),
    ("Favourite contacts", "Contatos favoritos"),
    (
        "Choose contacts above to add favourites",
        "Escolha contatos acima para adicionar favoritos",
    ),
    ("Choose contacts", "Escolher contatos"),
    ("Search contacts", "Pesquisar contatos"),
    ("No contacts match", "Nenhum contato corresponde"),
    (
        "Showing {shown} of {total} — search to narrow the list",
        "Mostrando {shown} de {total} — pesquise para restringir a lista",
    ),
    ("Auto-download", "Download automático"),
    (
        "Auto-download chooses which favourites save on their own.",
        "O download automático escolhe quais favoritos salvam sozinhos.",
    ),
    ("No status today", "Sem status hoje"),
    ("Add favourite", "Adicionar favorito"),
    ("Add", "Adicionar"),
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

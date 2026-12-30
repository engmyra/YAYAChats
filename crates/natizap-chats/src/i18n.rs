//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    // The list.
    ("Chats", "Conversas"),
    ("Chat list cache", "Cache da lista de conversas"),
    ("Search", "Pesquisar"),
    ("Hide chat list", "Ocultar lista de conversas"),
    ("Show chat list", "Mostrar lista de conversas"),
    ("Mark all as read", "Marcar todas como lidas"),
    ("More", "Mais"),
    (
        "Mark all as read ({count} in {scope})",
        "Marcar todas como lidas ({count} em {scope})",
    ),
    ("Mark all as read?", "Marcar todas como lidas?"),
    (
        "{count} chats in {scope} will be marked read.",
        "{count} conversas em {scope} serão marcadas como lidas.",
    ),
    ("Show {count} more", "Mostrar mais {count}"),
    ("No message to open", "Nenhuma mensagem para abrir"),
    ("Back", "Voltar"),
    ("Archived", "Arquivadas"),
    ("Snoozed", "Adiadas"),
    (
        "Snoozed on this computer: out of the list and silent until they wake, then back on their own.",
        "Adiadas neste computador: fora da lista e silenciosas até acordarem, depois voltam sozinhas.",
    ),
    ("Snooze chat", "Adiar conversa"),
    ("Unsnooze", "Cancelar adiamento"),
    ("For 1 hour", "Por 1 hora"),
    ("Until tonight at 20:00", "Até hoje às 20:00"),
    ("Until tomorrow at 09:00", "Até amanhã às 09:00"),
    ("Custom…", "Personalizado…"),
    ("Snooze", "Adiar"),
    (
        "Out of the list and silent on this computer until then.",
        "Fora da lista e silenciosa neste computador até lá.",
    ),
    ("until {time}", "até {time}"),
    ("Tomorrow {time}", "Amanhã {time}"),
    (
        "These chats stay archived when new messages arrive. To change this, open WhatsApp on your phone: Settings > Chats.",
        "Estas conversas continuam arquivadas quando chegam novas mensagens. Para mudar isso, abra o WhatsApp no seu celular: Configurações > Conversas.",
    ),
    ("No chats yet", "Nenhuma conversa ainda"),
    (
        "Messages you send or receive on your phone will show up here.",
        "As mensagens que você enviar ou receber no celular vão aparecer aqui.",
    ),
    ("{name} (You)", "{name} (você)"),
    ("You: {message}", "Você: {message}"),
    ("Draft:", "Rascunho:"),
    ("Note", "Nota"),
    ("Tag", "Tag"),
    ("Company", "Empresa"),
    ("Role", "Cargo"),
    ("Site", "Local"),
    ("Yesterday", "Ontem"),
    (
        "Download files automatically",
        "Baixar arquivos automaticamente",
    ),
    ("Default", "Padrão"),
    ("Always", "Sempre"),
    ("Never", "Nunca"),
    // Filters.
    ("All", "Tudo"),
    ("Unread", "Não lidas"),
    ("Favorites", "Favoritas"),
    ("Groups", "Grupos"),
    ("No chats here", "Nenhuma conversa aqui"),
    ("You're all caught up", "Você está em dia"),
    (
        "No favorites yet: right-click a chat to add one",
        "Nenhuma favorita ainda: clique com o botão direito em uma conversa para adicionar",
    ),
    ("No groups", "Nenhum grupo"),
    // Typing.
    ("typing…", "digitando…"),
    ("recording audio…", "gravando áudio…"),
    ("{name} is typing…", "{name} está digitando…"),
    ("{name} is recording audio…", "{name} está gravando áudio…"),
    (
        "{count} people are typing…",
        "{count} pessoas estão digitando…",
    ),
    ("Someone", "Alguém"),
    // The right-click menu and its questions.
    ("Open beside", "Abrir ao lado"),
    ("Open in new tab", "Abrir em nova guia"),
    ("Open in new window", "Abrir em nova janela"),
    ("Load earlier messages", "Carregar mensagens anteriores"),
    ("Add to contacts", "Adicionar aos contatos"),
    ("Add a caption", "Adicionar uma legenda"),
    ("Add a message", "Adicionar uma mensagem"),
    ("Labels", "Etiquetas"),
    ("New label", "Nova etiqueta"),
    ("Earlier labels", "Etiquetas anteriores"),
    ("Media, links and docs", "Mídia, links e docs"),
    ("More labels", "Mais etiquetas"),
    ("Edit label", "Editar etiqueta"),
    ("Edit labels", "Editar etiquetas"),
    ("Delete label", "Apagar etiqueta"),
    ("Move left", "Mover para a esquerda"),
    ("Move right", "Mover para a direita"),
    ("Delete the label {name}?", "Apagar a etiqueta {name}?"),
    (
        "Chats keep everything else; only the label goes.",
        "As conversas mantêm todo o resto; só a etiqueta sai.",
    ),
    ("Create", "Criar"),
    ("Save", "Salvar"),
    (
        "Synced with your phone · right click edits or moves the label",
        "Sincronizada com o celular · clique direito edita ou move a etiqueta",
    ),
    (
        "Sync labels with phone",
        "Sincronizar etiquetas com o celular",
    ),
    (
        "{synced} of {total} labels are on the phone",
        "{synced} de {total} etiquetas estão no celular",
    ),
    (
        "Not sent to phone: {error}. Retry.",
        "Não enviado ao telefone: {error}. Tente de novo.",
    ),
    (
        "Send labels to phone now",
        "Enviar etiquetas ao celular agora",
    ),
    (
        "Right click edits or moves the label",
        "Clique direito edita ou move a etiqueta",
    ),
    (
        "Rename it, or pick another color.",
        "Renomeie, ou escolha outra cor.",
    ),
    (
        "That name is taken, or empty. Pick another.",
        "Esse nome já existe, ou está vazio. Escolha outro.",
    ),
    (
        "Maximum 8 labels. Delete one before adding another.",
        "Máximo de 8 etiquetas. Apague uma antes de adicionar outra.",
    ),
    (
        "Maximum 8 labels — delete one to add another",
        "Máximo de 8 etiquetas — apague uma para adicionar outra",
    ),
    (
        "Then put it on chats from their right-click menu.",
        "Depois coloque nas conversas pelo menu do clique direito.",
    ),
    ("Archive chat", "Arquivar conversa"),
    ("Unarchive chat", "Desarquivar conversa"),
    ("Lock chat", "Trancar conversa"),
    ("Blur this chat", "Desfocar esta conversa"),
    ("Unblur this chat", "Mostrar esta conversa"),
    ("Set a password first", "Defina uma senha primeiro"),
    (
        "Locked chats are guarded by YAYAChats's password. Set one in Settings, under Privacy, then lock this chat.",
        "As conversas trancadas são protegidas pela senha do YAYAChats. Defina uma em Configurações, em Privacidade, e depois tranque esta conversa.",
    ),
    ("Open Settings", "Abrir Configurações"),
    (
        "Let through Do not disturb",
        "Deixar passar no Não perturbe",
    ),
    (
        "Stop letting through Do not disturb",
        "Parar de deixar passar no Não perturbe",
    ),
    ("Bubble new messages", "Bolha para mensagens novas"),
    ("Open as bubble", "Abrir como bolha"),
    ("Hide notification preview", "Ocultar prévia da notificação"),
    ("Show notification preview", "Mostrar prévia da notificação"),
    ("Unlock chat", "Destrancar conversa"),
    ("Locked chats", "Conversas trancadas"),
    ("Locked chat", "Conversa trancada"),
    (
        "Locked on this computer: they stay out of the list, and their notifications \
         say only that a message arrived.",
        "Trancadas neste computador: ficam fora da lista, e as notificações delas \
         dizem apenas que chegou uma mensagem.",
    ),
    ("Mute notifications", "Silenciar notificações"),
    ("Unmute notifications", "Reativar notificações"),
    ("Select tone", "Selecionar toque"),
    ("Default tone", "Toque padrão"),
    ("Browse…", "Procurar…"),
    (
        "Choose tone (MP3, WAV, OGG, M4A, FLAC…)",
        "Escolher toque (MP3, WAV, OGG, M4A, FLAC…)",
    ),
    ("Disable sound", "Desativar som"),
    ("Mute for 1 hour", "Silenciar por 1 hora"),
    ("Mute for 8 hours", "Silenciar por 8 horas"),
    ("Mute for 2 days", "Silenciar por 2 dias"),
    ("Mute for…", "Silenciar por…"),
    ("Mute forever", "Silenciar para sempre"),
    ("Muted forever", "Silenciada para sempre"),
    ("Muted until {time}", "Silenciada até {time}"),
    ("Mute", "Silenciar"),
    (
        "Silent on every device until then.",
        "Silenciosa em todos os dispositivos até lá.",
    ),
    ("Pin chat", "Fixar conversa"),
    ("Unpin chat", "Desafixar conversa"),
    ("Add to Favorites", "Adicionar às Favoritas"),
    ("Remove from Favorites", "Remover das Favoritas"),
    ("Mark as read", "Marcar como lida"),
    ("Mark as unread", "Marcar como não lida"),
    ("Block", "Bloquear"),
    ("Unblock", "Desbloquear"),
    ("Clear chat", "Limpar conversa"),
    ("Delete chat", "Apagar conversa"),
    ("Block {name}?", "Bloquear {name}?"),
    (
        "Blocked contacts cannot call you or send you messages. They are not told.",
        "Contatos bloqueados não podem ligar para você nem enviar mensagens. Eles não são avisados.",
    ),
    ("Clear this chat?", "Limpar esta conversa?"),
    (
        "Its messages are removed from this computer and your phone. Starred messages stay.",
        "As mensagens dela são apagadas deste computador e do seu celular. As mensagens favoritas ficam.",
    ),
    (
        "Delete the chat with {name}?",
        "Apagar a conversa com {name}?",
    ),
    (
        "The chat and its messages are removed from this computer and your phone.",
        "A conversa e as mensagens dela são apagadas deste computador e do seu celular.",
    ),
    ("Cancel", "Cancelar"),
    ("{count} selected", "{count} selecionadas"),
    (
        "You can only pin up to {count} chats",
        "Você só pode fixar até {count} conversas",
    ),
    (
        "Unpin another chat to pin this one.",
        "Desafixe outra conversa para fixar esta.",
    ),
    ("OK", "OK"),
    // The picker.
    ("Choose up to {most} chats", "Escolha até {most} conversas"),
    ("{count} of {most} chosen", "{count} de {most} escolhidas"),
    ("Choose people", "Escolha pessoas"),
    ("{count} chosen", "{count} escolhidas"),
    ("Send", "Enviar"),
    // The switcher.
    (
        "Search chats, contacts, a number or a WhatsApp link",
        "Pesquisar conversas, contatos, um número ou um link do WhatsApp",
    ),
    ("Chat with {number}", "Conversar com {number}"),
    (
        "Join group from invite link",
        "Entrar no grupo pelo link de convite",
    ),
    (
        "That WhatsApp link is not valid",
        "Esse link do WhatsApp não é válido",
    ),
    ("WhatsApp link", "Link do WhatsApp"),
    ("to move", "para mover"),
    ("to open", "para abrir"),
    ("to close", "para fechar"),
    ("New chat", "Nova conversa"),
    ("New group", "Novo grupo"),
    // Follow-ups.
    ("Follow-ups", "Acompanhamentos"),
    (
        "No follow-ups: add one from a contact's profile",
        "Nenhum acompanhamento: adicione um no perfil de um contato",
    ),
    ("Overdue", "Atrasados"),
    ("Due today", "Para hoje"),
    ("Upcoming", "Próximos"),
    ("Open", "Abrir"),
    ("Snooze 1 day", "Adiar 1 dia"),
    ("Done", "Concluir"),
    ("Due {date}", "Para {date}"),
    (
        "No reply since your last message · due {date}",
        "Sem resposta desde sua última mensagem · para {date}",
    ),
    ("Follow up with {name}", "Acompanhar {name}"),
    // Shortcuts.
    ("Go to a chat", "Ir para uma conversa"),
    ("Previous chat", "Conversa anterior"),
    ("Next chat", "Próxima conversa"),
    ("Next unread chat", "Próxima conversa não lida"),
    ("Chat 1 to 9 in the list", "Conversa 1 a 9 da lista"),
    ("Chat in the list", "Conversa da lista"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

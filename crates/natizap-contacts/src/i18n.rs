//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    // Business hours.
    ("Closed today", "Fechado hoje"),
    ("Closed", "Fechado"),
    ("Open 24 hours", "Aberto 24 horas"),
    ("By appointment only", "Somente com hora marcada"),
    ("Open now", "Aberto agora"),
    ("Closed now", "Fechado agora"),
    // Business details.
    ("Description", "Descrição"),
    ("Address", "Endereço"),
    ("Email", "E-mail"),
    ("Website", "Site"),
    ("Category", "Categoria"),
    ("Business hours", "Horário de funcionamento"),
    // The profile panel.
    ("Group info", "Dados do grupo"),
    ("Business info", "Dados da empresa"),
    ("Contact info", "Dados do contato"),
    ("Close", "Fechar"),
    ("Message", "Mensagem"),
    ("Add to contacts", "Adicionar aos contatos"),
    ("Edit contact name", "Editar nome do contato"),
    ("Contact name", "Nome do contato"),
    ("Save contact", "Salvar contato"),
    ("Saving contact…", "Salvando contato…"),
    (
        "Saved to contacts and synced to your phone.",
        "Salvo nos contatos e sincronizado com seu celular.",
    ),
    (
        "Saved here. WhatsApp has not shared their phone number, so it could not be synced to your phone yet.",
        "Salvo aqui. O WhatsApp ainda não compartilhou o número, então ainda não pôde sincronizar com seu celular.",
    ),
    (
        "Saved here, but not synced to your phone: check the connection and save again.",
        "Salvo aqui, mas não sincronizado com seu celular: verifique a conexão e salve de novo.",
    ),
    (
        "WhatsApp has not shared their phone number yet.",
        "O WhatsApp ainda não compartilhou o número de telefone.",
    ),
    ("Copy name", "Copiar nome"),
    ("Copy number", "Copiar número"),
    ("Copy both", "Copiar ambos"),
    ("Name copied", "Nome copiado"),
    ("Number copied", "Número copiado"),
    ("Name and number copied", "Nome e número copiados"),
    ("{name} (You)", "{name} (você)"),
    ("Community group", "Grupo da comunidade"),
    ("Group", "Grupo"),
    ("{kind} · {count} members", "{kind} · {count} membros"),
    ("About", "Recado"),
    // Group members.
    ("{count} members", "{count} membros"),
    ("{count} of {total} members", "{count} de {total} membros"),
    ("Search members", "Buscar membros"),
    ("Clear search", "Limpar busca"),
    ("No members match", "Nenhum membro corresponde"),
    ("1 group in common", "1 grupo em comum"),
    ("{count} groups in common", "{count} grupos em comum"),
    ("View all ({count} more)", "Ver todos (mais {count})"),
    ("You", "Você"),
    ("Group admin", "Admin do grupo"),
    (
        "Created by {creator} on {date} at {time}",
        "Criado por {creator} em {date} às {time}",
    ),
    ("Created by {creator}", "Criado por {creator}"),
    ("Created on {date} at {time}", "Criado em {date} às {time}"),
    // Encryption.
    ("Encryption", "Criptografia"),
    (
        "Messages and calls are end-to-end encrypted. Click to verify.",
        "As mensagens e chamadas são protegidas com a criptografia de ponta a ponta. Clique para confirmar.",
    ),
    (
        "Messages and calls are end-to-end encrypted.",
        "As mensagens e chamadas são protegidas com a criptografia de ponta a ponta.",
    ),
    (
        "Working out the security code…",
        "Calculando o código de segurança…",
    ),
    (
        "The security code could not be worked out. Check the connection and try again.",
        "Não foi possível calcular o código de segurança. Verifique a conexão e tente de novo.",
    ),
    ("Verify security code", "Confirmar código de segurança"),
    (
        "Messages and calls with {name} are end-to-end encrypted. To be sure they reach only them, compare these numbers with the ones on their phone, in this chat's contact info, under Encryption.",
        "As mensagens e chamadas com {name} são protegidas com a criptografia de ponta a ponta. Para ter certeza de que só chegam a essa pessoa, compare estes números com os do celular dela, nos dados do contato desta conversa, em Criptografia.",
    ),
    ("Copy", "Copiar"),
    ("Done", "Concluir"),
    // Chat sections.
    ("Media, links and docs", "Mídia, links e docs"),
    ("Starred messages", "Mensagens favoritas"),
    ("Status favourite", "Favorito de status"),
    ("Mute notifications", "Silenciar notificações"),
    ("Bubble new messages", "Bolha para mensagens novas"),
    ("Open as bubble", "Abrir como bolha"),
    ("Disappearing messages", "Mensagens temporárias"),
    ("Off", "Desativadas"),
    ("COMING UP", "EM BREVE"),
    // Your own profile.
    ("Name", "Nome"),
    ("{field} can't be empty", "{field} não pode ficar vazio"),
    (
        "{field} can be at most {limit} characters ({count} now)",
        "{field} pode ter no máximo {limit} caracteres ({count} agora)",
    ),
    (
        "Could not change the picture: {error}",
        "Não foi possível mudar a foto: {error}",
    ),
    (
        "Could not change your name: {error}",
        "Não foi possível mudar seu nome: {error}",
    ),
    (
        "Could not change your about: {error}",
        "Não foi possível mudar seu recado: {error}",
    ),
    ("Choose", "Escolher"),
    (
        "That file is not a photo YAYAChats can read",
        "Esse arquivo não é uma foto que o YAYAChats consiga ler",
    ),
    (
        "Change these from WhatsApp Business on your phone.",
        "Altere estes dados pelo WhatsApp Business no seu celular.",
    ),
    ("Updating…", "Atualizando…"),
    ("Change photo", "Mudar foto"),
    ("Upload photo", "Carregar foto"),
    ("Remove photo", "Remover foto"),
    ("Save (Enter)", "Salvar (Enter)"),
    ("Loading…", "Carregando…"),
    (
        "WhatsApp is busy; it loads next time",
        "O WhatsApp está ocupado; carrega da próxima vez",
    ),
    ("Change name", "Mudar nome"),
    ("Change about", "Mudar recado"),
    ("Back to chats", "Voltar às conversas"),
    ("Profile", "Perfil"),
    ("Phone", "Telefone"),
    // Running a group.
    ("Group name", "Nome do grupo"),
    ("Group description", "Descrição do grupo"),
    ("Edit group name", "Editar nome do grupo"),
    ("Edit group description", "Editar descrição do grupo"),
    ("Change group photo", "Mudar foto do grupo"),
    ("Add members", "Adicionar membros"),
    ("Invite via link", "Convidar por link"),
    ("Reset link", "Redefinir link"),
    ("Group link", "Link do grupo"),
    ("Copy link", "Copiar link"),
    ("Forward link via WhatsApp", "Encaminhar link pelo WhatsApp"),
    ("Share link", "Compartilhar link"),
    ("QR code", "Código QR"),
    ("Get link", "Obter link"),
    ("Loading link…", "Carregando link…"),
    ("Manage permissions", "Gerenciar permissões"),
    ("Done", "Concluído"),
    (
        "Only admins have access to this link here.",
        "Somente admins têm acesso a este link aqui.",
    ),
    (
        "Any member can share this link here.",
        "Qualquer membro pode compartilhar este link aqui.",
    ),
    (
        "People need admin approval to join this group.",
        "As pessoas precisam de aprovação de um admin para entrar neste grupo.",
    ),
    (
        "People do not need admin approval to join this group.",
        "As pessoas não precisam de aprovação de um admin para entrar neste grupo.",
    ),
    ("Reset group link?", "Redefinir o link do grupo?"),
    (
        "The old link will stop working. Anyone with it will no longer be able to join; the new link is copied for you.",
        "O link antigo deixará de funcionar. Quem o tiver não poderá mais entrar; o novo link é copiado para você.",
    ),
    (
        "Link copied — paste it anywhere to share",
        "Link copiado — cole em qualquer lugar para compartilhar",
    ),
    (
        "QR code could not be made for this link.",
        "Não foi possível criar o código QR deste link.",
    ),
    (
        "Group link sent to {count} chats.",
        "Link do grupo enviado para {count} conversas.",
    ),
    (
        "Group link sent to {sent}; {failed} could not be reached.",
        "Link do grupo enviado para {sent}; {failed} não puderam ser alcançados.",
    ),
    ("Link copied", "Link copiado"),
    (
        "Only admins can send messages",
        "Só admins podem enviar mensagens",
    ),
    (
        "Only admins can edit group info",
        "Só admins podem editar os dados do grupo",
    ),
    ("{count} asking to join", "{count} pedindo para entrar"),
    ("Approve", "Aprovar"),
    ("Decline", "Recusar"),
    ("Leave group", "Sair do grupo"),
    ("Leave this group?", "Sair deste grupo?"),
    (
        "You will stop getting its messages. An admin can add you again.",
        "Você deixará de receber as mensagens dele. Um admin pode adicionar você de novo.",
    ),
    ("Cancel", "Cancelar"),
    ("Share recent messages", "Compartilhar mensagens recentes"),
    (
        "Send recent messages to {name}?",
        "Enviar mensagens recentes para {name}?",
    ),
    ("Not now", "Agora não"),
    (
        "Send invite link to them",
        "Enviar link de convite para eles",
    ),
    ("Copy invite link", "Copiar link de convite"),
    (
        "Sending the invite link\u{2026}",
        "Enviando o link de convite\u{2026}",
    ),
    (
        "Invite link sent to {count}. They join by tapping it; share recent messages only after they join.",
        "Link de convite enviado para {count}. Eles entram tocando nele; compartilhe mensagens recentes somente depois que entrarem.",
    ),
    (
        "The invite link could not be sent. Copy it from Group link and send it to them yourself.",
        "Não foi possível enviar o link de convite. Copie em Link do grupo e envie você mesmo.",
    ),
    (
        "Invite link sent to {sent}; {failed} could not be reached. Copy it from Group link for them.",
        "Link de convite enviado para {sent}; {failed} não puderam ser alcançados. Copie em Link do grupo para eles.",
    ),
    (
        "{count} could not be added: their privacy settings do not allow being added. They are not in the group and received nothing. Invite link copied: send it to them, and share recent messages only after they join.",
        "{count} não puderam ser adicionados: as configurações de privacidade deles não permitem. Eles não estão no grupo e não receberam nada. Link de convite copiado: envie para eles e compartilhe mensagens recentes somente depois que entrarem.",
    ),
    (
        "{count} could not be added: their privacy settings do not allow being added. They are not in the group and received nothing. Send them the invite link below, and share recent messages only after they join.",
        "{count} não puderam ser adicionados: as configurações de privacidade deles não permitem. Eles não estão no grupo e não receberam nada. Envie o link de convite abaixo e compartilhe mensagens recentes somente depois que entrarem.",
    ),
    ("They are already in the group.", "Eles já estão no grupo."),
    (
        "Recent messages were not shared: no recent text messages here can be shared.",
        "Mensagens recentes não foram compartilhadas: nenhuma mensagem de texto recente aqui pode ser compartilhada.",
    ),
    (
        "WhatsApp accepted {count} recent messages for them. If they see nothing, ask them to open the group, then share again from their menu.",
        "O WhatsApp aceitou {count} mensagens recentes para eles. Se não virem nada, peça para abrirem o grupo e compartilhe novamente pelo menu deles.",
    ),
    (
        "Share recent messages ({reason})",
        "Compartilhar mensagens recentes ({reason})",
    ),
    (
        "disappearing messages are on",
        "as mensagens temporárias estão ativadas",
    ),
    ("members only", "somente membros"),
    ("admins only", "somente admins"),
    (
        "Recent messages cannot be shared here: {reason}.",
        "Mensagens recentes não podem ser compartilhadas aqui: {reason}.",
    ),
    (
        "Press the menu beside the new member, then Share recent messages.",
        "Pressione o menu ao lado do novo membro e depois Compartilhar mensagens recentes.",
    ),
    (
        "Choose the new member below, then how many recent messages to send them.",
        "Escolha o novo membro abaixo e quantas mensagens recentes enviar.",
    ),
    (
        "Member added. Recent messages cannot be shared here: {reason}.",
        "Membro adicionado. Mensagens recentes não podem ser compartilhadas aqui: {reason}.",
    ),
    (
        "Member added. Press the menu beside them, then Share recent messages.",
        "Membro adicionado. Pressione o menu ao lado dele e depois Compartilhar mensagens recentes.",
    ),
    ("Last {count} messages", "Últimas {count} mensagens"),
    (
        "Sharing recent messages…",
        "Compartilhando mensagens recentes…",
    ),
    (
        "Shared {count} recent messages with them.",
        "{count} mensagens recentes compartilhadas com a pessoa.",
    ),
    (
        "Recent messages were not shared: {reason}.",
        "As mensagens recentes não foram compartilhadas: {reason}.",
    ),
    (
        "Sharing recent messages failed: {reason}",
        "Falha ao compartilhar mensagens recentes: {reason}",
    ),
    (
        "Sharing recent messages failed: {error}",
        "Falha ao compartilhar mensagens recentes: {error}",
    ),
    ("Make group admin", "Tornar admin do grupo"),
    ("Dismiss as admin", "Remover como admin"),
    ("Remove from group", "Remover do grupo"),
    (
        "Could not rename the group: {error}",
        "Não foi possível renomear o grupo: {error}",
    ),
    (
        "Could not change the description: {error}",
        "Não foi possível mudar a descrição: {error}",
    ),
    (
        "Could not change the group's members: {error}",
        "Não foi possível mudar os membros do grupo: {error}",
    ),
    (
        "{count} could not be added or changed: their privacy settings may not allow it",
        "{count} não puderam ser adicionados ou alterados: a privacidade deles pode não permitir",
    ),
    (
        "Could not change the group's settings: {error}",
        "Não foi possível mudar as configurações do grupo: {error}",
    ),
    (
        "Could not get the invite link: {error}",
        "Não foi possível obter o link de convite: {error}",
    ),
    (
        "Could not answer the request: {error}",
        "Não foi possível responder ao pedido: {error}",
    ),
    // Notes and follow-ups.
    ("Notes & tags", "Notas e tags"),
    ("Edit", "Editar"),
    ("Add", "Adicionar"),
    (
        "Kept on this computer only; not synced to your phone.",
        "Guardado só neste computador; não sincroniza com seu celular.",
    ),
    ("No notes yet.", "Nenhuma nota ainda."),
    ("Notes", "Notas"),
    ("Company", "Empresa"),
    ("Role", "Cargo"),
    ("Site", "Local"),
    ("Tags", "Etiquetas"),
    ("New tag", "Nova etiqueta"),
    ("Add tag", "Adicionar etiqueta"),
    ("Remove tag", "Remover etiqueta"),
    ("Follow up", "Acompanhar em"),
    ("Follow up on", "Acompanhar em"),
    ("Pick a date", "Escolher uma data"),
    ("Clear date", "Limpar data"),
    ("Remind if no reply", "Lembrar se não responder"),
    ("Remind if no reply in", "Lembrar se não responder em"),
    ("in {days} days", "em {days} dias"),
    ("waiting since {date}", "aguardando desde {date}"),
    ("Export notes (CSV)", "Exportar notas (CSV)"),
    ("1 day", "1 dia"),
    ("3 days", "3 dias"),
    ("7 days", "7 dias"),
    ("Custom", "Personalizado"),
    ("Days", "Dias"),
    (
        "days after my last message",
        "dias após minha última mensagem",
    ),
    (
        "The timer counts from my last outgoing message to this chat and stops when they reply.",
        "O prazo conta da minha última mensagem enviada para esta conversa e para quando a pessoa responde.",
    ),
    ("Save", "Salvar"),
    // Group tools.
    ("Group tools", "Ferramentas do grupo"),
    (
        "Only group admins can export the member list, see inactive members or add members in bulk.",
        "Só admins do grupo podem exportar a lista de membros, ver membros inativos ou adicionar membros em massa.",
    ),
    ("Export members (CSV)", "Exportar membros (CSV)"),
    (
        "Export saved contacts (CSV)",
        "Exportar contatos salvos (CSV)",
    ),
    (
        "Export unsaved contacts (CSV)",
        "Exportar contatos não salvos (CSV)",
    ),
    ("Copy numbers", "Copiar números"),
    ("Copy unsaved numbers", "Copiar números não salvos"),
    ("{count} numbers copied", "{count} números copiados"),
    (
        "{count} numbers copied; {missing} members share no number",
        "{count} números copiados; {missing} membros não compartilham número",
    ),
    ("No numbers to copy", "Nenhum número para copiar"),
    ("Inactive members", "Membros inativos"),
    ("Add members in bulk", "Adicionar membros em massa"),
    ("Member list exported", "Lista de membros exportada"),
    (
        "Could not export the member list",
        "Não foi possível exportar a lista de membros",
    ),
    (
        "No folder to save the member list in",
        "Nenhuma pasta para salvar a lista de membros",
    ),
    (
        "Based only on the message history on this computer: someone who wrote before it linked, or in history never loaded here, looks inactive.",
        "Baseado só no histórico de mensagens neste computador: quem escreveu antes da conexão, ou em histórico nunca carregado aqui, parece inativo.",
    ),
    ("30 days", "30 dias"),
    ("90 days", "90 dias"),
    ("Never wrote", "Nunca escreveu"),
    (
        "Reading the history on this computer…",
        "Lendo o histórico neste computador…",
    ),
    (
        "Nobody is inactive by this measure.",
        "Ninguém está inativo por essa medida.",
    ),
    ("{count} inactive members", "{count} membros inativos"),
    (
        "No messages in the history on this computer",
        "Nenhuma mensagem no histórico neste computador",
    ),
    ("Last wrote {date}", "Escreveu por último em {date}"),
    ("and {count} more", "e mais {count}"),
    ("Paste numbers…", "Colar números…"),
    (
        "One number per line, with country code",
        "Um número por linha, com código do país",
    ),
    (
        "One number per line or split by commas, with country code. They are added one by one; anyone whose privacy settings refuse is listed afterwards.",
        "Um número por linha ou separados por vírgulas, com código do país. Eles são adicionados um a um; quem a privacidade recusar aparece na lista depois.",
    ),
    ("Check numbers", "Conferir números"),
    (
        "Adding {done} of {total}…",
        "Adicionando {done} de {total}…",
    ),
    ("Stop", "Parar"),
    ("{added} of {total} added", "{added} de {total} adicionados"),
    ("Could not be added:", "Não puderam ser adicionados:"),
    (
        "their privacy settings may not allow being added",
        "a privacidade deles pode não permitir serem adicionados",
    ),
    ("Add {count} members?", "Adicionar {count} membros?"),
    (
        "They are added one by one. Anyone whose privacy settings refuse being added is listed afterwards.",
        "Eles são adicionados um a um. Quem a privacidade recusar aparece na lista depois.",
    ),
    (
        "{count} already in the group, skipped",
        "{count} já estão no grupo, ignorados",
    ),
    (
        "{count} could not be read as numbers: {list}",
        "{count} não puderam ser lidos como números: {list}",
    ),
    (
        "Could not leave the group: {error}",
        "Não foi possível sair do grupo: {error}",
    ),
    ("Keep media folder", "Manter a pasta de mídia"),
    (
        "Downloaded files stay where they are. Turn off to delete them too.",
        "Os arquivos baixados ficam onde estão. Desative para apagá-los também.",
    ),
    ("Make a full backup first", "Fazer um backup completo antes"),
    (
        "Off: no backup. On: pick a folder; log out waits until it finishes.",
        "Desativado: sem backup. Ativado: escolha uma pasta; a saída espera terminar.",
    ),
    (
        "Account data is deleted; no backup copy is left behind.",
        "Os dados da conta são apagados; nenhuma cópia de backup fica para trás.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

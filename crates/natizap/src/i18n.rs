//! The interface's language: every crate's catalog, installed at startup
//! and again whenever the user picks another language.

use gpui::{App, Entity};
use natizap_themes::{LanguageChosen, ThemeBook};
use natizap_ui::{Catalog, set_language};

/// Every crate's translations.
const CATALOGS: &[Catalog] = &[
    PT_BR,
    natizap_ui::i18n::PT_BR,
    natizap_protocol::PT_BR,
    natizap_themes::PT_BR,
    natizap_calendar::PT_BR,
    natizap_tasks::PT_BR,
    natizap_channels::PT_BR,
    natizap_groups::PT_BR,
    natizap_session::PT_BR,
    natizap_messages::PT_BR,
    natizap_chats::PT_BR,
    natizap_contacts::PT_BR,
    natizap_status::PT_BR,
    natizap_stickers::PT_BR,
    natizap_notifications::PT_BR,
    natizap_calls::PT_BR,
    natizap_mcp::PT_BR,
    natizap_backup::PT_BR,
    natizap_lock::PT_BR,
    natizap_accounts::PT_BR,
    natizap_update::PT_BR,
    natizap_tray::PT_BR,
    natizap_player::PT_BR,
];

/// The binary's own text: the rail, the settings' categories, what shows
/// with no chat open and the shortcuts it declares.
const PT_BR: Catalog = &[
    ("Restore backup or media folder", "Restaurar backup ou pasta de mídia"),
    ("Use default media folder", "Usar pasta de mídia padrão"),
    ("I have existing media folder", "Tenho uma pasta de mídia existente"),
    ("OK", "OK"),
    // A pasted WhatsApp link (fix441).
    (
        "That WhatsApp link is not valid",
        "Esse link do WhatsApp não é válido",
    ),
    (
        "Paste a whole link: wa.me/<number>, api.whatsapp.com/send?phone=<number>, or chat.whatsapp.com/<code> for a group. A wa.me/message/… business link cannot be opened here, because the number is not in the link.",
        "Cole um link inteiro: wa.me/<número>, api.whatsapp.com/send?phone=<número> ou chat.whatsapp.com/<código> para um grupo. Um link comercial wa.me/message/… não pode ser aberto aqui, porque o número não está no link.",
    ),
    ("Joining group…", "Entrando no grupo…"),
    (
        "Asking WhatsApp to join the group this invite link names.",
        "Pedindo ao WhatsApp para entrar no grupo deste link de convite.",
    ),
    ("Request sent", "Solicitação enviada"),
    (
        "This group needs an admin's approval. You will be in it once an admin approves the request.",
        "Este grupo precisa da aprovação de um admin. Você entrará quando um admin aprovar a solicitação.",
    ),
    (
        "Could not join that group",
        "Não foi possível entrar nesse grupo",
    ),
    (
        "WhatsApp would not join it: {error}. The invite link may have been reset or may no longer work.",
        "O WhatsApp não deixou entrar: {error}. O link de convite pode ter sido redefinido ou não funcionar mais.",
    ),
    ("Group", "Grupo"),
    ("Your device is linked. Choose where media goes on this device; coming media goes there too.", "Seu dispositivo está conectado. Escolha onde a mídia fica neste dispositivo; a mídia futura também vai para lá."),
    ("Before linking, choose first, then scan the QR code. Restore a backup or use your existing media folder so old downloads stay linked to their messages. Media default: Downloads\\YAYAChats.", "Antes de conectar, escolha primeiro e depois leia o código QR. Restaure um backup ou use sua pasta de mídia existente para os downloads antigos continuarem ligados às mensagens. Padrão de mídia: Downloads\\YAYAChats."),
    ("Restore backup", "Restaurar backup"),
    ("Change media folder", "Alterar pasta de mídia"),
    ("Use this folder for media", "Usar esta pasta para mídia"),
    ("Media folder:", "Pasta de mídia:"),
    (
        "Before linking, choose first, then scan the QR code. Restore a backup, use your existing media folder so old downloads stay linked to their messages, or change the media folder. Media default: Downloads\\YAYAChats. Change it before linking if restored and coming media should go elsewhere.",
        "Antes de conectar, escolha primeiro e depois leia o código QR. Restaure um backup, use sua pasta de mídia existente para os downloads antigos continuarem ligados às mensagens, ou altere a pasta de mídia. Padrão de mídia: Downloads\\YAYAChats. Altere antes de conectar se a mídia restaurada e a futura devem ir para outro lugar.",
    ),
    ("Restore a backup first", "Restaurar um backup primeiro"),
    ("Use existing media folder", "Usar pasta de mídia existente"),
    ("Use this media folder", "Usar esta pasta de mídia"),
    ("Choose data folder", "Escolher pasta de dados"),
    (
        "Keep YAYAChats data in this folder",
        "Manter os dados do YAYAChats nesta pasta",
    ),
    ("Back to linking", "Voltar para conectar"),
    (
        "Restoring a backup? Do it before linking: after the restart, link again with the QR code — the link is never in a backup.",
        "Vai restaurar um backup? Faça isso antes de conectar: depois de reiniciar, conecte de novo com o código QR — a conexão nunca está no backup.",
    ),
    ("Chats", "Conversas"),
    ("Downloads", "Downloads"),
    ("Storage", "Armazenamento"),
    ("Status", "Status"),
    ("Status · new updates", "Status · novas atualizações"),
    ("Calls", "Chamadas"),
    ("Calendar", "Agenda"),
    ("Tasks", "Tarefas"),
    ("Tasks · overdue", "Tarefas · atrasadas"),
    (
        "Select a task to see its checklist and details",
        "Selecione uma tarefa para ver a lista e os detalhes",
    ),
    ("Channels", "Canais"),
    ("Communities", "Comunidades"),
    (
        "Pick a group to open its chat",
        "Escolha um grupo para abrir a conversa",
    ),
    (
        "Pick a channel to read it here",
        "Escolha um canal para ler aqui",
    ),
    ("Calendar · plans to add", "Agenda · planos para adicionar"),
    ("Settings", "Configurações"),
    ("Profile", "Perfil"),
    ("Appearance", "Aparência"),
    ("Notifications", "Notificações"),
    ("Agents", "Agentes"),
    ("Privacy", "Privacidade"),
    ("Tray", "Bandeja"),
    ("About", "Sobre"),
    (
        "Pick a chat to read it here",
        "Escolha uma conversa para ler aqui",
    ),
    ("Go to a chat", "Ir para uma conversa"),
    ("Start a new chat", "Começar uma conversa"),
    (
        "Pick someone's status to watch it",
        "Escolha o status de alguém para ver",
    ),
    (
        "Pick a call to open its chat",
        "Escolha uma chamada para abrir a conversa",
    ),
    (
        "Pick an event to open its chat",
        "Escolha um evento para abrir a conversa",
    ),
    (
        "End-to-end encrypted",
        "Protegido com a criptografia de ponta a ponta",
    ),
    ("Forward to", "Encaminhar para"),
    ("Send to", "Enviar para"),
    ("Share contacts", "Compartilhar contatos"),
    ("Next", "Avançar"),
    ("Add", "Adicionar"),
    ("Connecting…", "Conectando…"),
    ("Syncing chats…", "Sincronizando conversas…"),
    ("Not linked", "Não conectado"),
    ("Unlinked", "Desconectado"),
    (
        "WhatsApp removed this device. Your chats and history stay on this computer — nothing was deleted. Link again to send and receive.",
        "O WhatsApp removeu este aparelho. Suas conversas e seu histórico ficam neste computador — nada foi apagado. Conecte de novo para enviar e receber.",
    ),
    ("Offline", "Offline"),
    ("Reconnecting…", "Reconectando…"),
    (
        "The connection dropped. YAYAChats keeps trying.",
        "A conexão caiu. O YAYAChats continua tentando.",
    ),
    ("General", "Geral"),
    ("Go to", "Ir para"),
    ("Conversation", "Conversa"),
    ("Keyboard shortcuts", "Atalhos de teclado"),
    ("Command palette", "Paleta de comandos"),
    ("Go back", "Voltar"),
    ("Go forward", "Avançar"),
    ("Components", "Componentes"),
    ("Restart", "Reiniciar"),
    ("Panes", "Painéis"),
    ("Split right", "Dividir à direita"),
    ("Open chat in new tab", "Abrir conversa em nova guia"),
    ("Open chat in split", "Abrir conversa dividida"),
    ("Split down", "Dividir abaixo"),
    ("New tab", "Nova guia"),
    ("New tab (Ctrl+T)", "Nova guia (Ctrl+T)"),
    (
        "Passing tab: send a message or double click to keep it",
        "Guia de passagem: mande uma mensagem ou clique duas vezes para fixá-la",
    ),
    ("Close tab", "Fechar guia"),
    ("Next tab", "Próxima guia"),
    ("Previous tab", "Guia anterior"),
    ("New space", "Novo espaço"),
    ("Next space", "Próximo espaço"),
    ("Previous space", "Espaço anterior"),
    ("Space {n}", "Espaço {n}"),
    ("Maximize pane", "Maximizar painel"),
    ("Move between panes", "Mover entre painéis"),
    ("Pane right", "Painel à direita"),
    ("Pane above", "Painel acima"),
    ("Pane below", "Painel abaixo"),
    // fix594: shortcut names the catalog lacked.
    ("Zoom reset", "Redefinir zoom"),
    ("Account 1 to 9", "Conta 1 a 9"),
];

/// Speaks the language `themes` keeps, and follows the user's choice.
pub(crate) fn follow(themes: &Entity<ThemeBook>, cx: &mut App) {
    let language = themes.read(cx).language();
    set_language(language, CATALOGS, cx);
    cx.subscribe(themes, |_, LanguageChosen(language), cx| {
        set_language(*language, CATALOGS, cx);
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn every_catalog_is_sound() {
        for catalog in CATALOGS {
            natizap_ui::i18n::check(catalog);
        }
    }

    #[test]
    fn every_shortcut_reads_in_portuguese() {
        let translated: std::collections::HashSet<&str> = CATALOGS
            .iter()
            .flat_map(|catalog| catalog.iter().map(|(english, _)| *english))
            .collect();
        for group in crate::keys::hotkeys().iter() {
            assert!(
                translated.contains(group.title()),
                "{:?} has no translation",
                group.title()
            );
            for hotkey in group.listed() {
                assert!(
                    translated.contains(hotkey.what()),
                    "{:?} has no translation",
                    hotkey.what()
                );
            }
        }
    }

    #[test]
    fn a_text_reads_the_same_in_every_crate() {
        let mut seen: HashMap<&str, &str> = HashMap::new();
        for (english, translated) in CATALOGS.iter().flat_map(|catalog| catalog.iter()) {
            if let Some(before) = seen.insert(english, translated) {
                assert_eq!(before, *translated, "{english:?} is translated two ways");
            }
        }
    }
}

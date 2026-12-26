//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Task due", "Tarefa vencida"),
    (
        "A task you asked to be reminded of",
        "Uma tarefa da qual você pediu para ser lembrado",
    ),
    ("{chat} · {count} messages", "{chat} · {count} mensagens"),
    ("New message", "Nova mensagem"),
    ("{count} new messages", "{count} novas mensagens"),
    ("Mark as read", "Marcar como lida"),
    ("Reply", "Responder"),
    ("Send", "Enviar"),
    ("Type a message", "Digite uma mensagem"),
    ("Loading messages…", "Carregando mensagens…"),
    ("Close", "Fechar"),
    ("Someone", "Alguém"),
    (
        "New messages arrived while you were offline",
        "Chegaram novas mensagens enquanto você estava offline",
    ),
    ("Messages", "Mensagens"),
    ("Groups", "Grupos"),
    ("Play a sound", "Tocar um som"),
    ("Bubble", "Bolha"),
    ("Remove bubble", "Remover bolha"),
    ("Marimba", "Marimba"),
    ("Soft", "Suave"),
    ("Sounds for other chats", "Sons de outras conversas"),
    ("Chime for other chats", "Tocar para outras conversas"),
    ("System notifications", "Notificações do sistema"),
    (
        "While YAYAChats is in the background, show new messages in the system's notifications.",
        "Enquanto o YAYAChats estiver em segundo plano, mostrar as novas mensagens nas notificações do sistema.",
    ),
    (
        "Muted and archived chats: notify only when mentioned",
        "Conversas silenciadas e arquivadas: notificar só quando mencionado",
    ),
    (
        "Contacts: show message text",
        "Contatos: mostrar o texto da mensagem",
    ),
    (
        "Contacts: show image preview",
        "Contatos: mostrar prévia da imagem",
    ),
    (
        "Groups: show message text",
        "Grupos: mostrar o texto da mensagem",
    ),
    (
        "Groups: show image preview",
        "Grupos: mostrar prévia da imagem",
    ),
    ("In notifications", "Nas notificações"),
    (
        "Photo and caption in notifications",
        "Foto e legenda nas notificações",
    ),
    ("Preview hidden for", "Prévia oculta para"),
    ("Reminder · {chat}", "Lembrete · {chat}"),
    ("Alert: {word} · {chat}", "Alerta: {word} · {chat}"),
    ("Alert words", "Palavras de alerta"),
    (
        "Incoming only. Snoozed/locked stay silent.",
        "Só recebidas. Adiadas/bloqueadas ficam silenciosas.",
    ),
    ("Add a word or phrase", "Adicionar uma palavra ou frase"),
    ("Get through Do Not Disturb", "Passar pelo Não perturbe"),
    (
        "A message you asked to be reminded of",
        "Uma mensagem que você pediu para lembrar",
    ),
    ("Do not disturb", "Não perturbe"),
    ("Now", "Agora"),
    ("Until {time}", "Até {time}"),
    ("Until tomorrow, {time}", "Até amanhã, {time}"),
    ("Until {date}, {time}", "Até {date}, {time}"),
    ("Until you turn it off", "Até você desativar"),
    ("Turn off Do not disturb", "Desativar o Não perturbe"),
    ("Except chats let through", "Exceto conversas liberadas"),
    ("For 1 hour", "Por 1 hora"),
    ("Until tomorrow morning", "Até amanhã de manhã"),
    ("Until I turn it off", "Até eu desativar"),
    ("Schedule", "Agendamento"),
    ("On a schedule", "Em horários definidos"),
    ("On chosen days and times", "Nos dias e horários escolhidos"),
    ("Mon", "Seg"),
    ("Tue", "Ter"),
    ("Wed", "Qua"),
    ("Thu", "Qui"),
    ("Fri", "Sex"),
    ("Sat", "Sáb"),
    ("Sun", "Dom"),
    ("From", "Das"),
    ("To", "Até as"),
    ("30 minutes earlier", "30 minutos antes"),
    ("30 minutes later", "30 minutos depois"),
    ("Chats that get through", "Conversas que passam"),
    (
        "Chime and ring during Do not disturb",
        "Toca durante Não perturbe",
    ),
    ("None yet", "Nenhuma ainda"),
    ("Stop letting through", "Parar de deixar passar"),
    ("Custom sound", "Som personalizado"),
    ("Built-in tones", "Tons incorporados"),
    ("Choose notification sound", "Escolher som de notificação"),
    ("Choose file…", "Escolher arquivo…"),
    ("Remove", "Remover"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

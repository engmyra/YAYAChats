//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("{chat} · {count} messages", "{chat} · {count} mensagens"),
    ("New message", "Nova mensagem"),
    ("{count} new messages", "{count} novas mensagens"),
    ("Mark as read", "Marcar como lida"),
    ("Reply", "Responder"),
    ("Send", "Enviar"),
    ("Someone", "Alguém"),
    (
        "New messages arrived while you were offline",
        "Chegaram novas mensagens enquanto você estava offline",
    ),
    ("Messages", "Mensagens"),
    ("Groups", "Grupos"),
    ("Play a sound", "Tocar um som"),
    ("Bubble", "Bolha"),
    ("Marimba", "Marimba"),
    ("Soft", "Suave"),
    ("Sounds for other chats", "Sons de outras conversas"),
    (
        "While YAYAChats is in use, chime for chats other than the one open.",
        "Enquanto o YAYAChats estiver em uso, tocar para conversas além da que está aberta.",
    ),
    ("System notifications", "Notificações do sistema"),
    (
        "While YAYAChats is in the background, show new messages in the system's notifications.",
        "Enquanto o YAYAChats estiver em segundo plano, mostrar as novas mensagens nas notificações do sistema.",
    ),
    ("Show message preview", "Mostrar prévia da mensagem"),
    (
        "Muted and archived chats: notify only when mentioned",
        "Conversas silenciadas e arquivadas: notificar só quando mencionado",
    ),
    (
        "Show what the message says in the notification, not just who sent it.",
        "Mostrar o conteúdo da mensagem na notificação, não só quem a enviou.",
    ),
    ("Reminder · {chat}", "Lembrete · {chat}"),
    ("Alert: {word} · {chat}", "Alerta: {word} · {chat}"),
    ("Alert words", "Palavras de alerta"),
    (
        "An incoming message with one of these words or phrases chimes and notifies even in a muted or archived chat. Snoozed and locked chats stay silent. Your own sent messages never alert. Case and accents do not matter.",
        "Uma mensagem recebida com uma destas palavras ou frases toca e notifica mesmo numa conversa silenciada ou arquivada. Conversas adiadas e trancadas continuam silenciosas. As suas mensagens enviadas nunca alertam. Maiúsculas e acentos não importam.",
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
    (
        "No sounds and no notifications, except from the chats you let through.",
        "Sem sons e sem notificações, exceto das conversas que você deixar passar.",
    ),
    ("For 1 hour", "Por 1 hora"),
    ("Until tomorrow morning", "Até amanhã de manhã"),
    ("Until I turn it off", "Até eu desativar"),
    ("Schedule", "Agendamento"),
    ("On a schedule", "Em horários definidos"),
    (
        "Turns on by itself on the days and at the times you choose.",
        "Ativa sozinho nos dias e horários que você escolher.",
    ),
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
        "Their messages chime and show, and their calls ring, even during Do not disturb. Let a chat through from its menu in the chat list.",
        "As mensagens delas tocam e aparecem, e as chamadas tocam, mesmo no Não perturbe. Deixe uma conversa passar pelo menu dela na lista de conversas.",
    ),
    ("None yet", "Nenhuma ainda"),
    ("Stop letting through", "Parar de deixar passar"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

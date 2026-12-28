//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Connecting…", "Conectando…"),
    ("Reaching WhatsApp.", "Falando com o WhatsApp."),
    ("Linked", "Aparelho conectado"),
    (
        "Bringing your chats over from your phone…",
        "Trazendo suas conversas do celular…",
    ),
    ("Connected", "Conectado"),
    ("Opening your chats…", "Abrindo suas conversas…"),
    ("Reconnecting…", "Reconectando…"),
    (
        "The connection dropped. YAYAChats keeps trying.",
        "A conexão caiu. O YAYAChats continua tentando.",
    ),
    ("The code expired", "O código expirou"),
    (
        "Codes refresh for a few minutes, then stop until you ask for a new one.",
        "Os códigos se renovam por alguns minutos e param até você pedir um novo.",
    ),
    ("Show a new code", "Mostrar um novo código"),
    (
        "This computer was unlinked",
        "Este computador foi desconectado",
    ),
    (
        "It was removed from Linked devices on your phone. Link it again to keep using YAYAChats.",
        "Ele foi removido dos Aparelhos conectados no seu celular. Conecte de novo para continuar usando o YAYAChats.",
    ),
    ("Link again", "Conectar de novo"),
    (
        "YAYAChats could not connect",
        "O YAYAChats não conseguiu se conectar",
    ),
    ("Try again", "Tentar de novo"),
    (
        "WhatsApp sent a pairing code that cannot be shown as a QR code.",
        "O WhatsApp enviou um código de conexão que não cabe em um QR code.",
    ),
    ("Linking failed: {reason}", "A conexão falhou: {reason}"),
    (
        "The phone's WhatsApp does not support linked devices. Update it and try again.",
        "O WhatsApp do celular não aceita aparelhos conectados. Atualize-o e tente de novo.",
    ),
    (
        "This account was opened in another YAYAChats instance.",
        "Esta conta foi aberta em outro YAYAChats.",
    ),
    (
        "WhatsApp rejected this client version. YAYAChats needs an update.",
        "O WhatsApp recusou esta versão. O YAYAChats precisa ser atualizado.",
    ),
    (
        "WhatsApp refused the connection: {reason}",
        "O WhatsApp recusou a conexão: {reason}",
    ),
    (
        "The account is temporarily banned for {minutes} min.",
        "A conta está suspensa temporariamente por {minutes} min.",
    ),
    (
        "Open WhatsApp on your phone",
        "Abra o WhatsApp no seu celular",
    ),
    (
        "Go to Settings, then Linked devices",
        "Vá em Configurações e depois em Aparelhos conectados",
    ),
    (
        "Tap Link a device and point the camera here",
        "Toque em Conectar um aparelho e aponte a câmera para cá",
    ),
    (
        "Link YAYAChats to your phone",
        "Conecte o YAYAChats ao seu celular",
    ),
    (
        "Messages stay end-to-end encrypted and are kept on this computer.",
        "As mensagens continuam com criptografia de ponta a ponta e ficam guardadas neste computador.",
    ),
    (
        "Link with phone number instead",
        "Conectar com o número de telefone",
    ),
    (
        "Link with phone number",
        "Conectar com o número de telefone",
    ),
    (
        "Tap Link a device, then Link with phone number instead",
        "Toque em Conectar um aparelho e depois em Conectar com o número de telefone",
    ),
    ("Type the code shown here", "Digite o código mostrado aqui"),
    (
        "Phone number with country code",
        "Número de telefone com código do país",
    ),
    (
        "The code stands for about {minutes} minutes.",
        "O código vale por cerca de {minutes} minutos.",
    ),
    ("Asking WhatsApp…", "Pedindo ao WhatsApp…"),
    ("Get a new code", "Pedir um novo código"),
    ("Get code", "Pedir código"),
    ("Back to QR code", "Voltar ao código QR"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

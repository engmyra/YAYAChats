//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Accounts", "Contas"),
    ("Account", "Conta"),
    ("Not linked yet", "Ainda não conectada"),
    ("Shown now", "Na tela"),
    ("Show", "Mostrar"),
    ("Remove for good", "Remover de vez"),
    (
        "Unlink and delete this account's data here",
        "Desconectar e apagar os dados desta conta aqui",
    ),
    (
        "Every account stays connected and notifies, whichever one the \
         window shows.",
        "Todas as contas continuam conectadas e notificando, seja qual for \
         a da tela.",
    ),
    ("Add account", "Adicionar conta"),
    ("Log out", "Sair"),
    ("Log out for good", "Sair de vez"),
    (
        "Unlink this device and delete this account's data here at the next start; downloaded files are kept unless you choose to delete them",
        "Desconectar este aparelho e apagar os dados desta conta aqui na próxima abertura; os arquivos baixados são mantidos, salvo se você escolher apagá-los",
    ),
    (
        "Delete downloaded files too",
        "Apagar também os arquivos baixados",
    ),
    (
        "Downloaded files are kept unless you turn this on.",
        "Os arquivos baixados são mantidos, salvo se você ativar isto.",
    ),
];

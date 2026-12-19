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
        "All accounts stay connected",
        "Todas as contas ficam conectadas",
    ),
    ("Add account", "Adicionar conta"),
    ("Log out", "Sair"),
    ("Log out for good", "Sair de vez"),
    (
        "Delete account data at next start",
        "Excluir os dados da conta ao reiniciar",
    ),
    (
        "Delete downloaded files too",
        "Apagar também os arquivos baixados",
    ),
    (
        "Downloaded files are kept unless you turn this on.",
        "Os arquivos baixados são mantidos, salvo se você ativar isto.",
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
];

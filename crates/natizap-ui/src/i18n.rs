//! The interface in the user's language. Text is written in English in
//! the code and looked up by that English when drawn, so a string missing
//! from a catalog still shows, in English, and every `&'static str` label,
//! wherever it comes from, can be translated where it is drawn.
//!
//! Each crate keeps its own catalog beside its code (a [`Catalog`] named
//! `PT_BR` in its `i18n` module); the binary hands them all to
//! [`set_language`] at startup and whenever the user picks another
//! language. Read text with [`Tr::tr`] (`cx.tr("Calls")`); text with
//! values in it names them in braces, filled with [`fill`].

use std::collections::HashMap;

use chrono::{Datelike as _, NaiveDate, Weekday};
use gpui::{App, Global};

/// A crate's translations: each English text and what it reads in the
/// language.
pub type Catalog = &'static [(&'static str, &'static str)];

/// A language the interface comes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// English, the language the code is written in.
    #[default]
    English,
    /// Portuguese as spoken in Brazil.
    Portuguese,
}

impl Language {
    /// Every language, in the order a picker lists them.
    pub const ALL: [Self; 2] = [Self::English, Self::Portuguese];

    /// Its code, as kept in settings files: `en`, `pt-BR`.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Portuguese => "pt-BR",
        }
    }

    /// The language a code names, in the forms `LANG` and settings files
    /// write it (`pt_BR.UTF-8`, `pt-BR`, `pt`).
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        let code = code.trim().to_ascii_lowercase();
        if code.starts_with("pt") {
            Some(Self::Portuguese)
        } else if code.starts_with("en") {
            Some(Self::English)
        } else {
            None
        }
    }

    /// The language the system is set to, English when it is none natizap
    /// speaks.
    #[must_use]
    pub fn system() -> Self {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty())
            .and_then(|value| Self::from_code(&value))
            .unwrap_or_default()
    }

    /// Its name, in itself.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Portuguese => "Português (Brasil)",
        }
    }
}

/// The language in use and its translations: a GPUI global.
#[derive(Debug, Default)]
struct Translations {
    language: Language,
    texts: HashMap<&'static str, &'static str>,
}

impl Global for Translations {}

/// Makes `language` the interface's, with the translations in `catalogs`,
/// one from each crate.
pub fn set_language(language: Language, catalogs: &[Catalog], cx: &mut App) {
    let texts = match language {
        Language::English => HashMap::new(),
        Language::Portuguese => catalogs
            .iter()
            .flat_map(|catalog| catalog.iter().copied())
            .collect(),
    };
    cx.set_global(Translations { language, texts });
    cx.refresh_windows();
}

/// Reads text in the interface's language.
pub trait Tr {
    /// `english` in the language in use; `english` itself when that is
    /// English or the text has no translation.
    fn tr(&self, english: &'static str) -> &'static str;

    /// Like [`Tr::tr`], for text that is not `'static`, such as a
    /// component's stored label.
    fn tr_text<'a>(&self, english: &'a str) -> &'a str;

    /// The language in use.
    fn language(&self) -> Language;
}

impl Tr for App {
    fn tr(&self, english: &'static str) -> &'static str {
        self.try_global::<Translations>()
            .and_then(|translations| translations.texts.get(english).copied())
            .unwrap_or(english)
    }

    fn tr_text<'a>(&self, english: &'a str) -> &'a str {
        self.try_global::<Translations>()
            .and_then(|translations| translations.texts.get(english).copied())
            .unwrap_or(english)
    }

    fn language(&self) -> Language {
        self.try_global::<Translations>()
            .map_or_else(Language::default, |translations| translations.language)
    }
}

/// `text` with each `{name}` in it replaced by its value in `values`.
#[must_use]
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(text.to_owned(), |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

/// A day as it reads, in the language in use: "Today", "Tomorrow",
/// "Friday, 4 December" ("sexta-feira, 4 de dezembro"), with its year
/// when not this one.
#[must_use]
pub fn day_label(date: NaiveDate, today: NaiveDate, cx: &App) -> String {
    if date == today {
        return cx.tr("Today").to_owned();
    }
    if Some(date) == today.succ_opt() {
        return cx.tr("Tomorrow").to_owned();
    }
    if Some(date) == today.pred_opt() {
        return cx.tr("Yesterday").to_owned();
    }
    let template = if date.year() == today.year() {
        cx.tr("{weekday}, {day} {month}")
    } else {
        cx.tr("{weekday}, {day} {month} {year}")
    };
    fill(
        template,
        &[
            ("weekday", cx.tr(weekday_name(date.weekday()))),
            ("day", &date.day().to_string()),
            ("month", cx.tr(month_name(date.month()))),
            ("year", &date.year().to_string()),
        ],
    )
}

/// The English name of `weekday`, to translate.
#[must_use]
pub fn weekday_name(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

/// The English name of month `month` (1 for January), to translate.
#[must_use]
pub fn month_name(month: u32) -> &'static str {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    month
        .checked_sub(1)
        .and_then(|index| NAMES.get(index as usize))
        .copied()
        .unwrap_or_default()
}

/// Checks `catalog`: no text twice, and every `{value}` an English text
/// names kept in its translation. For each crate's own test.
///
/// # Panics
///
/// When the catalog breaks either rule, naming the text.
pub fn check(catalog: Catalog) {
    let mut seen = std::collections::HashSet::new();
    for (english, translated) in catalog {
        assert!(seen.insert(english), "{english:?} is translated twice");
        assert!(
            !translated.trim().is_empty(),
            "{english:?} has an empty translation"
        );
        for value in values(english) {
            assert!(
                translated.contains(&format!("{{{value}}}")),
                "the translation of {english:?} lost {{{value}}}"
            );
        }
    }
}

/// The names in braces in `text`.
fn values(text: &str) -> impl Iterator<Item = &str> {
    text.split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}').map(|(name, _)| name))
}

/// This crate's own translations.
pub const PT_BR: Catalog = &[
    ("Today", "Hoje"),
    ("Tomorrow", "Amanhã"),
    ("Yesterday", "Ontem"),
    ("{weekday}, {day} {month}", "{weekday}, {day} de {month}"),
    (
        "{weekday}, {day} {month} {year}",
        "{weekday}, {day} de {month} de {year}",
    ),
    ("Monday", "segunda-feira"),
    ("Tuesday", "terça-feira"),
    ("Wednesday", "quarta-feira"),
    ("Thursday", "quinta-feira"),
    ("Friday", "sexta-feira"),
    ("Saturday", "sábado"),
    ("Sunday", "domingo"),
    ("January", "janeiro"),
    ("February", "fevereiro"),
    ("March", "março"),
    ("April", "abril"),
    ("May", "maio"),
    ("June", "junho"),
    ("July", "julho"),
    ("August", "agosto"),
    ("September", "setembro"),
    ("October", "outubro"),
    ("November", "novembro"),
    ("December", "dezembro"),
    ("Previous month", "Mês anterior"),
    ("Next month", "Próximo mês"),
    ("Mon", "seg"),
    ("Tue", "ter"),
    ("Wed", "qua"),
    ("Thu", "qui"),
    ("Fri", "sex"),
    ("Sat", "sáb"),
    ("Sun", "dom"),
    ("Hour", "Hora"),
    ("Minute", "Minuto"),
    ("Minimize", "Minimizar"),
    ("Maximize", "Maximizar"),
    ("Restore", "Restaurar"),
    ("Close", "Fechar"),
    ("Undo", "Desfazer"),
    ("Redo", "Refazer"),
    ("Undo (Ctrl+Z)", "Desfazer (Ctrl+Z)"),
    ("Redo (Ctrl+Y)", "Refazer (Ctrl+Y)"),
    ("Settings", "Configurações"),
    ("Search settings", "Buscar nas configurações"),
    ("No settings match", "Nenhuma configuração encontrada"),
    ("Setting", "Configuração"),
    ("Keyboard shortcuts", "Atalhos de teclado"),
    ("Type a command", "Digite um comando"),
    ("Verified business", "Empresa verificada"),
    ("Edit", "Editar"),
    ("Edit and resend", "Editar e reenviar"),
    ("Back to editing", "Voltar a editar"),
    ("Send", "Enviar"),
    ("Save as…", "Salvar como…"),
    ("Copy image", "Copiar imagem"),
    ("Reset", "Recomeçar"),
    ("Arrow and shapes", "Seta e formas"),
    ("Highlight", "Destacar"),
    ("Rectangular box", "Caixa retangular"),
    ("Emoji stamps", "Adesivos de emoji"),
    ("Numbered markers", "Marcadores numerados"),
    ("Mosaic brush", "Pincel mosaico"),
    ("Hide part", "Ocultar parte"),
    ("Eraser", "Borracha"),
    ("Pick a color", "Escolher uma cor"),
    ("Adjust", "Ajustar"),
    ("Filters", "Filtros"),
    ("Border", "Borda"),
    ("Watermark", "Marca d'água"),
    ("Size and quality", "Tamanho e qualidade"),
    ("Flip vertical", "Virar na vertical"),
    ("Arrow", "Seta"),
    ("Line", "Linha"),
    ("Rectangle", "Retângulo"),
    ("Circle", "Círculo"),
    ("Filled", "Preenchido"),
    ("Background", "Fundo"),
    ("Brightness", "Brilho"),
    ("Contrast", "Contraste"),
    ("Saturation", "Saturação"),
    ("Sharpen", "Nitidez"),
    ("Blur", "Desfoque"),
    ("Straighten", "Endireitar"),
    ("Grayscale", "Preto e branco"),
    ("Sepia", "Sépia"),
    ("Invert", "Inverter"),
    ("Add border", "Adicionar borda"),
    ("Add watermark", "Adicionar marca d'água"),
    ("Top left", "Superior esquerdo"),
    ("Top right", "Superior direito"),
    ("Bottom left", "Inferior esquerdo"),
    ("Bottom right", "Inferior direito"),
    ("Original", "Original"),
    ("Copy", "Copiar"),
    ("Copy diagnostics", "Copiar diagnósticos"),
    ("Check for updates", "Procurar atualizações"),
    (
        "Updates come from the YAYAChats fork on GitHub, \
         never from upstream natizap.",
        "As atualizações vêm do fork YAYAChats no GitHub, \
         nunca do natizap original.",
    ),
    ("Copying…", "Copiando…"),
    ("Copied", "Copiado"),
    ("YAYAChats {version}", "YAYAChats {version}"),
    (
        "Copy diagnostics puts the version, build, system, any store \
         warning and the recent log on the clipboard, ready to paste \
         into a report. It holds no message contents, and chat \
         addresses and phone numbers are taken out.",
        "Copiar diagnósticos coloca a versão, a compilação, o sistema, \
         qualquer aviso do armazenamento e o registro recente na área \
         de transferência, prontos para colar em um relatório. Não \
         contém mensagens, e endereços de conversa e números de \
         telefone são removidos.",
    ),
    ("Cut", "Recortar"),
    ("Paste", "Colar"),
    ("Select all", "Selecionar tudo"),
    ("Delete", "Apagar"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_language_codes_as_systems_write_them() {
        assert_eq!(
            Language::from_code("pt_BR.UTF-8"),
            Some(Language::Portuguese)
        );
        assert_eq!(Language::from_code("pt-BR"), Some(Language::Portuguese));
        assert_eq!(Language::from_code("en_US.UTF-8"), Some(Language::English));
        assert_eq!(Language::from_code("de_DE"), None);
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
        }
    }

    #[test]
    fn fills_values_and_keeps_its_own_catalog_sound() {
        assert_eq!(
            fill("Agreed in {chat}", &[("chat", "Família")]),
            "Agreed in Família"
        );
        check(PT_BR);
    }

    #[test]
    #[should_panic(expected = "lost {chat}")]
    fn a_translation_losing_a_value_fails_the_check() {
        check(&[("Agreed in {chat}", "Combinado")]);
    }
}

//! Matching a search in text: whether it is there, and where, telling
//! capitals apart only when asked.

use std::ops::Range;

/// Whether a search tells capitals from small letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Sensitive,
    Insensitive,
}

impl Case {
    /// Whether `text` holds `query` under this rule.
    pub(crate) fn finds(self, text: &str, query: &str) -> bool {
        !occurrences(text, query, self).is_empty()
    }

    /// Whether `text` holds every word of `query`, in any order: the
    /// search reads what is typed as words, not as one phrase (fix353d).
    pub(crate) fn finds_words(self, text: &str, query: &str) -> bool {
        let words: Vec<&str> = query.split_whitespace().collect();
        !words.is_empty() && words.iter().all(|word| self.finds(text, word))
    }
}

/// What kind of message a search looks among.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Any,
    /// Photos and videos.
    Media,
    Documents,
    /// Messages holding a link.
    Links,
    /// Only note hits (fix463): messages found by the local note
    /// beside them. The chat/contact notes and tags beside them
    /// in the results come from the notes book, not this search.
    Notes,
    /// Only messages saved to a topic (fix470), found by their
    /// words or their topic's name.
    Topics,
}

impl Kind {
    pub(crate) const ALL: [Self; 6] = [
        Self::Any,
        Self::Media,
        Self::Documents,
        Self::Links,
        Self::Notes,
        Self::Topics,
    ];

    /// How the search's chips name it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Any => "All",
            Self::Media => "Photos",
            Self::Documents => "Documents",
            Self::Links => "Links",
            Self::Notes => "Notes",
            Self::Topics => "Wallet",
        }
    }

    /// The SQL test that keeps messages of this kind.
    pub(crate) fn sql(self) -> &'static str {
        match self {
            Self::Any => "1",
            Self::Media => "messages.kind IN ('Photo', 'Video')",
            Self::Documents => "messages.kind = 'Document'",
            Self::Links => "(messages.link_url IS NOT NULL OR instr(messages.text, 'http') > 0)",
            Self::Notes => "(messages.local_note IS NOT NULL OR EXISTS \
                (SELECT 1 FROM topic_messages \
                 WHERE topic_messages.chat = messages.chat \
                 AND topic_messages.message_id = messages.id \
                 AND topic_messages.note IS NOT NULL))",
            Self::Topics => "EXISTS (SELECT 1 FROM topic_messages \
                WHERE topic_messages.chat = messages.chat \
                AND topic_messages.message_id = messages.id)",
        }
    }
}

/// `text` in small letters without accents: what the photos' text is kept
/// and looked up as, since the models reading it know no accents.
pub(crate) fn folded(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// Where `query` is in `text`, as byte ranges of `text`, left to right
/// and not overlapping.
pub(crate) fn occurrences(text: &str, query: &str, case: Case) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    match case {
        Case::Sensitive => text
            .match_indices(query)
            .map(|(start, found)| start..start + found.len())
            .collect(),
        Case::Insensitive => {
            // Lowering can change a letter's length (İ, ẞ), so each byte
            // of the lowered text remembers the letter it came from.
            let mut lowered = String::with_capacity(text.len());
            let mut origin: Vec<Range<usize>> = Vec::with_capacity(text.len());
            for (start, ch) in text.char_indices() {
                let letter = start..start + ch.len_utf8();
                for low in ch.to_lowercase() {
                    lowered.push(low);
                    origin.extend(std::iter::repeat_n(letter.clone(), low.len_utf8()));
                }
            }
            lowered
                .match_indices(&query.to_lowercase())
                .filter_map(|(start, found)| {
                    let first = origin.get(start)?;
                    let last = origin.get(start + found.len() - 1)?;
                    Some(first.start..last.end)
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_occurrence_where_it_is() {
        let text = "Não, NÃO e não";
        assert_eq!(
            occurrences(text, "não", Case::Insensitive)
                .into_iter()
                .map(|range| &text[range])
                .collect::<Vec<_>>(),
            ["Não", "NÃO", "não"]
        );
        assert_eq!(occurrences(text, "não", Case::Sensitive).len(), 1);
        assert_eq!(
            occurrences(text, "", Case::Insensitive),
            Vec::<Range<usize>>::new()
        );
    }

    #[test]
    fn finds_arabic_words_in_mixed_direction_text() {
        let text = "مرحبا Hello 123 كيف حالك";
        let found = occurrences(text, "كيف", Case::Insensitive);
        assert_eq!(
            found.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["كيف"]
        );
        assert!(Case::Insensitive.finds(text, "مرحبا"));
        assert!(!Case::Insensitive.finds(text, "وداعا"));
    }

    #[test]
    fn maps_letters_whose_lowered_form_grows_back_to_the_text() {
        // İ lowers to two characters.
        let text = "aİb";
        let found = occurrences(text, "b", Case::Insensitive);
        assert_eq!(
            found.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["b"]
        );
        assert!(Case::Insensitive.finds(text, "İ"));
    }
}

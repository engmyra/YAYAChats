//! Typing suggestions over the composer: while a word is being typed, a
//! strip offers completions for it — first the words this account's own
//! sent messages use most, then a small wordlist kept in the app. All of
//! it is local: nothing leaves the computer, and the learned words are
//! kept per account in `learned-words.txt` beside its chat settings.
//! A tap, or Tab, puts the word in; Escape hides the strip for the word
//! being typed; Enter still sends, untouched.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use gpui::prelude::*;
use gpui::{
    Context, Div, Focusable as _, KeyDownEvent, SharedString, Stateful, Window, div, px, rgb,
};
use natizap_ui::theme::ActiveTheme as _;

use super::ConversationView;

/// How many completions the strip offers.
const SHOWN: usize = 5;
/// The most learned words kept for an account; the least used go first.
const MOST_LEARNED: usize = 2_000;

/// The strip's state for one conversation pane.
#[derive(Debug, Default)]
pub(super) struct Suggesting {
    /// The word being typed when Escape hid the strip; it stays hidden
    /// until the word changes.
    dismissed: Option<String>,
}

impl ConversationView {
    /// The word being typed at the caret and its completions, when the
    /// strip should show: suggestions on, a word of at least two letters
    /// ending at the caret, and not a mention, a quick-reply slash word
    /// or part of a link.
    fn typing_suggestions(&self, cx: &Context<Self>) -> Option<(Range<usize>, Vec<String>)> {
        let log = self.log.read(cx);
        if !log.typing_suggestions() || self.recording() || self.noting() {
            return None;
        }
        let composer = self.composer.read(cx);
        let (text, caret) = (composer.text(), composer.cursor());
        let selection = composer.selection();
        if selection.start != selection.end {
            return None;
        }
        let (range, word) = word_at(text, caret)?;
        if self.suggesting.dismissed.as_deref() == Some(word) {
            return None;
        }
        let found = completions(word, &log.learned_words_path());
        (!found.is_empty()).then_some((range, found))
    }

    /// The completions strip over the composer, while a word is typed.
    pub(super) fn suggestion_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let (_, found) = self.typing_suggestions(cx)?;
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(found.into_iter().enumerate().map(|(at, word)| {
                    let label = word.clone();
                    div()
                        .id(SharedString::from(format!("typing-suggestion-{at}")))
                        .px_3()
                        .py_1p5()
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(rgb(theme.raised))
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text))
                        .cursor_pointer()
                        .hover(|chip| chip.bg(theme.hover))
                        .on_click(cx.listener(move |this, _, window: &mut Window, cx| {
                            this.accept_suggestion(&word, window, cx);
                        }))
                        .child(label)
                })),
        )
    }

    /// Puts `word` in place of the word being typed, with a space after
    /// it unless one is already there, and gives the composer back the
    /// keyboard.
    fn accept_suggestion(&mut self, word: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((range, _)) = self.typing_suggestions(cx) else {
            return;
        };
        let after = self.composer.read(cx).text()[range.end..].chars().next();
        let spaced = match after {
            Some(next) if next.is_whitespace() => word.to_owned(),
            _ => format!("{word} "),
        };
        self.suggesting.dismissed = None;
        self.composer.update(cx, |composer, cx| {
            composer.replace(range, &spaced, window, cx);
        });
        let focus = self.composer.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Tab takes the first completion and Escape hides the strip, while
    /// it shows; with it hidden, both keys go on to the field and the
    /// lists over it. Enter is never taken: it still sends.
    pub(super) fn with_suggestion_keys(
        composer: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        composer.capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            let tab = event.keystroke.key == "tab" && !event.keystroke.modifiers.shift;
            if !tab && event.keystroke.key != "escape" {
                return;
            }
            let Some((range, found)) = this.typing_suggestions(cx) else {
                return;
            };
            if tab {
                if let Some(first) = found.into_iter().next() {
                    this.accept_suggestion(&first, window, cx);
                }
            } else {
                let word = this.composer.read(cx).text()[range].to_owned();
                this.suggesting.dismissed = Some(word);
                cx.notify();
            }
            cx.stop_propagation();
        }))
    }

    /// Learns the words of a message this account just sent, so they
    /// complete first next time. Kept locally, per account.
    pub(super) fn learn_sent_words(&self, text: &str, cx: &Context<Self>) {
        if self.log.read(cx).typing_suggestions() {
            learn(&self.log.read(cx).learned_words_path(), text);
        }
    }
}

/// The word ending at `caret`, when it is one worth completing: at
/// least two letters, the caret at its end, and its chunk holds no
/// `@`, `/` or digit — a mention, a quick reply or a link is not a word.
fn word_at(text: &str, caret: usize) -> Option<(Range<usize>, &str)> {
    let before = text.get(..caret)?;
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !c.is_alphabetic() && *c != '\'')
        .map_or(0, |(at, c)| at + c.len_utf8());
    let word = &before[start..];
    if word.chars().filter(|c| c.is_alphabetic()).count() < 2 {
        return None;
    }
    // The caret is inside a longer word: completing would eat its tail.
    if text[caret..]
        .chars()
        .next()
        .is_some_and(char::is_alphabetic)
    {
        return None;
    }
    let chunk_start = before.rfind(char::is_whitespace).map_or(0, |at| {
        at + before[at..].chars().next().map_or(0, char::len_utf8)
    });
    let chunk = &before[chunk_start..];
    if chunk.contains('@') || chunk.contains('/') || chunk.chars().any(char::is_numeric) {
        return None;
    }
    Some((start..caret, word))
}

/// Completions for `word`: the account's learned words first, most used
/// first, then the bundled list in its order. The word itself, already
/// whole, is not offered back. A capital first letter is kept.
fn completions(word: &str, learned_path: &Path) -> Vec<String> {
    let lower = word.to_lowercase();
    let mut found: Vec<String> = Vec::new();
    let mut learned: Vec<(String, u32)> = learned_words(learned_path)
        .into_iter()
        .filter(|(kept, _)| kept.starts_with(&lower) && kept != &lower)
        .collect();
    learned.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (kept, _) in learned {
        found.push(kept);
    }
    for kept in BUNDLED.split_whitespace() {
        if kept.starts_with(&lower) && kept != lower && !found.iter().any(|had| had == kept) {
            found.push(kept.to_owned());
        }
    }
    found.truncate(SHOWN);
    if word.chars().next().is_some_and(char::is_uppercase) {
        for kept in &mut found {
            let mut chars = kept.chars();
            if let Some(first) = chars.next() {
                *kept = first.to_uppercase().collect::<String>() + chars.as_str();
            }
        }
    }
    found
}

/// Every account's learned words, read once from its file and kept in
/// step with it as messages are sent.
fn store() -> &'static Mutex<HashMap<PathBuf, HashMap<String, u32>>> {
    static STORE: OnceLock<Mutex<HashMap<PathBuf, HashMap<String, u32>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn learned_words(path: &Path) -> Vec<(String, u32)> {
    let mut store = store().lock().unwrap_or_else(PoisonError::into_inner);
    let words = store.entry(path.to_owned()).or_insert_with(|| {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter_map(|(word, count)| {
                count
                    .trim()
                    .parse()
                    .ok()
                    .map(|count| (word.trim().to_owned(), count))
            })
            .filter(|(word, _)| !word.is_empty())
            .collect()
    });
    words
        .iter()
        .map(|(word, count)| (word.clone(), *count))
        .collect()
}

/// Counts the words of `text` into the account's learned words and
/// writes them back, most used first, the list capped.
fn learn(path: &Path, text: &str) {
    // Read first, so a first send does not wipe what earlier runs kept.
    let _ = learned_words(path);
    let mut store = store().lock().unwrap_or_else(PoisonError::into_inner);
    let Some(words) = store.get_mut(path) else {
        return;
    };
    let mut changed = false;
    for word in text.split(|c: char| !c.is_alphabetic() && c != '\'') {
        let word = word.trim_matches('\'').to_lowercase();
        if word.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
            *words.entry(word).or_insert(0) += 1;
            changed = true;
        }
    }
    if !changed {
        return;
    }
    if words.len() > MOST_LEARNED {
        let mut ranked: Vec<(String, u32)> = words
            .iter()
            .map(|(word, count)| (word.clone(), *count))
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(MOST_LEARNED);
        *words = ranked.into_iter().collect();
    }
    let mut ranked: Vec<(&String, &u32)> = words.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let text: String = ranked
        .into_iter()
        .map(|(word, count)| format!("{word}\t{count}\n"))
        .collect();
    if let Err(error) = std::fs::write(path, text) {
        tracing::warn!(%error, "could not keep the learned words");
    }
}

/// A small English wordlist, common words first, with the words of site
/// and office work among them, and common Arabic words after. Bundled,
/// so suggestions work with no download and no internet.
const BUNDLED: &str = "\
the of and a to in is you that it he was for on are as with his they i at be this have from or one had by words but not what all were we when your can said there use an each which she do how their if will up other about out many then them these so some her would make like him into time has look two more write go see number no way could people my than first water been call who oil its now find long down day did get come made may part over new sound take only little work know place year live me back give most very after thing our just name good sentence man think say great where help through much before line right too mean old any same tell boy follow came want show also around form three small set put end does another large must big even such because turn here why ask went men read need land different home us move try kind hand picture again change off play spell air away animal house point page letter mother answer found study still learn should world high every near add food between own below country plant last school father keep tree never start city earth eye light thought head under story saw left few while along might close something seem next hard open example begin life always those both paper together got group often run \
hello hi thanks thank please sorry yes no okay ok welcome morning evening night today tomorrow yesterday week month year time day hour minute soon later now already still again \
send sent receive received check checked confirm confirmed update updated report reports site sites work working team teams price prices quote quotation invoice payment paid amount total cost costs delivery delivered material materials equipment cable cables fiber fibre tower towers antenna antennas radio battery batteries power generator fuel transport vehicle driver meeting meetings schedule scheduled plan plans project projects install installed installation maintenance repair repaired replace replaced test tested testing survey surveys photo photos document documents file files message messages call called phone number numbers address location locations area areas zone zones client clients customer customers company office offices manager managers engineer engineers technician technicians supervisor supervisors safety permit permits access approval approved pending complete completed progress issue issues problem problems solution solutions available unavailable ready waiting arrive arrived leave left start started finish finished bring brought take taken give given show shown tell told ask asked answer answered need needs want wants know known think thought see seen look looked make made do done go going come coming get got put keep kept let help helped talk talked turn turned move moved live lived feel felt become became leave left mean meant keep kept let begin began seem seemed talk talked turn turned start started show showed hear heard play played run ran move moved like liked live lived believe believed hold held bring brought happen happened write wrote provide provided sit sat stand stood lose lost pay paid meet met continue continued set learned change changed lead led understand understood watch watched follow followed stop stopped create created speak spoke read allowed added spend spent grow grew open opened walk walked win won offer offered remember remembered love loved consider considered appear appeared buy bought wait waited serve served die died send expected build built stay stayed fall fell cut reached kill remained suggest suggested raise raised pass passed sell sold require required report decided pull returned explain explained hope hoped develop developed carry carried break broke receive received agree agreed support supported hit produced base based eat eaten cover covered catch caught draw drew choose chose cause caused point pointed listen listened realize realized place placed close closed involve involved seek sought throw threw fill filled represent represented deal dealt fight fought throw threw \
سلام مرحبا أهلا شكرا من فضلك نعم لا حسناً اليوم غداً أمس صباح مساء الخير العمل الموقع المواقع الفريق السعر الأسعار عرض الفاتورة الدفع التوصيل المواد المعدات الكابل الألياف البرج الهوائي البطارية الطاقة الوقود النقل السيارة السائق اجتماع الجدول الخطة المشروع التركيب الصيانة الإصلاح الاستبدال الاختبار المسح صورة صور مستند ملف رسالة اتصال هاتف رقم العنوان الموقع المنطقة العميل الشركة المكتب المدير المهندس الفني المشرف السلامة التصريح الموافقة الانتظار كامل جاهز الوصول المغادرة البداية النهاية إرسال استلام تأكيد تحديث تقرير متاح مشكلة الحل";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_from_the_bundled_list() {
        let nowhere = Path::new("/nonexistent/learned-words.txt");
        let found = completions("tha", nowhere);
        assert!(found.contains(&"thank".to_owned()) || found.contains(&"thanks".to_owned()));
        assert!(!found.contains(&"tha".to_owned()));
        assert!(
            completions("Thank", nowhere)
                .iter()
                .all(|word| word.chars().next().is_some_and(char::is_uppercase))
        );
        assert!(!completions("شك", nowhere).is_empty());
    }

    #[test]
    fn the_word_at_the_caret_and_what_is_left_alone() {
        assert_eq!(word_at("please che", 10), Some((7..10, "che")));
        assert_eq!(word_at("please check", 10), None);
        assert_eq!(word_at("@ahm", 4), None);
        assert_eq!(word_at("/pri", 4), None);
        assert_eq!(word_at("a b", 3), None);
        assert_eq!(word_at("شكرا لك", 8), Some((0..8, "شكرا")));
    }

    #[test]
    fn learned_words_come_first_and_are_kept() {
        let dir = std::env::temp_dir().join(format!("natizap-learned-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("learned-words.txt");
        let _ = std::fs::remove_file(&path);
        learn(&path, "Zambia site Zambia Lusaka");
        learn(&path, "Zambia again");
        let found = completions("zam", &path);
        assert_eq!(found.first().map(String::as_str), Some("zambia"));
        let kept = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(kept.contains("zambia\t3"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

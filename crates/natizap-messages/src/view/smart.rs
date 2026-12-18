//! Smart reply chips over the composer: three short answers to the
//! last incoming message, worked out on this computer from what it
//! says — a greeting, thanks, a price, a time, a yes-or-no question —
//! in its own language, Arabic or English. The user's own templates
//! (Settings, Smart replies) come first when their trigger word is in
//! the message. A chip only puts its text in the composer; sending is
//! always the user's own press. No message leaves the computer for
//! this, and there is no AI service behind it.

use gpui::prelude::*;
use gpui::{Context, Div, Focusable as _, SharedString, Window, div, px, rgb};
use natizap_translate::looks_arabic;
use natizap_ui::theme::ActiveTheme as _;

use super::ConversationView;
use super::translating::text_of;
use crate::items::Item;
use crate::log::SmartTemplate;

/// How many chips show.
const CHIPS: usize = 3;

impl ConversationView {
    /// The chips for the open chat, when they show: smart replies on
    /// for the chat, the composer empty, and the newest message an
    /// incoming one with text — once the user has answered, the chips
    /// would answer a message already dealt with.
    fn smart_suggestions(&self, cx: &Context<Self>) -> Vec<String> {
        if !self.composer.read(cx).text().trim().is_empty() || self.recording() {
            return Vec::new();
        }
        let log = self.log.read(cx);
        let Some(chat) = log.open_chat(self.pane) else {
            return Vec::new();
        };
        if !log.smart_replies_in(&chat.id) {
            return Vec::new();
        }
        let last = log
            .items(self.pane)
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::Bubble(bubble) => Some(bubble),
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
            });
        let Some(last) = last.filter(|bubble| !bubble.from_me) else {
            return Vec::new();
        };
        let Some(text) = text_of(last) else {
            return Vec::new();
        };
        suggestions(&text, log.smart_templates())
    }

    /// The chips row over the composer, when there are suggestions.
    pub(super) fn smart_chips(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let chips = self.smart_suggestions(cx);
        if chips.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(chips.into_iter().enumerate().map(|(at, chip)| {
                    let label = chip.clone();
                    div()
                        .id(SharedString::from(format!("smart-chip-{at}")))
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
                            // Into the composer only, never sent.
                            this.composer
                                .update(cx, |composer, cx| composer.set_text(&chip, window, cx));
                            let focus = this.composer.focus_handle(cx);
                            window.focus(&focus, cx);
                            cx.notify();
                        }))
                        .child(label)
                })),
        )
    }
}

/// Three replies to `text`: the user's templates whose trigger it
/// holds first, then the built-in answers for what it asks, in its
/// language.
fn suggestions(text: &str, templates: &[SmartTemplate]) -> Vec<String> {
    let arabic = looks_arabic(text);
    let lower = text.to_lowercase();
    let mut replies: Vec<String> = templates
        .iter()
        .filter(|template| lower.contains(&template.trigger.to_lowercase()))
        .map(|template| template.reply.clone())
        .collect();
    for reply in built_in(&lower, arabic) {
        if !replies.contains(&reply.to_owned()) {
            replies.push(reply.to_owned());
        }
    }
    replies.truncate(CHIPS);
    replies
}

/// The built-in answers for a message (already lowercased), best
/// first. Each rule names what it hears in English and Arabic.
fn built_in(text: &str, arabic: bool) -> Vec<&'static str> {
    let hears = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let pick = |english: [&'static str; 3], arabic_replies: [&'static str; 3]| {
        if arabic { arabic_replies } else { english }
            .into_iter()
            .collect::<Vec<_>>()
    };
    if hears(&[
        "price",
        "cost",
        "quote",
        "quotation",
        "how much",
        "السعر",
        "سعر",
        "التكلفة",
        "كم",
        "عرض سعر",
    ]) {
        return pick(
            [
                "I will send you the price shortly.",
                "Please send the details for a quote.",
                "Let me check and confirm the price.",
            ],
            [
                "سأرسل لك السعر قريباً.",
                "من فضلك أرسل التفاصيل لعرض السعر.",
                "دعني أتحقق وأؤكد لك السعر.",
            ],
        );
    }
    if hears(&[
        "meeting",
        "meet",
        "tomorrow",
        "today",
        "when",
        "time",
        "schedule",
        "اجتماع",
        "نلتقي",
        "غداً",
        "اليوم",
        "متى",
        "الوقت",
        "موعد",
    ]) {
        return pick(
            [
                "That time works for me.",
                "Can we move it a bit later?",
                "I will confirm the time shortly.",
            ],
            [
                "هذا الوقت مناسب لي.",
                "هل يمكننا تأجيله قليلاً؟",
                "سأؤكد لك الوقت قريباً.",
            ],
        );
    }
    if hears(&["thank", "thanks", "شكرا", "شكراً", "مشكور"]) {
        return pick(
            ["You are welcome.", "Any time.", "Glad to help."],
            ["على الرحب والسعة.", "في أي وقت.", "يسعدني المساعدة."],
        );
    }
    if hears(&[
        "hello",
        "hi ",
        "hey",
        "good morning",
        "good evening",
        "السلام",
        "مرحبا",
        "مرحباً",
        "صباح الخير",
        "مساء الخير",
        "أهلا",
        "اهلا",
    ]) {
        return pick(
            ["Hello!", "Hi, how can I help?", "Good day!"],
            ["مرحباً!", "أهلاً، كيف يمكنني مساعدتك؟", "يومك سعيد!"],
        );
    }
    if text.contains('?') || text.contains('؟') {
        // A question that is none of the above still reads as one
        // asking for a yes or a no often enough to offer both.
        return pick(
            [
                "Yes, that works.",
                "No, not yet.",
                "Let me check and get back to you.",
            ],
            ["نعم، هذا مناسب.", "لا، ليس بعد.", "دعني أتحقق وأرد عليك."],
        );
    }
    pick(
        [
            "Okay, noted.",
            "Thanks for the update.",
            "I will get back to you shortly.",
        ],
        ["حسناً، تم.", "شكراً على التحديث.", "سأرد عليك قريباً."],
    )
}

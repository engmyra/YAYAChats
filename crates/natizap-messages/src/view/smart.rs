//! Smart reply chips over the composer: three short answers to the
//! last incoming message, worked out on this computer from what it
//! says or, when it says nothing, from what it is — a photo, a voice
//! note, a document, a location, a contact, a poll, a call — in the
//! language the conversation is going in, Arabic or English. The user's
//! own templates (Settings, Smart replies) come first when their
//! trigger word is in the message. A chip only puts its text in the
//! composer; sending is always the user's own press. No message leaves
//! the computer for this, and there is no AI service behind it.

use gpui::prelude::*;
use gpui::{Context, Div, Focusable as _, SharedString, Window, div, px, rgb};
use natizap_translate::looks_arabic;
use natizap_ui::theme::ActiveTheme as _;

use natizap_protocol::ContentKind;

use super::ConversationView;
use super::translating::text_of;
use crate::items::{Body, Bubble, Item};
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
        let items = log.items(self.pane);
        let last = items.iter().rev().find_map(|item| match item {
            Item::Bubble(bubble) => Some(bubble),
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
        });
        let Some(last) = last.filter(|bubble| !bubble.from_me) else {
            return Vec::new();
        };
        // A deleted message keeps its kind but offers nothing to
        // answer (fix450b): no photo replies to a photo that is gone,
        // and no falling back to answering the message before it.
        if matches!(last.body, Body::Deleted) {
            return Vec::new();
        }
        // The language the conversation is going in. A message with
        // words says it itself; a photo or a voice note carries none, so
        // the newest incoming message that had words decides, rather
        // than every chip falling back to English (fix450).
        let arabic = text_of(last).map_or_else(
            || {
                items
                    .iter()
                    .rev()
                    .filter_map(|item| match item {
                        Item::Bubble(bubble) if !bubble.from_me => text_of(bubble),
                        _ => None,
                    })
                    .next()
                    .is_some_and(|text| looks_arabic(&text))
            },
            |text| looks_arabic(&text),
        );
        suggestions(last, arabic, log.smart_templates())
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

/// Three replies to `last`: the user's templates whose trigger its
/// words hold first, then the built-in answers for what it says, or for
/// what it is when it says nothing, in the conversation's language.
fn suggestions(last: &Bubble, arabic: bool, templates: &[SmartTemplate]) -> Vec<String> {
    let mut replies: Vec<String> = Vec::new();
    match text_of(last) {
        Some(text) => {
            let lower = text.to_lowercase();
            for template in templates {
                let trigger = template.trigger.trim();
                if !trigger.is_empty()
                    && lower.contains(&trigger.to_lowercase())
                    && !replies.contains(&template.reply)
                {
                    replies.push(template.reply.clone());
                }
            }
            for reply in built_in(&lower, arabic) {
                if !replies.iter().any(|kept| kept.as_str() == reply) {
                    replies.push(reply.to_owned());
                }
            }
        }
        None => {
            for reply in by_kind(last.kind, arabic) {
                if !replies.iter().any(|kept| kept.as_str() == reply) {
                    replies.push(reply.to_owned());
                }
            }
        }
    }
    replies.truncate(CHIPS);
    replies
}

/// The built-in answers for a message with no words, by what it is:
/// a photo, a voice note, a document, a place, a contact, a poll or a
/// call, in the conversation's language.
fn by_kind(kind: ContentKind, arabic: bool) -> Vec<&'static str> {
    let pick = |english: [&'static str; 3], arabic_replies: [&'static str; 3]| {
        if arabic { arabic_replies } else { english }
            .into_iter()
            .collect::<Vec<_>>()
    };
    match kind {
        ContentKind::Photo | ContentKind::Video | ContentKind::Sticker => pick(
            [
                "Got it, thank you.",
                "Looks good.",
                "Thanks for sending this.",
            ],
            ["وصلت، شكراً.", "شكلها حلو.", "شكراً على الإرسال."],
        ),
        ContentKind::VoiceMessage | ContentKind::Audio => pick(
            [
                "Got it, I will listen now.",
                "Thanks, I heard it.",
                "I will reply once I listen.",
            ],
            [
                "وصلت، هسمعها الآن.",
                "شكراً، سمعتها.",
                "هرد عليك بعد ما أسمعها.",
            ],
        ),
        ContentKind::Document => pick(
            [
                "Thanks, I will open it.",
                "Got the file, thank you.",
                "I will review it and reply.",
            ],
            ["شكراً، هفتحه.", "وصل الملف، شكراً.", "هراجعه وأرد عليك."],
        ),
        ContentKind::Location => pick(
            [
                "Got the location, thanks.",
                "I will be there.",
                "On my way.",
            ],
            ["وصل الموقع، شكراً.", "هكون هناك.", "في الطريق."],
        ),
        ContentKind::Contact => pick(
            [
                "Thanks for the contact.",
                "Got it, saved.",
                "I will reach out to them.",
            ],
            ["شكراً على جهة الاتصال.", "وصلت، حفظتها.", "هتواصل معاهم."],
        ),
        ContentKind::Poll => pick(
            [
                "Voted, thanks.",
                "I will vote now.",
                "Good question, let me think.",
            ],
            ["صوّتت، شكراً.", "هصوّت حالاً.", "سؤال كويس، خليني أفكر."],
        ),
        ContentKind::MissedVoiceCall | ContentKind::MissedVideoCall => pick(
            [
                "Sorry I missed your call.",
                "Sorry, I could not answer. What's up?",
                "Calling you back now.",
            ],
            [
                "آسف على المكالمة الفايتة.",
                "آسف مقدرت أرد، خير؟",
                "هكلمك حالاً.",
            ],
        ),
        ContentKind::VoiceCall | ContentKind::VideoCall => pick(
            ["Good talking to you.", "Thanks for the call.", "Talk soon."],
            ["كانت مكالمة حلوة.", "شكراً على المكالمة.", "نتكلم قريب."],
        ),
        ContentKind::Text => Vec::new(),
    }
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
        "how are you",
        "how're you",
        "how is it going",
        "how's it going",
        "what's up",
        "whats up",
        "عامل ايه",
        "عامل إيه",
        "ازيك",
        "إزيك",
        "كيف حالك",
        "اخبارك",
        "أخبارك",
    ]) {
        return pick(
            [
                "I am fine, thank you. How about you?",
                "All good, thanks. And you?",
                "Fine, thank you. How can I help?",
            ],
            [
                "أنا بخير، شكراً. وأنت؟",
                "تمام الحمد لله، وأنت؟",
                "بخير، شكراً. كيف أقدر أساعدك؟",
            ],
        );
    }
    if hears(&[
        "hello",
        "hi ",
        "hi!",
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
    if text.trim().trim_end_matches(['!', '.', '؟', '?']) == "hi" {
        return pick(
            ["Hello!", "Hi, how can I help?", "Good day!"],
            ["مرحباً!", "أهلاً، كيف يمكنني مساعدتك؟", "يومك سعيد!"],
        );
    }
    if hears(&["sorry", "apolog", "my bad", "آسف", "أسف", "معلش"]) {
        return pick(
            [
                "No problem at all.",
                "It is fine, do not worry.",
                "Thanks for letting me know.",
            ],
            ["ولا يهمك.", "مفيش مشكلة، متقلقش.", "شكراً إنك قلتلي."],
        );
    }
    if hears(&["congrat", "well done", "مبروك"]) {
        return pick(
            [
                "Congratulations!",
                "Great news, well done.",
                "Happy for you.",
            ],
            ["مبروك!", "خبر حلو، ألف مبروك.", "فرحان لك."],
        );
    }
    if hears(&["goodbye", "good bye", "see you", "bye", "سلام", "باي"]) {
        return pick(
            ["Talk soon.", "See you.", "Take care."],
            ["نتكلم قريب.", "أشوفك.", "خلي بالك من نفسك."],
        );
    }
    if hears(&[
        "please send",
        "send me",
        "could you send",
        "can you send",
        "ابعث",
        "ابعت",
        "محتاج",
        "عايز",
        "عاوز",
    ]) {
        return pick(
            [
                "On it, I will send it now.",
                "Sure, sending it shortly.",
                "Let me get it and send it.",
            ],
            [
                "حاضر، هبعته حالاً.",
                "تمام، هبعته قريب.",
                "خليني أجهزه وأبعته.",
            ],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_is_answered_as_a_photo() {
        assert_eq!(by_kind(ContentKind::Photo, false).len(), CHIPS);
        assert_eq!(by_kind(ContentKind::Photo, true).len(), CHIPS);
        assert_ne!(
            by_kind(ContentKind::Photo, false),
            by_kind(ContentKind::Document, false)
        );
    }

    #[test]
    fn a_message_with_no_words_offers_nothing_to_a_plain_one() {
        assert!(by_kind(ContentKind::Text, false).is_empty());
    }

    #[test]
    fn answers_follow_the_message_and_its_language() {
        let price = built_in("what is the price?", false);
        let thanks = built_in("thanks a lot", false);
        assert_ne!(price, thanks);
        assert!(
            built_in("شكراً جزيلاً", true)
                .iter()
                .all(|reply| !reply.is_ascii())
        );
        assert!(
            built_in("thanks a lot", false)
                .iter()
                .all(|reply| reply.is_ascii())
        );
    }

    #[test]
    fn how_are_you_is_not_the_generic_three() {
        let replies = built_in("how are you !", false);
        assert!(replies[0].contains("fine"));
        assert_ne!(replies[0], "Okay, noted.");
        assert_eq!(built_in("hi", false)[0], "Hello!");
    }
}

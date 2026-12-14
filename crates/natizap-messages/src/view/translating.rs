//! Translating a message: its menu offers it, the first time asks —
//! before message text goes to Microsoft's free online service, or
//! before the local models download — and the translation shows
//! under the message, which a click puts back as written.

use gpui::prelude::*;
use gpui::{AnyElement, App, ClipboardItem, Context, Div, SharedString, WeakEntity, div, px, rgb};
use natizap_translate::{Tongue, looks_arabic};
use natizap_ui::i18n::Language;
use natizap_ui::theme::Theme;
use natizap_ui::{AlertDialog, ButtonVariant, Icon, Menu, Tr as _, fill};

use super::ConversationView;
use super::message_menu::MessagePopup;
use crate::items::Item;
use crate::items::{Body, Bubble};
use crate::log::{TranslateFailure, TranslateTarget, Translation};

impl ConversationView {
    /// Translate, or Show original once translated, for a message with
    /// text.
    pub(super) fn with_translation(
        menu: Menu,
        bubble: &Bubble,
        shown: Option<&Translation>,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> Menu {
        let Some(text) = text_of(bubble) else {
            return menu;
        };
        let (view, id) = (view.clone(), bubble.id.clone());
        if let Some(shown) = shown.filter(|shown| !matches!(shown, Translation::Failed(_))) {
            let menu = match shown {
                Translation::Done { text, .. } => {
                    let (view, text) = (view.clone(), text.clone());
                    menu.action(Icon::Copy, cx.tr("Copy translation"), move |_, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        let _ = view.update(cx, ConversationView::close_message_popup);
                    })
                }
                _ => menu,
            };
            return menu.action(Icon::Translate, cx.tr("Show original"), move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.log.update(cx, |log, cx| log.show_original(&id, cx));
                });
            });
        }
        menu.action(Icon::Translate, cx.tr("Translate"), move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                let into = view.tongue_for(&text, cx);
                let log = view.log.read(cx);
                let asks_first = (log.online_translate() && !log.online_translate_seen())
                    || log.translation_megabytes(into) > 0;
                if !asks_first {
                    view.close_message_popup(cx);
                    view.translate(id.to_string(), text.clone(), cx);
                } else {
                    view.message_popup = Some(MessagePopup::Translating(id.clone()));
                    cx.notify();
                }
            });
        })
    }

    /// The language `text` translates into, by the setting: Auto reads
    /// the script, Arabic to English and the rest to Arabic.
    pub(super) fn tongue_for(&self, text: &str, cx: &App) -> Tongue {
        match self.log.read(cx).translate_target() {
            TranslateTarget::Auto => {
                if looks_arabic(text) {
                    Tongue::English
                } else {
                    Tongue::Arabic
                }
            }
            TranslateTarget::English => Tongue::English,
            TranslateTarget::Arabic => Tongue::Arabic,
            TranslateTarget::Interface => tongue(cx),
        }
    }

    /// Auto-translates the open chat's incoming messages when the chat
    /// is set to it; the log leaves ones already done or attempted, so
    /// this is cheap on every redraw.
    pub(super) fn auto_translate_open(&mut self, cx: &mut Context<Self>) {
        let messages = {
            let log = self.log.read(cx);
            let Some(chat) = log.open_chat(self.pane) else {
                return;
            };
            if !log.auto_translates(&chat.id) {
                return;
            }
            let messages = log
                .items(self.pane)
                .iter()
                .filter_map(|item| match item {
                    Item::Bubble(bubble) if !bubble.from_me => {
                        text_of(bubble).map(|text| (bubble.id.to_string(), text))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            messages
        };
        let messages = messages
            .into_iter()
            .map(|(id, text)| {
                let into = self.tongue_for(&text, cx);
                (id, text, into)
            })
            .collect();
        self.log
            .update(cx, |log, cx| log.auto_translate(messages, cx));
    }

    fn translate(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let into = self.tongue_for(&text, cx);
        self.log
            .update(cx, |log, cx| log.translate(id, text, into, cx));
    }

    /// Asks first: before message text goes online, or before the
    /// local models download.
    pub(super) fn translate_dialog(&self, bubble: &Bubble, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let (id, text) = (bubble.id.to_string(), text_of(bubble).unwrap_or_default());
        if self.log.read(cx).online_translate() {
            return AlertDialog::new(cx.tr("Translate online?"), close.clone())
                .description(cx.tr(concat!(
                    "YAYAChats sends this message's text to Microsoft's free translation ",
                    "service — no key, no 308 MB model download, and much better Arabic. ",
                    "The text leaves your computer, and the free service may rate-limit. ",
                    "Results are kept here, so each message is sent once. Turn online ",
                    "translation off in Settings to translate only on this computer."
                )))
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                .action(cx.tr("Translate"), ButtonVariant::Primary, move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.close_message_popup(cx);
                        view.log
                            .update(cx, |log, cx| log.mark_online_translate_seen(cx));
                        view.translate(id.clone(), text.clone(), cx);
                    });
                });
        }
        let megabytes = self
            .log
            .read(cx)
            .translation_megabytes(self.tongue_for(&text, cx));
        AlertDialog::new(cx.tr("Translate on this computer?"), close.clone())
            .description(fill(
                cx.tr(
                    "YAYAChats downloads {size} MB of translation models once. Messages are \
                     then translated here: they never leave your computer.",
                ),
                &[("size", &megabytes.to_string())],
            ))
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
            .action(cx.tr("Translate"), ButtonVariant::Primary, move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.translate(id.clone(), text.clone(), cx);
                });
            })
    }
}

/// The language messages are translated into: the interface's.
fn tongue(cx: &App) -> Tongue {
    match cx.language() {
        Language::Portuguese => Tongue::Portuguese,
        Language::English => Tongue::English,
    }
}

pub(super) fn text_of(bubble: &Bubble) -> Option<String> {
    match &bubble.body {
        Body::Content {
            text: Some(text), ..
        } => Some(text.text.to_string()).filter(|text| !text.trim().is_empty()),
        _ => None,
    }
}

/// What shows under message `id` while it is translated: the translation,
/// with where it came from; a click on that puts the message back.
pub(crate) fn translation_line(
    id: &SharedString,
    translation: Option<&Translation>,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Option<AnyElement> {
    let note = |text: SharedString| -> Div {
        div()
            .text_size(px(12.0))
            .italic()
            .text_color(rgb(theme.muted))
            .child(text)
    };
    let line = match translation? {
        Translation::Fetching => note(cx.tr("Downloading the translation models…").into()),
        Translation::Working => note(cx.tr("Translating…").into()),
        Translation::Same => note(cx.tr("Already in your language").into()),
        Translation::Failed(failure) => note(
            match failure {
                TranslateFailure::RateLimited => cx
                    .tr("Could not translate: the free online service is rate-limiting — try again later")
                    .to_owned(),
                TranslateFailure::Refused => cx
                    .tr("Could not translate: the free online service refused — try again later")
                    .to_owned(),
                TranslateFailure::Online(detail) => fill(
                    cx.tr("Could not translate online: {reason}"),
                    &[("reason", detail)],
                ),
                TranslateFailure::Local(detail) => fill(
                    cx.tr("Could not translate on this computer: {reason}"),
                    &[("reason", detail)],
                ),
                TranslateFailure::NoConsent => cx
                    .tr("Not translated: online translation needs your OK first — use Translate on this message")
                    .to_owned(),
                TranslateFailure::ModelsMissing => cx
                    .tr("Not translated: the local translation models are not downloaded — use Translate on this message")
                    .to_owned(),
            }
            .into(),
        ),
        Translation::Done { from, text } => {
            let (view, id, copying) = (view.clone(), id.clone(), text.clone());
            let source = from.as_ref().map_or_else(
                || cx.tr("Translated").to_owned(),
                |from| fill(cx.tr("Translated from {language}"), &[("language", from)]),
            );
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().text_color(rgb(theme.text)).child(text.clone()))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            note(cx.tr("Copy translation").into())
                                .id(SharedString::from(format!("copy-translation-{id}")))
                                .cursor_pointer()
                                .hover(|note| note.text_color(rgb(theme.link)))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copying.clone(),
                                    ));
                                }),
                        )
                        .child(
                            note(format!("{source} · {}", cx.tr("Show original")).into())
                                .id(SharedString::from(format!("original-{id}")))
                                .cursor_pointer()
                                .hover(|note| note.text_color(rgb(theme.link)))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = view.update(cx, |view, cx| {
                                        view.log.update(cx, |log, cx| log.show_original(&id, cx));
                                    });
                                }),
                        ),
                )
        }
    };
    Some(
        div()
            .mt_1()
            .pt_1()
            .border_t_1()
            .border_color(rgb(theme.line))
            .max_w(px(420.0))
            .child(line)
            .into_any_element(),
    )
}

//! Translating a message on this computer: its menu offers it, the first
//! time asks before downloading the models, and the translation shows
//! under the message, which a click puts back as written.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, SharedString, WeakEntity, div, px, rgb};
use natizap_translate::Tongue;
use natizap_ui::i18n::Language;
use natizap_ui::theme::Theme;
use natizap_ui::{AlertDialog, ButtonVariant, Icon, Menu, Tr as _, fill};

use super::ConversationView;
use super::message_menu::MessagePopup;
use crate::items::{Body, Bubble};
use crate::log::Translation;

impl ConversationView {
    /// Translate, or Show original once translated, for a message with
    /// text.
    pub(super) fn with_translation(
        menu: Menu,
        bubble: &Bubble,
        shown: bool,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> Menu {
        let Some(text) = text_of(bubble) else {
            return menu;
        };
        let (view, id) = (view.clone(), bubble.id.clone());
        if shown {
            return menu.action(Icon::Translate, cx.tr("Show original"), move |_, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.close_message_popup(cx);
                    view.log.update(cx, |log, cx| log.show_original(&id, cx));
                });
            });
        }
        menu.action(Icon::Translate, cx.tr("Translate"), move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                let into = tongue(cx);
                if view.log.read(cx).translation_megabytes(into) == 0 {
                    view.close_message_popup(cx);
                    view.translate(id.to_string(), text.clone(), cx);
                } else {
                    view.message_popup = Some(MessagePopup::Translating(id.clone()));
                    cx.notify();
                }
            });
        })
    }

    fn translate(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let into = tongue(cx);
        self.log
            .update(cx, |log, cx| log.translate(id, text, into, cx));
    }

    /// Asks before downloading the translation models.
    pub(super) fn translate_dialog(&self, bubble: &Bubble, cx: &mut Context<Self>) -> AlertDialog {
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut gpui::Window, cx: &mut App| {
                let _ = view.update(cx, ConversationView::close_message_popup);
            }
        };
        let megabytes = self.log.read(cx).translation_megabytes(tongue(cx));
        let (id, text) = (bubble.id.to_string(), text_of(bubble).unwrap_or_default());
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

fn text_of(bubble: &Bubble) -> Option<String> {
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
        Translation::Failed => note(cx.tr("Could not translate this message").into()),
        Translation::Done { from, text } => {
            let (view, id) = (view.clone(), id.clone());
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

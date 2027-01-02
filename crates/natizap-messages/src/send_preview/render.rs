//! How the files about to be sent are drawn, in the panel inside the
//! chat's borders: the selected one fitted inside it (never at its own
//! size), its caption below it and the send button, and a strip to
//! choose among files when there is more than one — all showing at
//! once, without scrolling the panel.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, ExternalPaths, FontWeight, ImageSource, KeyDownEvent, ObjectFit,
    SharedString, Stateful, Window, anchored, deferred, div, img, point, px, relative, rgb, svg,
};
use natizap_outbox::kind_of;
use natizap_protocol::ContentKind;
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::motion::rise_in;
use natizap_ui::text_input::{Down, Submit, Up};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, fill};
use natizap_ui::{PictureSize, pictures};

use super::{MOST_FILES, PreviewClosed, SendPreview, Staged, fitted};
use crate::emoji;
use crate::items::file_size;
use crate::text_pill::text_pill;

/// Side of a file's thumbnail in the strip.
const THUMB: f32 = 56.0;

impl Render for SendPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        if let Some(editor) = &self.editing {
            if self.editing_expanded {
                // Expanded (fix606), the editor takes the whole
                // window: the chat pane it normally sits in has no
                // room for the photo to grow into, so raising the
                // stage cap alone did nothing visible there.
                let viewport = window.viewport_size();
                return deferred(
                    anchored().position(point(px(0.0), px(0.0))).child(
                        div()
                            .w(viewport.width)
                            .h(viewport.height)
                            .overflow_hidden()
                            .occlude()
                            .child(editor.clone()),
                    ),
                )
                .with_priority(4)
                .into_any_element();
            }
            return div()
                .size_full()
                .overflow_hidden()
                .child(editor.clone())
                .into_any_element();
        }
        let Some(file) = self.files.get(self.selected).cloned() else {
            // Nothing staged — everything dropped was a folder, say:
            // the reason and the way back, not a blank panel.
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_4()
                .bg(rgb(theme.pane))
                .children(self.problem.clone().map(|problem| {
                    div()
                        .max_w(px(480.0))
                        .text_center()
                        .text_color(rgb(theme.alert))
                        .child(problem)
                }))
                .child(
                    Button::new("close-empty-preview")
                        .label(cx.tr("Cancel").to_owned())
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewClosed))),
                )
                .into_any_element();
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(theme.pane))
            // More files of any type can be dropped on the preview
            // itself; they join what is staged (the conversation
            // underneath hears the same drop, and files already
            // staged are skipped there).
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                this.add(dropped.paths().to_vec(), cx);
            }))
            .child(top_bar(&file, self.selected, cx))
            .child(
                // The picture's own room, bounded on every side: it
                // can never paint under the caption or the strip,
                // however tall or wide the file is (a pasted PNG at
                // its own size included).
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_4()
                            .child(big_preview(&file, cx)),
                    ),
            )
            .children(self.problem.clone().map(|problem| {
                div()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.alert))
                    .bg(rgb(theme.pane))
                    .child(problem)
            }))
            .children(self.quality_row(cx))
            .children(self.send_as_row(cx))
            .child(self.caption_bar(window, cx))
            // The strip is for choosing among files; one file needs
            // no strip (adding more lives in the caption bar then),
            // and it must not sit over the picture.
            .when(self.files.len() > 1, |panel| panel.child(self.strip(cx)))
            .into_any_element()
    }
}

impl SendPreview {
    /// The quick replies the caption's text calls up, over the
    /// caption bar, as over the composer (fix600).
    fn quick_list(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = *cx.theme();
        let matches = self.quick_matches(cx);
        if matches.is_empty() {
            return None;
        }
        let lit = self.quick_lit.min(matches.len().min(6) - 1);
        let rows = matches
            .into_iter()
            .take(6)
            .enumerate()
            .map(|(index, reply)| {
                let chosen = reply.clone();
                div()
                    .id(("caption-quick-reply", index))
                    .mx_1()
                    .h(px(40.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_md()
                    .cursor_pointer()
                    .when(index == lit, |row| row.bg(rgb(theme.raised)))
                    .hover(|row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.use_quick_reply(&chosen, window, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(14.0))
                            .text_color(rgb(theme.accent))
                            .child(SharedString::from(format!("/{}", reply.word))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .text_color(rgb(theme.muted))
                            .child(reply.text),
                    )
            });
        Some(deferred(
            div()
                .absolute()
                .bottom(relative(1.0))
                .left_4()
                .right_4()
                .mb_2()
                .occlude()
                .child(rise_in(
                    "caption-quick-replies",
                    div()
                        .max_w(px(480.0))
                        .py_1()
                        .rounded_xl()
                        .bg(rgb(theme.panel))
                        .map(|list| theme.glass(list))
                        .children(rows),
                    6.0,
                )),
        ))
    }

    /// How what is staged goes out (fix603): Compressed, as photos,
    /// videos and sound WhatsApp shrinks, or File, every file as a
    /// document at its own quality, as the phone's quality choice
    /// offers. Shown only while something staged can go either
    /// way; a document-only staging has no choice to make.
    fn quality_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self
            .files
            .iter()
            .any(|file| kind_of(&file.path).0 != ContentKind::Document)
        {
            return None;
        }
        let theme = *cx.theme();
        let choice = |id: &'static str, label: String, document: bool, cx: &mut Context<Self>| {
            Button::new(id)
                .label(label)
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Ghost)
                .selected(self.as_document == document)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_as_document(document, cx);
                }))
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap_3()
                .px_4()
                .pt_2()
                .bg(rgb(theme.pane))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Quality").to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .p_1()
                        .rounded_lg()
                        .bg(rgb(theme.panel))
                        .child(choice(
                            "quality-compressed",
                            cx.tr("Compressed").to_owned(),
                            false,
                            cx,
                        ))
                        .child(choice("quality-file", cx.tr("File").to_owned(), true, cx)),
                ),
        )
    }

    /// Album or Separately (fix607): one album bubble for the
    /// pictures, the default, or each on its own. Shown only
    /// while two or more photos or videos go as media.
    fn send_as_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.can_album() {
            return None;
        }
        let theme = *cx.theme();
        let choice = |id: &'static str, label: String, separately: bool, cx: &mut Context<Self>| {
            Button::new(id)
                .label(label)
                .size(ButtonSize::Small)
                .variant(ButtonVariant::Ghost)
                .selected(self.separately == separately)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_separately(separately, cx);
                }))
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap_3()
                .px_4()
                .pt_2()
                .bg(rgb(theme.pane))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Send as").to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .p_1()
                        .rounded_lg()
                        .bg(rgb(theme.panel))
                        .child(choice(
                            "send-as-album",
                            cx.tr("Album").to_owned(),
                            false,
                            cx,
                        ))
                        .child(choice(
                            "send-as-separately",
                            cx.tr("Separately").to_owned(),
                            true,
                            cx,
                        )),
                ),
        )
    }

    /// The caption field and the send button.
    fn caption_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let count = self.files.len();
        div()
            .id("caption-bar")
            // Quick replies over the caption take the arrows, Enter
            // and Tab while listed, as in the composer: Enter uses
            // the lit reply instead of sending the files.
            .capture_action(cx.listener(|this, _: &Up, _, cx| this.step_quick(false, cx)))
            .capture_action(cx.listener(|this, _: &Down, _, cx| this.step_quick(true, cx)))
            .capture_action(cx.listener(|this, _: &Submit, window, cx| {
                this.pick_quick(window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" && !event.keystroke.modifiers.shift {
                    this.pick_quick(window, cx);
                }
            }))
            .relative()
            .flex_none()
            .flex()
            .items_end()
            .justify_center()
            .gap_3()
            .px_4()
            .pt_2()
            .pb_3()
            // Below the picture in its own opaque row: the caption
            // never overlaps the picture, and the options beside it
            // (add, view once, send) always show.
            .bg(rgb(theme.pane))
            .border_t_1()
            .border_color(rgb(theme.line))
            .when(count == 1, |bar| {
                bar.child(
                    Button::new("add-files")
                        .icon(Icon::Plus)
                        .size(ButtonSize::Large)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Add"))
                        .on_click(cx.listener(|_, _, _, cx| Self::add_more(cx))),
                )
            })
            .child(
                Button::new("caption-emoji")
                    .icon(Icon::Emoji)
                    .size(ButtonSize::Large)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .selected(self.emoji_open)
                    .tooltip(cx.tr("Emoji"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emoji_open = !this.emoji_open;
                        cx.notify();
                    })),
            )
            .when(self.emoji_open, |bar| {
                bar.child(deferred(
                    div()
                        .absolute()
                        .bottom(relative(1.0))
                        .left_4()
                        .mb_2()
                        .occlude()
                        .child(
                            div()
                                .w(px(emoji::WIDTH))
                                .h(px(emoji::HEIGHT))
                                .rounded_xl()
                                .overflow_hidden()
                                .bg(rgb(theme.panel))
                                .map(|surface| theme.glass(surface))
                                .child(self.emoji_picker.clone()),
                        ),
                ))
            })
            .children(self.quick_list(cx))
            .child(
                text_pill("caption-scrollbar", &self.caption, window, cx)
                    .flex_1()
                    .min_w_0()
                    .max_w(px(640.0)),
            )
            .child(
                // No save button: the draft keeps itself as files and
                // captions change, and closing keeps it too. This is
                // the way to throw the staged files away for good.
                Button::new("discard-draft")
                    .icon(Icon::Trash)
                    .label(cx.tr("Discard").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .tooltip(cx.tr("Throw these files and their draft away"))
                    .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
            )
            .when(self.can_view_once(), |bar| {
                bar.child(
                    Button::new("view-once")
                        .icon(Icon::ViewOnce)
                        .size(ButtonSize::Large)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .selected(self.view_once)
                        .tooltip(if self.view_once {
                            cx.tr("Opens only once: on")
                        } else {
                            cx.tr("Let it be opened only once")
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_view_once(cx))),
                )
            })
            .child(
                div()
                    .relative()
                    .child(
                        Button::new("send-files")
                            .icon(Icon::Send)
                            .size(ButtonSize::Large)
                            .round()
                            .tooltip(if count == 1 {
                                cx.tr("Send").to_owned()
                            } else {
                                fill(
                                    cx.tr("Send {count} files"),
                                    &[("count", &count.to_string())],
                                )
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    )
                    .when(count > 1, |button| {
                        button.child(
                            div()
                                .absolute()
                                .top(px(-4.0))
                                .right(px(-4.0))
                                .min_w(px(18.0))
                                .h(px(18.0))
                                .px_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(theme.panel))
                                .border_1()
                                .border_color(rgb(theme.accent))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text))
                                .child(count.to_string()),
                        )
                    }),
            )
    }

    /// Every file's thumbnail, the selected one marked, and a tile to add
    /// more.
    fn strip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        // One row, scrolling sideways only when the files outgrow the
        // panel, so the strip never pushes the caption or the
        // picture out of it.
        div()
            .id("staged-strip")
            .flex_none()
            .flex()
            .justify_center()
            .overflow_x_scroll()
            .gap_2()
            .px_4()
            .pt_2()
            .pb_3()
            .bg(rgb(theme.pane))
            .children(
                self.files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| thumbnail(file, index, index == self.selected, cx)),
            )
            .when(self.files.len() < MOST_FILES, |strip| {
                strip.child(
                    div()
                        .id("add-files")
                        .flex_none()
                        .size(px(THUMB))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(theme.line))
                        .cursor_pointer()
                        .hover(|tile| tile.bg(rgb(theme.raised)))
                        .on_click(cx.listener(|_, _, _, cx| Self::add_more(cx)))
                        .child(
                            svg()
                                .path(Icon::Plus.path())
                                .size(px(20.0))
                                .text_color(rgb(theme.muted)),
                        ),
                )
            })
    }
}

/// Close, and the selected file's name and size.
fn top_bar(file: &Staged, selected: usize, cx: &mut Context<SendPreview>) -> Div {
    let theme = *cx.theme();
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py_2()
        .bg(rgb(theme.pane))
        .child(
            Button::new("close-preview")
                .icon(Icon::Close)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(cx.tr("Cancel"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewClosed))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(file.name.clone()),
                )
                .children(file.size.map(|size| {
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(file_size(size))
                })),
        )
        .child(
            // Collapse to the Photo draft bar over the composer:
            // the staged files and captions stay, the conversation
            // and the main composer come back, Open restores this.
            Button::new("minimize-preview")
                .icon(Icon::Minimize)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(cx.tr("Minimize"))
                .on_click(cx.listener(|this, _, _, cx| this.minimize(cx))),
        )
        // A photo staged as a file (fix603) is still a photo to
        // edit; its staged kind says Document, its file does not.
        .when(kind_of(&file.path).0 == ContentKind::Photo, |bar| {
            bar.child(
                Button::new("edit-photo")
                    .icon(Icon::Edit)
                    .label(cx.tr("Edit").to_owned())
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
            )
        })
        // Removing the shown file lives here too, not only on a
        // thumbnail's corner: one file staged has no strip, and a
        // file that cannot be sent (empty, past 2 GB) must be
        // removable without discarding the rest.
        .child(
            Button::new("remove-file")
                .icon(Icon::Trash)
                .label(cx.tr("Remove").to_owned())
                .variant(ButtonVariant::Secondary)
                .tooltip(cx.tr("Remove this file"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.remove(selected, window, cx);
                })),
        )
}

/// The selected file, as large as fits: photos and video stills as
/// pictures, anything else as a card with its kind.
fn big_preview(file: &Staged, cx: &App) -> Div {
    let theme = *cx.theme();
    let picture: Option<ImageSource> = match (file.kind, &file.still) {
        (ContentKind::Photo, _) => Some(file.path.clone().into()),
        (ContentKind::Video, Some(still)) => Some(Arc::clone(still).into()),
        _ => None,
    };
    if let Some(picture) = picture {
        // The box takes the picture's own aspect inside the room it
        // may use: an edited copy is drawn as it is, never stretched
        // to a fixed shape or letterboxed inside one.
        let (width, height) = fitted(file.dimensions, (640.0, 420.0));
        return div()
            .w(px(width))
            .h(px(height))
            .min_w_0()
            .min_h_0()
            .max_w_full()
            .max_h_full()
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(
                pictures(PictureSize::Full).absolute().inset_0().child(
                    img(picture)
                        .size_full()
                        .max_w_full()
                        .max_h_full()
                        .rounded(px(8.0))
                        .object_fit(ObjectFit::Contain),
                ),
            )
            .when(file.kind == ContentKind::Video, |preview| {
                preview.child(
                    div()
                        .absolute()
                        .size(px(56.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(theme.panel))
                        .opacity(0.85)
                        .child(
                            svg()
                                .path(Icon::Play.path())
                                .size(px(22.0))
                                .text_color(rgb(theme.text)),
                        ),
                )
            });
    }
    div()
        .w_full()
        .max_w(px(320.0))
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .p_8()
        .rounded_xl()
        .bg(rgb(theme.panel))
        .map(|surface| theme.glass(surface))
        .child(
            svg()
                .path(kind_icon(file.kind).path())
                .size(px(56.0))
                .text_color(rgb(theme.muted)),
        )
        .child(
            div()
                .w_full()
                .text_center()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(file.name.clone()),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(kind_line(file, cx)),
        )
}

/// A file in the strip; clicking selects it, and its corner removes it.
fn thumbnail(
    file: &Staged,
    index: usize,
    selected: bool,
    cx: &mut Context<SendPreview>,
) -> Stateful<Div> {
    let theme = *cx.theme();
    let group = SharedString::from(format!("staged-{index}"));
    let picture: Option<ImageSource> = match (file.kind, &file.still) {
        (ContentKind::Photo, _) => Some(file.path.clone().into()),
        (ContentKind::Video, Some(still)) => Some(Arc::clone(still).into()),
        _ => None,
    };
    div()
        .id(("staged", index))
        .group(group.clone())
        .relative()
        .flex_none()
        .size(px(THUMB))
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(rgb(theme.panel))
        .border_2()
        .border_color(rgb(if selected { theme.accent } else { theme.line }))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| this.select(index, window, cx)))
        .child(match picture {
            Some(picture) => img(picture)
                .size_full()
                .rounded_md()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => svg()
                .path(kind_icon(file.kind).path())
                .size(px(22.0))
                .text_color(rgb(theme.muted))
                .into_any_element(),
        })
        .child(
            div()
                .id(("remove-staged", index))
                .absolute()
                .top(px(-6.0))
                .right(px(-6.0))
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(theme.raised))
                .border_1()
                .border_color(rgb(theme.line))
                .invisible()
                .group_hover(group, Styled::visible)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.remove(index, window, cx);
                }))
                .child(
                    svg()
                        .path(Icon::Close.path())
                        .size(px(11.0))
                        .text_color(rgb(theme.text)),
                ),
        )
}

fn kind_icon(kind: ContentKind) -> Icon {
    match kind {
        ContentKind::Photo => Icon::Camera,
        ContentKind::Video => Icon::Video,
        ContentKind::Audio | ContentKind::VoiceMessage => Icon::Waveform,
        _ => Icon::File,
    }
}

/// What the file will be sent as, and its size.
fn kind_line(file: &Staged, cx: &App) -> String {
    let kind = match file.kind {
        ContentKind::Audio | ContentKind::VoiceMessage => cx.tr("Audio").to_owned(),
        ContentKind::Video => cx.tr("Video").to_owned(),
        _ => file.path.extension().map_or_else(
            || cx.tr("File").to_owned(),
            |extension| extension.to_string_lossy().to_uppercase(),
        ),
    };
    match file.size {
        Some(size) => format!("{kind} · {}", file_size(size)),
        None => kind,
    }
}

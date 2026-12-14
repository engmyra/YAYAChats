//! Files dragged over the conversation: dropping them shows them before
//! sending.

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, Div, DragMoveEvent, ExternalPaths,
    FontWeight, SharedString, bounce, div, ease_in_out, px, rgb, rgba, svg,
};
use natizap_ui::Icon;
use natizap_ui::theme::Theme;
use natizap_ui::{Tr as _, fill};

use super::ConversationView;
use crate::send_preview::MOST_FILES;

/// How long the zone takes to appear.
const FADE_IN: Duration = Duration::from_millis(160);
/// One rise and fall of the arrow.
const BOB: Duration = Duration::from_millis(1100);
/// Side of the round badge the tray and arrow sit in.
const BADGE: f32 = 72.0;
/// Side of the tray and arrow.
const ICON: f32 = 34.0;
/// Where the tray and arrow sit in the badge, centered.
const ICON_INSET: f32 = (BADGE - ICON) / 2.0;
/// How far the arrow rises above the tray, in pixels.
const BOB_HEIGHT: f32 = 6.0;

/// Whether the drag under way carries files, which drop on the
/// conversation to be sent; other drags, such as a resize handle's, pass
/// over it. GPUI tells only that something is dragged, not what, so the
/// conversation hears the files move over it.
#[derive(Debug, Default)]
pub(super) struct FilesDragged(bool);

impl FilesDragged {
    /// The drop zone, while files are dragged. Only then: the zone
    /// animates, and an animation redraws every frame.
    pub(super) fn zone(&self, theme: Theme, cx: &App) -> Option<AnyElement> {
        (self.0 && cx.has_active_drag()).then(|| drop_zone(theme, cx).into_any_element())
    }
}

impl ConversationView {
    /// Stages files dropped on `chat`'s row in the chat list: at once
    /// when it is already shown, otherwise once it becomes shown (the
    /// caller opens it). Staged in the preview only, never sent.
    pub fn stage_dropped(
        &mut self,
        chat: &str,
        paths: Vec<PathBuf>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        if self.shown_chat.as_ref().map(SharedString::as_str) == Some(chat) {
            self.stage(paths, false, window, cx);
        } else {
            self.pending_drop = Some((chat.to_owned().into(), paths));
        }
    }

    /// `pane` noting files dragged over it, and staging them when dropped.
    pub(super) fn takes_files(&mut self, pane: Div, cx: &mut Context<Self>) -> Div {
        if !cx.has_active_drag() {
            self.files_dragged = FilesDragged(false);
        }
        pane.on_drag_move(
            cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                if !this.files_dragged.0 {
                    this.files_dragged = FilesDragged(true);
                    cx.notify();
                }
            }),
        )
        .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
            this.stage(dropped.paths().to_vec(), false, window, cx);
        }))
    }
}

/// Shown over the conversation while files are dragged over the window,
/// so the user knows they can be dropped here: it fades in, its arrow
/// keeps dropping into the tray, and it lights up once the files are over it.
fn drop_zone(theme: Theme, cx: &App) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .p_3()
        // The messages show faintly through, so it reads as a layer over
        // the chat rather than a new screen.
        .bg(rgba((theme.pane << 8) | 0xf5))
        .child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .rounded_xl()
                .border_2()
                .border_dashed()
                .border_color(rgb(theme.line))
                .group_drag_over::<ExternalPaths>("conversation", |zone| {
                    zone.border_color(rgb(theme.accent))
                        .bg(rgba((theme.accent << 8) | 0x0f))
                })
                .child(
                    div()
                        .relative()
                        .mb_2()
                        .size(px(BADGE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgba((theme.accent << 8) | 0x1f))
                        .child(
                            svg()
                                .absolute()
                                .top(px(ICON_INSET))
                                .left(px(ICON_INSET))
                                .size(px(ICON))
                                .path(Icon::Tray.path())
                                .text_color(rgb(theme.accent)),
                        )
                        .child(
                            svg()
                                .absolute()
                                .left(px(ICON_INSET))
                                .size(px(ICON))
                                .path(Icon::ArrowDown.path())
                                .text_color(rgb(theme.accent))
                                .with_animation(
                                    "drop-bob",
                                    Animation::new(BOB)
                                        .repeat()
                                        .with_easing(bounce(ease_in_out)),
                                    |arrow, delta| arrow.top(px(ICON_INSET - BOB_HEIGHT * delta)),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text))
                        .child(cx.tr("Drop files to attach them")),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(fill(
                            cx.tr("Photos, videos and documents, up to {count} at once"),
                            &[("count", &MOST_FILES.to_string())],
                        )),
                ),
        )
        .with_animation("drop-fade-in", Animation::new(FADE_IN), |zone, delta| {
            zone.opacity(delta)
        })
}

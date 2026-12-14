//! A call ringing, as a small floating box over the clock: who calls,
//! and the answers, instead of a system notification. The binary
//! opens it above every other window while a call rings and closes it
//! when the ringing ends, answered, declined or gone.

use gpui::prelude::*;
use gpui::{Context, Entity, FontWeight, Window, div, px, rgb};
use natizap_profiles::ProfilePictures;
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, Tr as _, avatar, bare_window_frame, fill,
};

use crate::desk::CallDesk;
use crate::look::ringed;

/// The call ringing here, in a small window of its own. Draws nothing
/// once nothing rings; the binary closes the window then.
pub struct RingWindow {
    desk: Entity<CallDesk>,
    pictures: Entity<ProfilePictures>,
}

impl std::fmt::Debug for RingWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RingWindow").finish_non_exhaustive()
    }
}

impl RingWindow {
    /// Shows `desk`'s ringing call.
    pub fn new(
        desk: Entity<CallDesk>,
        pictures: Entity<ProfilePictures>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self { desk, pictures }
    }
}

impl Render for RingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let Some(ring) = self.desk.read(cx).ringing().cloned() else {
            return div().into_any_element();
        };
        // A group call shows the group, and who called under its name.
        let shown = ring.group.clone().unwrap_or_else(|| ring.caller.clone());
        let title = self.desk.read(cx).title(&shown, cx);
        let caller = ring
            .group
            .is_some()
            .then(|| self.desk.read(cx).title(&ring.caller, cx));
        let in_call = self.desk.read(cx).call(cx).is_some();
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&shown, cx));
        let kind = match (caller.as_deref(), in_call) {
            (Some(caller), false) => fill(
                cx.tr(if ring.video {
                    "{caller} · group video call"
                } else {
                    "{caller} · group voice call"
                }),
                &[("caller", caller)],
            ),
            _ => cx
                .tr(match (ring.video, in_call) {
                    (true, false) => "Incoming video call",
                    (false, false) => "Incoming voice call",
                    (_, true) => "Calling you · answering ends your call",
                })
                .to_owned(),
        };
        let content = div()
            .id("ring-window")
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .font(base_font())
            .text_color(rgb(theme.text))
            .child(ringed(
                "ring-window-pulse",
                avatar(shown.as_str(), &title, picture, px(52.0)),
                52.0,
                true,
                theme,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(kind),
                    ),
            )
            .child(
                Button::new("ring-window-decline")
                    .icon(Icon::CallEnd)
                    .variant(ButtonVariant::Danger)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Decline"))
                    .on_click(cx.listener(|ring, _, _, cx| {
                        ring.desk.update(cx, CallDesk::decline);
                    })),
            )
            .child(
                Button::new("ring-window-answer")
                    .icon(if ring.video { Icon::Video } else { Icon::Call })
                    .variant(ButtonVariant::Primary)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Answer"))
                    .on_click(cx.listener(|ring, _, _, cx| {
                        ring.desk.update(cx, CallDesk::answer);
                    })),
            );
        bare_window_frame(window, content, theme).into_any_element()
    }
}

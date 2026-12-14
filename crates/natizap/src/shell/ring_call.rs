//! A call ringing as a floating box over the clock, instead of a
//! system notification: who calls, Silence, and Answer and Decline,
//! above every other window. It goes when the ringing ends, answered,
//! declined or gone, and the main window is left as it is. Dragging
//! it moves it, and where it rests is kept for the next call.

use gpui::{
    AppContext as _, Bounds, Context, WindowBounds, WindowHandle, WindowKind, point, px, size,
};
use natizap_accounts::AccountId;
use natizap_calls::RingWindow;

use super::Shell;

/// How big the floating ringing box is: who calls over its answers.
// Wide enough for Silence, Recorded MSG and both answers beside
// the caller's name.
const RING_SIZE: gpui::Size<gpui::Pixels> = size(px(520.0), px(96.0));
/// How far from the screen's corner, over the clock, it sits.
const CORNER: gpui::Pixels = px(16.0);

/// The floating ringing box while it is open.
pub(super) struct RingCall {
    pub(super) window: WindowHandle<RingWindow>,
    /// The account whose call it shows, and the call ringing.
    pub(super) account: AccountId,
    pub(super) ring: String,
}

impl Shell {
    /// Shows or hides the floating ringing box as the calls now
    /// stand. Heard from every account's desk, so a call ringing
    /// floats over the clock and one that stops takes the box with
    /// it.
    pub(super) fn reconcile_ring(&mut self, cx: &mut Context<Self>) {
        let ringing = self.accounts.iter().find_map(|running| {
            let features = &running.account.features;
            let desk = features.desk.read(cx);
            if !desk.floating_ring_wanted() {
                return None;
            }
            desk.ringing().map(|ring| {
                (
                    running.account.dir.id,
                    ring.id.clone(),
                    features.desk.clone(),
                    features.pictures.clone(),
                )
            })
        });
        let Some((account, ring, desk, pictures)) = ringing else {
            self.ring_dismissed = None;
            self.close_ring(cx);
            return;
        };
        // Closed by hand for this call: it stays closed until the
        // ringing ends, which clears this above.
        if self.ring_dismissed.as_deref() == Some(ring.as_str()) {
            return;
        }
        if self
            .ring
            .as_ref()
            .is_some_and(|open| open.account == account && open.ring == ring)
        {
            return;
        }
        self.close_ring(cx);
        self.open_ring(account, ring, desk, pictures, cx);
    }

    /// Opens the floating ringing box for `account`'s call, where
    /// the user last left it, or in the primary screen's bottom
    /// right corner, over the clock and clear of the taskbar, the
    /// first time.
    fn open_ring(
        &mut self,
        account: AccountId,
        ring: String,
        desk: gpui::Entity<natizap_calls::CallDesk>,
        pictures: gpui::Entity<natizap_profiles::ProfilePictures>,
        cx: &mut Context<Self>,
    ) {
        let mut options = crate::window_options("YAYAChats call", RING_SIZE, RING_SIZE, cx);
        // Above every other window, and out of the taskbar: on
        // Windows a popup is a topmost tool window. It takes no
        // focus, so it never steals the keyboard from what the user
        // is doing; its buttons still answer a click.
        options.kind = WindowKind::PopUp;
        options.focus = false;
        options.is_resizable = false;
        options.is_minimizable = false;
        let origin = Self::ring_origin(&desk, cx);
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(origin, RING_SIZE)));
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| RingWindow::new(desk, pictures, window, cx))
        }) {
            Ok(window) => {
                self.ring = Some(RingCall {
                    window,
                    account,
                    ring,
                });
            }
            Err(error) => tracing::error!(?error, "could not open the floating ringing box"),
        }
    }

    /// Where the floating ringing box opens: where the user left
    /// it, while a screen still holds it, else the primary screen's
    /// corner, clear of the taskbar.
    fn ring_origin(
        desk: &gpui::Entity<natizap_calls::CallDesk>,
        cx: &gpui::App,
    ) -> gpui::Point<gpui::Pixels> {
        if let Some((x, y)) = desk.read(cx).ring_place() {
            let place = Bounds::new(point(px(x), px(y)), RING_SIZE);
            let on_screen = cx
                .displays()
                .iter()
                .any(|display| place.intersects(&display.visible_bounds()));
            if on_screen {
                return place.origin;
            }
        }
        cx.primary_display()
            .map_or(point(CORNER, CORNER), |display| {
                let area = display.visible_bounds();
                point(
                    area.right() - RING_SIZE.width - CORNER,
                    area.bottom() - RING_SIZE.height - CORNER,
                )
            })
    }

    fn close_ring(&mut self, cx: &mut gpui::App) {
        let Some(ring) = self.ring.take() else {
            return;
        };
        // As the floating call closes: from inside the shell's own
        // update, removing it at once would update the shell again.
        cx.defer(move |cx| {
            let _ = ring
                .window
                .update(cx, |_, window, _| window.remove_window());
        });
    }
}

//! A call ringing as a floating box over the clock, instead of a
//! system notification: who calls, Silence, Message, and Answer and
//! Decline, above every other window. It goes when the ringing ends,
//! answered, declined or gone, and the main window is left as it is.
//! Dragging it moves it, and where it rests is kept for the next call.
//! Message opens the small reply box over it, as a phone offers: a
//! quick reply or one's own words, sent to the call's chat, and the
//! call declined; closing that box leaves the call ringing.

use gpui::{
    AppContext as _, Bounds, Context, Subscription, WindowBounds, WindowHandle, WindowKind, point,
    px, size,
};
use natizap_accounts::AccountId;
use natizap_calls::{
    RingMessageRequested, RingReply, RingReplyDismissed, RingReplySent, RingWindow,
};
use natizap_protocol::ChatId;

use super::Shell;

/// How big the floating ringing box is: who calls beside its answers.
// Compact, like a phone's heads-up call: the caller's name beside
// icon-only Silence, Message and Reject with message, and the two
// answers. It must never sprawl across the screen.
const RING_SIZE: gpui::Size<gpui::Pixels> = size(px(380.0), px(84.0));
/// How big the reply box over it is: the quick replies over a field.
const REPLY_SIZE: gpui::Size<gpui::Pixels> = size(px(400.0), px(304.0));
/// How far from the screen's corner, over the clock, it sits.
const CORNER: gpui::Pixels = px(16.0);
/// The gap between the reply box and the ringing box under it.
const GAP: gpui::Pixels = px(8.0);

/// The floating ringing box while it is open.
pub(super) struct RingCall {
    pub(super) window: WindowHandle<RingWindow>,
    /// The account whose call it shows, and the call ringing.
    pub(super) account: AccountId,
    pub(super) ring: String,
}

/// The reply box while it is open, over the ringing box.
pub(super) struct RingReplyCall {
    pub(super) window: WindowHandle<RingReply>,
    /// The account and call it answers: it goes when that call
    /// stops ringing, however it stops.
    account: AccountId,
    ring: String,
    /// What the shell hears from it: sent, or closed unsent.
    _heard: [Subscription; 2],
}

impl Shell {
    /// Shows or hides the floating ringing box as the calls now
    /// stand. Heard from every account's desk, so a call ringing
    /// floats over the clock and one that stops takes the box with
    /// it, and the reply box with it.
    pub(super) fn reconcile_ring(&mut self, cx: &mut Context<Self>) {
        // The reply box answers one call: it goes when that call
        // stops ringing, and not before — with the floating box
        // turned off it stands over the ring card instead, where
        // nothing below would keep it.
        if let Some(reply) = &self.ring_reply {
            let still = self.accounts.iter().any(|running| {
                running.account.dir.id == reply.account
                    && running
                        .account
                        .features
                        .desk
                        .read(cx)
                        .ringing()
                        .is_some_and(|ring| ring.id == reply.ring)
            });
            if !still {
                self.close_ring_reply(cx);
            }
        }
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

    /// Opens the reply box `asked` for, on `account`, right over
    /// the ringing box, in place of one already open. Unlike the
    /// ringing box it takes the keyboard: typing and Enter are the
    /// point of it.
    pub(super) fn open_ring_reply(
        &mut self,
        account: AccountId,
        asked: &RingMessageRequested,
        cx: &mut Context<Self>,
    ) {
        self.close_ring_reply(cx);
        let mut options = crate::window_options("YAYAChats reply", REPLY_SIZE, REPLY_SIZE, cx);
        options.kind = WindowKind::PopUp;
        options.is_resizable = false;
        options.is_minimizable = false;
        let origin = self.ring_reply_origin(cx);
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(origin, REPLY_SIZE)));
        let title = asked.title.clone();
        let mut made = None;
        let opened = cx.open_window(options, |window, cx| {
            let reply = cx.new(|cx| RingReply::new(title, window, cx));
            made = Some(reply.clone());
            reply
        });
        let (window, reply) = match (opened, made) {
            (Ok(window), Some(reply)) => (window, reply),
            (Err(error), _) => {
                tracing::error!(?error, "could not open the call reply box");
                return;
            }
            (Ok(_), None) => return,
        };
        let ring = asked.ring.clone();
        let chat = asked.chat.clone();
        let sent = cx.subscribe(&reply, {
            let ring = ring.clone();
            move |shell, _, RingReplySent(text), cx| {
                shell.send_ring_reply(account, &ring, &chat, text, cx);
                shell.close_ring_reply(cx);
            }
        });
        let dismissed = cx.subscribe(&reply, |shell, _, _: &RingReplyDismissed, cx| {
            shell.close_ring_reply(cx);
        });
        self.ring_reply = Some(RingReplyCall {
            window,
            account,
            ring,
            _heard: [sent, dismissed],
        });
    }

    /// Sends `text` to the call's `chat` on `account`, then declines
    /// that call and no other, as a phone's message reply does. The
    /// message is filed and on its way first; the decline does not
    /// wait for WhatsApp to accept it, or a slow send would leave
    /// the call ringing past its welcome.
    fn send_ring_reply(
        &self,
        account: AccountId,
        ring: &str,
        chat: &ChatId,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(features) = self.features(account) else {
            return;
        };
        let sending = features
            .messages
            .update(cx, |log, cx| log.send_to(chat.clone(), text.to_owned(), cx));
        cx.spawn(async move |_, _| {
            if let Err(error) = sending.await {
                tracing::warn!(%error, "could not send the call reply");
            }
        })
        .detach();
        features
            .desk
            .update(cx, |desk, cx| desk.decline_ring(ring, cx));
    }

    /// Where the reply box opens: right-aligned over the ringing
    /// box, or under it while the ringing box rests too near the
    /// top of the screen for it to fit above.
    fn ring_reply_origin(&self, cx: &mut gpui::App) -> gpui::Point<gpui::Pixels> {
        let under = self
            .ring
            .as_ref()
            .and_then(|ring| ring.window.update(cx, |_, window, _| window.bounds()).ok());
        let Some(under) = under else {
            return cx
                .primary_display()
                .map_or(point(CORNER, CORNER), |display| {
                    let area = display.visible_bounds();
                    point(
                        area.right() - REPLY_SIZE.width - CORNER,
                        area.bottom() - RING_SIZE.height - GAP - REPLY_SIZE.height - CORNER,
                    )
                });
        };
        let x = under.right() - REPLY_SIZE.width;
        let above = under.top() - GAP - REPLY_SIZE.height;
        let y = if above >= CORNER {
            above
        } else {
            under.bottom() + GAP
        };
        point(if x < CORNER { CORNER } else { x }, y)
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

    fn close_ring_reply(&mut self, cx: &mut gpui::App) {
        let Some(reply) = self.ring_reply.take() else {
            return;
        };
        cx.defer(move |cx| {
            let _ = reply
                .window
                .update(cx, |_, window, _| window.remove_window());
        });
    }
}

//! The call's small floating window while the main window is away:
//! minimized. It shows for a call that has been
//! answered, on whichever account, and goes when the main window comes
//! back or the call ends. Clicking it brings the main window back, on
//! the call's account.

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, Subscription, WindowBounds, WindowHandle,
    WindowKind, point, px, size,
};
use natizap_accounts::AccountId;
use natizap_calls::{CallDesk, CallMiniWindow, CallRestoreRequested, Phase};
use natizap_profiles::ProfilePictures;

use super::Shell;

/// How big the floating call is: who and how long over its controls.
const MINI_SIZE: gpui::Size<gpui::Pixels> = size(px(320.0), px(118.0));
/// How far from the screen's corner it first sits.
const CORNER: gpui::Pixels = px(24.0);

/// The floating call while it is open, and what the shell hears from it.
pub(super) struct MiniCall {
    pub(super) window: WindowHandle<CallMiniWindow>,
    /// The account whose call it shows.
    account: AccountId,
    _heard: Subscription,
}

impl Shell {
    /// Shows or hides the floating call as the main window and the
    /// calls now stand. Heard from every account's desk, so a call
    /// answered while the window is away floats, and one that ends
    /// takes the floating window with it.
    pub(super) fn reconcile_mini(&mut self, cx: &mut Context<Self>) {
        let active = (!self.main_visible).then(|| self.active_call(cx)).flatten();
        let Some((account, desk, pictures)) = active else {
            self.mini_dismissed = false;
            self.close_mini(cx);
            return;
        };
        // Closed by hand for this call: it stays closed until the main
        // window comes back or the call ends, which clears this above.
        if self.mini_dismissed {
            return;
        }
        if self
            .mini
            .as_ref()
            .is_some_and(|mini| mini.account == account)
        {
            return;
        }
        self.close_mini(cx);
        self.open_mini(account, desk, pictures, cx);
    }

    /// The answered call under way, on whichever account: its account,
    /// desk and pictures. A call still ringing or being placed is not
    /// answered yet, and an ended one is over.
    fn active_call(
        &self,
        cx: &App,
    ) -> Option<(AccountId, Entity<CallDesk>, Entity<ProfilePictures>)> {
        self.accounts.iter().find_map(|running| {
            let features = &running.account.features;
            let answered =
                features.desk.read(cx).call(cx).is_some_and(|call| {
                    matches!(call.phase, Phase::Connecting | Phase::Live { .. })
                });
            answered.then(|| {
                (
                    running.account.dir.id,
                    features.desk.clone(),
                    features.pictures.clone(),
                )
            })
        })
    }

    /// Opens the floating call for `account`, where the user last left
    /// it, or in the screen's corner the first time.
    fn open_mini(
        &mut self,
        account: AccountId,
        desk: Entity<CallDesk>,
        pictures: Entity<ProfilePictures>,
        cx: &mut Context<Self>,
    ) {
        let mut options = crate::window_options("YAYAChats call", MINI_SIZE, MINI_SIZE, cx);
        // Above every other window, and out of the taskbar: on Windows
        // a popup is a topmost tool window. It takes no focus, so it
        // never steals the keyboard from what the user minimized
        // natizap to do.
        options.kind = WindowKind::PopUp;
        options.focus = false;
        options.is_resizable = false;
        options.is_minimizable = false;
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(
            Self::mini_origin(&desk, cx),
            MINI_SIZE,
        )));
        let mut made = None;
        let opened = cx.open_window(options, |window, cx| {
            let mini = cx.new(|cx| CallMiniWindow::new(desk, pictures, window, cx));
            made = Some(mini.clone());
            mini
        });
        let (window, mini) = match (opened, made) {
            (Ok(window), Some(mini)) => (window, mini),
            (Err(error), _) => {
                tracing::error!(?error, "could not open the floating call");
                return;
            }
            (Ok(_), None) => return,
        };
        let heard = cx.subscribe(&mini, move |shell, _, _: &CallRestoreRequested, cx| {
            shell.switch_to(account, cx);
            shell.show(None, cx);
        });
        self.mini = Some(MiniCall {
            window,
            account,
            _heard: heard,
        });
    }

    /// Where the floating call opens: where the user left it, while a
    /// screen still holds it, else the primary screen's corner, clear
    /// of the taskbar.
    fn mini_origin(desk: &Entity<CallDesk>, cx: &App) -> gpui::Point<gpui::Pixels> {
        if let Some((x, y)) = desk.read(cx).mini_place() {
            let place = Bounds::new(point(px(x), px(y)), MINI_SIZE);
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
                    area.right() - MINI_SIZE.width - CORNER,
                    area.bottom() - MINI_SIZE.height - CORNER,
                )
            })
    }

    fn close_mini(&mut self, cx: &mut App) {
        let Some(mini) = self.mini.take() else {
            return;
        };
        // As the reply window closes: from inside the shell's own
        // update, removing it at once would update the shell again.
        cx.defer(move |cx| {
            // Already closed by the user, when this fails.
            let _ = mini
                .window
                .update(cx, |_, window, _| window.remove_window());
        });
    }
}

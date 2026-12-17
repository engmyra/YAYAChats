//! Football and prayer places, each hidden whole when its
//! remote switch is false.

use gpui::{AppContext as _, Context};
use natizap_extras::{ExtrasMode, ExtrasPane};

use super::{Place, Root};

impl Root {
    pub(super) fn show_extras_place(&mut self, place: Place, cx: &mut Context<Self>) {
        let (mode, enabled) = match place {
            Place::Football => (ExtrasMode::Football, natizap_ui::football_enabled()),
            _ => (ExtrasMode::Prayer, natizap_ui::prayer_enabled()),
        };
        if !enabled {
            self.place = Place::Chats;
            cx.notify();
            return;
        }
        let slot = match place {
            Place::Football => &mut self.places.football,
            _ => &mut self.places.prayer,
        };
        if slot.is_none() {
            let notifier = self.notifier.clone();
            let pane = cx.new(|cx| ExtrasPane::new(mode, notifier, cx));
            // The rail's live dot is read from the pane, so the rail has
            // to be drawn again when the pane has news.
            cx.observe(&pane, |_, _, cx| cx.notify()).detach();
            *slot = Some(pane);
        }
        self.own_shown = false;
        self.place = place;
        cx.notify();
    }
}

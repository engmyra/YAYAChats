//! What a right click on what the viewer shows offers, and the
//! buttons stepping to its neighbours.

use gpui::prelude::*;
use gpui::{AnyElement, ClipboardItem, Context, Div, Window, anchored, deferred, div, px};
use natizap_protocol::ContentKind;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Menu, Tr as _};

use super::Moved;
use crate::feed::ChannelFeed;
use crate::media::Then;
use crate::menu::post_text;

impl ChannelFeed {
    /// What a right click on what shows offers, as in the chat
    /// carousel.
    pub(super) fn viewer_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let viewer = self.viewer.as_ref()?;
        let position = viewer.menu?;
        let post = self.viewer_post()?;
        let server_id = post.server_id;
        let photo = post.kind == Some(ContentKind::Photo);
        let here = self.book.read(cx).file_of(server_id).is_some();
        let view = cx.weak_entity();
        let act = |then: Then| {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |feed, cx| {
                    if let Some(viewer) = feed.viewer.as_mut() {
                        viewer.menu = None;
                    }
                    feed.book
                        .update(cx, |book, cx| book.download(server_id, then.clone(), cx));
                });
            }
        };
        let mut menu = Menu::new();
        if let Some(text) = post_text(post) {
            let copying = view.clone();
            menu = menu.action(Icon::Copy, cx.tr("Copy text"), move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                let _ = copying.update(cx, |feed, cx| {
                    if let Some(viewer) = feed.viewer.as_mut() {
                        viewer.menu = None;
                    }
                    cx.notify();
                });
            });
        }
        if photo {
            menu = menu.action(Icon::Copy, cx.tr("Copy image"), act(Then::CopyImage));
            let editing = view.clone();
            menu = menu.action(Icon::Edit, cx.tr("Edit"), move |window, cx| {
                let _ = editing.update(cx, |feed, cx| {
                    if let Some(viewer) = feed.viewer.as_mut() {
                        viewer.menu = None;
                    }
                    feed.edit_photo(server_id, window, cx);
                });
            });
        }
        if !here {
            menu = menu.action(Icon::Download, cx.tr("Download"), act(Then::Keep));
        }
        let (forwarding, saving, closing) = (view.clone(), view.clone(), view.clone());
        let menu = menu
            .action(Icon::Forward, cx.tr("Forward"), move |_, cx| {
                let _ = forwarding.update(cx, |feed, cx| {
                    feed.close_viewer(cx);
                    feed.forward_post(server_id, false, cx);
                });
            })
            .action(
                Icon::Archive,
                cx.tr("Show in folder"),
                act(Then::ShowInFolder),
            )
            .action(Icon::PopOut, cx.tr("Open in other app"), act(Then::Open))
            .action(Icon::Download, cx.tr("Save as…"), move |_, cx| {
                let _ = saving.update(cx, |feed, cx| {
                    if let Some(viewer) = feed.viewer.as_mut() {
                        viewer.menu = None;
                    }
                    feed.save_media_as(server_id, cx);
                });
            })
            .on_dismiss(move |_, cx| {
                let _ = closing.update(cx, |feed, cx| {
                    if let Some(viewer) = feed.viewer.as_mut() {
                        viewer.menu = None;
                    }
                    cx.notify();
                });
            });
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(menu),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    /// The button stepping `toward` a neighbour, at its side of the
    /// stage; nothing at the end of the channel's media.
    pub(super) fn side_button(&self, toward: Moved, cx: &mut Context<Self>) -> Div {
        if self.viewer.is_none() {
            return div();
        }
        let (id, icon, tooltip) = match toward {
            Moved::Older => ("viewer-older", Icon::ChevronLeft, "Previous (←)"),
            _ => ("viewer-newer", Icon::ChevronRight, "Next (→)"),
        };
        // The arrow shows only where a downloaded post lies that
        // way: stepping skips not-downloaded posts, so an arrow
        // over only missing ones would lead nowhere.
        let can = self.next_downloaded(toward, cx).is_some();
        let side = div().absolute().top_0().bottom_0().flex().items_center();
        let side = match toward {
            Moved::Older => side.left_4(),
            _ => side.right_4(),
        };
        side.when(can, |side| {
            side.child(
                Button::new(id)
                    .icon(icon)
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr(tooltip))
                    .on_click(cx.listener(move |feed, _, _, cx| {
                        cx.stop_propagation();
                        feed.step_viewer(toward, cx);
                    })),
            )
        })
    }
}

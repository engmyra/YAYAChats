//! The Channels place: the channels followed, and a field to follow one by
//! its link. A right click on a channel's name offers what a chat's
//! menu does, its automatic-download rule in a submenu flying out
//! beside it.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    Context, Entity, FontWeight, MouseButton, Pixels, Point, SharedString, Window, div, point, px,
    rgb, svg,
};
use natizap_protocol::{Channel, ChatId};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Icon, Menu, Submitted, TextInput, Tr as _, avatar, fill, verified_seal};

use crate::book::{ChannelBook, FollowError};
use crate::media::AutoRule;

/// The channels followed, in place of the chat list.
pub struct ChannelsPane {
    book: Entity<ChannelBook>,
    following: Entity<TextInput>,
    /// Why the last link could not be followed.
    problem: Option<FollowError>,
    /// The right-click menu open on a channel's name, if any.
    menu: Option<ChannelMenu>,
}

/// A channel's menu: which channel, where it was clicked, and
/// whether its download submenu flies out beside it.
struct ChannelMenu {
    channel: ChatId,
    at: Point<Pixels>,
    download_open: bool,
}

impl std::fmt::Debug for ChannelsPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelsPane").finish_non_exhaustive()
    }
}

impl ChannelsPane {
    /// Shows `book`'s channels in `window`.
    pub fn new(book: Entity<ChannelBook>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        let following = cx.new(|cx| TextInput::new("Follow a channel: paste its link", cx));
        cx.subscribe_in(&following, window, Self::follow).detach();
        // The latest list, each time the place opens.
        book.update(cx, ChannelBook::refresh);
        Self {
            book,
            following,
            problem: None,
            menu: None,
        }
    }

    fn follow(
        &mut self,
        _: &Entity<TextInput>,
        Submitted(link): &Submitted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let following = self.book.update(cx, |book, cx| book.follow(link, cx));
        self.following
            .update(cx, |input, cx| input.clear(window, cx));
        self.problem = None;
        cx.spawn(async move |this, cx| {
            let problem = following.await.err();
            let _ = this.update(cx, |pane, cx| {
                pane.problem = problem;
                cx.notify();
            });
        })
        .detach();
    }

    fn row(
        channel: &Channel,
        last_post_at: Option<i64>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let id = channel.id.clone();
        let menu_id = channel.id.clone();
        let followers = followers(channel.followers, cx);
        // When it last posted, as a chat row says (fix462): the
        // time today, else the date. Nothing while unknown.
        let when = last_post_at.and_then(|at| {
            Local.timestamp_opt(at, 0).single().map(|sent| {
                if sent.date_naive() == Local::now().date_naive() {
                    sent.format("%H:%M").to_string()
                } else {
                    sent.format("%d/%m/%Y").to_string()
                }
            })
        });
        div()
            .id(SharedString::from(format!(
                "channel-{}",
                channel.id.as_str()
            )))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .cursor_pointer()
            .when(open, |row| row.bg(rgb(theme.raised)))
            .hover(|row| row.bg(theme.hover))
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.book.update(cx, |book, cx| book.open(id.clone(), cx));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |pane, event: &gpui::MouseDownEvent, _, cx| {
                    pane.menu = Some(ChannelMenu {
                        channel: menu_id.clone(),
                        at: event.position,
                        download_open: false,
                    });
                    cx.notify();
                }),
            )
            .child(avatar(channel.id.as_str(), &channel.name, None, px(44.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(channel.name.clone()),
                            )
                            .when(channel.verified, |name| {
                                name.child(verified_seal(15.0, theme))
                            }),
                    )
                    .children(followers.map(|followers| {
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(followers)
                    })),
            )
            .children(when.map(|when| {
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(when)
            }))
            .when(channel.muted, |row| {
                row.child(
                    svg()
                        .path(Icon::Muted.path())
                        .size(px(14.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
            })
    }
}

impl ChannelsPane {
    /// The open channel menu, if any: open, mute, unfollow, and
    /// whether its media downloads automatically, that last in a
    /// submenu flying out to the menu's right with a tick on the rule
    /// in force, flipping left when the window has no room, as a
    /// chat's menu does.
    fn channel_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let open = self.menu.as_ref()?;
        let channel = self
            .book
            .read(cx)
            .channels()
            .iter()
            .find(|channel| channel.id == open.channel)?
            .clone();
        let rule = self.book.read(cx).auto_rule_of(&channel.id);
        let view = cx.weak_entity();
        let muted = channel.muted;
        let menu = Menu::new()
            .on_dismiss({
                let view = view.clone();
                move |_: &mut Window, cx: &mut gpui::App| {
                    let _ = view.update(cx, |pane, cx| {
                        pane.menu = None;
                        cx.notify();
                    });
                }
            })
            .action(
                Icon::Channel,
                cx.tr("Open channel"),
                channel_act(&view, &channel.id, |book, id, cx| {
                    book.open(id.clone(), cx);
                }),
            )
            .action(
                Icon::Muted,
                cx.tr(if muted {
                    "Unmute updates"
                } else {
                    "Mute updates"
                }),
                channel_act(&view, &channel.id, move |book, id, cx| {
                    book.set_muted(id, !muted, cx);
                }),
            )
            .separator()
            .submenu(
                Icon::Download,
                cx.tr("Download files automatically"),
                open.download_open,
                {
                    let view = view.clone();
                    move |_, cx| {
                        let _ = view.update(cx, |pane, cx| {
                            if let Some(menu) = &mut pane.menu {
                                menu.download_open = true;
                            }
                            cx.notify();
                        });
                    }
                },
            )
            .separator()
            .danger(
                Icon::Trash,
                cx.tr("Unfollow"),
                channel_act(&view, &channel.id, |book, id, cx| {
                    book.unfollow(id, cx);
                }),
            );
        if !open.download_open {
            return Some(menu.at(open.at).into_any_element());
        }
        let mut flyout = Menu::new();
        for (choice, label) in [
            (AutoRule::Default, "Default"),
            (AutoRule::Always, "Always"),
            (AutoRule::Never, "Never"),
        ] {
            let (view, id) = (view.clone(), channel.id.clone());
            let label = if rule == choice {
                format!("✓ {}", cx.tr(label))
            } else {
                cx.tr(label).to_owned()
            };
            flyout = flyout.action(Icon::Download, label, move |_, cx| {
                let _ = view.update(cx, |pane, cx| {
                    pane.menu = None;
                    pane.book
                        .update(cx, |book, cx| book.set_auto_rule_for(&id, choice, cx));
                });
            });
        }
        let room = window.viewport_size().width - px(8.0);
        let flipped =
            open.at.x + menu.estimated_width() + px(4.0) + flyout.estimated_width() > room;
        // Flyout hangs absolute beside the menu; anchor stays
        // at the click so the menu never jumps.
        let anchor = open.at;
        // Hiding the flyout once the pointer moves away from it and
        // its parent, only while this menu is still the one showing,
        // so a hide counting down cannot close a flyout opened since.
        let (view, channel, at) = (view.clone(), open.channel.clone(), open.at);
        Some(
            menu.flyout(flyout, flipped, move |_, cx| {
                let _ = view.update(cx, |pane, cx| {
                    if let Some(menu) = &mut pane.menu
                        && menu.channel == channel
                        && menu.at == at
                        && menu.download_open
                    {
                        menu.download_open = false;
                        cx.notify();
                    }
                });
            })
            .at(anchor)
            .into_any_element(),
        )
    }
}

/// A channel menu action: closes the menu, then runs `run` on the
/// book for `channel`.
fn channel_act(
    view: &gpui::WeakEntity<ChannelsPane>,
    channel: &ChatId,
    run: impl Fn(&mut ChannelBook, &ChatId, &mut Context<ChannelBook>) + 'static,
) -> impl Fn(&mut Window, &mut gpui::App) + 'static {
    let (view, channel) = (view.clone(), channel.clone());
    move |_, cx| {
        let _ = view.update(cx, |pane, cx| {
            pane.menu = None;
            pane.book.update(cx, |book, cx| run(book, &channel, cx));
        });
    }
}

/// "12,4 mil seguidores" style counts, as WhatsApp shortens them;
/// `None` when the count is unknown, so no line shows at all.
pub(crate) fn followers(count: Option<u64>, cx: &gpui::App) -> Option<String> {
    let count = count?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a follower count shown to one decimal place"
    )]
    let (number, template) = match count {
        0..1_000 => (count.to_string(), cx.tr("{count} followers")),
        1_000..1_000_000 => (
            format!("{:.1}", count as f64 / 1_000.0),
            cx.tr("{count}K followers"),
        ),
        _ => (
            format!("{:.1}", count as f64 / 1_000_000.0),
            cx.tr("{count}M followers"),
        ),
    };
    let number = number.trim_end_matches(".0");
    // Portuguese writes the decimal point as a comma.
    let number = match cx.language() {
        natizap_ui::Language::Portuguese => number.replace('.', ","),
        natizap_ui::Language::English => number.to_owned(),
    };
    Some(fill(template, &[("count", &number)]))
}

fn problem_line(problem: &FollowError, theme: Theme, cx: &gpui::App) -> impl IntoElement + use<> {
    div()
        .px_5()
        .text_size(px(12.0))
        .text_color(rgb(theme.alert))
        .child(match problem {
            FollowError::NotALink => cx.tr("That is not a channel link."),
            FollowError::Refused => cx.tr("No channel could be followed with that link."),
        })
}

impl Render for ChannelsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let (channels, open) = {
            let book = self.book.read(cx);
            (
                book.channels().to_vec(),
                book.open_channel().map(|channel| channel.id.clone()),
            )
        };
        let rows: Vec<_> = channels
            .iter()
            .map(|channel| {
                let is_open = open.as_ref() == Some(&channel.id);
                let last_post_at = self.book.read(cx).last_post_at(&channel.id);
                Self::row(channel, last_post_at, is_open, cx).into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(24.0))
                    .font_weight(FontWeight::BOLD)
                    .child(cx.tr("Channels")),
            )
            .child(
                div()
                    .mx_3()
                    .px_3()
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_size(px(14.0))
                    .child(
                        svg()
                            .path(Icon::Link.path())
                            .size(px(15.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(div().flex_1().min_w_0().child(self.following.clone())),
            )
            .children(
                self.problem
                    .as_ref()
                    .map(|problem| problem_line(problem, theme, cx)),
            )
            .child(
                div()
                    .id("channel-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_3()
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px_5()
                                .pt_6()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "No channels yet. Paste a channel's link above to follow it.",
                                )),
                        )
                    }),
            )
            .children(self.channel_menu(window, cx))
    }
}

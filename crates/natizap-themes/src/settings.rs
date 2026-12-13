//! The appearance section of the settings window: a card per theme, the
//! one in use ringed, and the editor that makes a theme of one's own.

use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, SharedString, Subscription, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Language, Switch, Tr as _};

use crate::book::{Choice, ThemeBook, Thickness};
use crate::editor::{Draft, actions};

/// Chooses, makes and changes themes.
pub struct ThemeSettings {
    book: Entity<ThemeBook>,
    /// The theme being made, while the editor is open.
    pub(crate) draft: Option<Draft>,
    /// Following the editor's fields while it is open.
    fields: Vec<Subscription>,
}

impl std::fmt::Debug for ThemeSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThemeSettings").finish_non_exhaustive()
    }
}

impl ThemeSettings {
    /// Shows `book`'s themes.
    pub fn new(book: Entity<ThemeBook>, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        Self {
            book,
            draft: None,
            fields: Vec::new(),
        }
    }

    /// Opens the editor on the theme in use: a copy of a native one, or
    /// the user's own to change.
    fn customize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let book = self.book.read(cx);
        let chosen = book.chosen().clone();
        let custom = book
            .choices()
            .into_iter()
            .find(|choice| choice.name == chosen)
            .is_some_and(|choice| choice.custom);
        let base = book.base_of(&chosen);
        let (editing, name) = if custom {
            (Some(chosen.clone()), chosen.to_string())
        } else {
            (None, format!("{chosen} copy"))
        };
        let theme = *cx.theme();
        let draft = Draft::new(base, editing, &name, theme, window, cx);
        self.fields = draft
            .inputs()
            .map(|input| {
                cx.observe(input, |this, _, cx| {
                    if let Some(draft) = &mut this.draft {
                        draft.update(&this.book, cx);
                    }
                })
            })
            .collect();
        self.draft = Some(draft);
        cx.notify();
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        self.fields.clear();
        cx.notify();
    }

    fn card(
        choice: &Choice,
        chosen: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let shown = choice.theme;
        let name = choice.name.clone();
        let group = SharedString::from(format!("theme-card-{}", choice.name));
        let deleted = choice.name.clone();
        div()
            .id(SharedString::from(format!("theme-{}", choice.name)))
            .group(group.clone())
            .relative()
            .w(px(84.0))
            .flex()
            .flex_col()
            .gap_1p5()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.book.update(cx, |book, cx| book.choose(&name, cx));
            }))
            .child(
                div()
                    .h(px(52.0))
                    .rounded_lg()
                    .border_2()
                    .border_color(rgb(if chosen { theme.accent } else { theme.line }))
                    .bg(rgb(shown.pane))
                    .overflow_hidden()
                    .flex()
                    .child(div().w(px(22.0)).h_full().bg(rgb(shown.panel)))
                    .child(
                        div()
                            .flex_1()
                            .p_1p5()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .items_end()
                            .gap_1()
                            .child(
                                div()
                                    .w(px(28.0))
                                    .h(px(8.0))
                                    .rounded_full()
                                    .bg(rgb(shown.raised)),
                            )
                            .child(
                                div()
                                    .w(px(22.0))
                                    .h(px(8.0))
                                    .rounded_full()
                                    .bg(rgb(shown.accent)),
                            ),
                    ),
            )
            .child(
                div()
                    // Ports carry long names, such as Catppuccin Macchiato.
                    .line_clamp(2)
                    .text_size(px(12.5))
                    .text_color(rgb(if chosen { theme.text } else { theme.muted }))
                    .child(choice.name.clone()),
            )
            // The user's own themes can go: a bin over the card's corner,
            // under the pointer.
            .when(choice.custom, |card| {
                card.child(
                    div()
                        .absolute()
                        .top_1()
                        .right_1()
                        .invisible()
                        .group_hover(group, Styled::visible)
                        .child(
                            Button::new(SharedString::from(format!("delete-theme-{deleted}")))
                                .icon(Icon::Trash)
                                .variant(ButtonVariant::Secondary)
                                .size(ButtonSize::Small)
                                .round()
                                .tooltip(cx.tr("Delete theme"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    // The card behind would choose it.
                                    cx.stop_propagation();
                                    let deleted = deleted.clone();
                                    this.book.update(cx, |book, cx| book.delete(&deleted, cx));
                                })),
                        ),
                )
            })
    }
}

impl Render for ThemeSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let book = self.book.read(cx);
        let chosen = book.chosen().clone();
        let choices = book.choices();
        let language = book.language();
        let heading = |text: &'static str| {
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let section = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_5()
            .py_3()
            .child(heading(cx.tr("Language")))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(Language::ALL.iter().map(|&choice| {
                        Button::new(SharedString::from(format!("language-{}", choice.code())))
                            .label(choice.name())
                            .variant(if choice == language {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.book
                                    .update(cx, |book, cx| book.choose_language(choice, cx));
                            }))
                    })),
            )
            .child(heading(cx.tr("Glass and motion")))
            .child(self.glass_and_motion(theme, cx))
            .child(heading(cx.tr("Theme")));
        if let Some(draft) = &self.draft {
            let editing = draft.editing().is_some();
            return section.child(draft.render(theme, cx)).child(actions(
                editing,
                |this: &mut Self, cx| {
                    if let Some(name) = this
                        .draft
                        .as_ref()
                        .and_then(|draft| draft.editing().cloned())
                    {
                        this.book.update(cx, |book, cx| book.delete(&name, cx));
                    }
                    this.close_editor(cx);
                },
                |this: &mut Self, cx| {
                    this.book.update(cx, |book, cx| book.restore(cx));
                    this.close_editor(cx);
                },
                |this: &mut Self, cx| {
                    if let Some(draft) = &this.draft {
                        draft.save(&this.book, cx);
                    }
                    this.close_editor(cx);
                },
                cx,
            ));
        }
        let cards: Vec<_> = choices
            .iter()
            .map(|choice| Self::card(choice, choice.name == chosen, theme, cx).into_any_element())
            .collect();
        section
            .child(div().flex().flex_wrap().gap_3().children(cards))
            .child(
                div().child(
                    Button::new("customize-theme")
                        .icon(Icon::Edit)
                        .label(cx.tr("Customize"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, window, cx| this.customize(window, cx))),
                ),
            )
    }
}

impl ThemeSettings {
    /// How thick the glass is, whether it is see-through at all, and
    /// whether things move.
    fn glass_and_motion(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let book = self.book.read(cx);
        let (thickness, opaque, still) = (book.thickness(), book.opaque(), book.still());
        let (opaque_book, still_book) = (self.book.clone(), self.book.clone());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(setting_stacked(
                cx.tr("Glass thickness"),
                cx.tr("How much of what passes under it shows"),
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(Thickness::ALL.into_iter().map(|choice| {
                        Button::new(SharedString::from(format!("glass-{}", choice.label())))
                            .label(cx.tr(choice.label()))
                            .variant(ButtonVariant::Ghost)
                            .selected(choice == thickness && !opaque)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.book
                                    .update(cx, |book, cx| book.set_thickness(choice, cx));
                            }))
                    })),
                theme,
            ))
            .child(setting(
                cx.tr("Reduce transparency"),
                cx.tr("Opaque surfaces, nothing showing under them"),
                Switch::new("glass-opaque", opaque).on_toggle(move |on, _, cx| {
                    opaque_book.update(cx, |book, cx| book.set_opaque(on, cx));
                }),
                theme,
            ))
            .child(setting(
                cx.tr("Reduce motion"),
                cx.tr("Things change at once, without springs or slides"),
                Switch::new("still", still).on_toggle(move |on, _, cx| {
                    still_book.update(cx, |book, cx| book.set_still(on, cx));
                }),
                theme,
            ))
    }
}

/// A setting: its name, a line saying what it does, and its control.
fn setting(
    title: &'static str,
    detail: &'static str,
    control: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(title)
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(detail),
                ),
        )
        // The control may shrink and wrap instead of claiming its
        // one-line width and squeezing the label to a letter a line.
        .child(div().min_w_0().max_w(px(360.0)).child(control))
}

/// A setting whose control is a row of choices too wide to sit
/// beside its label: label and detail full width, choices wrapping
/// underneath, as in the chat settings.
fn setting_stacked(
    title: &'static str,
    detail: &'static str,
    control: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(detail),
        )
        .child(div().w_full().min_w_0().child(control))
}

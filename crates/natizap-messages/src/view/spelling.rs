//! Spelling in the composer: words no dictionary knows are underlined as
//! they are typed, and a right click opens the composer's menu —
//! corrections for the word clicked, when it is underlined, then cut,
//! copy, the pastes, formatting and the emoji tray.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{Context, Entity, Pixels, Point, SharedString, Task, WeakEntity, Window};
use natizap_spelling::Spelling;
use natizap_ui::{ContextClicked, Icon, Menu, TextInput, Tr as _};

use super::ConversationView;
use super::tray::TrayTab;

/// The composer's spelling, checked as it changes.
pub(super) struct Spellcheck {
    spelling: Entity<Spelling>,
    /// The words underlined, as byte ranges of the composer's text.
    misspelled: Vec<Range<usize>>,
    checking: Task<()>,
    /// The corrections offered for a word right clicked, while open.
    offer: Option<Offer>,
}

impl std::fmt::Debug for Spellcheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spellcheck")
            .field("misspelled", &self.misspelled)
            .finish_non_exhaustive()
    }
}

/// The composer's right-click menu, while open: corrections for one
/// word, found off the UI thread, when the click landed on a word
/// underlined.
struct Offer {
    word: Option<Range<usize>>,
    at: Point<Pixels>,
    /// `None` while still being found.
    corrections: Option<Vec<String>>,
    /// Whether the clipboard held a picture when the menu opened, so
    /// Paste image can grey out when it did not.
    has_image: bool,
    _finding: Option<Task<()>>,
}

impl Spellcheck {
    pub(super) fn new(spelling: Entity<Spelling>) -> Self {
        Self {
            spelling,
            misspelled: Vec::new(),
            checking: Task::ready(()),
            offer: None,
        }
    }
}

impl ConversationView {
    /// Checks what the composer holds, off the UI thread, and underlines
    /// the words no dictionary knows.
    pub(super) fn check_spelling(&mut self, cx: &mut Context<Self>) {
        let composer = self.composer.read(cx);
        let (text, caret) = (composer.text().to_owned(), composer.cursor());
        // The dictionaries load the first time there is something to check.
        let speller = (self.log.read(cx).spell_check() && !text.trim().is_empty())
            .then(|| self.spelling.spelling.update(cx, Spelling::speller))
            .flatten();
        let Some(speller) = speller else {
            self.mark_misspelled(Vec::new(), cx);
            return;
        };
        self.spelling.checking = cx.spawn(async move |this, cx| {
            let checked = text.clone();
            let misspelled = cx
                .background_spawn(async move { speller.misspelled(&checked, Some(caret)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Typing went on meanwhile: the next check will mark it.
                if this.composer.read(cx).text() == text {
                    this.mark_misspelled(misspelled, cx);
                }
            });
        });
    }

    fn mark_misspelled(&mut self, misspelled: Vec<Range<usize>>, cx: &mut Context<Self>) {
        self.spelling.misspelled.clone_from(&misspelled);
        self.composer
            .update(cx, |composer, cx| composer.set_misspelled(misspelled, cx));
    }

    /// Opens the composer's menu where the user right clicked, with
    /// corrections first when the click landed on a word underlined.
    pub(super) fn offer_corrections(&mut self, clicked: &ContextClicked, cx: &mut Context<Self>) {
        let word = self
            .spelling
            .misspelled
            .iter()
            .find(|word| word.start <= clicked.index && clicked.index <= word.end)
            .cloned();
        let finding = word.as_ref().and_then(|word| {
            let speller = self.spelling.spelling.read(cx).loaded()?;
            let text = self.composer.read(cx).text().get(word.clone())?.to_owned();
            Some(cx.spawn(async move |this, cx| {
                let corrections = cx
                    .background_spawn(async move { speller.suggest(&text) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(offer) = &mut this.spelling.offer {
                        offer.corrections = Some(corrections);
                        cx.notify();
                    }
                });
            }))
        });
        self.spelling.offer = Some(Offer {
            corrections: finding.is_none().then(Vec::new),
            word,
            at: clicked.position,
            has_image: TextInput::clipboard_has_image(cx),
            _finding: finding,
        });
        cx.notify();
    }

    /// Closes the composer's menu; says whether it was open, for Escape.
    pub(super) fn close_corrections(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.spelling.offer.take().is_some();
        if was_open {
            cx.notify();
        }
        was_open
    }

    fn correct(&mut self, correction: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offer) = self.spelling.offer.take() else {
            return;
        };
        if let Some(word) = offer.word {
            self.composer.update(cx, |composer, cx| {
                if composer.text().get(word.clone()).is_some() {
                    composer.replace(word, correction, window, cx);
                }
            });
        }
        cx.notify();
    }

    fn learn_word(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.spelling.offer.take() else {
            return;
        };
        let word = offer
            .word
            .and_then(|word| self.composer.read(cx).text().get(word).map(str::to_owned));
        if let Some(word) = word {
            self.spelling
                .spelling
                .update(cx, |spelling, cx| spelling.learn(&word, cx));
        }
        cx.notify();
    }

    /// Wraps the composer's selection in WhatsApp's `marker` (bold `*`,
    /// italic `_`, strikethrough `~`, monospace ``` ``` ```), or unwraps
    /// it when it already is; with nothing selected, the markers go in
    /// with the caret between them.
    fn wrap_selection(&mut self, marker: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = {
            let composer = self.composer.read(cx);
            (composer.text().to_owned(), composer.selection())
        };
        let Some(selected) = text.get(selection.clone()) else {
            return;
        };
        let before = &text[..selection.start];
        let after = &text[selection.end..];
        self.composer.update(cx, |composer, cx| {
            if !selected.is_empty() && before.ends_with(marker) && after.starts_with(marker) {
                let range = selection.start - marker.len()..selection.end + marker.len();
                let inner = selected.to_owned();
                composer.replace(range, &inner, window, cx);
                let start = selection.start - marker.len();
                composer.select(start..start + inner.len(), window, cx);
            } else {
                let wrapped = format!("{marker}{selected}{marker}");
                composer.replace(selection.clone(), &wrapped, window, cx);
                let start = selection.start + marker.len();
                composer.select(start..start + selected.len(), window, cx);
            }
        });
        cx.notify();
    }

    /// One entry of the composer's menu: picking it closes the menu and
    /// runs `act` on the conversation.
    fn menu_entry(
        menu: Menu,
        view: &WeakEntity<Self>,
        icon: Icon,
        label: SharedString,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Menu {
        let view = view.clone();
        menu.action(icon, label, move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.spelling.offer = None;
                act(this, window, cx);
                cx.notify();
            });
        })
    }

    /// The composer's right-click menu, while open.
    pub(super) fn corrections_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let offer = self.spelling.offer.as_ref()?;
        let view = cx.weak_entity();
        let mut menu = Menu::new().on_dismiss({
            let view = view.clone();
            move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close_corrections(cx);
                });
            }
        });
        if offer.word.is_some() {
            match &offer.corrections {
                None => {
                    menu = menu.action(Icon::Search, cx.tr("Finding corrections…"), |_, _| {});
                }
                Some(corrections) if corrections.is_empty() => {
                    menu = menu.action(Icon::Search, cx.tr("No corrections"), |_, _| {});
                }
                Some(corrections) => {
                    for correction in corrections {
                        let (view, chosen) = (view.clone(), correction.clone());
                        menu = menu.action(Icon::Edit, correction.clone(), move |window, cx| {
                            let _ = view.update(cx, |this, cx| this.correct(&chosen, window, cx));
                        });
                    }
                }
            }
            let learn = view.clone();
            menu = menu
                .action(Icon::Plus, cx.tr("Add to dictionary"), move |_, cx| {
                    let _ = learn.update(cx, ConversationView::learn_word);
                })
                .separator();
        }
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Edit,
            cx.tr("Cut").into(),
            |this, window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.cut_selection(window, cx));
            },
        );
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Copy,
            cx.tr("Copy").into(),
            |this, _, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.copy_selection(cx));
            },
        );
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Copy,
            cx.tr("Paste").into(),
            |this, window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.paste_clipboard(window, cx));
            },
        );
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Text,
            cx.tr("Paste as plain text").into(),
            |this, window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.paste_plain_text(window, cx));
            },
        );
        menu = if offer.has_image {
            Self::menu_entry(
                menu,
                &view,
                Icon::Camera,
                cx.tr("Paste image").into(),
                |this, _, cx| {
                    this.composer
                        .update(cx, |composer, cx| composer.paste_image(cx));
                },
            )
        } else {
            menu.disabled_action(Icon::Camera, cx.tr("Paste image"))
        };
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Plus,
            cx.tr("Insert image…").into(),
            |_, window, cx| Self::attach(false, window, cx),
        );
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Trash,
            cx.tr("Delete").into(),
            |this, window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.delete_selection(window, cx));
            },
        );
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Grid,
            cx.tr("Select all").into(),
            |this, window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.select_all_text(window, cx));
            },
        )
        .separator();
        for (label, marker) in [
            ("Bold", "*"),
            ("Italic", "_"),
            ("Strikethrough", "~"),
            ("Monospace", "```"),
        ] {
            menu = Self::menu_entry(
                menu,
                &view,
                Icon::Text,
                cx.tr(label).into(),
                move |this, window, cx| this.wrap_selection(marker, window, cx),
            );
        }
        menu = menu.separator();
        menu = Self::menu_entry(
            menu,
            &view,
            Icon::Emoji,
            cx.tr("Emoji…").into(),
            |this, _, cx| {
                this.tray.open = true;
                this.tray.tab = TrayTab::Emoji;
                cx.notify();
            },
        );
        Some(menu.above(offer.at))
    }
}

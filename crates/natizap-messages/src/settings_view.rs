//! The chat settings' section of the settings window: how the conversation
//! shows who is typing, the quick replies, and what draws behind the
//! messages.

use gpui::prelude::*;
use std::path::Path;

use gpui::{
    ClickEvent, Context, Div, Entity, FontWeight, PathPromptOptions, Pixels, Point, SharedString,
    Window, div, px, rgb,
};
use natizap_ocr::MODELS_MEGABYTES;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Menu, Switch, TextInput, fill};

use crate::hold::ArchivedHold;
use crate::log::{
    AutoAge, AutoDownload, Backdrop, MessageLog, MoveReport, PhotoReading, SpeechLanguage,
    TypingLook,
};

mod smart;

/// Shows and changes how `log`'s conversation shows who is typing.
pub struct ChatSettings {
    pub(super) log: Entity<MessageLog>,
    /// The app-wide hold on automatic downloads in archived chats.
    hold: Entity<ArchivedHold>,
    /// The word of the quick reply being added.
    word: Entity<TextInput>,
    /// Its text.
    text: Entity<TextInput>,
    /// The word a smart-reply template listens for, being added.
    pub(super) trigger: Entity<TextInput>,
    /// The reply it offers.
    pub(super) reply: Entity<TextInput>,
    /// Where the auto-download age menu opened, while open.
    age_menu: Option<Point<Pixels>>,
    /// How the last download-folder move went, while it shows.
    move_note: Option<SharedString>,
    /// Every scheduled message and reminder, to edit or cancel.
    manager: Entity<crate::manager::Manager>,
}

impl std::fmt::Debug for ChatSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatSettings").finish_non_exhaustive()
    }
}

impl ChatSettings {
    /// Shows `log`'s chat settings, with the app-wide archived hold.
    pub fn new(
        log: Entity<MessageLog>,
        hold: Entity<ArchivedHold>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&log, |_, _, cx| cx.notify()).detach();
        cx.observe(&hold, |_, _, cx| cx.notify()).detach();
        let manager = cx.new(|cx| crate::manager::Manager::new(log.clone(), cx));
        let word = cx.new(|cx| TextInput::new("word", cx));
        let text = cx.new(|cx| TextInput::new("What it sends", cx));
        let trigger = cx.new(|cx| TextInput::new("When it says", cx));
        let reply = cx.new(|cx| TextInput::new("Offer this reply", cx));
        Self {
            log,
            hold,
            word,
            text,
            trigger,
            reply,
            age_menu: None,
            move_note: None,
            manager,
        }
    }

    /// Buttons choosing the language voice notes are transcribed in.
    /// Reading photos, so a search finds them by their words, and how far
    /// along it is.
    fn photo_text(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let log = self.log.read(cx);
        let (on, reading) = (log.reads_photos(), log.photo_reading());
        let detail: SharedString = match reading {
            PhotoReading::Off => fill(
                cx.tr("On this computer ({size} MB download)"),
                &[("size", &MODELS_MEGABYTES.to_string())],
            )
            .into(),
            PhotoReading::Fetching => cx.tr("Downloading the reading models…").into(),
            PhotoReading::Reading(left) => fill(
                cx.tr("{count} photos left to read"),
                &[("count", &left.to_string())],
            )
            .into(),
            PhotoReading::Done => cx.tr("Every downloaded photo is read").into(),
            PhotoReading::Failed => cx.tr("The reading models could not be downloaded").into(),
        };
        let reader = self.log.clone();
        setting(
            cx.tr("Find photos by their text"),
            detail,
            Switch::new("photo-text", on).on_toggle(move |on, _, cx| {
                reader.update(cx, |log, cx| log.set_reads_photos(on, cx));
            }),
            theme,
        )
    }

    /// The account switch, a switch for each kind of media downloaded
    /// as soon as it shows, the age window, and the archived hold.
    fn auto_download(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let taken = self.log.read(cx).auto_download();
        let hold = self.hold.clone();
        let held = self.hold.read(cx).on();
        div()
            .flex()
            .flex_col()
            .child(self.auto_switch(
                (
                    "auto-enabled",
                    "Download files automatically",
                    "In this account; a chat set to Always still downloads",
                ),
                taken.enabled,
                |taken, on| taken.enabled = on,
                theme,
                cx,
            ))
            .child(self.auto_switch(
                ("auto-photos", "Photos", "Photos in chats"),
                taken.photos,
                |taken, on| taken.photos = on,
                theme,
                cx,
            ))
            .child(self.auto_switch(
                ("auto-stickers", "Stickers", "Stickers in chats"),
                taken.stickers,
                |taken, on| taken.stickers = on,
                theme,
                cx,
            ))
            .child(self.auto_switch(
                ("auto-videos", "Videos", "GIFs, video notes and videos"),
                taken.videos,
                |taken, on| taken.videos = on,
                theme,
                cx,
            ))
            .child(self.auto_switch(
                ("auto-documents", "Documents", "Documents and other files"),
                taken.documents,
                |taken, on| taken.documents = on,
                theme,
                cx,
            ))
            .child(self.auto_switch(
                ("auto-voice", "Voice notes", "Voice notes and audio files"),
                taken.voice,
                |taken, on| taken.voice = on,
                theme,
                cx,
            ))
            .child(setting(
                cx.tr("Auto-download age"),
                cx.tr("Older files wait for a press"),
                self.age_choices(taken.age, cx),
                theme,
            ))
            .child(setting(
                cx.tr("No automatic downloads in archived chats"),
                cx.tr("In every account; a chat set to Always still downloads"),
                Switch::new("archived-hold", held).on_toggle(move |on, _, cx| {
                    hold.update(cx, |hold, cx| hold.set(on, cx));
                }),
                theme,
            ))
    }

    /// A compact dropdown choosing how old a message may be and still
    /// download on its own: the five choices in a menu, so the row's
    /// label and detail keep their width like every other row's.
    fn age_choices(&self, chosen: AutoAge, cx: &mut Context<Self>) -> Div {
        let menu = self.age_menu.map(|position| {
            let view = cx.weak_entity();
            let mut menu = Menu::new();
            for age in AutoAge::ALL {
                let (view, log) = (view.clone(), self.log.clone());
                menu = menu.action(
                    if age == chosen {
                        Icon::Check
                    } else {
                        Icon::Clock
                    },
                    cx.tr(age.label()),
                    move |_, cx| {
                        log.update(cx, |log, cx| {
                            let mut taken = log.auto_download();
                            taken.age = age;
                            log.set_auto_download(taken, cx);
                        });
                        let _ = view.update(cx, |this, cx| {
                            this.age_menu = None;
                            cx.notify();
                        });
                    },
                );
            }
            let view = cx.weak_entity();
            menu.on_dismiss(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.age_menu = None;
                    cx.notify();
                });
            })
            .at(position)
        });
        div()
            .flex_none()
            .child(
                Button::new("auto-age")
                    .icon(Icon::ChevronDown)
                    .label(cx.tr(chosen.label()))
                    .variant(ButtonVariant::Secondary)
                    .selected(self.age_menu.is_some())
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        this.age_menu = match this.age_menu {
                            Some(_) => None,
                            None => Some(event.position()),
                        };
                        cx.notify();
                    })),
            )
            .children(menu)
    }

    /// The row of one kind of media: its switch's `id`, `title` and
    /// `detail`, whether it is `on`, and how turning it changes the set.
    fn auto_switch(
        &self,
        (id, title, detail): (&'static str, &'static str, &'static str),
        on: bool,
        turn: fn(&mut AutoDownload, bool),
        theme: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let log = self.log.clone();
        setting(
            cx.tr(title),
            cx.tr(detail),
            Switch::new(id, on).on_toggle(move |on, _, cx| {
                log.update(cx, |log, cx| {
                    let mut taken = log.auto_download();
                    turn(&mut taken, on);
                    log.set_auto_download(taken, cx);
                });
            }),
            theme,
        )
    }

    /// Asks for the folder downloads go into, then keeps it.
    fn choose_download_folder(&mut self, cx: &mut Context<Self>) {
        let log = self.log.downgrade();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Download into this folder").into()),
        });
        cx.spawn(async move |_, cx| {
            let folder = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to download");
                    return;
                }
            };
            let _ = log.update(cx, |log, cx| log.set_download_folder(Some(folder), cx));
        })
        .detach();
    }

    /// Asks for the new download folder, moves this account's
    /// files there (chat/date/Download/Sent shape kept, recorded
    /// paths updated), then uses it from then on.
    fn move_download_folder(&mut self, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Move downloads into this folder").into()),
        });
        self.move_note = Some(cx.tr("Moving…").into());
        cx.notify();
        let log = self.log.clone();
        cx.spawn(async move |this, cx| {
            let folder = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.move_note = None;
                        cx.notify();
                    });
                    return;
                }
            };
            let moving = log.update(cx, |log, cx| log.move_download_folder(folder.clone(), cx));
            let result = moving.await;
            let _ = this.update(cx, |this, cx| {
                this.move_note = Some(match result {
                    Ok(report) => moved_note(report).into(),
                    Err(reason) => reason.into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Where downloads go: the folder chosen, or by default
    /// `YAYAChats` in Downloads; in either a folder for the
    /// account's name or number, in it one per chat and in that
    /// one per message date with `Download` and `Sent` inside, and
    /// the way to choose that folder or go back to the default.
    fn download_folder(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let log = self.log.read(cx);
        let chosen = log.download_folder().map(Path::to_owned);
        let root = log.download_root();
        let detail: SharedString = match (&chosen, &root) {
            (Some(folder), _) => fill(
                cx.tr("{folder} — then a folder for your account name or number, one for each chat, one for the message's date, with Download and Sent inside"),
                &[("folder", &folder.display().to_string())],
            )
            .into(),
            (None, Some(folder)) => fill(
                cx.tr("{folder} (default) — then a folder for your account name or number, one for each chat, one for the message's date, with Download and Sent inside. Choose a folder to use it instead"),
                &[("folder", &folder.display().to_string())],
            )
            .into(),
            (None, None) => cx
                .tr("Default folder. Choose for Download/Sent by chat.")
                .into(),
        };
        let stop = chosen.is_some().then(|| {
            let log = self.log.clone();
            Button::new("stop-download-folder")
                .label(cx.tr("Use default"))
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, _, cx| {
                    log.update(cx, |log, cx| log.set_download_folder(None, cx));
                })
        });
        let choose = Button::new("choose-download-folder")
            .label(cx.tr("Choose folder…"))
            .variant(ButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, _, cx| this.choose_download_folder(cx)));
        let move_files = Button::new("move-download-folder")
            .label(cx.tr("Move files…"))
            .variant(ButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, _, cx| this.move_download_folder(cx)));
        let detail: SharedString = match &self.move_note {
            Some(note) => format!("{detail} {note}").into(),
            None => detail,
        };
        setting(
            cx.tr("Download folder"),
            detail,
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(stop)
                .child(choose)
                .child(move_files),
            theme,
        )
    }

    fn speech_languages(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.log.read(cx).speech_language();
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(SpeechLanguage::ALL.into_iter().map(|language| {
                let log = self.log.clone();
                Button::new(SharedString::from(format!("speech-{}", language.label())))
                    .label(cx.tr(language.label()))
                    .variant(ButtonVariant::Ghost)
                    .selected(language == chosen)
                    .on_click(move |_, _, cx| {
                        log.update(cx, |log, cx| log.set_speech_language(language, cx));
                    })
            }))
    }

    /// Saves the quick reply typed in, and empties the fields.
    fn add_quick_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let word = self.word.read(cx).text().to_owned();
        let text = self.text.read(cx).text().trim().to_owned();
        if word.trim().is_empty() || text.is_empty() {
            return;
        }
        self.log
            .update(cx, |log, cx| log.set_quick_reply(&word, Some(text), cx));
        self.word.update(cx, |field, cx| field.clear(window, cx));
        self.text.update(cx, |field, cx| field.clear(window, cx));
    }

    /// The saved quick replies, each with a way to delete it, then fields
    /// to add one.
    fn quick_replies(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let replies = self.log.read(cx).quick_replies().to_vec();
        let field = |input: &Entity<TextInput>| {
            div()
                .px_3()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(theme.raised))
                .text_size(px(13.5))
                .child(input.clone())
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .py_2()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Type / and the word in a chat to send its text.")),
            )
            .children(replies.into_iter().map(|reply| {
                let (log, word) = (self.log.clone(), reply.word.clone());
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(px(13.5))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.accent))
                            .child(format!("/{}", reply.word)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(reply.text),
                    )
                    .child(
                        Button::new(SharedString::from(format!("forget-{word}")))
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Delete"))
                            .on_click(move |_, _, cx| {
                                log.update(cx, |log, cx| log.set_quick_reply(&word, None, cx));
                            }),
                    )
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(110.0)).flex_none().child(field(&self.word)))
                    .child(div().flex_1().min_w_0().child(field(&self.text)))
                    .child(
                        Button::new("add-quick-reply")
                            .label(cx.tr("Add"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_quick_reply(window, cx);
                            })),
                    ),
            )
    }
}

impl Render for ChatSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let names = self.log.read(cx).typing_look() == TypingLook::NamesAndFaces;
        let dots = self.log.read(cx).backdrop() == Backdrop::Dots;
        let undo = self.log.read(cx).undo_send();
        let spelling = self.log.read(cx).spell_check();
        let (typing, backdrop, holding) = (self.log.clone(), self.log.clone(), self.log.clone());
        let checking = self.log.clone();
        div()
            .flex()
            .flex_col()
            .child(heading(cx.tr("Typing"), theme))
            .child(setting(
                cx.tr("Names while typing"),
                cx.tr("Say who is typing beside their pictures"),
                Switch::new("typing-names", names).on_toggle(move |on, _, cx| {
                    let look = if on {
                        TypingLook::NamesAndFaces
                    } else {
                        TypingLook::FacesOnly
                    };
                    typing.update(cx, |log, cx| log.set_typing_look(look, cx));
                }),
                theme,
            ))
            .child(setting(
                cx.tr("Check spelling"),
                cx.tr("Underline misspelled words, in Portuguese and English"),
                Switch::new("spell-check", spelling).on_toggle(move |on, _, cx| {
                    checking.update(cx, |log, cx| log.set_spell_check(on, cx));
                }),
                theme,
            ))
            .child(heading(cx.tr("Sending"), theme))
            .child(setting(
                cx.tr("Undo send"),
                cx.tr("Wait 5 seconds before a message goes, to take it back"),
                Switch::new("undo-send", undo).on_toggle(move |on, _, cx| {
                    holding.update(cx, |log, cx| log.set_undo_send(on, cx));
                }),
                theme,
            ))
            .child(heading(cx.tr("Automatic download"), theme))
            .child(
                div()
                    .px_5()
                    .pt_1()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("What is off downloads when you click it.")),
            )
            .child(self.auto_download(theme, cx))
            .child(self.download_folder(theme, cx))
            .child(setting(
                cx.tr("Keep view-once I send"),
                cx.tr("In the chat's Sent folder; off keeps nothing"),
                Switch::new(
                    "keep-view-once-sent",
                    self.log.read(cx).keep_view_once_sent(),
                )
                .on_toggle({
                    let log = self.log.clone();
                    move |on, _, cx| log.update(cx, |log, cx| log.set_keep_view_once_sent(on, cx))
                }),
                theme,
            ))
            .child(heading(cx.tr("Voice notes"), theme))
            .child(setting_stacked(
                cx.tr("Language"),
                cx.tr("Auto can miss on short notes"),
                self.speech_languages(cx),
                theme,
            ))
            .child(heading(cx.tr("Search"), theme))
            .child(self.photo_text(theme, cx))
            .child(heading(cx.tr("Scheduled and reminders"), theme))
            .child(self.manager.clone())
            .child(heading(cx.tr("Quick replies"), theme))
            .child(self.quick_replies(cx))
            .child(heading(cx.tr("Translation"), theme))
            .child(setting(
                cx.tr("Online translation"),
                cx.tr("Via Google. Text is sent to Google."),
                Switch::new("online-translate", self.log.read(cx).online_translate()).on_toggle({
                    let log = self.log.clone();
                    move |on, _, cx| log.update(cx, |log, cx| log.set_online_translate(on, cx))
                }),
                theme,
            ))
            .child(setting_stacked(
                cx.tr("Translate into"),
                cx.tr("Set per chat menu"),
                self.translate_targets(cx),
                theme,
            ))
            .child(heading(cx.tr("Smart replies"), theme))
            .child(setting(
                cx.tr("Reply suggestions"),
                cx.tr("Three chips over the composer; a tap only fills it in"),
                Switch::new("smart-replies", self.log.read(cx).smart_replies()).on_toggle({
                    let log = self.log.clone();
                    move |on, _, cx| log.update(cx, |log, cx| log.set_smart_replies(on, cx))
                }),
                theme,
            ))
            .child(self.smart_templates(cx))
            .child(heading(cx.tr("Background"), theme))
            .child(setting(
                cx.tr("Dotted background"),
                cx.tr("A faint grid of dots behind the messages"),
                Switch::new("backdrop-dots", dots).on_toggle(move |on, _, cx| {
                    let look = if on { Backdrop::Dots } else { Backdrop::Plain };
                    backdrop.update(cx, |log, cx| log.set_backdrop(look, cx));
                }),
                theme,
            ))
    }
}

fn heading(title: &'static str, theme: Theme) -> Div {
    div()
        .px_5()
        .pt_3()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.muted))
        .child(title)
}

/// How a download-folder move went, in one line.
fn moved_note(report: MoveReport) -> String {
    let mut note = format!("Moved {} files.", report.moved);
    if report.left > 0 {
        note.push_str(&format!(
            " {} left in the old folder (name already taken).",
            report.left
        ));
    }
    if report.failed > 0 {
        note.push_str(&format!(" {} could not be moved.", report.failed));
    }
    note
}

/// One setting's row: what it is, a line on what it does, and `control`.
fn setting(
    title: &'static str,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_5()
        .py_3()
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
                        .child(detail.into()),
                ),
        )
        // The control may shrink and wrap (a row of language
        // buttons) instead of claiming its one-line width and
        // squeezing the label to a letter a line.
        .child(div().min_w_0().max_w(px(360.0)).child(control))
}

/// A setting whose control is a row of choices too wide to sit
/// beside its label: label and detail full width, choices wrapping
/// underneath. Beside the label, the choices claimed their one-line
/// width and the detail wrapped a letter at a time.
fn setting_stacked(
    title: &'static str,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_5()
        .py_3()
        .child(title)
        .child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(detail.into()),
        )
        .child(div().w_full().min_w_0().child(control))
}

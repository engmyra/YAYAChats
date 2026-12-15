//! The recorded-message part of the calls settings: the switch,
//! the message file chosen, and recording one here.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, PathPromptOptions, SharedString, div};
use natizap_playback::{Recorder, save_recording};
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonVariant, Switch, Tr as _};

use super::{CallSettings, note, row, section};

impl CallSettings {
    /// Asks for custom audio files to play to callers — one or
    /// several at once — then keeps them all to choose from.
    fn choose_message_file(&mut self, cx: &mut Context<Self>) {
        let desk = self.desk.clone();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(cx.tr("Play this message to callers").into()),
        });
        cx.spawn(async move |this, cx| {
            let files = match picking.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => paths,
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for the recorded message");
                    return;
                }
            };
            desk.update(cx, |desk, cx| {
                desk.add_recorded_message_files(files, cx);
            });
            let _ = this.update(cx, |settings, cx| {
                settings.message_note = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts recording the message here, or stops and keeps what
    /// was recorded as the message.
    fn toggle_message_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(recorder) = self.message_recorder.take() {
            let heard = recorder.stop();
            let path = self.desk.read(cx).recorded_message_home();
            let desk = self.desk.clone();
            self.message_note = Some(cx.tr("Keeping the message…").into());
            let saving = cx.background_spawn({
                let path = path.clone();
                async move { save_recording(&heard, &path).map_err(|error| error.to_string()) }
            });
            cx.spawn(async move |this, cx| {
                let kept = saving.await;
                let note = match &kept {
                    Ok(_) => {
                        desk.update(cx, |desk, cx| {
                            desk.set_recorded_message_file(Some(path), cx);
                        });
                        None
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not keep the recorded message");
                        Some(error.clone())
                    }
                };
                let _ = this.update(cx, |settings, cx| {
                    settings.message_note = note.map(SharedString::from);
                    cx.notify();
                });
            })
            .detach();
        } else {
            match Recorder::start() {
                Ok(recorder) => {
                    self.message_recorder = Some(recorder);
                    self.message_note = None;
                    // The clock on the button, redrawn while it goes.
                    cx.spawn(async move |this, cx| {
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(500))
                                .await;
                            let going = this.update(cx, |settings, cx| {
                                let going = settings.message_recorder.is_some();
                                if going {
                                    cx.notify();
                                }
                                going
                            });
                            if !matches!(going, Ok(true)) {
                                break;
                            }
                        }
                    })
                    .detach();
                }
                Err(error) => {
                    self.message_note = Some(error.to_string().into());
                }
            }
        }
        cx.notify();
    }

    /// Recorded message: the switch, and the file it plays.
    pub(super) fn message(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let on = desk.recorded_message();
        let file = desk.recorded_message_file().map(|file| file.to_owned());
        let files: Vec<std::path::PathBuf> = desk.recorded_message_files().to_vec();
        let detail: SharedString = match &file {
            Some(file) => file.display().to_string().into(),
            None if on => cx
                .tr("On, but no message chosen yet: calls ring as usual")
                .into(),
            None => cx.tr("No message chosen yet").into(),
        };
        let recording = self.message_recorder.as_ref().map(|recorder| {
            let seconds = recorder.elapsed().as_secs();
            format!("{}:{:02}", seconds / 60, seconds % 60)
        });
        let mut section = section(cx.tr("Recorded message"), theme)
            .child(note(
                cx.tr("Auto-answer, or Reject with message while it rings. Play, hang up. No group calls."),
                theme,
            ))
            .child(row(
                cx.tr("Answer with a recorded message"),
                cx.tr("Plays the message below, then hangs up").into(),
                Switch::new("recorded-message", on).on_toggle({
                    let desk = self.desk.clone();
                    move |on, _, cx| desk.update(cx, |desk, cx| desk.set_recorded_message(on, cx))
                }),
                theme,
            ))
            .child(row(
                cx.tr("Message files"),
                detail,
                div()
                    .flex()
                    .gap_2()
                    .children(file.is_some().then(|| {
                        let desk = self.desk.clone();
                        Button::new("remove-message-file")
                            .label(cx.tr("Remove"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |settings, _, _, cx| {
                                desk.update(cx, |desk, cx| {
                                    if let Some(file) =
                                        desk.recorded_message_file().map(|f| f.to_owned())
                                    {
                                        desk.remove_recorded_message_file(&file, cx);
                                    }
                                });
                                settings.message_note = None;
                                cx.notify();
                            }))
                    }))
                    .child(
                        Button::new("choose-message-file")
                            .label(cx.tr("Choose files…"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|settings, _, _, cx| {
                                settings.choose_message_file(cx);
                            })),
                    )
                    .child(
                        Button::new("record-message")
                            .label(match &recording {
                                Some(clock) => {
                                    format!("{} ({clock})", cx.tr("Stop recording"))
                                }
                                None => cx.tr("Record message").to_owned(),
                            })
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|settings, _, _, cx| {
                                settings.toggle_message_recording(cx);
                            })),
                    ),
                theme,
            ));
        for kept in &files {
            let active = file.as_deref() == Some(kept.as_path());
            let name = kept.file_name().map_or_else(
                || kept.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let detail: SharedString = if active {
                format!("{} · {}", cx.tr("Playing this one"), kept.display()).into()
            } else {
                kept.display().to_string().into()
            };
            section = section.child(row(
                name,
                detail,
                div()
                    .flex()
                    .gap_2()
                    .children((!active).then(|| {
                        let desk = self.desk.clone();
                        let kept = kept.clone();
                        Button::new(gpui::SharedString::from(format!(
                            "use-message-{}",
                            kept.display()
                        )))
                        .label(cx.tr("Use this"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            desk.update(cx, |desk, cx| {
                                desk.set_recorded_message_file(Some(kept.clone()), cx);
                            });
                        }))
                    }))
                    .child({
                        let desk = self.desk.clone();
                        let kept = kept.clone();
                        Button::new(gpui::SharedString::from(format!(
                            "remove-message-{}",
                            kept.display()
                        )))
                        .label(cx.tr("Remove"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            desk.update(cx, |desk, cx| {
                                desk.remove_recorded_message_file(&kept, cx);
                            });
                        }))
                    }),
                theme,
            ));
        }
        if let Some(note_text) = &self.message_note {
            section = section.child(note(note_text.clone(), theme));
        }
        section
    }
}

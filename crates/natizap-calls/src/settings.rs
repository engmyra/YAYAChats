//! The calls settings page: which ringtone calls coming in ring with, and
//! the microphone, speaker and camera calls use. Choosing a device during
//! a call moves the call to it.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, FontWeight, PathPromptOptions, SharedString, Window, div, px, rgb, svg,
};
use natizap_playback::{Device, Recorder, cameras, microphones, speakers};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Switch, Tr as _, fill, separator};

use crate::choices::CaptionsLanguage;
use crate::desk::{CallDesk, DeviceKind};
use crate::ringtone::Ringtone;

mod message;

/// The devices there are, once listed.
#[derive(Debug, Default)]
struct Listed {
    microphones: Vec<Device>,
    speakers: Vec<Device>,
    cameras: Vec<Device>,
}

/// Changes a [`CallDesk`]'s ringtone and devices: the calls page of the
/// settings window.
#[derive(Debug)]
pub struct CallSettings {
    desk: Entity<CallDesk>,
    /// `None` while the devices are being listed.
    listed: Option<Listed>,
    /// The recorded message being recorded here, while it is.
    message_recorder: Option<Recorder>,
    /// What to say about the recorded message, when something
    /// needs saying (keeping it, or why it could not be kept).
    message_note: Option<SharedString>,
}

impl CallSettings {
    /// Shows and changes `desk`'s ringtone and devices, listing the devices
    /// there are now.
    pub fn new(desk: Entity<CallDesk>, cx: &mut Context<Self>) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        // Listing asks the sound server and the kernel: off the UI thread.
        let listing = cx.background_spawn(async {
            Listed {
                microphones: microphones(),
                speakers: speakers(),
                cameras: cameras(),
            }
        });
        cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |settings, cx| {
                settings.listed = Some(listed);
                cx.notify();
            });
        })
        .detach();
        Self {
            desk,
            listed: None,
            message_recorder: None,
            message_note: None,
        }
    }

    /// Asks for the folder recordings go into, then keeps it.
    fn choose_recording_folder(&mut self, cx: &mut Context<Self>) {
        let desk = self.desk.clone();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Record into this folder").into()),
        });
        cx.spawn(async move |this, cx| {
            let folder = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to record");
                    return;
                }
            };
            desk.update(cx, |desk, cx| desk.set_recording_folder(Some(folder), cx));
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Asks for the sound file calls ring with, then keeps it.
    fn choose_ringtone_file(&mut self, cx: &mut Context<Self>) {
        let desk = self.desk.clone();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(cx.tr("Choose ringtone").into()),
        });
        cx.spawn(async move |_, cx| {
            let file = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                _ => return,
            };
            desk.update(cx, |desk, cx| desk.set_ringtone_file(Some(file), cx));
        })
        .detach();
    }

    /// The user's own ringtone file, instead of a built-in ringtone.
    fn custom_ringtone(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let file = self.desk.read(cx).ringtone_file().map(Path::to_owned);
        let detail: SharedString = match &file {
            Some(file) => file
                .file_name()
                .map_or_else(
                    || file.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
                .into(),
            None => cx.tr("Built-in ringtone").into(),
        };
        row(
            cx.tr("Custom ringtone"),
            detail,
            div()
                .flex()
                .gap_2()
                .children(file.is_some().then(|| {
                    let desk = self.desk.clone();
                    Button::new("remove-ringtone-file")
                        .label(cx.tr("Remove"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            desk.update(cx, |desk, cx| desk.set_ringtone_file(None, cx));
                        }))
                }))
                .child(
                    Button::new("choose-ringtone-file")
                        .label(cx.tr("Choose file…"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|settings, _, _, cx| {
                            settings.choose_ringtone_file(cx);
                        })),
                ),
            theme,
        )
    }

    /// A ringtone to choose; choosing it plays it.
    fn chip(&self, ringtone: Ringtone, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let desk = self.desk.read(cx);
        let selected = desk.ringtone() == ringtone && desk.ringtone_file().is_none();
        let tint = if selected { theme.accent } else { theme.text };
        div()
            .id(SharedString::from(format!("ringtone-{}", ringtone.key())))
            .flex()
            .items_center()
            .gap_1p5()
            .px_3()
            .py_1p5()
            .rounded_full()
            .border_1()
            .border_color(rgb(if selected { theme.accent } else { theme.line }))
            .text_size(px(13.0))
            .text_color(rgb(tint))
            .cursor_pointer()
            .hover(|chip| chip.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.desk
                    .update(cx, |desk, cx| desk.set_ringtone(ringtone, cx));
            }))
            .child(
                svg()
                    .path(Icon::Play.path())
                    .size(px(11.0))
                    .text_color(rgb(tint)),
            )
            .child(cx.tr(ringtone.name()))
    }

    /// A captions (CC) language to choose, by its exact code.
    fn captions_chip(
        &self,
        language: CaptionsLanguage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let selected = self.desk.read(cx).captions_language() == language;
        let tint = if selected { theme.accent } else { theme.text };
        div()
            .id(SharedString::from(format!(
                "captions-language-{}",
                language.code().unwrap_or("auto")
            )))
            .flex()
            .items_center()
            .px_3()
            .py_1p5()
            .rounded_full()
            .border_1()
            .border_color(rgb(if selected { theme.accent } else { theme.line }))
            .text_size(px(13.0))
            .text_color(rgb(tint))
            .cursor_pointer()
            .hover(|chip| chip.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.desk
                    .update(cx, |desk, cx| desk.set_captions_language(language, cx));
            }))
            .child(language.label())
    }

    /// The `kind` of device to choose from `devices`, the system's own
    /// first.
    fn devices(&self, kind: DeviceKind, devices: &[Device], cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let chosen = {
            let chosen = self.desk.read(cx).devices();
            match kind {
                DeviceKind::Microphone => chosen.microphone.clone(),
                DeviceKind::Speaker => chosen.speaker.clone(),
                DeviceKind::Camera => chosen.camera.clone(),
            }
        };
        // A chosen device that is gone is not on the list: the system's own
        // is used, and shows as chosen.
        let present = chosen
            .as_ref()
            .filter(|key| devices.iter().any(|device| &device.key == *key));
        let heading = cx.tr(kind.heading());
        let rows = std::iter::once((None, cx.tr("System default").to_owned()))
            .chain(
                devices
                    .iter()
                    .map(|device| (Some(device.key.clone()), device.name.clone())),
            )
            .enumerate()
            .map(|(index, (key, name))| {
                let selected = key.as_ref() == present;
                Self::device_row(kind, index, key, name, selected, theme, cx)
            });
        section(heading, theme).child(div().flex().flex_col().children(rows))
    }

    fn device_row(
        kind: DeviceKind,
        index: usize,
        key: Option<String>,
        name: String,
        selected: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .id(SharedString::from(format!("{}-{index}", kind.heading())))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|row| row.bg(rgb(theme.raised)))
            .text_size(px(13.5))
            .when(selected, |row| row.text_color(rgb(theme.accent)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let key = key.clone();
                this.desk
                    .update(cx, |desk, cx| desk.set_device(kind, key, cx));
            }))
            .child(div().size(px(14.0)).flex_none().when(selected, |slot| {
                slot.child(
                    svg()
                        .path(Icon::Check.path())
                        .size(px(14.0))
                        .text_color(rgb(theme.accent)),
                )
            }))
            .child(div().min_w_0().truncate().child(name))
    }
}

impl DeviceKind {
    fn heading(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::Speaker => "Speaker",
            Self::Camera => "Camera",
        }
    }
}

impl CallSettings {
    /// Recording: where it goes, whether it starts itself, whether
    /// the other end is told, and the recordings there are.
    fn recording(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let (auto, announce, note_seen) = (
            desk.auto_record(),
            desk.recording_announce(),
            desk.recording_note_seen(),
        );
        let announcement = desk.announcement_text(cx);
        let chosen = desk.recording_folder().map(Path::to_owned);
        let home = desk.recording_home().folder();
        let folder_detail: SharedString = match &chosen {
            Some(folder) => folder.display().to_string().into(),
            None => fill(
                cx.tr("In {folder}, by contact and date"),
                &[("folder", &home.display().to_string())],
            )
            .into(),
        };
        let switch = |id: &'static str,
                      label: &'static str,
                      detail: SharedString,
                      on: bool,
                      turn: fn(&mut CallDesk, bool, &mut Context<CallDesk>)| {
            let desk = self.desk.clone();
            row(
                cx.tr(label),
                detail,
                Switch::new(id, on).on_toggle(move |on, _, cx| {
                    desk.update(cx, |desk, cx| turn(desk, on, cx));
                }),
                theme,
            )
        };
        let mut section = section(cx.tr("Call recording"), theme)
            .child(note(
                cx.tr("May need consent. Voice WAV, video MP4 with sound."),
                theme,
            ))
            .child(switch(
                "auto-record",
                "Record every call",
                cx.tr("Starts by itself once a call is under way").into(),
                auto,
                CallDesk::set_auto_record,
            ))
            .child(switch(
                "recording-announce",
                "Tell the other end",
                fill(
                    cx.tr("Sends them a message: \u{201c}{text}\u{201d}"),
                    &[("text", &announcement)],
                )
                .into(),
                announce,
                CallDesk::set_recording_announce,
            ))
            .child(switch(
                "recording-note",
                "Show the consent note",
                cx.tr("Asked before a recording starts").into(),
                !note_seen,
                |desk, show, cx| desk.set_recording_note_seen(!show, cx),
            ))
            .child(row(
                cx.tr("Recording folder"),
                folder_detail,
                div()
                    .flex()
                    .gap_2()
                    .children(chosen.is_some().then(|| {
                        let desk = self.desk.clone();
                        Button::new("stop-recording-folder")
                            .label(cx.tr("Stop"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                desk.update(cx, |desk, cx| {
                                    desk.set_recording_folder(None, cx);
                                });
                                cx.notify();
                            }))
                    }))
                    .child(
                        Button::new("choose-recording-folder")
                            .label(cx.tr("Choose folder…"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|settings, _, _, cx| {
                                settings.choose_recording_folder(cx);
                            })),
                    ),
                theme,
            ))
            .child(note(
                cx.tr("Recordings are in Media, links and docs, Recordings tab."),
                theme,
            ));
        section
    }
}

/// A settings row: its name and what it does, and its control.
fn row(
    label: impl Into<SharedString>,
    detail: SharedString,
    control: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .py_1()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.text))
                        .child(label.into()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(detail),
                ),
        )
        .child(control)
}

/// A line of explanation.
fn note(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(text.into())
}

/// A section of the page, under its heading.
fn section(heading: &'static str, theme: Theme) -> Div {
    div().flex().flex_col().gap_2().px_5().py_3().child(
        div()
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.muted))
            .child(heading),
    )
}

impl Render for CallSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let chips: Vec<_> = Ringtone::ALL
            .into_iter()
            .map(|ringtone| self.chip(ringtone, cx).into_any_element())
            .collect();
        let ringtone = section(cx.tr("Ringtone"), theme)
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("What a call coming in rings with. Choosing one plays it.")),
            )
            .child(div().flex().flex_wrap().gap_2().children(chips))
            .child(self.custom_ringtone(theme, cx))
            .child(row(
                cx.tr("Floating call box"),
                cx.tr("Box over the clock").into(),
                Switch::new("floating-ring", self.desk.read(cx).floating_ring()).on_toggle({
                    let desk = self.desk.clone();
                    move |on, _, cx| desk.update(cx, |desk, cx| desk.set_floating_ring(on, cx))
                }),
                theme,
            ))
            .child(row(
                cx.tr("Block all incoming calls"),
                cx.tr("Declined unseen. Wins over recorded message.").into(),
                Switch::new("block-calls", self.desk.read(cx).block_calls()).on_toggle({
                    let desk = self.desk.clone();
                    move |on, _, cx| desk.update(cx, |desk, cx| desk.set_block_calls(on, cx))
                }),
                theme,
            ));
        let captions = section(cx.tr("Captions language (CC)"), theme)
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "The language the other end speaks, by exact code. Auto follows the interface language.",
                    )),
            )
            .child(
                div().flex().flex_wrap().gap_2().children(
                    CaptionsLanguage::ALL
                        .into_iter()
                        .map(|language| self.captions_chip(language, cx).into_any_element()),
                ),
            );
        let devices = match self.listed.take() {
            Some(listed) => {
                let sections = [
                    self.devices(DeviceKind::Microphone, &listed.microphones, cx),
                    self.devices(DeviceKind::Speaker, &listed.speakers, cx),
                    self.devices(DeviceKind::Camera, &listed.cameras, cx),
                ];
                self.listed = Some(listed);
                div().flex().flex_col().children(sections)
            }
            None => div()
                .px_5()
                .py_3()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Looking for devices…")),
        };
        // While the owner's remote switch disables recording,
        // its whole section goes: no rows, no folder, no note.
        let recording = natizap_ui::recording_enabled().then(|| self.recording(theme, cx));
        let message = self.message(theme, cx);
        div()
            .flex()
            .flex_col()
            .child(ringtone)
            .child(div().px_5().py_1().child(separator(theme)))
            .child(captions)
            .children(recording.map(|recording| {
                div()
                    .flex()
                    .flex_col()
                    .child(div().px_5().py_1().child(separator(theme)))
                    .child(recording)
            }))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(message)
            .child(div().px_5().py_1().child(separator(theme)))
            .child(devices)
    }
}

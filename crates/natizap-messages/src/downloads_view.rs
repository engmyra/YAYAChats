//! The Downloads page of the settings window: what is downloading,
//! waiting, paused and failed, with a way to pause, resume, retry,
//! cancel and dismiss each.
//!
//! WhatsApp serves a whole file or nothing, so pausing stops a
//! download and resuming starts it again from the beginning; the
//! page says so rather than promising a continue it cannot do.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, SharedString, Window, div, px, rgb};
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Tooltip, fill, progress};

use crate::items::file_size;
use crate::log::{DownloadJob, DownloadState, MessageLog};

/// Shows `log`'s download queue.
pub struct DownloadSettings {
    log: Entity<MessageLog>,
}

impl std::fmt::Debug for DownloadSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadSettings").finish_non_exhaustive()
    }
}

impl DownloadSettings {
    /// Shows `log`'s downloads, redrawn as they move.
    pub fn new(log: Entity<MessageLog>, cx: &mut Context<Self>) -> Self {
        cx.observe(&log, |_, _, cx| cx.notify()).detach();
        Self { log }
    }

    /// One job's row: its name and chat, how far it got, and its
    /// buttons.
    fn row(&self, job: &DownloadJob, theme: Theme, cx: &mut Context<Self>) -> Div {
        let detail = self.detail(job, cx);
        let fraction = job.size.map(|size| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a file's size is far below f32's exact range"
            )]
            let fraction = job.received.min(size) as f32 / size.max(1) as f32;
            fraction
        });
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .px_5()
            .py_2()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                // The row truncates a long name; hovering
                                // it shows the whole name, wrapped, with
                                // the message's caption under it.
                                div()
                                    .id(SharedString::from(format!("download-name-{}", job.id)))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .tooltip(Tooltip::text(hover_text(job)))
                                    .child(job.name.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("download-detail-{}", job.id)))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .tooltip(Tooltip::text(detail.clone()))
                                    .child(detail),
                            ),
                    )
                    .children(self.buttons(job, cx)),
            )
            .children(
                fraction
                    .filter(|_| job.state != DownloadState::Failed)
                    .map(|fraction| progress(fraction, theme)),
            )
    }

    /// What a job's second line says: its kind, chat and whether it
    /// was asked for, then how far it got, how fast, or why it failed.
    fn detail(&self, job: &DownloadJob, cx: &Context<Self>) -> SharedString {
        let mut parts = vec![
            cx.tr(job.kind.label()).to_owned(),
            job.chat.clone(),
            cx.tr(if job.manual { "Asked for" } else { "Automatic" })
                .to_owned(),
        ];
        match job.state {
            DownloadState::Failed => {
                if let Some(error) = &job.error {
                    parts.push(error.clone());
                }
                if let Some(at) = job
                    .failed_at
                    .and_then(|at| Local.timestamp_opt(at, 0).single())
                {
                    parts.push(at.format("%H:%M").to_string());
                }
            }
            _ => {
                if let Some(size) = job.size {
                    parts.push(fill(
                        cx.tr("{received} of {size}"),
                        &[
                            ("received", &file_size(job.received.min(size))),
                            ("size", &file_size(size)),
                        ],
                    ));
                } else if job.received > 0 {
                    parts.push(file_size(job.received));
                }
                if let Some(speed) = job.speed {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a download's speed fits a u64 of bytes a second"
                    )]
                    let speed = file_size(speed as u64);
                    parts.push(format!("{speed}/s"));
                }
            }
        }
        if job.state != DownloadState::Failed {
            // A pause the queue made for itself, an expired link for
            // one, says why here rather than looking like a pause the
            // user chose.
            if let Some(error) = &job.error {
                parts.push(error.clone());
            }
        }
        parts.join(" · ").into()
    }

    /// A job's buttons: pause or resume/retry, and cancel or dismiss.
    fn buttons(&self, job: &DownloadJob, cx: &Context<Self>) -> Vec<Button> {
        let (log, id) = (self.log.clone(), job.id.clone());
        let first = match job.state {
            DownloadState::Active | DownloadState::Queued => {
                Button::new(SharedString::from(format!("pause-download-{}", job.id)))
                    .icon(Icon::Pause)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Pause"))
                    .on_click(move |_, _, cx| {
                        log.update(cx, |log, cx| log.pause_download(&id, cx));
                    })
            }
            DownloadState::Paused => {
                Button::new(SharedString::from(format!("resume-download-{}", job.id)))
                    .icon(Icon::Play)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Resume"))
                    .on_click(move |_, _, cx| {
                        log.update(cx, |log, cx| log.resume_download(&id, cx));
                    })
            }
            DownloadState::Failed => {
                Button::new(SharedString::from(format!("retry-download-{}", job.id)))
                    .icon(Icon::Download)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Retry"))
                    .on_click(move |_, _, cx| {
                        log.update(cx, |log, cx| log.resume_download(&id, cx));
                    })
            }
        };
        let (log, id) = (self.log.clone(), job.id.clone());
        let second = if job.state == DownloadState::Failed {
            Button::new(SharedString::from(format!("dismiss-download-{}", job.id)))
                .icon(Icon::Close)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(cx.tr("Dismiss"))
                .on_click(move |_, _, cx| {
                    log.update(cx, |log, cx| log.dismiss_download(&id, cx));
                })
        } else {
            Button::new(SharedString::from(format!("cancel-download-{}", job.id)))
                .icon(Icon::Close)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip(cx.tr("Cancel"))
                .on_click(move |_, _, cx| {
                    log.update(cx, |log, cx| log.cancel_download(&id, cx));
                })
        };
        vec![first, second]
    }

    /// A section of jobs in one state, or nothing when it has none.
    fn section(
        &self,
        title: &'static str,
        jobs: &[&DownloadJob],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if jobs.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .child(heading(cx.tr(title), theme))
                .children(jobs.iter().map(|job| self.row(job, theme, cx))),
        )
    }
}

impl Render for DownloadSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let jobs = self.log.read(cx).download_jobs();
        let in_state = |state: DownloadState| {
            jobs.iter()
                .filter(|job| job.state == state)
                .collect::<Vec<_>>()
        };
        let (active, queued, paused, failed) = (
            in_state(DownloadState::Active),
            in_state(DownloadState::Queued),
            in_state(DownloadState::Paused),
            in_state(DownloadState::Failed),
        );
        let (pause_log, resume_log, retry_log, clear_log) = (
            self.log.clone(),
            self.log.clone(),
            self.log.clone(),
            self.log.clone(),
        );
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_5()
                    .pt_3()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr(
                                "Pausing stops a download; resuming starts the file again from the beginning.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("pause-all-downloads")
                                    .label(cx.tr("Pause all"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, _, cx| {
                                        pause_log
                                            .update(cx, |log, cx| log.pause_all_downloads(cx));
                                    }),
                            )
                            .child(
                                Button::new("resume-all-downloads")
                                    .label(cx.tr("Resume all"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, _, cx| {
                                        resume_log
                                            .update(cx, |log, cx| log.resume_all_downloads(cx));
                                    }),
                            )
                            .child(
                                Button::new("retry-failed-downloads")
                                    .label(cx.tr("Retry failed"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, _, cx| {
                                        retry_log
                                            .update(cx, |log, cx| log.retry_all_downloads(cx));
                                    }),
                            )
                            .child(
                                Button::new("clear-failed-downloads")
                                    .label(cx.tr("Clear failed"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, _, cx| {
                                        clear_log
                                            .update(cx, |log, cx| log.clear_failed_downloads(cx));
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .px_5()
                    .pt_1()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Three downloads you asked for run at once, and two automatic ones; a stalled or waiting automatic download never holds up one you asked for. Failed downloads leave this list after a day; pressing the file again retries it.",
                    )),
            )
            .when(jobs.is_empty(), |page| {
                page.child(
                    div()
                        .px_5()
                        .py_6()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Nothing is downloading.")),
                )
            })
            .children(self.section("Active", &active, theme, cx))
            .children(self.section("Queued", &queued, theme, cx))
            .children(self.section("Paused", &paused, theme, cx))
            .children(self.section("Failed", &failed, theme, cx))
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

/// What hovering a job's name shows: the whole file name, and
/// under it the message's text or caption when it has one that
/// is not just the file's name said again.
fn hover_text(job: &DownloadJob) -> String {
    match job
        .caption
        .as_deref()
        .map(str::trim)
        .filter(|caption| !caption.is_empty() && *caption != job.name)
    {
        Some(caption) => format!("{}\n\n{caption}", job.name),
        None => job.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::DownloadState;
    use natizap_protocol::ContentKind;

    fn job(caption: Option<&str>) -> DownloadJob {
        DownloadJob {
            id: "1".into(),
            name: "report.pdf".into(),
            kind: ContentKind::Document,
            chat: "Ana".into(),
            caption: caption.map(str::to_owned),
            size: None,
            received: 0,
            state: DownloadState::Queued,
            manual: false,
            error: None,
            failed_at: None,
            speed: None,
        }
    }

    #[test]
    fn hover_shows_the_caption_under_the_file_name() {
        assert_eq!(
            hover_text(&job(Some("the signed copy"))),
            "report.pdf\n\nthe signed copy"
        );
        assert_eq!(hover_text(&job(None)), "report.pdf");
        assert_eq!(hover_text(&job(Some("  "))), "report.pdf");
        assert_eq!(hover_text(&job(Some("report.pdf"))), "report.pdf");
    }
}

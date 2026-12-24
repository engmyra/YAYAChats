//! Whether natizap's icon shows in the tray, near the clock, while it
//! runs; and the settings page that asks. On, closing the window
//! hides it in the tray; off, closing exits natizap.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{Context, Entity, Window, div, px, rgb};
use natizap_ui::Switch;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};

/// The choice, kept in `tray.conf` in natizap's data folder.
pub struct KeepRunning {
    keep: bool,
    path: PathBuf,
}

impl std::fmt::Debug for KeepRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeepRunning")
            .field("keep", &self.keep)
            .finish_non_exhaustive()
    }
}

impl KeepRunning {
    /// Reads the choice kept at `path`; showing the icon, as natizap
    /// has always done, when none is kept there.
    pub fn new(path: PathBuf) -> Self {
        let keep = std::fs::read_to_string(&path)
            .map(|text| !text.lines().any(|line| line.trim() == "keep_running=off"))
            .unwrap_or(true);
        Self { keep, path }
    }

    /// Whether the tray icon shows while natizap runs.
    #[must_use]
    pub fn keep(&self) -> bool {
        self.keep
    }

    /// Chooses, and keeps the choice.
    pub fn set(&mut self, keep: bool, cx: &mut Context<Self>) {
        if self.keep == keep {
            return;
        }
        self.keep = keep;
        let text = if keep {
            "keep_running=on\n"
        } else {
            "keep_running=off\n"
        };
        if let Err(error) = std::fs::write(&self.path, text) {
            tracing::warn!(%error, path = %self.path.display(), "could not keep the tray choice");
        }
        cx.notify();
    }
}

/// The tray's section of the settings window.
pub struct TraySettings {
    choice: Entity<KeepRunning>,
}

impl std::fmt::Debug for TraySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TraySettings").finish_non_exhaustive()
    }
}

impl TraySettings {
    /// Shows and changes `choice`.
    pub fn new(choice: Entity<KeepRunning>, cx: &mut Context<Self>) -> Self {
        cx.observe(&choice, |_, _, cx| cx.notify()).detach();
        Self { choice }
    }
}

impl Render for TraySettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = *cx.theme();
        let keep = self.choice.read(cx).keep();
        let choice = self.choice.clone();
        div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_5()
                .py_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(cx.tr("Show in the tray (near the clock)"))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "YAYAChats shows in the tray while it runs, so you can \
                                     open it or exit from there. Closing the window hides \
                                     YAYAChats in the tray and it keeps running. Off, no \
                                     tray icon shows and closing exits YAYAChats.",
                                )),
                        ),
                )
                .child(
                    Switch::new("keep-running", keep).on_toggle(move |on, _, cx| {
                        choice.update(cx, |choice, cx| choice.set(on, cx));
                    }),
                ),
        )
    }
}

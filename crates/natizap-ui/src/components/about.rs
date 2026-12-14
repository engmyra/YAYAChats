//! The settings' About page: the version, and Copy diagnostics —
//! a paste-ready report (version, build, system, the store
//! banners the caller hands over, and the log's recent tail,
//! identifiers scrubbed) for a bug report, since a Windows
//! release has no console to copy from.

use gpui::prelude::*;
use gpui::{ClipboardItem, Context, Window, div, px, rgb};

use crate::Icon;
use crate::components::button::{Button, ButtonVariant};
use crate::i18n::{Tr as _, fill};
use crate::log_file::{app_version, diagnostics_text};
use crate::theme::{ActiveTheme as _, Theme};

/// About YAYAChats, with the diagnostics copy button. `extra` is
/// what the binary knows at open (the shown account's store
/// banners and recent store notes); it is scrubbed before copying
/// like the log tail is.
pub struct AboutSettings {
    extra: Vec<String>,
    copied: bool,
    copying: bool,
}

impl std::fmt::Debug for AboutSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AboutSettings").finish_non_exhaustive()
    }
}

impl AboutSettings {
    /// The About page, carrying `extra` lines into diagnostics.
    #[must_use]
    pub fn new(extra: Vec<String>) -> Self {
        Self {
            extra,
            copied: false,
            copying: false,
        }
    }

    /// Builds the report off the UI thread (it reads the log
    /// file), then puts it on the clipboard.
    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.copying {
            return;
        }
        self.copying = true;
        self.copied = false;
        let extra = self.extra.clone();
        let building = cx.background_spawn(async move { diagnostics_text(&extra) });
        cx.spawn(async move |this, cx| {
            let text = building.await;
            let _ = this.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.copying = false;
                this.copied = true;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for AboutSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = *cx.theme();
        let label = if self.copied {
            "Copied"
        } else if self.copying {
            "Copying…"
        } else {
            "Copy diagnostics"
        };
        div()
            .flex()
            .flex_col()
            .child(div().px_5().pt_3().text_size(px(14.0)).child(fill(
                cx.tr("YAYAChats {version}"),
                &[("version", app_version())],
            )))
            .child(
                div()
                    .px_5()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Copy diagnostics puts the version, build, system, any store \
                         warning and the recent log on the clipboard, ready to paste \
                         into a report. It holds no message contents, and chat \
                         addresses and phone numbers are taken out.",
                    )),
            )
            .child(
                div()
                    .px_5()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Updates come from the YAYAChats fork on GitHub,                          never from upstream natizap.",
                    )),
            )
            .child(
                div().px_5().py_2().child(
                    Button::new("about-check-updates")
                        .label(cx.tr("Check for updates"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.open_url(
                                "https://github.com/engmyra/natizap-arabic/releases",
                            );
                        })),
                ),
            )
            .child(
                div().px_5().py_2().child(
                    Button::new("about-copy-diagnostics")
                        .icon(if self.copied { Icon::Check } else { Icon::Copy })
                        .label(cx.tr(label))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx))),
                ),
            )
    }
}

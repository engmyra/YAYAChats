//! The agents page of the settings window: whether AI agents may use
//! natizap and send from it, who is connected, and how to add natizap to
//! the agents people use most.

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Div, Entity, FontWeight, SharedString, Stateful, Window, div, px, rgb,
};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, Switch, Tr as _, code_block, fill, separator,
};

use crate::access::Access;
use crate::server::McpServer;
use crate::setup::Agent;

/// Changes what agents may do and shows how to add natizap to them: the
/// agents page of the settings window.
#[derive(Debug)]
pub struct AgentSettings {
    server: Entity<McpServer>,
    /// The agent whose setup shows.
    shown: Agent,
    /// Its setup was just copied.
    copied: bool,
}

impl AgentSettings {
    /// Shows and changes `server`'s access.
    pub fn new(server: Entity<McpServer>, cx: &mut Context<Self>) -> Self {
        cx.observe(&server, |_, _, cx| cx.notify()).detach();
        Self {
            server,
            shown: Agent::ClaudeCode,
            copied: false,
        }
    }

    /// A setting that is on or off, with what it does below its name.
    fn switch_row(
        id: &'static str,
        (label, description): (&'static str, &'static str),
        on: bool,
        change: fn(&mut Access, bool),
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = *cx.theme();
        let this = cx.weak_entity();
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
                    .child(cx.tr(label))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr(description)),
                    ),
            )
            .child(Switch::new(id, on).on_toggle(move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.server.update(cx, |server, cx| {
                        let mut access = server.access();
                        change(&mut access, on);
                        server.set_access(access, cx);
                    });
                });
            }))
    }

    /// Who is connected now.
    fn connected(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let names: Vec<&str> = self.server.read(cx).connected().collect();
        let (dot, text) = if names.is_empty() {
            (theme.muted, cx.tr("No agent connected").to_owned())
        } else {
            (
                theme.mint,
                fill(
                    cx.tr("Connected now: {agents}"),
                    &[("agents", &names.join(", "))],
                ),
            )
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_5()
            .pb_3()
            .text_size(px(12.5))
            .text_color(rgb(theme.muted))
            .child(div().size(px(7.0)).rounded_full().bg(rgb(dot)))
            .child(text)
    }

    /// How to add natizap to the agent chosen among the chips above it.
    fn setup(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let setup = self.shown.setup(self.server.read(cx).executable());
        let snippet = setup.snippet.clone();
        let chips: Vec<_> = Agent::ALL
            .into_iter()
            .map(|agent| self.chip(agent, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .px_5()
            .py_3()
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Add YAYAChats to an agent")),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Agents reach the YAYAChats running here, so keep it open, or in the \
                         tray, while they work.",
                    )),
            )
            .child(div().flex().flex_wrap().gap_2().children(chips))
            .child(div().text_size(px(13.0)).child(cx.tr(setup.place)))
            .child(code_block(setup.snippet, theme))
            .child(
                div().flex().child(
                    Button::new("copy-setup")
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .icon(if self.copied { Icon::Check } else { Icon::Copy })
                        .label(cx.tr(if self.copied { "Copied" } else { "Copy" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(snippet.clone()));
                            this.copied = true;
                            cx.notify();
                        })),
                ),
            )
    }

    /// An agent to show the setup of.
    fn chip(&self, agent: Agent, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let selected = agent == self.shown;
        div()
            .id(SharedString::from(format!("agent-{}", agent.name())))
            .px_3()
            .py_1p5()
            .rounded_full()
            .border_1()
            .border_color(rgb(if selected { theme.accent } else { theme.line }))
            .text_size(px(13.0))
            .text_color(rgb(if selected { theme.accent } else { theme.text }))
            .cursor_pointer()
            .hover(|chip| chip.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shown = agent;
                this.copied = false;
                cx.notify();
            }))
            .child(agent.name())
    }
}

impl Render for AgentSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let access = self.server.read(cx).access();
        div()
            .flex()
            .flex_col()
            .child(Self::switch_row(
                "agents",
                (
                    "Let AI agents use YAYAChats",
                    "Agents such as Claude Code or Codex can list your chats and \
                     contacts and read and search your messages.",
                ),
                access.agents,
                |access, on| access.agents = on,
                cx,
            ))
            .when(access.agents, |page| {
                page.child(Self::switch_row(
                    "sending",
                    (
                        "Let agents send messages",
                        "Off, agents only read. Your agent may still ask you before \
                         each message it sends.",
                    ),
                    access.sending,
                    |access, on| access.sending = on,
                    cx,
                ))
                .child(self.connected(cx))
            })
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.setup(cx))
    }
}

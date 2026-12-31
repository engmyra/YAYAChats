//! The agents page of the settings window: whether AI agents may use
//! natizap and send from it, who is connected, the same five tools to run
//! by hand and share their output, and how to add natizap to the agents
//! people use most.

use chrono::{Duration, Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Div, Entity, FontWeight, SharedString, Stateful, Window, div, px, rgb,
};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, DateTimePicker, Icon, Switch, TextInput, Tr as _,
    code_block, fill, separator,
};
use serde_json::{Value, json};

use crate::access::Access;
use crate::server::McpServer;
use crate::setup::Agent;
use crate::tools::Tool;

/// One of the five tools, as the tools panel offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolKind {
    ListChats,
    ListContacts,
    ReadMessages,
    SearchMessages,
    SendMessage,
}

impl ToolKind {
    const ALL: [Self; 5] = [
        Self::ListChats,
        Self::ListContacts,
        Self::ReadMessages,
        Self::SearchMessages,
        Self::SendMessage,
    ];

    /// The tool's MCP name, as an agent calls it.
    fn name(self) -> &'static str {
        match self {
            Self::ListChats => "list_chats",
            Self::ListContacts => "list_contacts",
            Self::ReadMessages => "read_messages",
            Self::SearchMessages => "search_messages",
            Self::SendMessage => "send_message",
        }
    }

    /// What it does, in a few words for its chip.
    fn label(self) -> &'static str {
        match self {
            Self::ListChats => "List chats",
            Self::ListContacts => "List contacts",
            Self::ReadMessages => "Read messages",
            Self::SearchMessages => "Search messages",
            Self::SendMessage => "Send message",
        }
    }
}

/// A chat or contact the picker offers.
#[derive(Debug, Clone)]
struct Choice {
    /// Its exact chat id, put in the target field when picked.
    id: String,
    /// Its title or saved/chosen name.
    label: String,
    /// Number, group, unread: what tells two alike apart.
    detail: String,
}

/// What one run gave, ready to copy or save either way.
#[derive(Debug, Clone)]
struct Output {
    /// The tool that ran.
    tool: &'static str,
    /// Its answer, pretty JSON: exactly what an agent would get.
    json: String,
    /// The same answer as plain text, to paste to any AI.
    text: String,
}

/// Which form of the output the panel shows and Copy copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Json,
    Text,
}

/// Changes what agents may do, runs their tools by hand and shows how to
/// add natizap to them: the agents page of the settings window.
#[derive(Debug)]
pub struct AgentSettings {
    server: Entity<McpServer>,
    /// The agent whose setup shows.
    shown: Agent,
    /// Its setup was just copied.
    copied: bool,
    /// The tool the panel will run.
    tool: ToolKind,
    /// Chat/contact id, name or number for the tool.
    target: Entity<TextInput>,
    /// Search text, or the name/number filter of a list.
    query: Entity<TextInput>,
    /// How many at most; empty is the tool's own default.
    limit: Entity<TextInput>,
    /// Read only messages before this Unix second; empty is newest.
    before: Entity<TextInput>,
    /// read_messages: a From/To date range instead of a page.
    date_range: bool,
    /// The range's first day, on the small calendar export uses.
    range_from: Entity<DateTimePicker>,
    /// The range's last day.
    range_to: Entity<DateTimePicker>,
    /// The text send_message sends.
    message: Entity<TextInput>,
    /// list_chats: unread chats only.
    unread_only: bool,
    /// list_chats: archived chats too.
    include_archived: bool,
    /// The chat/contact picker is open.
    picker_open: bool,
    /// Chats and contacts the picker offers, once loaded.
    choices: Vec<Choice>,
    /// The picker is loading them.
    choices_loading: bool,
    /// The choice picked, while the target field still holds its id.
    picked: Option<Choice>,
    /// A run is under way.
    running: bool,
    /// send_message was pressed once and waits to be confirmed.
    confirming_send: bool,
    /// What the last run gave.
    output: Option<Output>,
    /// Which form of it shows.
    format: OutputFormat,
    /// The output was just copied.
    output_copied: bool,
    /// What the panel last did, or why it could not.
    status: Option<String>,
}

impl AgentSettings {
    /// Shows and changes `server`'s access.
    pub fn new(server: Entity<McpServer>, cx: &mut Context<Self>) -> Self {
        cx.observe(&server, |_, _, cx| cx.notify()).detach();
        let target = cx.new(|cx| TextInput::new("Chat/contact name, number or id", cx));
        let query = cx.new(|cx| TextInput::new("Search text or name filter", cx));
        let limit = cx.new(|cx| TextInput::new("Limit (empty = default)", cx));
        let before = cx.new(|cx| TextInput::new("Before Unix time (optional)", cx));
        let today = Local::now().date_naive();
        let range_from = cx.new(|_| DateTimePicker::small_date(today - Duration::days(30)));
        let range_to = cx.new(|_| DateTimePicker::small_date(today));
        let message = cx.new(|cx| TextInput::new("Message to send", cx).wrapping());
        // Changing any input calls off a send waiting to be confirmed:
        // what was confirmed is no longer what would go.
        for input in [&target, &query, &limit, &before, &message] {
            cx.observe(input, |this, _, cx| {
                this.confirming_send = false;
                this.output_copied = false;
                cx.notify();
            })
            .detach();
        }
        for picker in [&range_from, &range_to] {
            cx.observe(picker, |this, _, cx| {
                this.confirming_send = false;
                this.output_copied = false;
                cx.notify();
            })
            .detach();
        }
        Self {
            server,
            shown: Agent::ClaudeCode,
            copied: false,
            tool: ToolKind::ListChats,
            target,
            query,
            limit,
            before,
            date_range: false,
            range_from,
            range_to,
            message,
            unread_only: false,
            include_archived: false,
            picker_open: false,
            choices: Vec::new(),
            choices_loading: false,
            picked: None,
            running: false,
            confirming_send: false,
            output: None,
            format: OutputFormat::Text,
            output_copied: false,
            status: None,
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

    /// The local HTTP bridge (fix511): its switch, address,
    /// token and a ready example, for scripts and AIs that
    /// cannot speak MCP. 127.0.0.1 only, token required.
    fn http_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let server = self.server.read(cx);
        let access = server.access();
        let address = server
            .http_address()
            .unwrap_or_else(|| "http://127.0.0.1:8765".to_owned());
        let token = server.http_token();
        let example = format!(
            "curl {address}/tools/list_chats -H \"Authorization: Bearer {token}\" -d '{{}}'"
        );
        let mut panel = div().flex().flex_col().child(Self::switch_row(
            "http-bridge",
            (
                "Local HTTP bridge for agent tools",
                "Same five tools over HTTP on this computer only, token required",
            ),
            access.http,
            |access, on| access.http = on,
            cx,
        ));
        if access.http {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_5()
                    .pb_3()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(format!(
                                "{} {address} — POST /tools/<tool> with the token below",
                                cx.tr("Listening on")
                            )),
                    )
                    .child(code_block(token.clone(), theme))
                    .child(code_block(example.clone(), theme))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("copy-http-token")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ButtonSize::Small)
                                    .icon(Icon::Copy)
                                    .label(cx.tr("Copy token"))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            token.clone(),
                                        ));
                                    })),
                            )
                            .child(
                                Button::new("copy-http-example")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ButtonSize::Small)
                                    .icon(Icon::Copy)
                                    .label(cx.tr("Copy example"))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            example.clone(),
                                        ));
                                    })),
                            )
                            .child(
                                Button::new("regen-http-token")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Small)
                                    .label(cx.tr("New token"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.server.update(cx, |server, cx| {
                                            server.regenerate_http_token(cx);
                                        });
                                    })),
                            ),
                    ),
            );
        }
        panel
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

    /// The five tools to run by hand: pick one, fill its inputs, press
    /// Run, then copy or save the output to share with any AI. Runs go
    /// through the same access switches as a connected agent.
    fn tools_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let access = self.server.read(cx).access();
        let chips: Vec<_> = ToolKind::ALL
            .into_iter()
            .map(|tool| self.tool_chip(tool, cx))
            .collect();
        let mut panel = div()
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
                    .child(cx.tr("Use agent tools")),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Run a tool yourself, then copy or save its output to share with any AI.",
                    )),
            )
            .child(div().flex().flex_wrap().gap_2().children(chips));
        if !access.agents {
            panel = panel.child(self.note(
                cx.tr("Turn on “Let AI agents use YAYAChats” above first: the tools obey the same switches as a connected agent."),
                theme,
            ));
        } else if self.tool == ToolKind::SendMessage && !access.sending {
            panel = panel.child(self.note(
                cx.tr("Sending is off above: send_message will be refused until “Let agents send messages” is on."),
                theme,
            ));
        }
        panel = panel.children(self.tool_inputs(cx));
        if self.confirming_send {
            panel = panel.child(self.send_confirmation(cx));
        }
        panel = panel.child(
            div().flex().gap_2().child(
                Button::new("run-tool")
                    .variant(ButtonVariant::Primary)
                    .size(ButtonSize::Small)
                    .icon(Icon::Play)
                    .label(cx.tr(if self.running {
                        "Running…"
                    } else if self.confirming_send {
                        "Confirm send"
                    } else {
                        "Run"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
            ),
        );
        if let Some(status) = &self.status {
            panel = panel.child(self.note(status.clone(), theme));
        }
        panel.child(self.output_panel(cx))
    }

    /// A quiet line of explanation or status.
    fn note(&self, text: impl Into<SharedString>, theme: natizap_ui::theme::Theme) -> Div {
        div()
            .text_size(px(12.5))
            .text_color(rgb(theme.muted))
            .child(text.into())
    }

    /// A tool to run.
    fn tool_chip(&self, tool: ToolKind, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let selected = tool == self.tool;
        div()
            .id(SharedString::from(format!("tool-{}", tool.name())))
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
                this.tool = tool;
                this.confirming_send = false;
                cx.notify();
            }))
            .child(cx.tr(tool.label()))
    }

    /// The inputs the chosen tool takes.
    fn tool_inputs(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut inputs = Vec::new();
        match self.tool {
            ToolKind::ListChats => {
                inputs.push(self.field("Name filter (optional)", &self.query, cx));
                inputs.push(self.field("Limit", &self.limit, cx));
                inputs.push(self.toggle(
                    "tool-unread-only",
                    "Unread only",
                    self.unread_only,
                    |this, on| this.unread_only = on,
                    cx,
                ));
                inputs.push(self.toggle(
                    "tool-include-archived",
                    "Include archived",
                    self.include_archived,
                    |this, on| this.include_archived = on,
                    cx,
                ));
            }
            ToolKind::ListContacts => {
                inputs.push(self.field("Name or number filter (optional)", &self.query, cx));
                inputs.push(self.field("Limit", &self.limit, cx));
            }
            ToolKind::ReadMessages => {
                inputs.push(self.target_field(cx));
                inputs.push(self.toggle(
                    "tool-date-range",
                    "Date range (From / To days)",
                    self.date_range,
                    |this, on| this.date_range = on,
                    cx,
                ));
                if self.date_range {
                    inputs.push(self.range_calendars(cx));
                }
                inputs.push(self.field("Limit", &self.limit, cx));
                if !self.date_range {
                    inputs.push(self.field(
                        "Older than (Unix time, from older_before)",
                        &self.before,
                        cx,
                    ));
                }
            }
            ToolKind::SearchMessages => {
                inputs.push(self.field("Search text", &self.query, cx));
                inputs.push(self.target_field(cx));
                inputs.push(self.field("Limit", &self.limit, cx));
            }
            ToolKind::SendMessage => {
                inputs.push(self.target_field(cx));
                inputs.push(self.field("Message", &self.message, cx));
            }
        }
        inputs
    }

    /// A labelled text field.
    fn field(&self, label: &'static str, input: &Entity<TextInput>, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(label)),
            )
            .child(input.clone())
    }

    /// The From and To small calendars side by side, whole days
    /// included, as the export dialog shows them.
    fn range_calendars(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let labelled = |label: &'static str, picker: &Entity<DateTimePicker>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr(label)),
                )
                .child(picker.clone())
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(labelled("From", &self.range_from))
                    .child(labelled("To", &self.range_to)),
            )
            .child(self.note(
                cx.tr(
                    "Whole days included. Limit empty reads every message in the range, \
                     past 500.",
                ),
                theme,
            ))
    }

    /// A labelled on/off switch of the panel's own.
    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        change: fn(&mut Self, bool),
        cx: &mut Context<Self>,
    ) -> Div {
        let this = cx.weak_entity();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(div().flex_1().text_size(px(13.0)).child(cx.tr(label)))
            .child(Switch::new(id, on).on_toggle(move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    change(this, on);
                    this.confirming_send = false;
                    cx.notify();
                });
            }))
    }

    /// The chat/contact field, with its picker under it while open.
    fn target_field(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let label = if self.tool == ToolKind::SearchMessages {
            "In chat/contact (optional, empty = all chats)"
        } else {
            "Chat/contact"
        };
        let mut field = self.field(label, &self.target, cx).child(
            div().flex().gap_2().child(
                Button::new("pick-target")
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Small)
                    .icon(Icon::Contact)
                    .label(cx.tr(if self.picker_open {
                        "Hide picker"
                    } else {
                        "Choose chat/contact"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.picker_open = !this.picker_open;
                        if this.picker_open && this.choices.is_empty() {
                            this.load_choices(cx);
                        }
                        cx.notify();
                    })),
            ),
        );
        if let Some(picked) = &self.picked
            && picked.id == self.target.read(cx).text().trim()
        {
            field = field.child(self.note(
                fill(
                    cx.tr("Picked: {name}"),
                    &[("name", &format!("{} {}", picked.label, picked.detail))],
                ),
                theme,
            ));
        }
        if self.picker_open {
            field = field.child(self.picker(cx));
        }
        field
    }

    /// The open picker: chats and contacts, filtered by what the target
    /// field holds, a press putting that one's exact id in the field.
    fn picker(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let wanted = self.target.read(cx).text().trim().to_lowercase();
        let rows: Vec<_> = self
            .choices
            .iter()
            .filter(|choice| {
                wanted.is_empty()
                    || choice.label.to_lowercase().contains(&wanted)
                    || choice.detail.to_lowercase().contains(&wanted)
                    || choice.id.to_lowercase().contains(&wanted)
            })
            .take(40)
            .map(|choice| self.choice_row(choice.clone(), cx))
            .collect();
        let mut picker = div()
            .id("tool-picker")
            .flex()
            .flex_col()
            .max_h(px(240.0))
            .overflow_y_scroll()
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.deep));
        if self.choices_loading {
            picker = picker.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Loading chats and contacts…")),
            );
        } else if rows.is_empty() {
            picker = picker.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No chat or contact matches. Clear the field to see all.")),
            );
        }
        picker.children(rows)
    }

    /// One chat or contact in the picker.
    fn choice_row(&self, choice: Choice, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = *cx.theme();
        let picked = choice.clone();
        div()
            .id(SharedString::from(format!("choice-{}", choice.id)))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .cursor_pointer()
            .hover(|row| row.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.target
                    .update(cx, |field, cx| field.set_text(&picked.id, window, cx));
                this.picked = Some(picked.clone());
                this.picker_open = false;
                this.confirming_send = false;
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .child(choice.label),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(choice.detail),
            )
    }

    /// Loads the picker's chats and contacts through the tools
    /// themselves, so the access switches decide here too.
    fn load_choices(&mut self, cx: &mut Context<Self>) {
        if self.choices_loading {
            return;
        }
        self.choices_loading = true;
        let chats = self.server.update(cx, |server, cx| {
            server.run_tool(
                "Tools panel",
                Tool::parse(json!({
                    "name": "list_chats",
                    // Past any real chat count, so an archived chat is
                    // in the picker to be found by typing, not cut off
                    // behind every shown chat.
                    "arguments": { "include_archived": true, "limit": 5000 },
                }))
                .expect("list_chats parses"),
                cx,
            )
        });
        let contacts = self.server.update(cx, |server, cx| {
            server.run_tool(
                "Tools panel",
                Tool::parse(json!({
                    "name": "list_contacts",
                    "arguments": { "limit": 500 },
                }))
                .expect("list_contacts parses"),
                cx,
            )
        });
        cx.spawn(async move |this, cx| {
            let (chats, contacts) = (chats.await, contacts.await);
            let _ = this.update(cx, |this, cx| {
                this.choices_loading = false;
                match (chats, contacts) {
                    (Ok(chats), Ok(contacts)) => {
                        this.choices = choices(&chats, &contacts);
                        if this.choices.is_empty() {
                            this.status = Some("No chats or contacts to pick yet.".into());
                        }
                    }
                    (Err(why), _) | (_, Err(why)) => {
                        this.status = Some(why);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What send_message is about to send, waiting for Confirm send.
    fn send_confirmation(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let target = self.target.read(cx).text().trim().to_owned();
        let target = match &self.picked {
            Some(picked) if picked.id == target => {
                format!("{} ({})", picked.label, picked.detail)
            }
            _ => target,
        };
        let text = self.message.read(cx).text().trim().to_owned();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(theme.alert))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(fill(
                        cx.tr("Send this message to {target}?"),
                        &[("target", &target)],
                    )),
            )
            .child(div().text_size(px(13.0)).child(text))
            .child(self.note(
                cx.tr("Press Confirm send to send it, or change anything above to call it off."),
                theme,
            ))
    }

    /// Runs the chosen tool with the panel's inputs. send_message first
    /// asks, above, and only the confirming press sends.
    fn run(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let tool = match self.tool_call(cx) {
            Ok(tool) => tool,
            Err(why) => {
                self.status = Some(why);
                cx.notify();
                return;
            }
        };
        if self.tool == ToolKind::SendMessage && !self.confirming_send {
            self.confirming_send = true;
            self.status = None;
            cx.notify();
            return;
        }
        self.confirming_send = false;
        self.running = true;
        self.output_copied = false;
        self.status = Some("Running…".into());
        let name = self.tool.name();
        let task = self
            .server
            .update(cx, |server, cx| server.run_tool("Tools panel", tool, cx));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.running = false;
                let (value, status) = match outcome {
                    Ok(value) => (
                        value,
                        "Done. Copy the output, or save it as JSON or TXT, to share with any AI."
                            .to_owned(),
                    ),
                    Err(why) => (json!({ "error": why.clone() }), why),
                };
                this.output = Some(Output {
                    tool: name,
                    json: serde_json::to_string_pretty(&value)
                        .unwrap_or_else(|_| value.to_string()),
                    text: output_text(name, &value),
                });
                this.status = Some(status);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The chosen tool with the panel's inputs, or why they do not make
    /// a call yet.
    fn tool_call(&self, cx: &Context<Self>) -> Result<Tool, String> {
        let target = self.target.read(cx).text().trim().to_owned();
        let query = self.query.read(cx).text().trim().to_owned();
        // A date-range read may pass 500 whole, so its limit cap is
        // the range cap; every other call keeps the page cap.
        let cap = if self.tool == ToolKind::ReadMessages && self.date_range {
            20_000
        } else {
            500
        };
        let limit = parse_limit(self.limit.read(cx).text(), cap)?;
        let arguments = match self.tool {
            ToolKind::ListChats => json!({
                "query": (!query.is_empty()).then_some(query),
                "unread_only": self.unread_only,
                "include_archived": self.include_archived,
                "limit": limit,
            }),
            ToolKind::ListContacts => json!({
                "query": (!query.is_empty()).then_some(query),
                "limit": limit,
            }),
            ToolKind::ReadMessages => {
                if target.is_empty() {
                    return Err("Choose a chat/contact first.".into());
                }
                if self.date_range {
                    // Whole days, both included; picked backwards,
                    // the ends swap rather than read nothing.
                    let (first, last) = if self.range_from.read(cx).picked_day()
                        <= self.range_to.read(cx).picked_day()
                    {
                        (&self.range_from, &self.range_to)
                    } else {
                        (&self.range_to, &self.range_from)
                    };
                    json!({
                        "chat": target,
                        "limit": limit,
                        "from": first.read(cx).day_start_timestamp(),
                        "to": last.read(cx).day_end_timestamp(),
                    })
                } else {
                    json!({
                        "chat": target,
                        "limit": limit,
                        "before": parse_before(self.before.read(cx).text())?,
                    })
                }
            }
            ToolKind::SearchMessages => {
                if query.is_empty() {
                    return Err("Type the search text first.".into());
                }
                json!({
                    "query": query,
                    "chat": (!target.is_empty()).then_some(target),
                    "limit": limit,
                })
            }
            ToolKind::SendMessage => {
                if target.is_empty() {
                    return Err("Choose a chat/contact first.".into());
                }
                let text = self.message.read(cx).text().trim().to_owned();
                if text.is_empty() {
                    return Err("Type the message first.".into());
                }
                json!({ "chat": target, "text": text })
            }
        };
        Tool::parse(json!({ "name": self.tool.name(), "arguments": arguments }))
    }

    /// The last run's output, as JSON or text, with Copy and Save.
    fn output_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Output")),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.format_chip(OutputFormat::Text, "Text", cx))
                    .child(self.format_chip(OutputFormat::Json, "JSON", cx)),
            );
        let Some(output) = &self.output else {
            return panel.child(self.note(
                cx.tr("Nothing yet. Press Run and the tool's answer shows here."),
                theme,
            ));
        };
        let shown = match self.format {
            OutputFormat::Json => output.json.clone(),
            OutputFormat::Text => output.text.clone(),
        };
        panel = panel.child(
            div()
                .id("tool-output")
                .max_h(px(320.0))
                .overflow_y_scroll()
                .child(code_block(shown.clone(), theme)),
        );
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("copy-output")
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .icon(if self.output_copied {
                            Icon::Check
                        } else {
                            Icon::Copy
                        })
                        .label(cx.tr(if self.output_copied {
                            "Copied"
                        } else {
                            "Copy output"
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(shown.clone()));
                            this.output_copied = true;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("save-output-json")
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .icon(Icon::Download)
                        .label(cx.tr("Save JSON"))
                        .on_click(cx.listener(|this, _, _, cx| this.save_output(true, cx))),
                )
                .child(
                    Button::new("save-output-txt")
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .icon(Icon::Download)
                        .label(cx.tr("Save TXT"))
                        .on_click(cx.listener(|this, _, _, cx| this.save_output(false, cx))),
                ),
        )
    }

    /// Which form of the output shows.
    fn format_chip(
        &self,
        format: OutputFormat,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = *cx.theme();
        let selected = format == self.format;
        div()
            .id(SharedString::from(format!("output-format-{label}")))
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
                this.format = format;
                this.output_copied = false;
                cx.notify();
            }))
            .child(label)
    }

    /// Saves the output where the user picks: the tool's JSON answer, or
    /// the same as plain text.
    fn save_output(&mut self, as_json: bool, cx: &mut Context<Self>) {
        let Some(output) = self.output.clone() else {
            return;
        };
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            self.status = Some("No folder to offer for saving the output.".into());
            cx.notify();
            return;
        };
        let (name, text) = if as_json {
            (
                format!("yayachats-{}-output.json", output.tool),
                output.json,
            )
        } else {
            (format!("yayachats-{}-output.txt", output.tool), output.text)
        };
        let picking = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let path = match picking.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = Some(format!("Could not ask where to save: {error}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let saved = cx
                .background_spawn({
                    let path = path.clone();
                    async move { std::fs::write(&path, text) }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = Some(match saved {
                    Ok(()) => format!("Saved to {}", path.display()),
                    Err(error) => format!("Could not save the output: {error}"),
                });
                cx.notify();
            });
        })
        .detach();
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
                    .child(cx.tr("Keep YAYAChats open")),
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
                    "Agents can read chats and messages",
                ),
                access.agents,
                |access, on| access.agents = on,
                cx,
            ))
            .when(access.agents, |page| {
                page.child(Self::switch_row(
                    "sending",
                    ("Let agents send messages", "Off: agents read only"),
                    access.sending,
                    |access, on| access.sending = on,
                    cx,
                ))
                .child(self.http_panel(cx))
                .child(self.connected(cx))
            })
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.tools_panel(cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.setup(cx))
    }
}

/// The limit field: empty is the tool's default, else a count the panel
/// caps at `cap` so an output stays a size worth sharing.
fn parse_limit(text: &str, cap: usize) -> Result<Option<usize>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<usize>() {
        Ok(limit) if limit > 0 => Ok(Some(limit.min(cap))),
        _ => Err("Limit must be a whole number above zero.".into()),
    }
}

/// The before field: empty is the newest page, else a Unix second.
fn parse_before(text: &str) -> Result<Option<i64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<i64>()
        .map(Some)
        .map_err(|_| "Before must be a Unix time in seconds, as older_before gave.".into())
}

/// Chats and contacts as picker choices, chats first, each id once.
fn choices(chats: &Value, contacts: &Value) -> Vec<Choice> {
    let mut choices: Vec<Choice> = Vec::new();
    let mut push = |choice: Choice| {
        if !choices.iter().any(|kept| kept.id == choice.id) {
            choices.push(choice);
        }
    };
    for chat in chats.as_array().into_iter().flatten() {
        let Some(id) = chat["chat"].as_str() else {
            continue;
        };
        let mut detail = Vec::new();
        if chat["group"].as_bool() == Some(true) {
            detail.push("Group".to_owned());
        }
        if let Some(phone) = chat["phone"].as_str() {
            detail.push(phone.to_owned());
        }
        if let Some(unread) = chat["unread"].as_u64().filter(|unread| *unread > 0) {
            detail.push(format!("{unread} unread"));
        }
        if chat["archived"].as_bool() == Some(true) {
            detail.push("Archived".to_owned());
        }
        push(Choice {
            id: id.to_owned(),
            label: chat["title"].as_str().unwrap_or(id).to_owned(),
            detail: detail.join(" · "),
        });
    }
    for contact in contacts.as_array().into_iter().flatten() {
        let Some(id) = contact["chat"].as_str() else {
            continue;
        };
        let label = contact["name"]
            .as_str()
            .or_else(|| contact["chosen_name"].as_str())
            .unwrap_or(id);
        push(Choice {
            id: id.to_owned(),
            label: label.to_owned(),
            detail: contact["phone"].as_str().unwrap_or_default().to_owned(),
        });
    }
    choices
}

/// A tool's answer as plain text to paste to any AI: the tool named
/// first, then its answer readably, nothing the JSON holds left out.
fn output_text(tool: &str, value: &Value) -> String {
    let mut text = format!("YAYAChats tool: {tool}\n");
    if let Some(messages) = value["messages"].as_array() {
        if let Some(title) = value["title"].as_str() {
            text.push_str(&format!("Chat: {title}\n"));
        }
        if let Some(chat) = value["chat"].as_str() {
            text.push_str(&format!("Chat id: {chat}\n"));
        }
        if let (Some(from), Some(to)) = (value["from"].as_i64(), value["to"].as_i64()) {
            text.push_str(&format!(
                "Range: {} to {} ({} message(s))\n",
                moment(from),
                moment(to),
                messages.len()
            ));
            if value["truncated"].as_bool() == Some(true) {
                text.push_str("Truncated: more messages in the range are older than these.\n");
            }
        }
        for message in messages {
            text.push_str(&message_line(message));
            text.push('\n');
        }
        if let Some(older) = value["older_before"].as_i64() {
            text.push_str(&format!("Older messages before: {older}\n"));
        }
        return text;
    }
    match value {
        Value::Array(items) => {
            text.push_str(&format!("{} item(s)\n", items.len()));
            for (at, item) in items.iter().enumerate() {
                text.push_str(&format!("\n{}. ", at + 1));
                text.push_str(&value_lines(item, "   "));
                text.push('\n');
            }
        }
        _ => {
            text.push_str(&value_lines(value, ""));
            text.push('\n');
        }
    }
    text
}

/// A Unix second as local date and time, for a range's ends.
fn moment(at: i64) -> String {
    Local.timestamp_opt(at, 0).single().map_or_else(
        || at.to_string(),
        |at| at.format("%Y-%m-%d %H:%M").to_string(),
    )
}

/// One message as a line: when, who, what, and its file when downloaded.
fn message_line(message: &Value) -> String {
    let mut line = String::new();
    if let Some(time) = message["time"].as_str() {
        line.push_str(&format!("[{time}] "));
    }
    if let Some(from) = message["from"].as_str() {
        line.push_str(&format!("{from}: "));
    }
    match message["text"].as_str() {
        Some(text) => line.push_str(text),
        None => {
            if let Some(kind) = message["kind"].as_str() {
                line.push_str(&format!("[{kind}]"));
            }
        }
    }
    if let Some(kind) = message["kind"].as_str()
        && message["text"].is_string()
    {
        line.push_str(&format!(" [{kind}]"));
    }
    if message["deleted"].as_bool() == Some(true) {
        line.push_str(" [deleted]");
    }
    if let Some(file) = message["file"].as_str() {
        line.push_str(&format!("\n   file: {file}"));
    }
    if let Some(id) = message["id"].as_str() {
        line.push_str(&format!("\n   id: {id}"));
    }
    line
}

/// A value as `key: value` lines, nested values as compact JSON.
fn value_lines(value: &Value, indent: &str) -> String {
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(key, field)| format!("{key}: {}", scalar(field)))
            .collect::<Vec<_>>()
            .join(&format!("\n{indent}")),
        _ => scalar(value),
    }
}

/// A value in one line: strings as they are, the rest as JSON.
fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "—".to_owned(),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_and_before_parse_or_refuse() {
        assert_eq!(parse_limit("", 500), Ok(None));
        assert_eq!(parse_limit(" 20 ", 500), Ok(Some(20)));
        assert_eq!(parse_limit("9999", 500), Ok(Some(500)));
        assert_eq!(parse_limit("9999", 20_000), Ok(Some(9999)));
        assert!(parse_limit("0", 500).is_err());
        assert!(parse_limit("many", 500).is_err());
        assert_eq!(parse_before(""), Ok(None));
        assert_eq!(parse_before("1766000000"), Ok(Some(1_766_000_000)));
        assert!(parse_before("yesterday").is_err());
    }

    #[test]
    fn picker_choices_merge_chats_and_contacts_once() {
        let chats = json!([
            { "chat": "1@s.whatsapp.net", "title": "Amr", "group": false,
              "phone": "+260 1", "unread": 2, "archived": false },
            { "chat": "2@g.us", "title": "Family", "group": true, "unread": 0 },
        ]);
        let contacts = json!([
            { "chat": "1@s.whatsapp.net", "name": "Amr Saved", "phone": "+260 1" },
            { "chat": "3@s.whatsapp.net", "chosen_name": "Ana", "phone": "+260 3" },
        ]);
        let choices = choices(&chats, &contacts);
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[0].label, "Amr");
        assert_eq!(choices[0].detail, "+260 1 · 2 unread");
        assert_eq!(choices[1].detail, "Group");
        assert_eq!(choices[2].label, "Ana");
    }

    #[test]
    fn text_output_reads_messages_and_lists() {
        let read = json!({
            "chat": "1@s.whatsapp.net",
            "title": "Amr",
            "messages": [
                { "id": "A1", "time": "2026-12-24 12:00", "from": "Amr",
                  "text": "invoice ready" },
                { "id": "A2", "time": "2026-12-24 12:01", "from": "me",
                  "text": null, "kind": "Document", "file": "C:\\invoice.xlsx" },
            ],
            "older_before": 1766000000,
        });
        let text = output_text("read_messages", &read);
        assert!(text.contains("YAYAChats tool: read_messages"));
        assert!(text.contains("[2026-12-24 12:00] Amr: invoice ready"));
        assert!(text.contains("me: [Document]"));
        assert!(text.contains("file: C:\\invoice.xlsx"));
        assert!(text.contains("Older messages before: 1766000000"));

        let list = json!([{ "chat": "2@g.us", "title": "Family", "unread": 3 }]);
        let text = output_text("list_chats", &list);
        assert!(text.contains("1 item(s)"));
        assert!(text.contains("title: Family"));
        assert!(text.contains("unread: 3"));
    }
}

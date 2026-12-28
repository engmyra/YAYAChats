use chrono::Local;
use gpui::prelude::*;
use gpui::{
    AnyView, App, ClickEvent, Context, Div, DragMoveEvent, Entity, EventEmitter, ExternalPaths,
    FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, SharedString,
    UniformListScrollHandle, Window, div, px, relative, rgb, rgba, svg, uniform_list,
};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{
    Alert, AlertTone, BlurMode, Button, ButtonVariant, Icon, TextInput, Tr as _, avatar, blur_disc,
    scrollbar, skeleton, status_ring,
};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use natizap_profiles::ProfilePictures;
use natizap_protocol::{ChatAction, ChatId};

use crate::filters::{Filter, chips, none_shown};
use crate::list::{ChatList, ChatRow};

mod choosing;
mod dragging;
mod folders;
mod followups;
mod header;
mod labels;
mod menu;
mod mute;
mod row;
mod searching;
mod snooze;
mod stepping;

pub use dragging::DraggedChat;
pub use folders::LockedChatRequested;
use folders::{ARCHIVE_ABOUT, Folder, SNOOZED_ABOUT, folder_header};
pub use header::{HideChatsRequested, NewChatRequested};
pub use labels::AllMediaRequested;
use labels::{LabelForm, dot_color};
use menu::ChatPopup;
pub use menu::{
    BubbleChatToggled, ChatForgotten, ChatSoundToggled, ChatTone, ChatToneChosen,
    ChatToneFileChosen, ContactAddRequested, EarlierRequested, LetThroughToggled,
    LockPasswordRequested, PreviewHiddenToggled, RecoverRequested,
};
use row::{Line, chat_row, folded_row};
pub use searching::{ChatHit, HitChatsChanged, QueryChanged, SearchChatOpened};
pub use stepping::{ChatAt, ChatStep, NextChat, NextUnreadChat, PreviousChat};

const ROW_HEIGHT: f32 = 68.0;
const AVATAR_SIZE: f32 = 44.0;

/// A chat row's height at the view zoom in force.
fn row_height() -> f32 {
    natizap_ui::zoomed_f32(ROW_HEIGHT)
}

/// One row the list draws: a chat, and the message a search found in it
/// when the row is one the search merged into its Chats section.
#[derive(Debug, Clone)]
pub(super) struct ListRow {
    pub(super) row: ChatRow,
    pub(super) hit: Option<ChatHit>,
}

impl ListRow {
    /// A row as the list draws it away from a search.
    pub(super) fn plain(row: ChatRow) -> Self {
        Self { row, hit: None }
    }
}

/// The chat list column: heading, archive entry and the scrollable chats.
#[derive(Debug)]
pub struct ChatListView {
    list: Entity<ChatList>,
    pictures: Entity<ProfilePictures>,
    selected: Option<ChatId>,
    syncing: bool,
    search: Entity<TextInput>,
    filter: Filter,
    /// Which chats show: the rest or the archive.
    folder: Folder,
    /// The locked chats opened with the password this session, by
    /// every address they go by; cleared when natizap locks.
    unlocked: HashSet<ChatId>,
    /// Whether natizap has an app lock, which chats can be locked behind.
    lock_available: bool,
    /// Every address of the chats let through Do Not Disturb.
    let_through: HashSet<ChatId>,
    /// Every address of the chats whose notification preview is hidden.
    preview_hidden: HashSet<ChatId>,
    /// Every address of the chats whose new messages bubble up.
    bubble_chats: HashSet<ChatId>,
    /// Every address of the chats whose notification sound is off:
    /// their notifications still show, they just never chime.
    sound_off: HashSet<ChatId>,
    /// The tone chosen for a chat alone, by every address it goes
    /// by; a chat not here chimes with its kind's tone.
    chat_tones: HashMap<ChatId, ChatTone>,
    /// The sound file chosen for a chat alone, by every address
    /// it goes by; a chat not here has no file of its own.
    chat_tone_files: HashMap<ChatId, PathBuf>,
    /// How far the list is scrolled, for its scrollbar.
    scroll: UniformListScrollHandle,
    /// Row ids as last drawn, with the folder/filter/query they
    /// were drawn under: while scrolled, a snapshot reordering
    /// rows above the viewport shifts the offset by the top
    /// row's move, so content stays under the finger instead of
    /// flapping during restore/history sync.
    anchored_rows: Option<(String, Vec<ChatId>)>,
    /// The chats matching a search, above the messages holding it.
    search_scroll: UniformListScrollHandle,
    /// What is typed in the search field, as last told.
    query: String,
    /// The messages holding what is typed, as the app hands them over.
    message_results: Option<AnyView>,
    /// The chats the messages' search found what is typed in, and the
    /// query they were found for.
    hit_chats: Vec<ChatHit>,
    hit_query: String,
    /// Whether every chat the search found shows, rather than the first
    /// few; cleared when the query changes.
    all_hit_chats: bool,
    /// Who has a status, and whether it holds something unseen.
    rings: HashMap<ChatId, bool>,
    /// What AI agents do in which chats.
    agents: HashMap<ChatId, SharedString>,
    /// A chat's right-click menu or one of its questions, when open.
    popup: Option<ChatPopup>,
    /// What was written in which chats and not sent yet, and when it
    /// last changed: the chat orders by that time while it stands.
    drafts: HashMap<ChatId, (SharedString, i64)>,
    /// Folded to a column of pictures, too narrow for names.
    folded: bool,
    /// The label whose chats alone show, when a pill is lit.
    active_label: Option<String>,
    /// First label pill shown; at most eight show, the rest scroll.
    label_offset: usize,
    /// A drag across the label pills: where it started, the offset
    /// then, and whether it moved far enough to scroll (so the pill
    /// under the pointer is not also clicked on release).
    label_drag: Option<(f32, usize, bool)>,
    /// Making or editing a label: the dialog, its name field and
    /// chosen color.
    label_form: Option<LabelForm>,
    /// The chat a label made from its menu goes on, when made that way.
    label_for: Option<ChatId>,
    label_input: Entity<TextInput>,
    label_color: &'static str,
    label_bad: bool,
    /// Picking when a snoozed chat wakes, and which chat.
    snooze_picker: Option<(ChatId, Entity<natizap_ui::DateTimePicker>)>,
    /// Picking when a muted chat sounds again, and which chat.
    mute_picker: Option<(ChatId, Entity<natizap_ui::DateTimePicker>)>,
    /// How much the privacy blur hides, as the app tells it.
    blur_mode: BlurMode,
    /// The panic blur, hiding everything until its shortcut again.
    panic_blur: bool,
    /// The chat the pointer rests on, shown while it does.
    hovered: Option<ChatId>,
    /// The chats checked while choosing several at once, opened by
    /// a swipe left on a row; none away from the choosing.
    choosing: Option<HashSet<ChatId>>,
    /// A row being dragged, watched for a swipe.
    swipe: Option<choosing::Swipe>,
    /// When a swipe last fired, so its release is not also a click.
    swipe_fired: Option<std::time::Instant>,
}

/// The user picked a chat in the list.
#[derive(Debug, Clone)]
pub struct ChatSelected(pub ChatRow);

/// The pointer is resting on a chat's row: its newest rows may be
/// read ahead, so clicking it paints at once.
#[derive(Debug, Clone)]
pub struct ChatHovered(pub ChatRow);

impl EventEmitter<ChatHovered> for ChatListView {}

impl EventEmitter<ChatSelected> for ChatListView {}

/// The user asked to read a chat beside the one on screen: Ctrl+click on
/// it, or Open beside from its menu.
#[derive(Debug, Clone)]
pub struct ChatOpenedBeside(pub ChatRow);

impl EventEmitter<ChatOpenedBeside> for ChatListView {}

/// The user asked to read a chat in a new tab: a middle click on it, or
/// Open in new tab from its menu.
#[derive(Debug, Clone)]
pub struct ChatOpenedInTab(pub ChatRow);

impl EventEmitter<ChatOpenedInTab> for ChatListView {}

/// The user asked to read a chat in a window of its own: Open in
/// new window from its menu.
#[derive(Debug, Clone)]
pub struct ChatOpenedInWindow(pub ChatRow);

impl EventEmitter<ChatOpenedInWindow> for ChatListView {}

/// Files dropped on a chat's row in the list: open that chat and stage
/// them in its composer preview, never send them straight away.
#[derive(Debug, Clone)]
pub struct FilesDroppedOnChat {
    pub row: ChatRow,
    pub paths: Vec<PathBuf>,
}

impl EventEmitter<FilesDroppedOnChat> for ChatListView {}
impl EventEmitter<QueryChanged> for ChatListView {}
impl EventEmitter<ChatForgotten> for ChatListView {}
impl EventEmitter<LetThroughToggled> for ChatListView {}
impl EventEmitter<PreviewHiddenToggled> for ChatListView {}
impl EventEmitter<ChatToneChosen> for ChatListView {}
impl EventEmitter<ChatToneFileChosen> for ChatListView {}
impl EventEmitter<ChatSoundToggled> for ChatListView {}
impl EventEmitter<BubbleChatToggled> for ChatListView {}
impl EventEmitter<EarlierRequested> for ChatListView {}
impl EventEmitter<RecoverRequested> for ChatListView {}
impl EventEmitter<ContactAddRequested> for ChatListView {}
impl EventEmitter<LockPasswordRequested> for ChatListView {}

/// The user clicked the ringed avatar of someone with a status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRequested(pub ChatId);

impl EventEmitter<StatusRequested> for ChatListView {}

impl ChatListView {
    /// Creates a view that re-renders whenever `list` changes or a chat's
    /// picture arrives.
    pub fn new(
        list: Entity<ChatList>,
        pictures: Entity<ProfilePictures>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| TextInput::new("Search", cx));
        let label_input = cx.new(|cx| TextInput::new("VIP", cx));
        // Typing narrows the list, and searches the messages.
        cx.observe(&search, |view, _, cx| {
            view.query_changed(cx);
            cx.notify();
        })
        .detach();
        Self {
            list,
            pictures,
            selected: None,
            syncing: false,
            search,
            filter: Filter::All,
            folder: Folder::Chats,
            unlocked: HashSet::new(),
            lock_available: false,
            let_through: HashSet::new(),
            preview_hidden: HashSet::new(),
            bubble_chats: HashSet::new(),
            sound_off: HashSet::new(),
            chat_tones: HashMap::new(),
            chat_tone_files: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            anchored_rows: None,
            search_scroll: UniformListScrollHandle::new(),
            query: String::new(),
            message_results: None,
            hit_chats: Vec::new(),
            hit_query: String::new(),
            all_hit_chats: false,
            rings: HashMap::new(),
            agents: HashMap::new(),
            popup: None,
            drafts: HashMap::new(),
            folded: false,
            active_label: None,
            label_offset: 0,
            label_drag: None,
            label_form: None,
            label_for: None,
            label_input,
            label_color: natizap_ui::theme::LABEL_COLORS[0].0,
            label_bad: false,
            snooze_picker: None,
            mute_picker: None,
            blur_mode: BlurMode::Off,
            panic_blur: false,
            hovered: None,
            choosing: None,
            swipe: None,
            swipe_fired: None,
        }
    }

    /// Says, in place of their last message, which chats AI agents work in
    /// and how: "Claude Code is reading…", by any address of the chat.
    pub fn set_agents_at_work(
        &mut self,
        agents: HashMap<ChatId, SharedString>,
        cx: &mut Context<Self>,
    ) {
        if self.agents != agents {
            self.agents = agents;
            cx.notify();
        }
    }

    /// Shows, in place of their last message, what was written in these
    /// chats and not sent yet.
    pub fn set_drafts(
        &mut self,
        drafts: HashMap<ChatId, (SharedString, i64)>,
        cx: &mut Context<Self>,
    ) {
        if self.drafts != drafts {
            self.drafts = drafts;
            cx.notify();
        }
    }

    /// Folds the list to a column of the chats' pictures, as when its
    /// column is dragged too narrow for their names, or opens it again.
    pub fn set_folded(&mut self, folded: bool, cx: &mut Context<Self>) {
        if self.folded != folded {
            self.folded = folded;
            cx.notify();
        }
    }

    /// Whether the first sync after linking is still under way: an empty
    /// list then shows placeholders rather than "no chats".
    pub fn set_syncing(&mut self, syncing: bool, cx: &mut Context<Self>) {
        if self.syncing != syncing {
            self.syncing = syncing;
            cx.notify();
        }
    }

    /// Rings the avatars of people with a status, by every address they go
    /// by: `true` while it holds something unseen.
    pub fn set_status_rings(&mut self, rings: HashMap<ChatId, bool>, cx: &mut Context<Self>) {
        self.rings = rings;
        cx.notify();
    }

    /// Marks `chat` as the one on screen, e.g. after going back to it, or
    /// none once the chat closes.
    pub fn show(&mut self, chat: Option<&ChatId>, cx: &mut Context<Self>) {
        self.selected = chat.cloned();
        cx.notify();
    }

    /// Hides as much of the chats as `mode` says, or everything while
    /// the panic blur holds; a blurred name or preview returns while
    /// the pointer rests on its row. A change forgets the hovered row,
    /// so pressing the panic shortcut with the pointer already resting
    /// on a chat still hides it until it is hovered afresh.
    pub fn set_blur(&mut self, mode: BlurMode, panic: bool, cx: &mut Context<Self>) {
        if self.blur_mode != mode || self.panic_blur != panic {
            self.blur_mode = mode;
            self.panic_blur = panic;
            self.hovered = None;
            cx.notify();
        }
    }

    /// Opens `row` as picking it in the list does: a locked chat
    /// still shut asks for the password first, any other is
    /// emitted as selected. For callers outside the list (a
    /// contact, a profile) that found the row themselves.
    /// Keeps the top visible row where it is when `rows` reorder
    /// under a scrolled list (restore/history sync churn). At the
    /// top, new chats arriving is expected and nothing shifts.
    fn anchor_rows(&mut self, rows: &[ChatRow], context: String) {
        let top = self.scroll.scroll_top();
        if top > px(0.)
            && let Some((old_context, old_ids)) = &self.anchored_rows
            && *old_context == context
        {
            let index = (f32::from(top) / row_height()) as usize;
            if let Some(id) = old_ids.get(index)
                && let Some(moved) = rows.iter().position(|row| &row.id == id)
                && moved != index
            {
                let shift = (moved as f32 - index as f32) * row_height();
                self.scroll.set_scroll_top(top + px(shift));
            }
        }
        self.anchored_rows = Some((context, rows.iter().map(|row| row.id.clone()).collect()));
    }

    pub fn pick(&mut self, row: ChatRow, cx: &mut Context<Self>) {
        self.select(row, cx);
    }

    fn select(&mut self, row: ChatRow, cx: &mut Context<Self>) {
        // A locked chat not opened this session asks for the
        // password instead of opening, however it was picked: a
        // click, the keyboard, a follow-up's Open.
        if self.locked_shut(&row) {
            cx.emit(LockedChatRequested(row));
            return;
        }
        self.selected = Some(row.id.clone());
        cx.emit(ChatSelected(row));
        cx.notify();
    }
}

impl Render for ChatListView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        if self.folded {
            // Only the chats' pictures: no room for a title or a search.
            let rows = self.shown_rows(cx);
            self.anchor_rows(&rows, "folded".to_owned());
            return div()
                .size_full()
                .flex()
                .flex_col()
                .pt_3()
                .text_color(rgb(theme.text))
                .child(Self::chats(
                    rows.into_iter().map(ListRow::plain).collect(),
                    &self.scroll,
                    cx,
                ))
                .children(self.popup(window, cx))
                .into_any_element();
        }
        let list = self.list.read(cx);
        let source = self.folder.rows(list).clone();
        let query = self.search.read(cx).text().to_owned();
        let rows = self.shown_rows(cx);
        self.anchor_rows(
            &rows,
            format!(
                "{:?}/{:?}/{}/{}",
                self.folder,
                self.filter,
                query,
                self.active_label.as_deref().unwrap_or_default()
            ),
        );
        let unread = list
            .rows()
            .iter()
            .chain(list.locked().iter().filter(|row| !row.archived))
            .filter(|row| row.unread > 0 || row.marked_unread)
            .count();
        let store_notice = list.store_notice();
        let nothing_yet = source.is_empty();
        let due_badge = list.crm_due_badge();
        let has_follow_ups = !list.crm_follow_ups().is_empty();
        let narrowing =
            !query.trim().is_empty() || self.filter != Filter::All || self.active_label.is_some();

        let choosing_bar = self.choosing_bar(&rows, theme, cx);
        let body = if self.filter == Filter::FollowUps
            && self.folder == Folder::Chats
            && query.trim().is_empty()
        {
            self.follow_ups_body(cx).into_any_element()
        } else if let Some(searching) = self.searching(rows.clone(), window, cx) {
            searching
        } else if rows.is_empty() && nothing_yet && self.syncing {
            placeholder_rows(theme).into_any_element()
        } else if rows.is_empty() && !narrowing && self.folder == Folder::Chats {
            empty_state(theme, cx).into_any_element()
        } else if rows.is_empty() {
            none_shown(self.filter, theme, cx).into_any_element()
        } else {
            // Offered wherever there are unread chats to clear, not only
            // under the Unread filter (fix353e).
            let catching_up = self.folder == Folder::Chats && unread > 0;
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .when(catching_up, |body| {
                    body.child(Self::mark_all_read(&rows, cx))
                })
                .child(Self::chats(
                    rows.into_iter().map(ListRow::plain).collect(),
                    &self.scroll,
                    cx,
                ))
                .child(scrollbar("chats-scrollbar", &self.scroll, window, cx))
                .into_any_element()
        };

        let view = cx.weak_entity();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .child(match self.folder {
                Folder::Archive => folder_header("Archived", ARCHIVE_ABOUT, cx),
                Folder::Snoozed => folder_header("Snoozed", SNOOZED_ABOUT, cx),
                Folder::Chats => div().flex().items_center().px_5().pt_4().pb_2().child(
                    div()
                        .flex_1()
                        .flex()
                        .font_family(DISPLAY_FONT)
                        .text_size(px(24.0))
                        .font_weight(FontWeight::BOLD)
                        // The brand name heads the list, its first letter
                        // in the brand icon's green.
                        .child(div().text_color(rgb(0x12_b8_86)).child("Y"))
                        .child("AYAChats"),
                ),
            })
            .child(self.search_row(theme, cx))
            .children(store_notice.map(|notice| {
                div().px_4().pt_2().child(
                    Alert::new(AlertTone::Warning, cx.tr("Chat list cache")).description(notice),
                )
            }))
            .when(self.folder == Folder::Chats, |panel| {
                panel.child(div().pt_2p5().child(chips(
                    // A chosen label is the selection: no filter
                    // chip, All included, is marked beside it.
                    self.active_label.is_none().then_some(self.filter),
                    unread,
                    due_badge,
                    has_follow_ups || self.filter == Filter::FollowUps,
                    move |filter, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.filter = filter;
                            // All (and any filter) leaves the label.
                            view.active_label = None;
                            cx.notify();
                        });
                    },
                    theme,
                    cx,
                )))
            })
            .when(self.folder == Folder::Chats, |panel| {
                panel.child(self.label_pills(theme, cx))
            })
            .child(div().h_2())
            .when(self.folder == Folder::Chats && !narrowing, |panel| {
                let entries: Vec<Div> = self.snoozed_entry(theme, cx).into_iter().collect();
                panel.children(entries)
            })
            .children(choosing_bar)
            .child(body)
            .children(self.label_dialog(cx))
            .children(self.snooze_dialog(cx))
            .children(self.mute_dialog(cx))
            .children(self.popup(window, cx))
            .into_any_element()
    }
}

impl ChatListView {
    /// A button marking every chat in `rows` read at once, over the
    /// unread chats.
    fn mark_all_read(rows: &[ChatRow], cx: &mut Context<Self>) -> Div {
        let rows = rows.to_vec();
        div().flex().justify_end().px_4().pb_1().child(
            Button::new("mark-all-read")
                .label(cx.tr("Mark all as read"))
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let list = this.list.read(cx);
                    for row in &rows {
                        list.act(row, ChatAction::MarkRead(true), cx);
                    }
                })),
        )
    }

    /// `rows` as a lazily drawn list: only rows on screen are built.
    fn chats(
        rows: Vec<ListRow>,
        scroll: &UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = *cx.theme();
        let count = rows.len();
        uniform_list(
            "chats",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let now = Local::now();
                rows[range]
                    .iter()
                    .map(|entry| {
                        let row = &entry.row;
                        let selected = this.selected.as_ref() == Some(&row.id)
                            || matches!(
                                &this.popup,
                                Some(ChatPopup::Menu(chat, _, _)) if *chat == row.id
                            );
                        let clicked = row.clone();
                        let opened_hit = entry.hit.clone();
                        let pressed = row.id.clone();
                        // Only rows on screen ask, so pictures load as the
                        // list scrolls.
                        let locked_shut = this.locked_shut(row);
                        let picture = this
                            .pictures
                            .update(cx, |pictures, cx| pictures.picture(&row.id, cx));
                        let face = avatar(
                            row.id.as_str(),
                            &row.title,
                            picture,
                            natizap_ui::zoomed(AVATAR_SIZE),
                        );
                        let ring = row
                            .addresses
                            .iter()
                            .find_map(|address| this.rings.get(address).copied());
                        let face = match ring {
                            Some(unseen) => {
                                let poster = row.id.clone();
                                let locked_row = row.clone();
                                status_ring(face, Some(unseen), theme)
                                    .id(SharedString::from(format!("ring-{}", row.id.as_str())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        // The row behind would open the chat.
                                        cx.stop_propagation();
                                        if this.choosing() {
                                            this.toggle_chosen(&poster, cx);
                                        } else if locked_shut {
                                            cx.emit(LockedChatRequested(locked_row.clone()));
                                        } else {
                                            cx.emit(StatusRequested(poster.clone()));
                                        }
                                    }))
                                    .into_any_element()
                            }
                            None => status_ring(face, None, theme).into_any_element(),
                        };
                        let agent = row
                            .addresses
                            .iter()
                            .chain([&row.id])
                            .find_map(|address| this.agents.get(address).cloned());
                        // A draft shows only away from the chat: in it, the
                        // composer holds the text. The open chat may be
                        // known by its other address (LID against the
                        // row's number, or the reverse), so every
                        // address counts, not the row's alone.
                        let in_chat = this
                            .selected
                            .as_ref()
                            .is_some_and(|open| open == &row.id || row.addresses.contains(open));
                        let draft = row
                            .addresses
                            .iter()
                            .chain([&row.id])
                            .find_map(|address| this.drafts.get(address))
                            .filter(|_| !in_chat)
                            // One line only: its breaks become spaces
                            // and the row's ellipsis cuts the rest.
                            .map(|(text, _)| {
                                Line::Draft(
                                    text.split_whitespace().collect::<Vec<_>>().join(" ").into(),
                                )
                            });
                        // A shut locked chat says nothing of its
                        // last message, draft or typing either.
                        let line = if locked_shut {
                            None
                        } else if let Some(hit) = &entry.hit {
                            // What the search found here, in place of the
                            // last message: the line around the match. A
                            // hit with no message to go to says so, rather
                            // than pretending the row jumps.
                            Some(Line::Found {
                                line: hit.line.clone(),
                                found: hit.found.clone(),
                                by: hit.id.as_ref().map_or_else(
                                    || Some(cx.tr("No message to open").into()),
                                    |_| hit.by.clone(),
                                ),
                            })
                        } else {
                            match agent {
                                Some(agent) => Some(Line::Agent(agent)),
                                None => this
                                    .list
                                    .read(cx)
                                    .typing_line(row, cx)
                                    .map(Line::Typing)
                                    .or(draft),
                            }
                        };
                        // The privacy blur: a name or preview hides
                        // behind a bar until the pointer rests here.
                        let resting = this.hovered.as_ref() == Some(&row.id);
                        let hide_name = !resting
                            && (this.panic_blur || this.blur_mode.obscures_names() || row.blurred);
                        let hide_preview = locked_shut
                            || !resting
                                && (this.panic_blur
                                    || this.blur_mode.obscures_previews()
                                    || row.blurred);
                        let face = if hide_name {
                            blur_disc(natizap_ui::zoomed_f32(AVATAR_SIZE), theme).into_any_element()
                        } else {
                            face
                        };
                        let checked = this.chosen(&row.id);
                        let shown = if this.folded {
                            folded_row(row, face, checked, theme)
                        } else {
                            // The chat's labels as dots, four at most.
                            let dots: Vec<u32> = this
                                .list
                                .read(cx)
                                .labels()
                                .carried(&row.addresses, &row.id)
                                .iter()
                                .take(4)
                                .map(|label| dot_color(label))
                                .collect();
                            // The chat's CRM tags, for the chips
                            // under its pin.
                            let tags = this
                                .list
                                .read(cx)
                                .crm_entry(
                                    &row.addresses
                                        .iter()
                                        .chain([&row.id])
                                        .cloned()
                                        .collect::<Vec<_>>(),
                                )
                                .map(|entry| entry.tags)
                                .unwrap_or_default();
                            chat_row(
                                row,
                                face,
                                checked,
                                line,
                                dots,
                                tags,
                                now,
                                hide_name,
                                hide_preview,
                                locked_shut,
                                theme,
                                cx,
                            )
                        };
                        let dragged = DraggedChat(clicked.clone());
                        let dropped_on = clicked.clone();
                        let tabbed = clicked.clone();
                        let choosing = this.choosing();
                        let swiped_id = row.id.clone();
                        let moved_id = row.id.clone();
                        let drag_moved_id = row.id.clone();
                        // Only a row something hides on tracks the
                        // pointer, so an unblurred list never redraws
                        // for a hover.
                        let tracks_hover =
                            this.panic_blur || this.blur_mode != BlurMode::Off || row.blurred;
                        let hovered_id = row.id.clone();
                        let hovered_row = row.clone();
                        div().w_full().px_2().child(
                            shown
                                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                    if *hovered {
                                        cx.emit(ChatHovered(hovered_row.clone()));
                                    }
                                    if !tracks_hover {
                                        return;
                                    }
                                    let now = hovered.then(|| hovered_id.clone());
                                    if *hovered {
                                        if this.hovered != now {
                                            this.hovered = now;
                                            cx.notify();
                                        }
                                    } else if this.hovered.as_ref() == Some(&hovered_id) {
                                        this.hovered = None;
                                        cx.notify();
                                    }
                                }))
                                // The open chat sits under a lens of glass.
                                .when(selected, |row| theme.glass_low(row.bg(rgb(theme.raised))))
                                // While choosing, a drag is a swipe
                                // cancelling or checking, never a
                                // chat dragged to a pane.
                                .when(!choosing && !locked_shut, |row| {
                                    row.on_drag(dragged, DraggedChat::chip)
                                })
                                // Files dragged from outside light the
                                // row they are over; dropping opens this
                                // chat with them staged, not sent.
                                .drag_over::<ExternalPaths>(move |style, _, _, _| {
                                    style.bg(rgba((theme.accent << 8) | 0x33))
                                })
                                .on_drop(cx.listener(
                                    move |this, dropped: &ExternalPaths, _, cx| {
                                        let paths = dropped.paths().to_vec();
                                        if this.locked_shut(&dropped_on) {
                                            cx.emit(LockedChatRequested(dropped_on.clone()));
                                        } else if !paths.is_empty() {
                                            this.selected = Some(dropped_on.id.clone());
                                            cx.emit(FilesDroppedOnChat {
                                                row: dropped_on.clone(),
                                                paths,
                                            });
                                            cx.notify();
                                        }
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, _, _| {
                                        this.swipe_down(swiped_id.clone(), event.position);
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    move |this, event: &MouseMoveEvent, window, cx| {
                                        this.swipe_move(&moved_id, event, window, cx);
                                    },
                                ))
                                // The row's own chat drag starts at
                                // 2px and stops mouse-move reaching
                                // the swipe tracker; drag moves are
                                // capture-phase and hover-free, so
                                // the swipe still sees the gesture.
                                .on_drag_move::<DraggedChat>(cx.listener(
                                    move |this, event: &DragMoveEvent<DraggedChat>, window, cx| {
                                        this.swipe_move(&drag_moved_id, &event.event, window, cx);
                                    },
                                ))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &MouseUpEvent, window, cx| {
                                        this.swipe_up(event.position, window, cx);
                                    }),
                                )
                                .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                                    if this.swipe_click() {
                                        // The tail of a swipe, not a press.
                                    } else if this.choosing() {
                                        this.toggle_chosen(&clicked.id, cx);
                                    } else if click.modifiers().secondary(cx) {
                                        // Ctrl+click opens a new tab;
                                        // Ctrl+Shift+click opens beside,
                                        // in a split pane.
                                        if this.locked_shut(&clicked) {
                                            cx.emit(LockedChatRequested(clicked.clone()));
                                        } else if click.modifiers().shift {
                                            cx.emit(ChatOpenedBeside(clicked.clone()));
                                        } else {
                                            cx.emit(ChatOpenedInTab(clicked.clone()));
                                        }
                                    } else if this.locked_shut(&clicked) {
                                        // A hit row is no way past the lock,
                                        // however it got into the section.
                                        cx.emit(LockedChatRequested(clicked.clone()));
                                    } else if let Some(hit) = &opened_hit {
                                        // A chat the search merged: open it
                                        // at the message found, when there
                                        // is one to go to.
                                        this.selected = Some(clicked.id.clone());
                                        cx.emit(SearchChatOpened {
                                            row: clicked.clone(),
                                            id: hit.id.clone(),
                                            sent_at: hit.sent_at,
                                        });
                                        cx.notify();
                                    } else {
                                        this.select(clicked.clone(), cx);
                                    }
                                }))
                                .on_mouse_up(
                                    MouseButton::Middle,
                                    cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                                        if this.choosing() {
                                        } else if this.locked_shut(&tabbed) {
                                            cx.emit(LockedChatRequested(tabbed.clone()));
                                        } else {
                                            cx.emit(ChatOpenedInTab(tabbed.clone()));
                                        }
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                        this.open_menu(pressed.clone(), event.position, cx);
                                    }),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .flex_1()
        .pb_2()
    }
}

/// Chat-shaped placeholders while the first sync fills the list.
fn placeholder_rows(theme: Theme) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .px_2()
        .children((0..7_usize).map(|index| {
            div()
                .h(px(row_height()))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .child(skeleton(
                    ("chat-avatar", index),
                    div().size(natizap_ui::zoomed(AVATAR_SIZE)).flex_none().rounded_full(),
                    theme,
                ))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(skeleton(
                            ("chat-title", index),
                            div().w(relative(0.45)).h(px(12.0)).rounded_md(),
                            theme,
                        ))
                        .child(skeleton(
                            ("chat-preview", index),
                            div().w(relative(0.8)).h(px(10.0)).rounded_md(),
                            theme,
                        )),
                )
        }))
}

fn empty_state(theme: Theme, cx: &App) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .px_8()
        .pb_16()
        .child(
            svg()
                .path(Icon::Chats.path())
                .size(px(40.0))
                .text_color(rgb(theme.line)),
        )
        .child(
            div()
                .pt_2()
                .font_weight(FontWeight::MEDIUM)
                .child(cx.tr("No chats yet")),
        )
        .child(
            div()
                .text_size(px(13.5))
                .text_center()
                .text_color(rgb(theme.muted))
                .child(cx.tr("Messages you send or receive on your phone will show up here.")),
        )
}

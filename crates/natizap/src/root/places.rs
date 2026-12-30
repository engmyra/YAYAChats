//! The places the rail leads to, and their views, each built when its
//! place first opens.

use gpui::Entity;
use natizap_calendar::CalendarPane;
use natizap_calls::CallsPane;
use natizap_channels::{ChannelFeed, ChannelsPane};
use natizap_extras::ExtrasPane;
use natizap_groups::CommunitiesPane;
use natizap_messages::TopicsPane;
use natizap_status::StatusPane;
use natizap_tasks::TasksPane;

/// The views of the places other than the chats, each built the first
/// time its place opens and kept after.
#[derive(Default)]
pub(super) struct PlaceViews {
    pub(super) status: Option<Entity<StatusPane>>,
    pub(super) calls: Option<Entity<CallsPane>>,
    pub(super) calendar: Option<Entity<CalendarPane>>,
    pub(super) tasks: Option<Entity<TasksPane>>,
    pub(super) topics: Option<Entity<TopicsPane>>,
    /// The open topic's saved messages, in the right pane (fix474).
    pub(super) topics_detail: Option<Entity<TopicsPane>>,
    /// The picked task's details, docked in the right panel.
    pub(super) tasks_detail: Option<Entity<TasksPane>>,
    /// The channels followed, and the open channel's posts.
    pub(super) channels: Option<(Entity<ChannelsPane>, Entity<ChannelFeed>)>,
    pub(super) communities: Option<Entity<CommunitiesPane>>,
    pub(super) football: Option<Entity<ExtrasPane>>,
    pub(super) prayer: Option<Entity<ExtrasPane>>,
}

/// What the side column shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Chats,
    Status,
    Calls,
    Calendar,
    Tasks,
    Topics,
    Channels,
    Communities,
    Football,
    Prayer,
}

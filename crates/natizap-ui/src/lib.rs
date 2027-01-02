//! natizap's shared look: color and type tokens, bundled fonts and icons, and
//! the window frame with its title bar.
//!
//! It is also the component library: buttons, badges, tooltips and the rest,
//! each shown in every state by the [`Gallery`].
//!
//! Features style their views from [`theme`] so the app reads as one piece;
//! the binary registers [`Assets`] and calls [`load_fonts`] and
//! [`bind_text_input_keys`] at startup.

mod app_icon;
mod assets;
mod avatar;
mod blur;
mod call_length;
mod components;
mod copied_files;
mod direction;
mod frame;
mod gallery;
mod hotkeys;
pub mod i18n;
mod image_editor;
mod input;
mod input_element;
mod input_handler;
mod input_keys;
mod input_layout;
mod input_marks;
mod input_menu;
mod log_file;
pub mod motion;
mod photo_edit;
mod pictures;
mod remote_azkar;
mod remote_switches;
mod search_line;
mod shortcut;
mod text_boundary;
pub mod theme;
mod view_zoom;
mod zoom;

pub use app_icon::{app_icon, brand_icon};
pub use assets::{Assets, Icon, PICTURE_FONTS, load_fonts};
pub use avatar::{avatar, name_color, name_tint, status_ring};
pub use blur::{BlurMode, blur_bar, blur_disc};
pub use call_length::call_length;
pub use components::about::AboutSettings;
pub use components::alert::{Alert, AlertTone};
pub use components::alert_dialog::AlertDialog;
pub use components::badge::{BadgeTone, badge, count_label, verified_seal};
pub use components::button::{Button, ButtonSize, ButtonVariant};
pub use components::code_block::code_block;
pub use components::color_picker::{ColorPicked, ColorPicker, ColorPickerDismissed};
pub use components::command_palette::{CommandChosen, CommandPalette, PaletteDismissed};
pub use components::date_time_picker::DateTimePicker;
pub use components::dialog::{dialog, dialog_viewer};
pub use components::drag_chip::DragChip;
pub use components::empty_state::empty_state;
pub use components::keycaps::keycaps;
pub use components::menu::Menu;
pub use components::progress::progress;
pub use components::rail::{RAIL_AVATAR, RAIL_WIDTH, Rail, rail_avatar};
pub use components::resize::{
    HANDLE_THICKNESS, HandleState, ResizeAxis, Resizing, Span, resize_handle,
};
pub use components::scrollbar::{ScrollSource, scrollbar};
pub use components::separator::separator;
pub use components::settings_window::{SettingsClosed, SettingsPage, SettingsWindow};
pub use components::shortcuts_sheet::shortcuts_sheet;
pub use components::skeleton::skeleton;
pub use components::slider::Slider;
pub use components::splash::{SPLASH_INTRO, SPLASH_OUT, splash};
pub use components::switch::Switch;
pub use components::tabs::{TAB_HEIGHT, TAB_PICTURE, TabFace, tab, tab_row};
pub use components::tooltip::Tooltip;
pub use direction::is_right_to_left;
pub use frame::{
    TITLE_STRIP_HEIGHT, bare_window_frame, title_strip, title_strip_closing, titlebar_options,
    window_buttons_clearance, window_buttons_room, window_frame,
};
pub use gallery::Gallery;
pub use hotkeys::{Hotkey, HotkeyGroup, bind_hotkeys};
pub use i18n::{Catalog, Language, Tr, fill, set_language};
pub use image_editor::{EditCancelled, EditDone, EditExpanded, ImageEditor, RedoEdit, UndoEdit};
pub use input::{FilesPasted, Submitted, TextInput};
pub use input_keys::bind_text_input_keys;
pub use input_marks::ContextClicked;
pub use log_file::{
    LOG_CAP, app_version, append_log_line, append_log_line_synced, diagnostics_text,
    install_panic_log, log_path, note as log_note, note_synced as log_note_synced, set_log_path,
    window_update_failed,
};
pub use photo_edit::{EditClosed, EditForward, EditSend, PhotoEdit};
pub use pictures::{
    PictureSize, picture_ready, pictures, preload_picture, release_pictures, trim_memory_now,
};
pub use remote_azkar::{remote_azkar, start_remote_azkar};
pub use remote_switches::{
    football_enabled, prayer_enabled, recording_enabled, start_remote_switches,
    status_download_enabled,
};
pub use search_line::found_line;
pub use shortcut::Shortcut;
pub use view_zoom::{
    LEAST_ZOOM, MOST_ZOOM, ZOOM_STEP, set_view_zoom, view_zoom, zoomed, zoomed_f32,
};
pub use zoom::{Vec2, Zoom};

/// The actions a [`TextInput`] answers to, for a view that must catch one
/// before the field does, e.g. arrows moving through a list it opened.
pub mod text_input {
    pub use crate::input_keys::{Copy, Down, Left, Right, Submit, Up};
}

//! Files about to be sent, shown before they go: dropped, pasted or picked
//! files gather here, each with a caption of its own, and Enter sends them
//! all, as the phone's preview before sending does.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable as _, Image, ImageFormat,
    PathPromptOptions, SharedString, Window,
};
use natizap_protocol::ContentKind;
use natizap_ui::Tr as _;
use natizap_ui::{
    EditCancelled, EditDone, EditExpanded, FilesPasted, ImageEditor, Submitted, TextInput, fill,
};

use natizap_outbox::{MAX_FILE_BYTES, kind_of};

use crate::emoji::{EmojiPicked, EmojiPicker};
use crate::store::QuickReply;
use crate::view::quick::matching;

mod render;

/// The most files sent at once, as on the phone.
pub(crate) const MOST_FILES: usize = 30;
/// Width the still of a video is drawn at.
const STILL_WIDTH: u32 = 960;

/// How files go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendAs {
    /// Photos, videos and sound as such, other files as documents.
    Media,
    /// Every file as a document, so pictures keep their quality.
    Document,
    /// One photo or video the other side may open only once.
    ViewOnce,
}

/// The user sent the files: each with its caption, as `send_as` says.
#[derive(Debug, Clone)]
pub(crate) struct PreviewSent {
    pub(crate) files: Vec<(PathBuf, Option<String>)>,
    pub(crate) send_as: SendAs,
    /// Each picture stands on its own bubble, never folded into
    /// an album here (fix607). Album is the default.
    pub(crate) separately: bool,
}

/// The user closed the preview: what is staged stays as the chat's
/// draft, kept automatically.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewClosed;

/// The user minimized the preview: what is staged stays staged,
/// captions and all, behind the Photo draft bar over the composer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewMinimized;

/// The user threw the staged files away, or removed every one: the
/// chat's draft of them goes too.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewDiscarded;

/// A file was removed and its caption was left behind: the text goes
/// back to the composer, so removing the picture never takes the
/// words typed with it (the composer's own text became the first
/// caption when the files were staged).
#[derive(Debug, Clone)]
pub(crate) struct PreviewCaptionLeft(pub(crate) String);

/// What is staged changed: a file added, removed or edited, a caption
/// typed, or how they go out toggled. The draft follows, debounced.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewChanged;

/// What is staged now, for the draft kept automatically: each file
/// with its caption, and how they were to go out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewDrafted {
    pub(crate) files: Vec<(PathBuf, String)>,
    pub(crate) as_document: bool,
    pub(crate) view_once: bool,
    pub(crate) separately: bool,
}

/// One file about to be sent.
#[derive(Debug, Clone)]
struct Staged {
    path: PathBuf,
    name: SharedString,
    kind: ContentKind,
    caption: String,
    /// How big it is, once read.
    size: Option<u64>,
    /// A photo's own width and height, once read, so its preview is
    /// drawn at the picture's aspect instead of stretched to a box.
    dimensions: Option<(u32, u32)>,
    /// A video's picture, once decoded.
    still: Option<Arc<Image>>,
}

/// The files about to be sent and their captions.
#[derive(Debug)]
pub(crate) struct SendPreview {
    files: Vec<Staged>,
    selected: usize,
    caption: Entity<TextInput>,
    /// The emoji picker for the caption, as the composer's
    /// tray has: the preview replaces the composer, so its
    /// caption bar carries its own emoji button (fix336).
    emoji_picker: Entity<EmojiPicker>,
    emoji_open: bool,
    /// The quick replies saved in Settings, as they stood when the
    /// preview opened: a slash word in the caption lists them, as
    /// in the composer (fix600).
    quick_replies: Vec<QuickReply>,
    /// Which listed quick reply Enter uses.
    quick_lit: usize,
    as_document: bool,
    /// Send each picture separately instead of as one album
    /// (fix607); Album, the default, is `false`.
    separately: bool,
    /// The user chose to let the one photo or video be opened only once.
    view_once: bool,
    /// The selected photo, being edited.
    editing: Option<Entity<ImageEditor>>,
    /// The editor asked for the whole window (fix606): inside the
    /// chat pane there is no room to grow into, so expanded it is
    /// drawn over the window instead of in the pane.
    editing_expanded: bool,
    /// Why a file could not be added or sent, shown over the caption
    /// bar; the staged files stay, so the user can remove the one
    /// named and send the rest.
    problem: Option<SharedString>,
}

impl EventEmitter<PreviewSent> for SendPreview {}
impl EventEmitter<PreviewClosed> for SendPreview {}
impl EventEmitter<PreviewMinimized> for SendPreview {}
impl EventEmitter<PreviewDiscarded> for SendPreview {}
impl EventEmitter<PreviewCaptionLeft> for SendPreview {}
impl EventEmitter<PreviewChanged> for SendPreview {}

impl SendPreview {
    /// Shows `paths` before sending them, as documents when `as_document`,
    /// the first captioned `caption`.
    pub(crate) fn new(
        paths: Vec<PathBuf>,
        as_document: bool,
        caption: String,
        quick_replies: Vec<QuickReply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new("Add a caption", cx).wrapping().accepting_pasted_files());
        cx.subscribe(&input, |this, _, _: &Submitted, cx| this.send(cx))
            .detach();
        cx.observe(&input, |_, _, cx| {
            cx.emit(PreviewChanged);
            // The caption's quick-reply list follows what is typed.
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&input, window, |_, _, pasted: &FilesPasted, _, cx| {
            Self::add_pasted(pasted, cx);
        })
        .detach();
        let emoji_picker = cx.new(|_| EmojiPicker::new());
        cx.subscribe_in(
            &emoji_picker,
            window,
            |this, _, EmojiPicked(emoji), window, cx| {
                this.caption.update(cx, |input, cx| {
                    input.insert(emoji, window, cx);
                    window.focus(&input.focus_handle(cx), cx);
                });
            },
        )
        .detach();
        let mut preview = Self {
            files: Vec::new(),
            selected: 0,
            caption: input,
            emoji_picker,
            emoji_open: false,
            quick_replies,
            quick_lit: 0,
            as_document,
            separately: false,
            view_once: false,
            editing: None,
            editing_expanded: false,
            problem: None,
        };
        preview.add(paths, cx);
        if let Some(first) = preview.files.first_mut() {
            first.caption = caption;
        }
        preview.show_caption(window, cx);
        preview
    }

    /// Shows a kept photo draft again: `files` are path, caption and
    /// the name each was staged under, and how they were to go out.
    pub(crate) fn draft(
        files: Vec<(PathBuf, String, String)>,
        as_document: bool,
        view_once: bool,
        separately: bool,
        quick_replies: Vec<QuickReply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let caption = files
            .first()
            .map_or_else(String::new, |(_, caption, _)| caption.clone());
        let paths = files.iter().map(|(path, _, _)| path.clone()).collect();
        let mut preview = Self::new(paths, as_document, caption, quick_replies, window, cx);
        for (file, (_, caption, name)) in preview.files.iter_mut().zip(files) {
            file.caption = caption;
            file.name = name.into();
        }
        preview.view_once = view_once && preview.can_view_once();
        preview.separately = separately;
        preview.show_caption(window, cx);
        preview
    }

    /// The caption field, which takes the keyboard while the preview shows,
    /// or the editor while a photo is edited.
    pub(crate) fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match &self.editing {
            Some(editor) => editor.focus_handle(cx),
            None => self.caption.focus_handle(cx),
        }
    }

    /// Opens the selected photo in the editor.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(self.selected) else {
            return;
        };
        if kind_of(&file.path).0 != ContentKind::Photo {
            return;
        }
        let path = file.path.clone();
        self.keep_caption(cx);
        let editor = cx.new(|cx| ImageEditor::new(path, cx));
        cx.subscribe_in(&editor, window, |this, _, done: &EditDone, window, cx| {
            // An edited photo goes as a photo, even if the preview
            // was flipped to documents while the editor was open.
            this.set_as_document(false, cx);
            if let Some(file) = this.files.get_mut(this.selected) {
                // The edited copy is what shows and what sends: name,
                // kind and picture all follow the new file, nothing of
                // the original left mixed in.
                file.path.clone_from(&done.0);
                file.name = done
                    .0
                    .file_name()
                    .map_or_default(|name| name.to_string_lossy().into_owned().into());
                file.kind = ContentKind::Photo;
                file.still = None;
                file.size = std::fs::metadata(&done.0)
                    .ok()
                    .map(|metadata| metadata.len());
                // The edited copy's own size: the preview follows it,
                // not the original's shape.
                file.dimensions = image::image_dimensions(&done.0).ok();
            }
            this.close_editor(window, cx);
            cx.emit(PreviewChanged);
        })
        .detach();
        cx.subscribe_in(&editor, window, |this, _, _: &EditCancelled, window, cx| {
            this.close_editor(window, cx);
        })
        .detach();
        cx.subscribe_in(&editor, window, |this, _, expanded: &EditExpanded, _, cx| {
            this.editing_expanded = expanded.0;
            cx.notify();
        })
        .detach();
        self.editing_expanded = false;
        let focus = editor.focus_handle(cx);
        window.focus(&focus, cx);
        self.editing = Some(editor);
        cx.notify();
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.editing_expanded = false;
        let focus = self.caption.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Adds `paths`, skipping files already here and any past
    /// [`MOST_FILES`], and reads their sizes and video stills off the UI
    /// thread.
    pub(crate) fn add(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // Any file type is staged: photos, videos and sound as such,
        // everything else (an .eml, an archive, a file with no
        // extension) as a document. Only what is not a file at all —
        // a folder dropped here, a path already gone — is turned
        // away, and it is named rather than silently dropped.
        let turned_away: Vec<String> = paths
            .iter()
            .filter(|path| !path.is_file())
            .map(|path| {
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let staged: Vec<&Path> = self.files.iter().map(|file| file.path.as_path()).collect();
        let mut wanted_paths: Vec<&Path> = Vec::new();
        for path in &paths {
            if path.is_file()
                && !staged.contains(&path.as_path())
                && !wanted_paths.contains(&path.as_path())
            {
                wanted_paths.push(path);
            }
        }
        let wanted = wanted_paths.len();
        let fresh = admitted(&staged, paths);
        let over_limit = self.files.len() + wanted > MOST_FILES && fresh.len() < wanted;
        if let Some(name) = turned_away.first() {
            self.problem =
                Some(fill(cx.tr("Folders cannot be sent: {name}"), &[("name", name)]).into());
        } else if over_limit {
            self.problem = Some(
                fill(
                    cx.tr("Only {count} files can be sent at once"),
                    &[("count", &MOST_FILES.to_string())],
                )
                .into(),
            );
        } else if !fresh.is_empty() {
            self.problem = None;
        }
        if fresh.is_empty() {
            cx.notify();
            return;
        }
        for path in &fresh {
            let kind = if self.as_document {
                ContentKind::Document
            } else {
                kind_of(path).0
            };
            self.files.push(Staged {
                name: path
                    .file_name()
                    .map_or_default(|name| name.to_string_lossy().into_owned().into()),
                path: path.clone(),
                kind,
                caption: String::new(),
                size: None,
                dimensions: None,
                still: None,
            });
        }
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    fresh
                        .into_iter()
                        .map(|path| {
                            // Read as media even while staged as
                            // documents: the quality choice (fix603)
                            // can flip back, and the picture must
                            // be there to show then.
                            let details = read_details(&path, false);
                            (path, details)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                for (path, (size, dimensions, still)) in read {
                    if let Some(file) = this.files.iter_mut().find(|file| file.path == path) {
                        file.size = size;
                        file.dimensions = dimensions;
                        file.still = still;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.emit(PreviewChanged);
        cx.notify();
    }

    /// Adds pasted files, writing pasted pictures to files first.
    fn add_pasted(pasted: &FilesPasted, cx: &mut Context<Self>) {
        let mut paths = pasted.paths.clone();
        let images = pasted.images.clone();
        cx.spawn(async move |this, cx| {
            let written = cx
                .background_spawn(async move { write_pasted(&images) })
                .await;
            paths.extend(written);
            let _ = this.update(cx, |this, cx| this.add(paths, cx));
        })
        .detach();
    }

    /// Asks for more files to send.
    fn add_more(cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(cx.tr("Add").into()),
        });
        cx.spawn(async move |this, cx| match picking.await {
            Ok(Ok(Some(paths))) => {
                let _ = this.update(cx, |this, cx| this.add(paths, cx));
            }
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(error)) => tracing::warn!(%error, "could not ask for files"),
        })
        .detach();
    }

    /// Sends what is staged as documents, or as media, from now on:
    /// picking Document or Photos & videos again while the preview is
    /// open changes how everything staged goes out, not only the
    /// files just picked.
    pub(crate) fn set_as_document(&mut self, as_document: bool, cx: &mut Context<Self>) {
        if self.as_document == as_document {
            return;
        }
        self.as_document = as_document;
        if as_document {
            self.view_once = false;
        }
        for file in &mut self.files {
            file.kind = if as_document {
                ContentKind::Document
            } else {
                kind_of(&file.path).0
            };
            // The picture's size and a video's still stay read:
            // the document card does not draw them, and flipping
            // back to Compressed (fix603) shows the picture again
            // at once instead of a card with nothing to draw.
        }
        cx.emit(PreviewChanged);
        cx.notify();
    }

    /// Album or Separately (fix607), from the row over the
    /// caption bar. The draft follows, as with the quality.
    pub(crate) fn set_separately(&mut self, separately: bool, cx: &mut Context<Self>) {
        if self.separately == separately {
            return;
        }
        self.separately = separately;
        cx.emit(PreviewChanged);
        cx.notify();
    }

    /// Whether Album/Separately is a choice here: at least two
    /// photos or videos going as media, not documents.
    pub(crate) fn can_album(&self) -> bool {
        !self.as_document
            && self
                .files
                .iter()
                .filter(|file| {
                    matches!(
                        kind_of(&file.path).0,
                        ContentKind::Photo | ContentKind::Video
                    )
                })
                .count()
                >= 2
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.emoji_open = false;
        if index == self.selected || index >= self.files.len() {
            return;
        }
        self.keep_caption(cx);
        self.selected = index;
        self.show_caption(window, cx);
        cx.notify();
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.files.len() {
            return;
        }
        self.keep_caption(cx);
        self.problem = None;
        let removed = self.files.remove(index);
        if !removed.caption.trim().is_empty() {
            cx.emit(PreviewCaptionLeft(removed.caption));
        }
        if self.files.is_empty() {
            cx.emit(PreviewDiscarded);
            return;
        }
        cx.emit(PreviewChanged);
        if self.selected >= index && self.selected > 0 {
            self.selected -= 1;
        }
        self.show_caption(window, cx);
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        self.emoji_open = false;
        // Checked here, while the files are still staged: an empty
        // file, one past WhatsApp's 2 GB ceiling or one that has gone
        // since it was staged is named and kept in the preview to
        // remove, instead of closing the preview and failing after.
        for file in &self.files {
            let problem = match std::fs::metadata(&file.path) {
                Err(_) => Some(fill(
                    cx.tr("{name} could not be read and cannot be sent. Remove it to send the rest."),
                    &[("name", file.name.as_ref())],
                )),
                Ok(metadata) if metadata.len() == 0 => Some(fill(
                    cx.tr("{name} is empty and cannot be sent. Remove it to send the rest."),
                    &[("name", file.name.as_ref())],
                )),
                Ok(metadata) if metadata.len() > MAX_FILE_BYTES => Some(fill(
                    cx.tr("{name} is larger than 2 GB and cannot be sent. Remove it to send the rest."),
                    &[("name", file.name.as_ref())],
                )),
                Ok(_) => None,
            };
            if let Some(problem) = problem {
                self.problem = Some(problem.into());
                cx.notify();
                return;
            }
        }
        self.problem = None;
        self.keep_caption(cx);
        let separately = self.separately && self.can_album();
        // Documents keep every caption: grouping is for an
        // album of pictures only.
        let grouped = self.can_album() && !self.separately;
        let captions = grouped_captions(
            self.files
                .iter()
                .map(|file| {
                    let caption = file.caption.trim();
                    (!caption.is_empty()).then(|| caption.to_owned())
                })
                .collect(),
            &self
                .files
                .iter()
                .map(|file| {
                    matches!(
                        kind_of(&file.path).0,
                        ContentKind::Photo | ContentKind::Video
                    )
                })
                .collect::<Vec<_>>(),
            !grouped,
        );
        let files = self
            .files
            .iter()
            .map(|file| file.path.clone())
            .zip(captions)
            .collect();
        let send_as = if self.as_document {
            SendAs::Document
        } else if self.view_once && self.can_view_once() {
            SendAs::ViewOnce
        } else {
            SendAs::Media
        };
        cx.emit(PreviewSent {
            files,
            send_as,
            separately,
        });
    }

    /// What is staged now, captions and all, for the draft kept
    /// automatically; `None` when nothing is staged.
    pub(crate) fn snapshot(&mut self, cx: &Context<Self>) -> Option<PreviewDrafted> {
        self.keep_caption(cx);
        if self.files.is_empty() {
            return None;
        }
        Some(PreviewDrafted {
            files: self
                .files
                .iter()
                .map(|file| (file.path.clone(), file.caption.clone()))
                .collect(),
            as_document: self.as_document,
            view_once: self.view_once && self.can_view_once(),
            separately: self.separately,
        })
    }

    /// Collapses the preview to the Photo draft bar: the caption
    /// being typed is kept first, so nothing staged is lost.
    fn minimize(&mut self, cx: &mut Context<Self>) {
        self.emoji_open = false;
        self.keep_caption(cx);
        cx.emit(PreviewMinimized);
    }

    /// What the Photo draft bar says of what is staged while the
    /// preview is minimized: the first file's caption, else its
    /// name, with how many files wait when more than one does —
    /// the same words a kept draft's bar uses. `None` when nothing
    /// is staged.
    pub(crate) fn draft_label(&self) -> Option<String> {
        let first = self.files.first()?;
        let caption = first.caption.trim();
        let label = if caption.is_empty() {
            first.name.to_string()
        } else {
            caption.to_owned()
        };
        Some(if self.files.len() > 1 {
            format!("{label} · {}", self.files.len())
        } else {
            label
        })
    }

    /// Throws the staged files away, draft and all.
    fn discard(&mut self, cx: &mut Context<Self>) {
        self.emoji_open = false;
        cx.emit(PreviewDiscarded);
    }

    /// Points the staged files at their copies in the draft's folder,
    /// once the draft is kept, so later saves update it in place
    /// instead of copying the originals again.
    pub(crate) fn adopt(&mut self, paths: Vec<PathBuf>) {
        if paths.len() != self.files.len() {
            return;
        }
        for (file, path) in self.files.iter_mut().zip(paths) {
            file.path = path;
        }
    }

    /// Whether what is about to go can be sent to be opened only once: a
    /// single photo or video, as on the phone.
    fn can_view_once(&self) -> bool {
        matches!(
            self.files.as_slice(),
            [file] if matches!(file.kind, ContentKind::Photo | ContentKind::Video)
        )
    }

    fn toggle_view_once(&mut self, cx: &mut Context<Self>) {
        self.view_once = !self.view_once;
        cx.emit(PreviewChanged);
        cx.notify();
    }

    /// The quick replies the caption's text calls up, as in the
    /// composer: those whose word starts with what follows a
    /// leading slash, before any space.
    fn quick_matches(&self, cx: &gpui::App) -> Vec<QuickReply> {
        matching(&self.quick_replies, self.caption.read(cx).text())
    }

    /// Puts quick reply `reply`'s text in the caption in place of
    /// the slash and word.
    fn use_quick_reply(
        &mut self,
        reply: &QuickReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = reply.text.clone();
        self.caption.update(cx, |caption, cx| {
            caption.clear(window, cx);
            caption.insert(&text, window, cx);
        });
        self.quick_lit = 0;
        self.emoji_open = false;
        window.focus(&self.caption.focus_handle(cx), cx);
        cx.notify();
    }

    /// Arrows while quick replies are listed over the caption.
    fn step_quick(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.quick_matches(cx).len().min(6);
        if count == 0 {
            return;
        }
        let lit = self.quick_lit.min(count - 1);
        self.quick_lit = match down {
            true if lit + 1 < count => lit + 1,
            true => 0,
            false => lit.checked_sub(1).unwrap_or(count - 1),
        };
        cx.stop_propagation();
        cx.notify();
    }

    /// Enter or Tab while quick replies are listed: use the lit
    /// one instead of sending the files.
    fn pick_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.quick_matches(cx);
        let Some(reply) = matches.get(self.quick_lit.min(matches.len().saturating_sub(1))) else {
            return;
        };
        let reply = reply.clone();
        self.use_quick_reply(&reply, window, cx);
        cx.stop_propagation();
    }

    /// Keeps what the caption field says as the selected file's caption.
    fn keep_caption(&mut self, cx: &Context<Self>) {
        let text = self.caption.read(cx).text().to_owned();
        if let Some(file) = self.files.get_mut(self.selected) {
            file.caption = text;
        }
    }

    /// Puts the selected file's caption in the caption field.
    fn show_caption(&self, window: &mut Window, cx: &mut Context<Self>) {
        let caption = self
            .files
            .get(self.selected)
            .map_or_default(|file| file.caption.clone());
        self.caption.update(cx, |input, cx| {
            input.clear(window, cx);
            input.insert(&caption, window, cx);
        });
    }
}

/// Captions as they go out (fix607). Album, the default: every
/// caption typed on a photo or video joins, in order, on the
/// last one, and the rest go bare — a caption on an earlier
/// picture would end the album run there, splitting what the
/// user asked to send as one. Separately, or fewer than two
/// pictures, every caption stays on its own file. Files that
/// are not photos or videos keep theirs either way.
fn grouped_captions(
    mut captions: Vec<Option<String>>,
    picture: &[bool],
    separately: bool,
) -> Vec<Option<String>> {
    let pictures: Vec<usize> = picture
        .iter()
        .enumerate()
        .filter(|(_, is)| **is)
        .map(|(index, _)| index)
        .collect();
    if separately || pictures.len() < 2 {
        return captions;
    }
    let joined: Vec<String> = pictures
        .iter()
        .filter_map(|index| captions[*index].take())
        .collect();
    if let Some(last) = pictures.last()
        && !joined.is_empty()
    {
        captions[*last] = Some(joined.join("\n"));
    }
    captions
}

/// The composer text after a removed file's caption is left in it:
/// the caption alone when the composer is empty, else under what is
/// already there, one newline between unless one already stands.
pub(crate) fn caption_left(existing: &str, caption: &str) -> String {
    if existing.is_empty() {
        caption.to_owned()
    } else if existing.ends_with('\n') || caption.starts_with('\n') {
        format!("{existing}{caption}")
    } else {
        format!("{existing}\n{caption}")
    }
}

/// Which of `paths` join the `staged` files: files not staged yet, as
/// many as fit under [`MOST_FILES`]. Folders cannot be sent.
fn admitted(staged: &[&Path], paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut fresh: Vec<PathBuf> = Vec::new();
    for path in paths {
        if staged.len() + fresh.len() >= MOST_FILES {
            break;
        }
        if path.is_file() && !staged.contains(&path.as_path()) && !fresh.contains(&path) {
            fresh.push(path);
        }
    }
    fresh
}

/// A file's size, a photo's own dimensions and, for a video, its
/// picture. Blocks while it decodes.
fn read_details(
    path: &Path,
    as_document: bool,
) -> (Option<u64>, Option<(u32, u32)>, Option<Arc<Image>>) {
    let size = std::fs::metadata(path).ok().map(|metadata| metadata.len());
    let dimensions = (!as_document && kind_of(path).0 == ContentKind::Photo)
        .then(|| image::image_dimensions(path).ok())
        .flatten();
    let still = (!as_document && kind_of(path).0 == ContentKind::Video)
        .then(|| natizap_playback::still_jpeg(path, STILL_WIDTH))
        .and_then(|still| {
            still
                .inspect_err(|error| tracing::debug!(%error, "no still for a video to send"))
                .ok()
        })
        .map(|jpeg| Arc::new(Image::from_bytes(ImageFormat::Jpeg, jpeg)));
    (size, dimensions, still)
}

/// The room a picture of `dimensions` takes inside `bounds`: as large
/// as fits, at the picture's own aspect, never stretched to fill the
/// box and never past it. No dimensions known, the whole box.
pub(crate) fn fitted(dimensions: Option<(u32, u32)>, bounds: (f32, f32)) -> (f32, f32) {
    let Some((width, height)) = dimensions.filter(|(width, height)| *width > 0 && *height > 0)
    else {
        return bounds;
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "picture sizes fit in an f32 exactly enough to draw"
    )]
    let aspect = width as f32 / height as f32;
    let (room_w, room_h) = bounds;
    if room_w / room_h > aspect {
        (room_h * aspect, room_h)
    } else {
        (room_w, room_w / aspect)
    }
}

/// Longest side a pasted picture keeps; a screenshot wider than this is
/// scaled down, as the phone does with photos it sends.
const PASTED_SIDE: u32 = 2560;

/// Writes pasted pictures, which have no file, to files of their own. A
/// screenshot arrives as a huge BMP, which WhatsApp would send as a
/// document with no preview, so anything that is not already a photo
/// format (or is larger than [`PASTED_SIDE`]) is re-encoded as PNG and
/// goes out as a photo with a preview. A GIF keeps its animation.
pub(crate) fn write_pasted(images: &[Image]) -> Vec<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    images
        .iter()
        .filter_map(|image| {
            let (extension, bytes) = pasted_file(image);
            // Two pastes in the same second must not take one another's
            // file: the preview would skip the second as already staged.
            let mut path =
                std::env::temp_dir().join(format!("yayachats-pasted-{stamp}.{extension}"));
            let mut suffix = 2;
            while path.exists() {
                path = std::env::temp_dir()
                    .join(format!("yayachats-pasted-{stamp}-{suffix}.{extension}"));
                suffix += 1;
            }
            match std::fs::write(&path, &bytes) {
                Ok(()) => Some(path),
                Err(error) => {
                    tracing::warn!(%error, "could not keep a pasted picture");
                    None
                }
            }
        })
        .collect()
}

/// A pasted picture as a file to send: its extension and bytes, PNG
/// unless it already is a reasonably sized photo or an animated GIF.
/// One that cannot be decoded keeps its own bytes and format.
fn pasted_file(image: &Image) -> (&'static str, Vec<u8>) {
    let own = match image.format() {
        ImageFormat::Png => Some("png"),
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Webp => Some("webp"),
        ImageFormat::Gif => Some("gif"),
        _ => None,
    };
    let decoded = image::load_from_memory(image.bytes());
    match decoded {
        Ok(picture) => {
            let (width, height) = (picture.width(), picture.height());
            if let Some(extension) = own
                && (extension == "gif" || (width <= PASTED_SIDE && height <= PASTED_SIDE))
            {
                return (extension, image.bytes().to_vec());
            }
            let picture = if width > PASTED_SIDE || height > PASTED_SIDE {
                picture.thumbnail(PASTED_SIDE, PASTED_SIDE)
            } else {
                picture
            };
            let mut png = std::io::Cursor::new(Vec::new());
            match picture.write_to(&mut png, image::ImageFormat::Png) {
                Ok(()) => ("png", png.into_inner()),
                Err(error) => {
                    tracing::warn!(%error, "could not turn a pasted picture into a PNG");
                    own.map_or(("bin", image.bytes().to_vec()), |extension| {
                        (extension, image.bytes().to_vec())
                    })
                }
            }
        }
        Err(error) => {
            tracing::warn!(%error, "could not read a pasted picture");
            let extension = match image.format() {
                ImageFormat::Bmp => "bmp",
                ImageFormat::Tiff => "tiff",
                ImageFormat::Svg => "svg",
                ImageFormat::Ico => "ico",
                ImageFormat::Pnm => "pnm",
                _ => own.unwrap_or("bin"),
            };
            (extension, image.bytes().to_vec())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{MOST_FILES, admitted, caption_left, fitted, grouped_captions};

    /// A folder of its own for one test, removed when dropped.
    struct Folder(PathBuf);

    impl Folder {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Real files, since folders and missing paths are turned away.
    fn files(count: usize) -> std::io::Result<(Folder, Vec<PathBuf>)> {
        let dir = std::env::temp_dir().join(format!(
            "natizap-send-preview-{}-{count}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)?;
        let mut paths = Vec::new();
        for index in 0..count {
            let path = dir.join(format!("photo-{index}.jpg"));
            std::fs::write(&path, b"jpeg")?;
            paths.push(path);
        }
        Ok((Folder(dir), paths))
    }

    #[test]
    fn skips_files_already_staged_or_given_twice() -> std::io::Result<()> {
        let (_dir, paths) = files(2)?;
        let staged: Vec<&Path> = vec![paths[0].as_path()];
        let given = vec![paths[0].clone(), paths[1].clone(), paths[1].clone()];
        assert_eq!(admitted(&staged, given), vec![paths[1].clone()]);
        Ok(())
    }

    #[test]
    fn a_removed_files_caption_is_left_in_the_composer() {
        // Empty composer: the caption is the text, exactly as typed.
        assert_eq!(caption_left("", "fuel request"), "fuel request");
        // Text already there (typed while minimized, say): the
        // caption joins under it, nothing overwritten.
        assert_eq!(
            caption_left("see this", "fuel request"),
            "see this\nfuel request"
        );
        // A newline already standing is not doubled.
        assert_eq!(caption_left("see this\n", "fuel"), "see this\nfuel");
        assert_eq!(caption_left("see this", "\nfuel"), "see this\nfuel");
    }

    #[test]
    fn stops_at_the_most_files_sent_at_once() -> std::io::Result<()> {
        let (_dir, paths) = files(MOST_FILES + 5)?;
        assert_eq!(admitted(&[], paths).len(), MOST_FILES);
        Ok(())
    }

    #[test]
    fn a_preview_keeps_the_pictures_aspect_inside_its_box() {
        // A wide edited photo in the preview box: full width, its own
        // height, no stretch to the box's shape.
        assert_eq!(fitted(Some((1600, 900)), (640.0, 420.0)), (640.0, 360.0));
        // A tall one: full height, narrower than the box.
        assert_eq!(fitted(Some((900, 1600)), (640.0, 420.0)), (236.25, 420.0));
        // Unknown or empty dimensions take the whole box, as before.
        assert_eq!(fitted(None, (640.0, 420.0)), (640.0, 420.0));
        assert_eq!(fitted(Some((0, 900)), (640.0, 420.0)), (640.0, 420.0));
    }

    #[test]
    fn an_album_carries_every_caption_on_its_last_picture() {
        let captions = vec![
            Some("first".to_owned()),
            None,
            Some("third".to_owned()),
            Some("doc".to_owned()),
        ];
        // Album: picture captions join on the last picture; the
        // document keeps its own.
        assert_eq!(
            grouped_captions(captions.clone(), &[true, true, true, false], false),
            vec![
                None,
                None,
                Some("first\nthird".to_owned()),
                Some("doc".to_owned())
            ]
        );
        // Separately: nothing moves.
        assert_eq!(
            grouped_captions(captions.clone(), &[true, true, true, false], true),
            captions
        );
        // One picture is no album: its caption stays.
        assert_eq!(
            grouped_captions(vec![Some("only".to_owned())], &[true], false),
            vec![Some("only".to_owned())]
        );
    }

    #[test]
    fn turns_away_folders_and_missing_files() -> std::io::Result<()> {
        let (dir, mut paths) = files(1)?;
        paths.push(dir.path().to_owned());
        paths.push(dir.path().join("gone.jpg"));
        assert_eq!(admitted(&[], paths).len(), 1);
        Ok(())
    }
}

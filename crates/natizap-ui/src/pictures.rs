//! Pictures drawn from files, decoded at the size they are drawn at and let
//! go once off screen. Left to itself, GPUI decodes every picture whole and
//! keeps it for the rest of the run: a chat's photos alone grew natizap by
//! hundreds of megabytes, a 1200×1600 photo taking 7.7 MB to fill a bubble
//! a few hundred pixels wide.
//!
//! What is on screen is what the last frame drew: natizap caches no view,
//! so every frame loads every picture it shows. Right after each frame,
//! every size lets go of the pictures the frame did not draw, the longest
//! unseen first, until what is left fits its budget. Trimming only when a
//! size draws again kept a chat's animated sticker, tens of megabytes of
//! frames, until another sticker came on screen.
//!
//! Wrap what draws pictures in [`pictures`] with the [`PictureSize`] they
//! are drawn at; `img` inside it then goes through the matching cache.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyImageCache, App, AppContext as _, Entity, EntityId, Global, ImageCache, ImageCacheError,
    ImageCacheProvider, RenderImage, Resource, Task, WeakEntity, Window, WindowId, hash,
};
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, Frame, ImageFormat, RgbaImage};
use smallvec::{SmallVec, smallvec};

/// How big pictures are drawn, which sets how big they are decoded and
/// how much of them is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureSize {
    /// Avatars: a few dozen pixels.
    Avatar,
    /// Stickers, in a bubble or the picker.
    Sticker,
    /// Photos in the chat, in grids and in panels.
    Inline,
    /// One picture over the window: the carousel, a status, a profile
    /// photo opened.
    Full,
    /// Viewer filmstrip tiles: a few dozen pixels, hundreds of them.
    Tile,
    /// One rendered PDF page, kept sharp at zoom.
    Page,
}

impl PictureSize {
    /// The longest side a picture is decoded at: twice the most it is
    /// drawn at, for sharp pictures on a high-density screen.
    fn side(self) -> u32 {
        match self {
            Self::Avatar => 128,
            Self::Sticker => 256,
            Self::Inline => 768,
            Self::Full => 1600,
            Self::Tile => 128,
            Self::Page => 3600,
        }
    }

    /// How much decoded pixels the cache keeps, those on screen included:
    /// enough to go back to the last chat or photo without decoding again.
    /// Each picture also takes as much again on the GPU.
    fn budget(self) -> usize {
        const MB: usize = 1 << 20;
        match self {
            // An avatar decodes at 128px, 64 KB of pixels: 1 MB held
            // only sixteen, so any list longer than a screenful
            // evicted the rows above and scrolling back re-decoded
            // them, the row blank for a moment. 8 MB holds about
            // 128 avatars, a long chat list and the groups in it.
            Self::Avatar => 8 * MB,
            Self::Sticker => 2 * MB,
            Self::Inline => 3 * MB,
            // The photo showing and the one each side of it, preloaded
            // so stepping to a neighbour is instant: three decoded
            // photos at the size they are drawn.
            Self::Full => 10 * MB,
            Self::Tile => MB,
            // The page showing and the last one at another zoom.
            Self::Page => 24 * MB,
        }
    }

    /// Pictures of this size decoding at once (fix420): the
    /// viewer's current photo decodes alone, so neighbours and
    /// the strip never share its CPU or hold their full-size
    /// pixels beside it; the next photo follows once it lands.
    /// PDF pages decode three at once (fix528): the reader
    /// stacks the showing page with three either side, and
    /// one-at-a-time left the stack blank while each waited.
    fn decoding_at_once(self) -> usize {
        match self {
            Self::Full => 1,
            Self::Page => 3,
            _ => DECODING_AT_ONCE,
        }
    }

    /// Decoded pictures kept at most, whatever the byte budget
    /// says (fix420): the viewer's current, next and previous,
    /// so stepping back and forth is instant but a long walk
    /// through a chat does not accumulate full-size photos
    /// behind the budget trim's on-screen exemption.
    /// PDF pages keep nine (fix528): the reader draws up to
    /// seven stacked pages at once, and keeping only two made
    /// the trim evict pages still on screen every frame, so
    /// the showing page re-decoded and flashed blank about
    /// once a second.
    fn kept_at_most(self) -> Option<usize> {
        match self {
            Self::Full => Some(3),
            Self::Page => Some(9),
            _ => None,
        }
    }
}

/// Draws the `img` elements inside it through the cache for pictures of
/// `size`.
#[must_use]
pub fn pictures(size: PictureSize) -> gpui::ImageCacheElement {
    gpui::image_cache(Provider(size))
}

/// How many preloaded-but-undrawn pictures one size keeps: what
/// shows and the next one (or the one hovered and the one before
/// it). Hovering across a chat of photos must not queue a decode
/// for every one passed over, nor hold them all: the oldest
/// undrawn preload is let go, decoding or decoded. The byte
/// budget above still caps what is held in all.
const PRELOADED_KEPT: usize = 2;

/// Pictures one size decodes at once. Decoding reads the whole
/// original before shrinking it, so every picture a frame drew
/// decoding in parallel held its full-size pixels at once: a
/// screenful of phone photos was hundreds of megabytes of
/// transient RAM and a CPU spike, however small the cache
/// budget they landed in. The rest wait their turn, still
/// counted as held so drawing them again queues nothing twice.
const DECODING_AT_ONCE: usize = 3;

/// How long a preloaded-but-undrawn picture is kept: long enough
/// to hover, read the caption and click, where the ordinary idle
/// trim (ten seconds) dropped it before the click it was decoded
/// for. Still bounded: at most [`PRELOADED_KEPT`] of them, inside
/// the size's budget, and the viewer closing releases Full/Tile.
const PRELOADED_IDLE: Duration = Duration::from_secs(60);

/// Decodes the picture at `path` into the cache for `size` before it is
/// drawn, so drawing it later is instant: hovering a photo, the
/// click's double-click wait and the carousel each preload what
/// opens next. Already held or decoding, it only counts as used
/// now, so the trim lets older pictures go first. Returns whether
/// it is already decoded and drawing it would be instant.
pub fn preload_picture(size: PictureSize, path: std::path::PathBuf, cx: &mut App) -> bool {
    if !cx.has_global::<Caches>() {
        let caches = Caches::new(cx);
        cx.set_global(caches);
    }
    let cache = cx.global::<Caches>().of(size);
    cache.update(cx, |pictures, cx| {
        pictures.preload(&Resource::from(path), cx)
    })
}

/// Whether the picture at `path` is already decoded in the cache
/// for `size`, so drawing it now shows it sharp at once. Starts
/// no decode: the viewer logs this at open to tell a preloaded
/// open from one that still waits on decoding.
pub fn picture_ready(size: PictureSize, path: &std::path::Path, cx: &App) -> bool {
    cx.has_global::<Caches>()
        && cx
            .global::<Caches>()
            .of(size)
            .read(cx)
            .ready(&Resource::from(path.to_owned()))
}

/// Lets go of every picture of `size` now, decoded or decoding: the
/// viewer closing calls this, so its full-size photos do not sit in
/// the cache (and on the GPU) until the budget trim happens to run.
pub fn release_pictures(size: PictureSize, cx: &mut App) {
    if !cx.has_global::<Caches>() {
        return;
    }
    let cache = cx.global::<Caches>().of(size);
    cache.update(cx, |pictures, cx| pictures.release(cx));
}

struct Provider(PictureSize);

impl ImageCacheProvider for Provider {
    fn provide(&mut self, _: &mut Window, cx: &mut App) -> AnyImageCache {
        if !cx.has_global::<Caches>() {
            let caches = Caches::new(cx);
            cx.set_global(caches);
        }
        cx.global::<Caches>().of(self.0).into()
    }
}

/// One cache per size, made on first use, and the frames they share.
struct Caches(HashMap<PictureSize, Entity<Pictures>>);

impl Global for Caches {}

impl Caches {
    fn new(cx: &mut App) -> Self {
        let sizes = [
            PictureSize::Avatar,
            PictureSize::Sticker,
            PictureSize::Inline,
            PictureSize::Full,
            PictureSize::Tile,
            PictureSize::Page,
        ];
        let frames = cx.new(|cx| Frames {
            this: cx.weak_entity(),
            drawn: HashMap::new(),
            caches: Vec::new(),
        });
        let caches: HashMap<_, _> = sizes
            .into_iter()
            .map(|size| {
                let frames = frames.clone();
                (
                    size,
                    cx.new(|cx| Pictures::new(size, frames, cx.weak_entity())),
                )
            })
            .collect();
        let weak = caches.values().map(Entity::downgrade).collect();
        frames.update(cx, |frames, _| frames.caches = weak);
        // Once a minute, let idle pictures go: an idle window draws
        // no frames, so the after-frame trim alone never runs then.
        let idle_frames = frames.downgrade();
        cx.spawn(async move |cx| {
            let mut tick = 0_u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
                tick += 1;
                let alive = idle_frames
                    .update(cx, |frames, cx| {
                        let mut held = 0_usize;
                        let mut freed = 0_usize;
                        for cache in &frames.caches {
                            let _ = cache.update(cx, |pictures, cx| {
                                freed += pictures.trim_idle(&frames.drawn, cx);
                                held += pictures.bytes;
                            });
                        }
                        // Freed heap pages sit in the process until the
                        // allocator hands them back; on Windows nothing
                        // did, so Task Manager kept the high-water mark
                        // (300-500 MB) long after viewer/OCR closed.
                        // Every minute, not every five: OCR/viewer
                        // pages freed between ticks sat in the
                        // allocator, so the number stayed at the
                        // high-water mark through the whole test.
                        if freed >= 1 << 20 || tick % 3 == 0 {
                            trim_process_memory();
                        }
                        if tick % 3 == 0 {
                            let (private_mb, working_mb) = process_memory_mb();
                            let (models_loaded, ocr_mb) = natizap_ocr::ocr_state();
                            tracing::info!(
                                private_mb,
                                working_mb,
                                pictures_mb = held >> 20,
                                freed_mb = freed >> 20,
                                models_loaded,
                                ocr_mb,
                                "memory held"
                            );
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
        Self(caches)
    }

    #[expect(
        clippy::expect_used,
        reason = "every size gets its cache when the caches are made"
    )]
    fn of(&self, size: PictureSize) -> Entity<Pictures> {
        self.0.get(&size).cloned().expect("a cache for every size")
    }
}

/// The frames windows draw, numbered, so the caches know what is on
/// screen; once a frame is drawn, every cache trims.
struct Frames {
    this: WeakEntity<Self>,
    /// The frame each window is drawing, or last drew.
    drawn: HashMap<WindowId, Drawing>,
    caches: Vec<WeakEntity<Pictures>>,
}

#[derive(Default)]
struct Drawing {
    number: u64,
    /// Being drawn: the trim after it is already asked for.
    drawing: bool,
}

impl Frames {
    /// Notes that `window` is drawing a frame, asking for a trim once it is
    /// drawn, and returns the frame's number.
    fn frame(&mut self, window: &mut Window) -> (WindowId, u64) {
        let id = window.window_handle().window_id();
        let frame = self.drawn.entry(id).or_default();
        if !frame.drawing {
            frame.drawing = true;
            frame.number += 1;
            let this = self.this.clone();
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |frames, cx| frames.done(id, window, cx));
            });
        }
        (id, frame.number)
    }

    /// `window`'s frame is drawn: what it did not draw may go.
    fn done(&mut self, id: WindowId, window: &mut Window, cx: &mut App) {
        if let Some(frame) = self.drawn.get_mut(&id) {
            frame.drawing = false;
        }
        let open: HashSet<WindowId> = cx
            .windows()
            .iter()
            .map(gpui::AnyWindowHandle::window_id)
            .collect();
        self.drawn.retain(|id, _| open.contains(id));
        for cache in &self.caches {
            let _ = cache.update(cx, |pictures, cx| pictures.trim(&self.drawn, window, cx));
        }
    }
}

/// The pictures of one size: decoded, decoding, or failed.
struct Pictures {
    size: PictureSize,
    frames: Entity<Frames>,
    this: WeakEntity<Self>,
    held: HashMap<u64, Held>,
    /// Keys waiting for a decode slot, oldest first.
    queued: VecDeque<u64>,
    /// Decodes running now, at most [`DECODING_AT_ONCE`].
    decoding: usize,
    /// The decoded pixels held, in bytes.
    bytes: usize,
    /// Counts preloads, so the oldest undrawn one goes first.
    preload_seq: u64,
}

struct Held {
    state: State,
    used: Instant,
    /// Preloaded ahead of drawing, by preload order; cleared
    /// once drawn, when the frame trim protects it instead.
    preloaded: Option<u64>,
    /// The last frame of each window that drew it.
    drawn: SmallVec<[(WindowId, u64); 1]>,
}

enum State {
    /// Waiting for a decode slot ([`DECODING_AT_ONCE`]); the
    /// views drawing it are redrawn once it is ready.
    Queued {
        waiting: Vec<EntityId>,
        resource: Resource,
    },
    /// Decoding; the views drawing it are redrawn once it is ready.
    Decoding {
        waiting: Vec<EntityId>,
        _task: Task<()>,
    },
    Done(Result<Arc<RenderImage>, ImageCacheError>),
}

impl Pictures {
    fn new(size: PictureSize, frames: Entity<Frames>, this: WeakEntity<Self>) -> Self {
        Self {
            size,
            frames,
            this,
            held: HashMap::new(),
            queued: VecDeque::new(),
            decoding: 0,
            bytes: 0,
            preload_seq: 0,
        }
    }

    /// Whether the last frame of a window still open drew `held`.
    fn on_screen(held: &Held, drawn: &HashMap<WindowId, Drawing>) -> bool {
        held.drawn.iter().any(|(window, number)| {
            drawn
                .get(window)
                .is_some_and(|frame| frame.number == *number)
        })
    }

    fn decode(&self, key: u64, resource: &Resource, cx: &mut App) -> Task<()> {
        let side = self.size.side();
        let started = Instant::now();
        // Reading and decoding in the one background task: two
        // tasks (read, then a hop to decode) added a scheduling
        // round-trip to every picture that was not preloaded.
        let decoded = match resource {
            Resource::Path(path) => {
                let path = path.clone();
                cx.background_spawn(async move {
                    let bytes = std::fs::read(path.as_ref()).map_err(ImageCacheError::from)?;
                    decode(&bytes, side)
                })
            }
            Resource::Embedded(path) => {
                let found = cx.asset_source().load(path).ok().flatten();
                match found {
                    Some(bytes) => {
                        let bytes = bytes.to_vec();
                        cx.background_spawn(async move { decode(&bytes, side) })
                    }
                    None => Task::ready(Err(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "no such embedded picture",
                    )
                    .into())),
                }
            }
            Resource::Uri(_) => Task::ready(Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "pictures are read from this computer only",
            )
            .into())),
        };
        let this = self.this.clone();
        cx.spawn(async move |cx| {
            let decoded = decoded.await;
            let _ = this.update(cx, |pictures, cx| {
                pictures.finish(key, decoded, started, cx)
            });
        })
    }

    /// Whether `resource` is decoded and ready to draw sharp.
    fn ready(&self, resource: &Resource) -> bool {
        matches!(
            self.held.get(&hash(resource)).map(|held| &held.state),
            Some(State::Done(Ok(_)))
        )
    }

    /// Starts decoding `resource` without drawing it, or counts it as
    /// used now when it is already held. Returns whether it is
    /// already decoded. Undrawn preloads past [`PRELOADED_KEPT`]
    /// are let go, oldest first, so hovering across many photos
    /// holds (and finishes decoding) only the last few.
    fn preload(&mut self, resource: &Resource, cx: &mut App) -> bool {
        let key = hash(resource);
        self.preload_seq += 1;
        let seq = self.preload_seq;
        if let Some(held) = self.held.get_mut(&key) {
            held.used = Instant::now();
            held.preloaded = Some(seq);
            let ready = matches!(held.state, State::Done(Ok(_)));
            self.evict_preloaded(cx);
            return ready;
        }
        self.held.insert(
            key,
            Held {
                state: State::Queued {
                    waiting: Vec::new(),
                    resource: resource.clone(),
                },
                used: Instant::now(),
                preloaded: Some(seq),
                drawn: SmallVec::new(),
            },
        );
        self.queued.push_back(key);
        self.evict_preloaded(cx);
        self.start_queued(cx);
        false
    }

    /// Lets go of undrawn preloads past [`PRELOADED_KEPT`], oldest
    /// first. What a frame drew is never taken here: the budget
    /// and idle trims own drawn pictures.
    fn evict_preloaded(&mut self, cx: &mut App) {
        let entries: Vec<(u64, u64)> = self
            .held
            .iter()
            .filter(|(_, held)| held.drawn.is_empty())
            .filter_map(|(key, held)| held.preloaded.map(|seq| (seq, *key)))
            .collect();
        for key in preloaded_evictions(entries, PRELOADED_KEPT) {
            self.remove_held(key, cx);
        }
    }

    /// Lets go of one held picture, whatever state it is in:
    /// queued entries leave the queue, a decoding task drops
    /// (cancelling it, so `finish` never runs to free the
    /// slot), and decoded pixels leave the byte count and GPU.
    fn remove_held(&mut self, key: u64, cx: &mut App) {
        self.queued.retain(|queued| *queued != key);
        if let Some(held) = self.held.remove(&key) {
            match held.state {
                State::Done(Ok(image)) => {
                    self.bytes = self.bytes.saturating_sub(bytes_of(&image));
                    cx.drop_image(image, None);
                }
                State::Decoding { .. } => {
                    self.decoding = self.decoding.saturating_sub(1);
                }
                State::Queued { .. } | State::Done(Err(_)) => {}
            }
        }
    }

    /// Cancels queued decodes a newer frame of the same window
    /// no longer draws (fix420): stepping quickly through the
    /// viewer queued every photo passed, and the one landed on
    /// waited behind all of them. What is decoding already
    /// finishes (it is the previous photo, kept for stepping
    /// back); what only queued and is already stale goes.
    fn cancel_stale_queued(&mut self, window: WindowId, number: u64, keep: u64, cx: &mut App) {
        let stale: Vec<u64> = self
            .queued
            .iter()
            .copied()
            .filter(|key| *key != keep)
            .filter(|key| {
                self.held.get(key).is_some_and(|held| {
                    !held.drawn.is_empty()
                        && held.drawn.iter().all(|(drawn_window, drawn_number)| {
                            *drawn_window != window || *drawn_number < number
                        })
                })
            })
            .collect();
        for key in stale {
            self.remove_held(key, cx);
        }
    }

    /// Starts queued decodes while a slot is free, oldest first.
    /// A queued picture let go meanwhile (preload eviction,
    /// release) is skipped.
    fn start_queued(&mut self, cx: &mut App) {
        while self.decoding < self.size.decoding_at_once() {
            let Some(key) = self.queued.pop_front() else {
                break;
            };
            let Some(held) = self.held.get_mut(&key) else {
                continue;
            };
            let State::Queued { waiting, resource } = &held.state else {
                continue;
            };
            let waiting = waiting.clone();
            let resource = resource.clone();
            let task = self.decode(key, &resource, cx);
            self.decoding += 1;
            if let Some(held) = self.held.get_mut(&key) {
                held.state = State::Decoding {
                    waiting,
                    _task: task,
                };
            }
        }
    }

    fn finish(
        &mut self,
        key: u64,
        decoded: Result<Arc<RenderImage>, ImageCacheError>,
        started: Instant,
        cx: &mut App,
    ) {
        // The viewer's timing line pairs with this: open (and
        // whether it was ready then) in the carousel, decode
        // finished here, first drawn in `load` below.
        if self.size == PictureSize::Full {
            tracing::info!(
                decode_ms = started.elapsed().as_millis(),
                ok = decoded.is_ok(),
                "viewer picture decoded"
            );
        }
        self.decoding = self.decoding.saturating_sub(1);
        let Some(held) = self.held.get_mut(&key) else {
            self.start_queued(cx);
            return;
        };
        // A preloaded picture counts from when it is ready, not from
        // when its decode started, or a slow decode is trimmed first.
        held.used = Instant::now();
        if let State::Decoding { waiting, .. } = &held.state {
            for view in waiting {
                cx.notify(*view);
            }
        }
        if let Ok(image) = &decoded {
            self.bytes += bytes_of(image);
        }
        held.state = State::Done(decoded);
        self.start_queued(cx);
    }

    fn release(&mut self, cx: &mut App) {
        self.queued.clear();
        // Decoding tasks drop with their entries and are
        // cancelled, so `finish` never frees their slots.
        self.decoding = 0;
        for (_, held) in self.held.drain() {
            if let State::Done(Ok(image)) = held.state {
                cx.drop_image(image, None);
            }
        }
        self.bytes = 0;
    }

    /// Lets go of the pictures off screen, the longest unseen first, while
    /// the cache holds more than its budget.
    fn trim(&mut self, drawn: &HashMap<WindowId, Drawing>, window: &mut Window, cx: &mut App) {
        let _ = self.trim_idle(drawn, cx);
        // The count cap (fix420): oldest decoded go past it,
        // on screen or not — what shows was used this frame, so
        // it is never among the oldest.
        if let Some(kept) = self.size.kept_at_most() {
            let mut done: Vec<(u64, Instant)> = self
                .held
                .iter()
                .filter(|(_, held)| matches!(held.state, State::Done(Ok(_))))
                .map(|(key, held)| (*key, held.used))
                .collect();
            done.sort_by_key(|(_, used)| *used);
            let excess = done.len().saturating_sub(kept);
            for (key, _) in done.into_iter().take(excess) {
                if let Some(Held {
                    state: State::Done(Ok(image)),
                    ..
                }) = self.held.remove(&key)
                {
                    self.bytes = self.bytes.saturating_sub(bytes_of(&image));
                    cx.drop_image(image, Some(window));
                }
            }
        }
        if self.bytes <= self.size.budget() {
            return;
        }
        let mut away: Vec<(u64, Instant)> = self
            .held
            .iter()
            .filter(|(_, held)| {
                // A preloaded next photo is not budget fodder
                // (fix420): evicting it for the current photo's
                // bytes made every step decode again. The count
                // cap above bounds the total instead.
                matches!(held.state, State::Done(_))
                    && held.preloaded.is_none()
                    && !Self::on_screen(held, drawn)
            })
            .map(|(key, held)| (*key, held.used))
            .collect();
        away.sort_by_key(|(_, used)| *used);
        for (key, _) in away {
            if self.bytes <= self.size.budget() {
                break;
            }
            if let Some(Held {
                state: State::Done(Ok(image)),
                ..
            }) = self.held.remove(&key)
            {
                self.bytes = self.bytes.saturating_sub(bytes_of(&image));
                cx.drop_image(image, Some(window));
            }
        }
    }

    /// Lets go of pictures off screen and unused for a while, even
    /// under budget, so idle RAM falls back instead of holding every
    /// budget full. Run after frames and every 20 seconds by the
    /// caches' own task, since an idle window draws no frames.
    fn trim_idle(&mut self, drawn: &HashMap<WindowId, Drawing>, cx: &mut App) -> usize {
        // Idle pictures go even under budget: budgets alone kept the
        // full 40 MB decoded (as much again on the GPU) sitting in RAM
        // long after the viewer or chat was left. Off screen and
        // unused for a while is enough; re-decoding is cheap.
        // Avatars are kept two minutes off screen: ten seconds
        // dropped them while reading one chat, so coming back to
        // the list re-decoded every row and they flickered in.
        // The budget above still caps how many are held.
        let idle = if self.size == PictureSize::Avatar {
            Duration::from_secs(120)
        } else {
            Duration::from_secs(10)
        };
        let idle_before = Instant::now() - idle;
        let preloaded_before = Instant::now() - PRELOADED_IDLE;
        let before = self.bytes;
        let stale: Vec<u64> = self
            .held
            .iter()
            .filter(|(_, held)| {
                // A preload nobody drew yet is kept for the
                // click it was decoded for; drawn pictures keep
                // the shorter idle window.
                let before = if held.preloaded.is_some() && held.drawn.is_empty() {
                    preloaded_before
                } else {
                    idle_before
                };
                matches!(held.state, State::Done(_))
                    && !Self::on_screen(held, drawn)
                    && held.used < before
            })
            .map(|(key, _)| *key)
            .collect();
        for key in stale {
            if let Some(Held {
                state: State::Done(Ok(image)),
                ..
            }) = self.held.remove(&key)
            {
                self.bytes = self.bytes.saturating_sub(bytes_of(&image));
                cx.drop_image(image, None);
            }
        }
        let freed = before.saturating_sub(self.bytes);
        if freed >= 1 << 20 {
            tracing::info!(
                size = ?self.size,
                held_mb = self.bytes >> 20,
                freed_mb = freed >> 20,
                "picture cache idle trim"
            );
        }
        freed
    }
}

impl ImageCache for Pictures {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        let now = Instant::now();
        let (id, number) = self.frames.update(cx, |frames, _| frames.frame(window));
        // What a frame draws now outranks every preload queued
        // before it, and queued pictures this frame no longer
        // draws are stale (fix420).
        if matches!(self.size, PictureSize::Full | PictureSize::Page) {
            self.cancel_stale_queued(id, number, key, cx);
        }
        if let Some(position) = self.queued.iter().position(|queued| *queued == key) {
            self.queued.remove(position);
            self.queued.push_front(key);
        }
        if let Some(held) = self.held.get_mut(&key) {
            held.used = now;
            let first_draw = held.drawn.is_empty();
            held.preloaded = None;
            if first_draw
                && self.size == PictureSize::Full
                && matches!(held.state, State::Done(Ok(_)))
            {
                tracing::info!("viewer picture first drawn sharp");
            }
            match held.drawn.iter_mut().find(|(window, _)| *window == id) {
                Some(drawn) => drawn.1 = number,
                None => held.drawn.push((id, number)),
            }
            return match &mut held.state {
                State::Done(done) => Some(done.clone()),
                State::Queued { waiting, .. } | State::Decoding { waiting, .. } => {
                    let view = window.current_view();
                    if !waiting.contains(&view) {
                        waiting.push(view);
                    }
                    None
                }
            };
        }
        self.held.insert(
            key,
            Held {
                state: State::Queued {
                    waiting: vec![window.current_view()],
                    resource: resource.clone(),
                },
                used: now,
                preloaded: None,
                drawn: smallvec![(id, number)],
            },
        );
        self.queued.push_front(key);
        self.start_queued(cx);
        None
    }
}

/// Which undrawn preloads to let go, oldest first, keeping the
/// newest `keep`: `entries` are (preload order, cache key).
fn preloaded_evictions(mut entries: Vec<(u64, u64)>, keep: usize) -> Vec<u64> {
    entries.sort_unstable();
    let excess = entries.len().saturating_sub(keep);
    entries
        .into_iter()
        .take(excess)
        .map(|(_, key)| key)
        .collect()
}

/// How many bytes `image`'s frames take.
fn bytes_of(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .map(|frame| {
            let size = image.size(frame);
            usize::try_from(size.width.0 * size.height.0 * 4).unwrap_or(usize::MAX)
        })
        .sum()
}

/// `bytes` as GPUI draws a picture, no side longer than `side`: animated
/// GIF and WebP pictures keep every frame.
fn decode(bytes: &[u8], side: u32) -> Result<Arc<RenderImage>, ImageCacheError> {
    let format = image::guess_format(bytes)?;
    let frames = match format {
        ImageFormat::Gif => animated(GifDecoder::new(Cursor::new(bytes))?, side)?,
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
            if decoder.has_animation() {
                // Transparent where the sticker draws nothing, as GPUI does.
                decoder.set_background_color(image::Rgba([0, 0, 0, 0]))?;
                animated(decoder, side)?
            } else {
                still(decoder, side)?
            }
        }
        _ => still(
            image::ImageReader::with_format(Cursor::new(bytes), format).into_decoder()?,
            side,
        )?,
    };
    Ok(Arc::new(RenderImage::new(frames)))
}

fn still(
    mut decoder: impl image::ImageDecoder,
    side: u32,
) -> Result<SmallVec<[Frame; 1]>, ImageCacheError> {
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > side {
        image = image.resize(side, side, FilterType::Triangle);
    }
    Ok(smallvec![Frame::new(bgra(image.into_rgba8()))])
}

fn animated<'a>(
    decoder: impl AnimationDecoder<'a>,
    side: u32,
) -> Result<SmallVec<[Frame; 1]>, ImageCacheError> {
    // Every frame is held decoded: a long animated sticker at 256px
    // is 256 KB a frame, so 100 frames alone were 25 MB on screen,
    // exempt from the budget trim. Keep at most 48, evenly spaced,
    // their delays summed so the animation keeps its pace.
    let frames: Vec<Frame> = decoder
        .into_frames()
        .map(|frame| -> Result<Frame, image::ImageError> {
            let frame = frame?;
            let delay = frame.delay();
            let mut buffer = frame.into_buffer();
            let (width, height) = buffer.dimensions();
            if width.max(height) > side {
                let scale = f64::from(side) / f64::from(width.max(height));
                buffer = image::imageops::resize(
                    &buffer,
                    scaled(width, scale),
                    scaled(height, scale),
                    FilterType::Triangle,
                );
            }
            Ok(Frame::from_parts(bgra(buffer), 0, 0, delay))
        })
        .collect::<Result<Vec<Frame>, image::ImageError>>()?;
    if frames.len() <= 48 {
        return Ok(frames.into_iter().collect());
    }
    let step = frames.len().div_ceil(48);
    let mut kept: SmallVec<[Frame; 1]> = SmallVec::new();
    let mut delay = Duration::ZERO;
    for (index, frame) in frames.into_iter().enumerate() {
        delay += Duration::from(frame.delay());
        if index % step == 0 {
            kept.push(Frame::from_parts(
                frame.into_buffer(),
                0,
                0,
                image::Delay::from_saturating_duration(delay),
            ));
            delay = Duration::ZERO;
        }
    }
    Ok(kept)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a side scaled down stays within u32 and above zero"
)]
fn scaled(length: u32, scale: f64) -> u32 {
    ((f64::from(length) * scale).round() as u32).max(1)
}

/// GPUI draws pixels blue first.
fn bgra(mut image: RgbaImage) -> RgbaImage {
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image
}

/// Freed picture memory is dropped by the idle trim above; this
/// hands the freed pages back to Windows so the process number
/// falls instead of holding its high-water mark. The Windows
/// calls live in the patched GPUI copy, behind safe functions,
/// because this workspace forbids unsafe code.
fn trim_process_memory() {
    gpui::process_memory::trim_process_memory();
}

/// Hands freed heap pages back to Windows now: a viewer closing calls
/// this so the process number falls at once instead of holding its
/// high-water mark until the minute trim.
pub fn trim_memory_now() {
    trim_process_memory();
}

/// This process's private and working-set megabytes, for the
/// minute memory log: pictures held beside the process total
/// tells whether pictures or the baseline (protocol, chat list,
/// fonts, GPU) is holding the RAM. (0, 0) off Windows.
fn process_memory_mb() -> (usize, usize) {
    gpui::process_memory::process_memory_mb()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap_or_default();
        bytes
    }

    #[test]
    fn a_big_picture_is_decoded_no_bigger_than_its_size_keeping_its_shape() {
        let image = decode(&png(1200, 1600), PictureSize::Inline.side());
        let size = image.map(|image| image.size(0)).ok();
        assert_eq!(
            size.map(|size| (size.width.0, size.height.0)),
            Some((576, 768))
        );
    }

    #[test]
    fn a_small_picture_keeps_its_size_and_turns_blue_first() {
        let image = decode(&png(40, 30), PictureSize::Inline.side());
        let image = image.ok();
        let size = image.as_ref().map(|image| image.size(0));
        assert_eq!(
            size.map(|size| (size.width.0, size.height.0)),
            Some((40, 30))
        );
        let first = image
            .as_ref()
            .and_then(|image| image.as_bytes(0))
            .map(|bytes| bytes[..4].to_vec());
        assert_eq!(first, Some(vec![30, 20, 10, 255]));
    }

    #[test]
    fn undrawn_preloads_keep_only_the_newest() {
        // Hovering across four photos keeps the last two; the
        // older two go, oldest first.
        assert_eq!(
            preloaded_evictions(vec![(3, 30), (1, 10), (4, 40), (2, 20)], PRELOADED_KEPT),
            vec![10, 20]
        );
        assert_eq!(
            preloaded_evictions(vec![(1, 10)], PRELOADED_KEPT),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn what_is_not_a_picture_fails() {
        assert!(decode(b"not a picture", 768).is_err());
    }
}

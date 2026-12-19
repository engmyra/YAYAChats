# Patched dependencies

Copies of published crates with a fix natizap needs before upstream ships
it. Each is wired through a `[patch]` section of the root `Cargo.toml` and
kept out of the workspace, so it builds with its own lints. Remove the copy
and its patch entry once a release carries the fix.

## wacore-appstate

From [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust) at the
commit the root `Cargo.toml` pins, MIT licensed; its manifest has the
workspace inheritance written out. The only change is in `src/processor.rs` (`process_patch`), marked
`natizap:`, and the test that covered the old behavior.

When a device syncs a collection from version N, WhatsApp's server can
answer with its latest snapshot and every patch after it, older than N
included. The library skips the stale snapshot, then rejects the first
older patch as a version mismatch, so the collection never syncs again
and the client retries forever (`patch version mismatch: expected N+1,
got M`). The copy skips patches the state already went through instead:
nothing from them is applied, so they still cannot roll the state back.

## gpui

From [Zed](https://github.com/zed-industries/zed) at the commit the root
`Cargo.toml` pins, Apache-2.0 licensed; its manifest is written out from
Zed's workspace with the Git dependencies pinned to the same commit, and
the examples, benches and tests are left out. Every change is marked
`natizap:`:

- `src/text_system/bidi_wrap.rs` (new) wraps a paragraph holding
  right-to-left letters, and finds positions in it.
- `src/text_system/line_layout.rs` sends such paragraphs there and gives
  `WrappedLineLayout::row_offset`, where an aligned row starts.
- `src/text_system/line.rs` looks a glyph's decoration up by its byte,
  and continues underlines and backgrounds where an aligned row starts.
- `src/elements/text.rs` takes the text's alignment into account when it
  maps the mouse to a character and back, and maps it to the nearest
  caret boundary (`TextLayout::closest_index_for_position`) for
  selecting message text.
- `src/window/a11y.rs` discards a duplicate accessibility node id with
  a once-per-id warning naming the first node's element, instead of
  panicking in debug builds when the same keyed element renders twice
  in one frame.
- `src/process_memory.rs` (new) gives the app safe Windows heap and
  working-set trimming and process memory readings; the app workspace
  forbids unsafe code, and this copy builds with its own lints.

GPUI shapes a whole paragraph once, with its bidirectional reordering, and
then wraps it in the order the glyphs are drawn. Arabic and Hebrew are
drawn right to left, so a long message came out with its rows in reverse,
cut in the middle of words. The copy breaks such a paragraph in reading
order, shapes each row on its own as a line of the paragraph's direction,
and lays the rows side by side in one layout. Paragraphs with no
right-to-left letter take GPUI's own path, unchanged.

It is checked on Linux, where GPUI shapes with cosmic-text
(`crates/natizap-ui/tests/right_to_left.rs`); macOS's CoreText path has
not been tried. On Windows, GPUI's DirectWrite shaper at this commit also
reverses right-to-left runs; Zed fixed that later
(zed-industries/zed#67281), and bumping the pin brings it.

Bumping the GPUI pin means copying the new `crates/gpui` here and carrying
the `natizap:` changes over, until GPUI wraps bidirectional text itself.

## gpui_windows

From [Zed](https://github.com/zed-industries/zed) at the commit the root
`Cargo.toml` pins, Apache-2.0 licensed; its manifest is written out from
Zed's workspace with the Git dependencies pinned to the same commit. The
changes, all marked `natizap:`, are in `src/direct_write.rs` (plus its
tests), in the file drop in `src/window.rs` (a drag carrying no file
paths — a mail program's virtual `.msg`/`.eml` file, offered as
`FileGroupDescriptorW`/`FileContents` instead of `CF_HDROP` — is
accepted, its bytes written to a temp folder on drop so the app
hears of real files of any type; a refused drag stays refused
through `DragOver`), and in the window icon: `src/platform.rs` loads the embedded icon
at both the big and the small system size (and logs a failure instead of
silently showing none), and `src/window.rs` registers the window class
with `WNDCLASSEXW` so it carries the small icon (`hIconSm`) the taskbar
and title bar draw; with only the big one they showed no icon.

It ports zed-industries/zed#67281 (still open upstream, so no pin bump can
bring it): DirectWrite had already reordered and shaped each run, but the
renderer dropped its `bidiLevel` and `baselineOriginX`, so Arabic, Hebrew
and Persian came out reversed on Windows. A right-to-left run is now laid
out leftwards from its baseline origin, its glyphs are sorted left to
right, the run width ignores glyph offsets, and UTF-16 positions map to
UTF-8 through a table (none for ASCII) since such runs report their
clusters in descending order. When a style boundary splits an RTL span
into several runs, the runs are ordered by their position on the line.
The matching half in the `gpui` copy is `LineLayout::split_at`, which no
longer assumes glyph byte indices ascend.

Upstream's fix also turns `ShapedRun::glyphs` into an ordered `ShapedGlyphs`
buffer; this port deliberately does not adopt that API change, so no other
crate (`gpui_apple`, `gpui_web`, `gpui_wgpu`) needs touching: the
DirectWrite glyphs are sorted into paint order here, and the split follows
the run's index order there.

Remove this copy and its patch entry once a Zed release carries #67281
and registers its window class with a small icon.

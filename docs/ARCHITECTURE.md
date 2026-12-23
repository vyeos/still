# Architecture

How Still is put together, and what keeps it fast. Still has two siblings
built on the same GPUI base: [Leaf](https://github.com/vyeos/leaf), the PDF
reader, and [Reel](https://github.com/vyeos/reel), the video player. All
three face the same problem (get pixels from a file onto the screen without
the window ever stalling) and solve it differently because their content is
different. This document says what Still does, and where it borrowed from or
differs from the other two. The look is in [DESIGN.md](DESIGN.md); building
and shipping are in [RELEASE.md](RELEASE.md).

## The three apps at a glance

|                     | Still (images)                          | Leaf (PDFs)                                   | Reel (video)                                    |
|---------------------|-----------------------------------------|------------------------------------------------|--------------------------------------------------|
| Decoder             | `image` crate, pure Rust                | PDFium (a C++ library loaded at run time)      | The OS: Media Foundation, AVFoundation, GStreamer |
| Where decoding runs | GPUI's background executor, plus rayon  | One dedicated worker thread (PDFium isn't thread-safe) | The backend's own thread (main thread on macOS) |
| What is decoded     | The whole image, once                   | One page at one zoom, on demand                | A stream of frames, continuously                 |
| What reaches GPUI   | A chain of BGRA textures, halving in size | One BGRA image per page per zoom level        | The newest frame, already scaled and turned      |
| UI library          | Plain GPUI, the shared widgets          | Plain GPUI, the shared widgets                 | Plain GPUI, the shared widgets                   |
| Code layout         | `viewer/` by concern, `ui/` by region   | `viewer/` by concern, `ui/` by region          | One `player.rs`                                  |

## Code layout

```text
src/
  main.rs         window, fonts, "Open with" events
  document.rs     decoding, display textures, edits, saving. No UI: all of it can run off the UI thread
  crop.rs         crop rectangle geometry (handles, aspect ratios), pure and tested
  viewer/         state and behaviour, each file adding methods to `Viewer`
    mod.rs          the state: `Viewer`, `Doc`, `Step`, `Status`, `Drag`
    keys.rs         actions, key bindings, the shortcut list
    files.rs        opening, folder listing, decoding ahead
    edits.rs        the edit queue, undo and redo, save and save as, the unsaved-edits dialog
    crop_mode.rs    crop mode and screen/image coordinate conversion
    zoom.rs         layout, zooming smoothly around a point
    pointer.rs      clicks, drags, the wheel
    chrome.rs       on-screen message, full-screen controls, Settings, Escape
  ui/             drawing, one file per window region
    mod.rs          `Render for Viewer`, per-frame bookkeeping
    titlebar.rs     the file's name and info, Open, Shortcuts, Settings
    stage.rs        the image, crop overlay, empty / loading / error states
    dock.rs         the controls along the bottom, full-screen overlay
    dialog.rs       the unsaved-edits dialog
  family/         shared with Reel and Leaf: the look, the widgets, Settings, updates
  theme.rs        the shared look, plus the crop overlay's colors
  platform.rs     app id, macOS menu and Dock icon, file URLs
  assets.rs       icons and fonts compiled into the binary
```

The split follows Leaf: behaviour in `viewer/`, drawing in `ui/`, and the
decoder behind a module with no UI in it (Leaf's `pdf/`, Still's
`document.rs`). Reel still has its whole view in one 1,700-line file, which is
where Still was before the split.

To add a feature, put its state on `Viewer` in `viewer/mod.rs`, its behaviour
in the `viewer/` file for its concern (or a new one), and its drawing in the
`ui/` file for the region it appears in. Fields are `pub(crate)` so `ui/` can
read them; only `viewer/` changes them.

## From file to screen

1. **Folder listing.** When a file from a new folder opens, the folder is
   listed on the background executor (`list_folder`). Until it lands, the
   folder is just that one file. A big folder no longer holds up the window.
2. **Decode.** `document::decode` runs on the background executor: format
   sniffing, decoding with no size limits, then the EXIF orientation applied.
   The previous image stays on screen meanwhile (a thin loading line shows),
   so stepping through a folder never flashes empty.
3. **Display textures.** `build_levels` turns the image into a chain of
   textures, from full size (capped at 8,192 px a side, half GPUI's atlas
   limit) down in halves to about 96 px:
   - 8-bit RGB, RGBA, gray and gray+alpha go straight to BGRA, the order
     GPUI uploads, in one pass split across cores by rows. 16-bit and float
     images are narrowed by `image` first.
   - Each half is the alpha-weighted mean of a 2×2 block, again split by rows.
     Images with no alpha channel take a fast path that skips the weighting
     (identical result when every alpha is 255).
   - An image more than twice the cap is halved until it isn't, so the one
     filtered resize down to the cap never sees more than 16k pixels a side.

   GPUI keeps every texture's pixels in memory as well as in the GPU atlas,
   so a `Picture` doesn't keep the decoded image beside them when it doesn't
   have to. For 8-bit gray, RGB and RGBA up to the cap (nearly every photo)
   the full-size texture holds exactly the image's pixels, and
   `Picture::image` reads them back into the image's own layout, in one
   parallel pass, when an edit or a save needs them. Only 16-bit and float
   images and images past the cap keep the decoded image too. That saves 3
   to 4 bytes a pixel for every picture held; a test checks the read-back is
   exact for every layout.
4. **Paint.** The stage is a single `canvas`. It paints the image straight
   into its rectangle from the smallest texture still at least as wide as the
   image is on screen (`Picture::level_for`). A zoomed-out 50 MP photo samples
   a texture near screen size instead of skipping most of a huge one.
5. **Free.** A texture that is replaced goes on `retired` and is dropped from
   GPU memory at the start of the next render, once it is out of the scene.

**Leaf** does it differently because a PDF page is vector and a document
can have thousands of pages. It renders on demand: the visible pages (plus two
either side) at a fixed set of zoom levels (`ZOOM_BUCKETS`), on one worker
thread that takes the newest list of wanted pages and drops results for an
old document or zoom. Up to 192 MB of rendered pages are cached, and while a sharper
render is on its way the nearest cached one (or the thumbnail) is shown
scaled, so pages never flash blank. Precomputing every zoom would be wasteful
there; for a single image it is cheap, which is why Still builds all its
levels up front and never re-renders on zoom.

**Reel** gets frames continuously, so only the newest matters. Its backends
decode in hardware where they can, scale and turn each frame to the size it
is shown at, and leave it in a one-slot mailbox. The UI is woken through a
channel of capacity one, so a burst of frames costs one render, not many.
Still's texture chain plays the role Reel's scaling does: what reaches the
GPU is never much bigger than what is on screen.

## Stepping through a folder

Left and Right should feel instant, so Still decodes ahead
(`viewer/files.rs`):

- Once an image is shown, its neighbours are decoded in the background: the
  next one in the direction of travel first, then the one behind. One decode
  runs at a time (each briefly holds the whole image and its full-size
  texture), and the image being opened, or its full decode, goes first.
- A neighbour is kept at screen size (`Picture::trimmed`): only the
  textures that showing it fitted in the window needs, about 15 MB on a
  2560×1440 screen however large the photo, instead of about 200 MB for a
  24 MP one. The window's size in device pixels is noted each frame
  (`Viewer::screen`).
- Stepping onto a neighbour that is ready shows it immediately, with no
  decode, from those textures. `Viewer::upgrade` then decodes it in full in
  the background for zooming in, edits and saving: zooming in meanwhile
  shows the largest texture it has, scaled, and rotations, crops and Save as
  wait the moment it takes. Stepping onto one still decoding takes over that
  decode (`Viewer::awaiting`) and shows it in full.
- The image being left is kept as a neighbour if it is unedited and still
  matches its file. Once it is off screen it is cut down to screen size, the
  textures it keeps still uploaded, so stepping back costs nothing.
- Anything that stops being a neighbour is dropped. Dropping the decode task
  cancels it, and its textures are freed. Memory stays bounded at two
  screen-sized images besides the one on screen.
- Images over 36 MP aren't decoded ahead (decoding one briefly costs about
  9 bytes a pixel); they load when opened, as before.
- A decoded copy is only used if the file's modification time still matches.
  After a save through a lossy format the shown pixels differ from the file,
  so that copy is never kept.

Leaf's equivalent is the buffer of two pages either side of the visible ones
and the thumbnails for the visible part of the sidebar. Reel has no
equivalent: a video plays forward on its own.

## Zoom

A zoom sets where the view should end (`Viewer::zoom_to`), and each frame
until then moves it closer (`Glide` in `viewer/zoom.rs`): about two thirds of
what is left every 50 ms, over in 400 ms. `Viewer::zoom` and `pan` always
hold what is on screen, so pointer math needs no special case; code that asks
what zoom was chosen uses `zoom_goal` and `fitted`. A new zoom starts from
what is on screen and multiplies the goal, so a spun wheel or a held key is
one motion. Frames are only requested while a glide runs.

Zooming around a point moves the image's center in step with the zoom, so the
pan is interpolated by how far the *zoom* has come. That keeps the point still
on the way, and also takes the pan smoothly to its limit when the view ends
centered. The pan limits themselves apply only where the glide ends.

There are no fixed stops. A key press or button is 1.25×, a held key repeats
at 1.08×, and a step that ends close to fit or actual size ends exactly
there. A wheel notch is about 1.26× (systems send it as three lines).

## Keeping clear of the controls

With islands the dock floats over the stage, so the image isn't fitted to the
stage but to its free area (`Clear` in `viewer/zoom.rs`). That depends on how
many rows the dock wraps to, which only layout knows. So the stage and the dock
note their bounds as they are laid out (`Viewer::watch_bounds`), and the image,
painted after all layout is done, uses this frame's: it is never a frame behind.
Pointer math reads the same bounds. What was worked out before layout (the zoom
level shown) catches up on one more frame, asked for only when bounds changed.

The free area's center is where the image rests at every zoom, so zooming from
fit to anything and back has no jump, and an image larger than the area can be
dragged out from under the islands. With one bar, and in full screen, the free
area is the whole stage.

## Edits

Rotate, flip, crop, undo and redo run one at a time on the background executor, each
starting from the result of the one before (`viewer/edits.rs`). A generation
counter (`load_gen`) drops results that land after another file was opened,
the same idea as Leaf's `render_generation`.

- **Rotate and flip** (`document::Turn`) move the pixels of the existing
  textures (and of the decoded image, for a picture that keeps one), by
  output rows across cores. No pixel changes, so this gives the same pixels as rebuilding the textures from the
  turned image, for a fraction of the work.
- **Crop** reads the pixels back (`Picture::image`) and builds new textures
  from the cropped image. It is smaller than the original, so this is the
  cheaper side of the chain anyway.
- **Undo** takes the cheapest route: a turn or flip is undone by turning back; a
  crop by building textures again for the image kept from before it, a few
  tens of milliseconds. The two most recent crops keep that image (the
  pixels only, 3 to 4 bytes a pixel for most photos). Older ones fall back
  to replaying the remaining edits on the original image, which is kept
  from the first edit on (`Doc::original`; until then the picture on screen
  is the original).
- **Redo** applies the undone edit again, exactly like the first time. Only
  the edits are kept (`Doc::undone`), no pixels. A new edit or a save clears
  them.

The file on disk changes only when you save. Save (`Ctrl S`) writes the edits
over the open file; Save as (`Ctrl Shift S`) asks for a new name. Either way
`document::save` writes a temporary file next to the target and renames it
into place, so a failed save never leaves a half-written image. JPEGs are
written at quality 100, where every quantization step is 1 and color isn't
subsampled, so saving over a JPEG again and again barely changes it (the
files come out larger than at the usual 90 or so). After a save the written
file is the original and the history starts again. A file whose extension
Still can't write falls back to Save as.

Leaving an image with unsaved edits asks first, in Still's own dialog
(`ui/dialog.rs`, not the system message box): Save / Save as… / Don't save /
Cancel, with Enter for Save and Esc for Cancel. While it is up the root key
context is `Dialog` (and `Settings` while that is open), so no viewer shortcut fires underneath it. Every way out
goes through `Viewer::leave_then`: open, drop, previous / next, `Ctrl Q`
(every window is asked, `family::quit`), `Ctrl W`, an update, and the window's close button
(`on_window_should_close`, or `Quit` where Still draws the button itself).
Save runs the deferred step only once the file is written; cancelling the
name picker or a failed save keeps the image open.

## Shared code: `src/family`

The look, the widgets, Settings and updates are the same in Still, Reel and Leaf.
They live in `src/family/`, a folder copied, not linked, between the three
repositories so each one still builds on its own. Change it in one app and
copy the folder to the other two; nothing in it names the app, which passes
itself in as `family::AppInfo` (`main.rs`).

- `file.rs`: `theme.toml` in the shared folder (`%APPDATA%\vyeos`,
  `~/Library/Application Support/vyeos`, `~/.config/vyeos`): a `[look]`
  section for every app and one per app on top. Settings changes single lines
  and keeps the rest of the file, comments too.
- `look.rs`: every color, the corners, the fonts and the text size, worked out
  from that file. Drawing code reads them from a thread-local on every call (through `theme.rs`), so a change is a `set` plus
  a redraw.
- `kit.rs`: the widgets: title bar, dock, buttons, menus, dialogs, tooltips,
  messages, the empty and error screens.
- `focus.rs`: which part of the window has the keys: Tab between the controls,
  dialogs that keep them (`focus::keep`), and the content getting them back.
  GPUI 0.2 has no support for screen readers; 0.3, which Leaf uses, does.
- `menu.rs`: the right-click menu. An app passes rows to `menu::show`;
  `kit::window_root` draws it, and it swallows every key while it is open.
- `icons/` and `icons.rs`: the icons, and the list that puts them in the binary.
- `input.rs`: the text input (GPUI's example, ported).
- `fonts.rs`: the list of installed fonts behind Settings' font rows.
- `panel.rs`: the Settings window (Look, Shortcuts, Updates) and the title
  bar's update button. It owns the theme and looks at the file's timestamp on
  a timer, so a change made by hand or in another app shows within two seconds.
- `update.rs`: release checks, downloads and installs (see RELEASE.md).
  Downloads go to a folder only the user can get into (`~/.cache/vyeos`,
  `~/Library/Caches/vyeos`, `%LOCALAPPDATA%\vyeos`), are checked again as
  they are installed, and are replaced all together or not at all.
- `quit.rs`: asks every window before the app quits or restarts into an
  update. A window with something to lose registers `quit::guard`.
- `instance.rs`: one running app. The first takes `instance.lock` and listens
  on a localhost port named in `instance.txt` (with a token); a later launch
  forwards its files there and exits. The version an update starts comes with
  `--after-update` and waits for the old one to be gone.

## Patterns all three share

- **Nothing slow on the UI thread.** File reads, folder listings, decoding,
  texture building and saving all run elsewhere. The UI thread only swaps in
  finished results.
- **Hand GPUI what it uploads.** BGRA with straight alpha, built once, off the
  UI thread. Reel's backends deliver it directly; Leaf renders it from
  PDFium; Still converts once while building the levels.
- **Stale work is dropped, not waited for.** Generation counters (Still's
  `load_gen`, Leaf's `render_generation`), and tasks cancelled by dropping
  them.
- **Replaced textures are freed explicitly** with `drop_image` on the next
  render, through a `retired` list (Still, Reel) or on cache eviction (Leaf).
- **Wake-ups are coalesced.** Reel's capacity-one channel, Leaf's
  `WakeSignal` and its 700 ms debounced settings save.
- **Memory has a stated bound.** Still: two neighbours at screen size and
  the images from before the two latest crops. Leaf: 192 MB of rendered
  pages, 80 thumbnails, character boxes for 8 pages, and little for tabs in
  the background. Reel: a couple of frames; one that never reached the
  screen is freed as soon as it is replaced.
- **Release builds are tuned.** All three use `opt-level = 3`, thin LTO,
  one codegen unit, `panic = "abort"` and stripped symbols, and build
  dependencies at `opt-level = 2` even in debug so decoding isn't painfully
  slow while developing.

## Where it could go next

- **First paint sooner for very large files.** Show the level nearest the
  window as soon as it exists, and finish the rest of the chain after.
- **Remembered state.** Leaf's `settings.rs` (a small text file, debounced
  writes, no extra dependencies) would carry over directly for the last
  folder, window size or JPEG quality.
- **Reel's layout.** Its `player.rs` would split along the same lines as
  Still's `viewer/` and `ui/`.

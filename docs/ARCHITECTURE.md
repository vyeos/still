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
| Decoder             | Rust crates; the system's for HEIC      | PDFium (a C++ library loaded at run time)      | The OS: Media Foundation, AVFoundation, GStreamer |
| Where decoding runs | GPUI's background executor, plus rayon  | One dedicated worker thread (PDFium isn't thread-safe) | The backend's own thread (main thread on macOS) |
| What is decoded     | Enough for the window, then the whole image | One page at one zoom, on demand                | A stream of frames, continuously                 |
| What reaches GPUI   | A chain of BGRA textures, halving in size; tiles of very large ones | One BGRA image per page per zoom level        | The newest frame, already scaled and turned      |
| UI library          | Plain GPUI, the shared widgets          | Plain GPUI, the shared widgets                 | Plain GPUI, the shared widgets                   |
| Code layout         | `viewer/` by concern, `ui/` by region   | `viewer/` by concern, `ui/` by region          | One `player.rs`                                  |

## Code layout

```text
src/
  main.rs         window, fonts, "Open with" events
  source.rs       opening a file: what it is, its pixels at a wanted size, what to keep of it for a save
  document.rs     display textures, turns and crops, folder listing. No UI: all of it can run off the UI thread
  save.rs         writing a file and putting it in place of another
  exif.rs         camera details, carried over to the saved file
  color.rs        color profiles: to sRGB for the screen
  jpeg_turn.rs    turning a JPEG without decoding it
  heif.rs         what a HEIC or AVIF file says about its picture
  avif.rs         AVIF, decoded in Rust
  heic.rs         HEIC, decoded by the system, one function per system
  animation.rs    the frames of a GIF, WebP or APNG, one after the other
  clipboard.rs    copy and paste
  trash.rs        the Recycle Bin or Trash, and back from it
  pdf.rs          writing a PDF with an image on each page
  print/          printing, one file per system
  crop.rs         crop rectangle geometry (handles, aspect ratios), pure and tested
  viewer/         state and behaviour, each file adding methods to `Viewer`
    mod.rs          the state: `Viewer`, `Doc`, `Status`, `Drag`
    keys.rs         actions, key bindings, the shortcut list
    files.rs        opening, folder listing, decoding ahead
    edits.rs        rotate, flip, crop, undo and redo, and the picture following them
    saving.rs       save and save as, asking before edits are left
    ask.rs          the questions Still asks
    share.rs        copy, paste, print, delete
    to_pdf.rs       several images as one PDF
    playing.rs      animations
    crop_mode.rs    crop mode and screen/image coordinate conversion
    zoom.rs         layout, zooming smoothly around a point
    pointer.rs      clicks, drags, the wheel
    chrome.rs       on-screen message, full-screen controls, Settings, Escape
  ui/             drawing, one file per window region
    mod.rs          `Render for Viewer`, per-frame bookkeeping
    titlebar.rs     the file's name and info, Open, Shortcuts, Settings
    leaving.rs      freeing textures once their upload is through
    stage.rs        the image, crop overlay, empty / loading / error states
    tiles.rs        painting the image from its textures, in tiles when it is very large
    dock.rs         the controls along the bottom, full-screen overlay
    dialog.rs       the questions
  family/         shared with Reel and Leaf: the look, the widgets, Settings, updates
  theme.rs        the shared look, plus the crop overlay's colors
  platform.rs     app id, macOS menu and Dock icon, file URLs
  assets.rs       icons and fonts compiled into the binary
```

The split follows Leaf: behaviour in `viewer/`, drawing in `ui/`, and the
decoder behind a module with no UI in it (Leaf's `pdf/`, Still's
`source.rs` and `document.rs`). Reel still has its whole view in one 1,700-line file, which is
where Still was before the split.

To add a feature, put its state on `Viewer` in `viewer/mod.rs`, its behaviour
in the `viewer/` file for its concern (or a new one), and its drawing in the
`ui/` file for the region it appears in. Fields are `pub(crate)` so `ui/` can
read them; only `viewer/` changes them.

## From file to screen

1. **Folder listing.** When a file from a new folder opens, the folder is
   listed on the background executor (`list_folder`). Until it lands, the
   folder is just that one file. A big folder no longer holds up the window.
   Every two seconds the folder's modification time is looked at, and the
   list made again if it changed, so new and deleted files are noticed.
2. **Decode.** `source::open` runs in the background, for the file Still was
   started with on a thread that starts before the window does. It finds out
   what the file is from its first bytes, decodes it, brings its colors to
   sRGB if it has a color profile, and turns it the way its EXIF orientation
   says. The previous image stays on screen meanwhile (a thin loading line
   shows), so stepping through a folder never flashes empty.
   - A **JPEG** is decoded by zune-jpeg, which can work out a picture at 1/8
     to 1/2 of its size directly. That is what is shown first when it fills
     the window. The rest follows when zooming in or cropping asks for it
     (`Viewer::need_whole`). Above half size that would take longer than
     decoding all of it.
   - **AVIF** is decoded in Rust by rav1d. **HEIC** needs a decoder the system
     has, because its codec is patented: WIC on Windows, ImageIO on macOS,
     libheif on Linux, loaded only when a HEIC file is opened. If it is
     missing, the error names what to install.
   - Everything else is the `image` crate.

   At most two decodes run at once (`files::DECODES`): the one waited for,
   and one for a file that was passed since. Decoding can't be stopped half
   way, so with the arrow key held only the newest request waits its turn.
3. **Display textures.** `build_levels` turns the image into a chain of
   textures, from full size down in halves to about 96 px:
   - 8-bit RGB, RGBA, gray and gray+alpha go straight to BGRA, the order
     GPUI uploads, in one pass split across cores by rows. 16-bit and float
     images are narrowed by `image` first.
   - Each half is the alpha-weighted mean of a 2×2 block, again split by rows.
     Images with no alpha channel take a fast path that skips the weighting
     (identical result when every alpha is 255).

   GPUI keeps every texture's pixels in memory as well as in the GPU atlas,
   so a `Picture` is only its textures, not a decoded image beside them.
   `Picture::image` reads the full-size one back when something needs plain
   pixels. A save doesn't: it goes back to the file (see [Edits](#edits)), so
   16-bit images keep their depth.
4. **Paint.** The stage is a single `canvas`. It paints the image straight
   into its rectangle from the smallest texture still at least as wide as the
   image is on screen (`Picture::level_for`). A zoomed-out 50 MP photo samples
   a texture near screen size instead of skipping most of a huge one. A texture
   over 4,096 px a side isn't handed over whole, which would hold the window up
   for a tenth of a second or more: only the 1,000 px tiles in view are, two a
   frame, over the largest texture that may go up whole (`ui/tiles.rs`, which
   also says why the tiles don't show).
5. **Free.** A texture that is replaced goes on `retired`. The next render
   leaves it out of the scene, and two ticks later it is dropped from GPU
   memory (`ui/leaving.rs`). Not at once: a key press draws without presenting,
   so its upload can still be waiting, and on Linux GPUI 0.2 panics when a
   texture goes before its upload.
6. **Let go.** An image is shown from a copy of exactly the size it has in the
   window, each of its pixels one of the screen's (`Picture::fitted`). Once it
   has been fitted for 5 seconds, the larger textures, which only zooming in
   needs, go (`Viewer::rest_whole`): of a 50 MP photo's 250 MB, all but about
   10. They come back from the file. Not for an image with
   edits, a pasted one, or AVIF and HEIC, which are slow to decode again. And
   once nothing was drawn for a second, Windows gets back the memory that
   sending images to the graphics card took (`patches/README.md`).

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
  next one in the direction of travel first, then the one behind, one at a
  time and only when nothing else is being decoded.
- A neighbour is kept at screen size (`Picture::trimmed`): only the
  textures that showing it fitted in the window needs, about 10 MB on a
  2560×1440 screen however large the photo, instead of about 200 MB for a
  24 MP one. The window's size in device pixels is noted each frame
  (`Viewer::screen`). The file's bytes aren't kept either, only what was
  learned from them.
- Stepping onto a neighbour that is ready shows it immediately, with no
  decode, from those textures; like any image shown at screen size it is
  decoded in full when that is needed. Stepping onto one still
  decoding takes over that decode (`Viewer::awaiting`).
- The image being left is kept as a neighbour if it is unedited and still
  matches its file. Once it is off screen it is cut down to screen size, the
  textures it keeps still uploaded, so stepping back costs nothing.
- Anything that stops being a neighbour is dropped and its textures freed. A
  decode that hasn't started by then doesn't; one that has runs to its end,
  and its result is let go. Memory stays bounded at two screen-sized images
  besides the one on screen.
- Images over 36 MP aren't decoded ahead (decoding one briefly costs about
  9 bytes a pixel), except JPEGs, which are decoded small.
- A decoded copy is only used if the file's size and modification time
  still match.
- A file that is gone by the time its turn comes is stepped over.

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

An edit is made the moment it is asked for: it is added to `Doc::history`,
and from then on the image counts as edited, can be saved, and asks before it
is left. The picture follows in the background (`Viewer::catch_up` in
`viewer/edits.rs`), one step at a time, always toward the newest history; ten
quick presses of `R` are one or two steps, not ten. `load_gen` drops results
that land after another file was opened, the same idea as Leaf's
`render_generation`.

`Doc::route` picks the cheapest way to the picture with all the edits:

- **Only turns away** from a picture that is there: any number of rotations
  and flips are one of eight ways to lay the image out (`Pose`), so its
  textures' pixels are moved once, in blocks, by rows across cores. The
  texture that fills the window is turned first, in about a millisecond, and
  shown; the large ones follow.
- **A crop on top** of one that is there is cut from it, and its textures
  built again.
- **Undoing a crop** goes back to the whole picture from before it. Two of
  those are kept, up to 512 MB.
- Anything else starts from the file.

**Saving** writes the file's own pixels with the edits made to them
(`save::encode`), not the textures on screen, so it doesn't wait for those,
and undo and redo go on working after a save: `Doc::saved` is what the file
holds, `Doc::history` what the image should be, and they are compared to tell
whether there is something to save. A save takes the history as it is at that
moment; edits made while it runs are simply not in `saved` yet.

What goes into the file besides the picture: the camera details (with the
orientation reset, since the pixels are upright now, the size updated, and the
small preview dropped, since it shows the old picture), and the color profile
with the colors as they were. A JPEG that is only turned isn't decoded at all
when its size allows: `jpeg_turn.rs` moves its 8×8 blocks and turns each one,
which loses nothing. Otherwise JPEGs are written at quality 100, where every
quantization step is 1 and color isn't subsampled, so saving over a JPEG again
and again barely changes it (the files come out larger than at the usual 90
or so).

How the file is replaced (`save::put`):

1. The new file is written next to the target under a temporary name, flushed
   and synced, and every error on the way counts. A full disk leaves the
   target as it was.
2. A link is followed, so the file it points to is replaced and not the link.
   The permissions are carried over. A read-only file is refused.
3. If the target isn't the file that was opened any more (size or time
   differ), Still asks first.
4. The first time, the original goes to the Recycle Bin or Trash. Where there
   is none (some network drives), Still asks. After that the file is Still's
   own, and is replaced without another copy.
5. The new file is renamed into place. If that fails, the original comes back
   from the trash.

What Still would flatten it doesn't save over: an animation, a TIFF with
several pages and an icon with several sizes go to Save as, and the dialog says
why. So do HEIC and AVIF, which Still can't write.

Leaving an image with unsaved edits asks first, in Still's own dialog
(`viewer/ask.rs` and `ui/dialog.rs`, not the system message box): Save / Save
as… / Don't save / Cancel, with Enter for Save and Esc for Cancel. Every other
question looks the same. While it is up the root key context is `Dialog` (and
`Settings` while that is open), so no viewer shortcut fires underneath it. Every way out
goes through `Viewer::leave_then`: open, drop, previous / next, `Ctrl Q`
(every window is asked, `family::quit`), `Ctrl W`, an update, and the window's close button
(`on_window_should_close`, or `Quit` where Still draws the button itself).
Save runs the deferred step only once the file is written; cancelling the
name picker or a failed save keeps the image open.

## Animations

`animation::play` decodes on a thread of its own into a channel that holds two
frames, so memory doesn't grow with the length of the animation. The viewer
takes the next frame only after the last one was painted (`viewer/playing.rs`):
a paused, covered or minimized window stops the whole chain without anyone
telling it to. Edits are made to each frame as it comes.

## Clipboard, printing and the trash

Each behaves the same on the three systems; what differs is behind one small
module.

- **Copy** puts pixels in the clipboard (arboard). **Paste** opens a copied file,
  or copied pixels as an image without a file: it counts as unsaved.
- **Print** uses the system's dialog: the print dialog and GDI on Windows,
  `NSPrintOperation` on macOS, the desktop's print portal on Linux with a PDF of
  the page. Without a portal, the printers CUPS knows are offered in a dialog of
  Still's. `tests/print_macos.rs` prints to a file on macOS, where printing needs
  the main thread. The page is the same everywhere: the image as large as it fits, the
  paper turned to match.
- **Images to PDF** decodes one image at a time (JPEGs no larger than needed) and
  keeps only the JPEG made of it, at most 2,400 px a side, so memory follows the
  largest image and not their number. The file is written like any save: whole or
  not at all, and closing the window waits for it.
- **Delete** moves the file to the Recycle Bin or Trash, steps on, and `Ctrl Z`
  with no edits to undo brings it back. If there is no trash, Still asks
  before deleting for good.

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
  `load_gen`, Leaf's `render_generation`), and a flag a decode looks at before
  it starts.
- **Replaced textures are freed explicitly** with `drop_image` two
  ticks after the render that leaves them out, through a `retired` list (Still, Reel) or on cache eviction (Leaf).
- **Wake-ups are coalesced.** Reel's capacity-one channel, Leaf's
  `WakeSignal` and its 700 ms debounced settings save.
- **Memory has a stated bound.** Still: the open image, in full only while it
  is zoomed in or edited, two neighbours at screen size, two decodes at once, and 512 MB for the images from before the two latest crops. Leaf: 192 MB of rendered
  pages, 80 thumbnails, character boxes for 8 pages, and little for tabs in
  the background. Reel: a couple of frames; one that never reached the
  screen is freed as soon as it is replaced.
- **Release builds are tuned.** All three use `opt-level = 3`, thin LTO,
  one codegen unit, `panic = "abort"` and stripped symbols, and build
  dependencies at `opt-level = 2` even in debug so decoding isn't painfully
  slow while developing.

## Where it could go next

- **Remembered state.** Leaf's `settings.rs` (a small text file, debounced
  writes, no extra dependencies) would carry over directly for the last
  folder, window size or JPEG quality.
- **Reel's layout.** Its `player.rs` would split along the same lines as
  Still's `viewer/` and `ui/`.

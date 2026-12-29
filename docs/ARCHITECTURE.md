# Architecture

How Still is put together, and what keeps it fast. How it looks is in
[DESIGN.md](DESIGN.md), how it is built and shipped in [RELEASE.md](RELEASE.md).

Four rules run through all of it:

- **Nothing slow on the UI thread.** Reading, listing, decoding, building
  textures and saving run on GPUI's background executor, split across the cores
  with rayon where that helps. The UI thread only swaps in finished results.
- **Late results are dropped.** `load_gen` counts the files opened; what comes
  back for an earlier one is let go. A decode looks whether it is still wanted
  before it starts.
- **Memory has a bound.** The open image, in full only while it is zoomed in or
  edited; two neighbours at screen size; two decodes at once; and up to 512 MB
  for the pictures from before the two latest crops.
- **An idle window does nothing.** Frames are asked for only while something
  moves.

## Code layout

```text
src/
  main.rs         window, fonts, "Open with" events
  source.rs       opening a file: what it is, its pixels at a wanted size, what to keep of it for a save
  document.rs     display textures, turns and crops, folder listing. No UI: all of it can run off the UI thread
  save.rs         writing a file and putting it in place of another
  exif.rs         camera details: shown in the file info, carried over to the saved file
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
    typed.rs        numbers typed in the dock: the zoom level, a crop's width and height
    zoom.rs         layout, zooming smoothly around a point
    pointer.rs      clicks, drags, the wheel
    chrome.rs       on-screen message, full-screen controls, Settings, Escape
  ui/             drawing, one file per window region
    mod.rs          `Render for Viewer`, per-frame bookkeeping
    titlebar.rs     the file's name and info, undo, redo and Save, Open, Shortcuts, Settings
    stage.rs        the image, crop overlay, empty / loading / error states
    tiles.rs        painting the image from its textures, in tiles when it is very large
    dock.rs         the controls along the bottom, full-screen overlay
    dialog.rs       the questions
  family/         the look, the widgets, Settings and updates; copied between apps, see its README
  theme.rs        the look, plus the colors of the crop overlay and of the squares behind a transparent image
  platform.rs     app id, macOS menu and Dock icon, "Open with" paths
  assets.rs       icons and fonts compiled into the binary
```

Behaviour is in `viewer/`, drawing in `ui/`, and everything about files and
pixels in modules that know no window, so it can be tested without one.

To add a feature, put its state on `Viewer` in `viewer/mod.rs`, its behaviour
in the `viewer/` file for its concern (or a new one), and its drawing in the
`ui/` file for the region it appears in. Fields are `pub(crate)` so `ui/` can
read them; only `viewer/` changes them.

## From file to screen

1. **Folder listing.** When a file from a new folder opens, the folder is
   listed on the background executor (`list_folder`). Until it lands, the
   folder is just that one file, so a big folder never holds up the window.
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
5. **Free.** GPUI frees a texture once nothing refers to its image, with the
   first frame that does without it. Of images still in memory it keeps up to
   64 MB uploaded, so the neighbours show at once; what only undo needs is let go
   of with `drop_image` (`Viewer::show_edited`).
6. **Let go.** An image is shown from a copy of exactly the size it has in the
   window, each of its pixels one of the screen's (`Picture::fitted`). Once it
   has been fitted for 5 seconds, the larger textures, which only zooming in
   needs, go (`Viewer::rest_whole`): of a 50 MP photo's 250 MB, all but about
   10. They come back from the file. Not for an image with
   edits, a pasted one, or AVIF and HEIC, which are slow to decode again. And
   once nothing was drawn for a second, Windows gets back the memory that
   sending images to the graphics card took (`patches/README.md`).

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
quick presses of `R` are one or two steps, not ten. A crop is drawn on the
picture with all the edits, so one asked for or applied while that is still on
its way waits for it (`Viewer::crop_next`).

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

## The shared folder

`src/family` holds what Still has in common with other apps: the look, the
widgets, Settings, updates, and one running app for all windows. It is copied
between the repositories and must stay the same in all of them. What is in it and
the rules for changing it are in [its README](../src/family/README.md).

## Patches and the release build

Two dependencies are patched, `gpui_renderer_d3d11` for memory and start time on
Windows and `avif-decode` to build without an assembler:
[patches/README.md](../patches/README.md) says what and why.

Release builds use `opt-level = 3`, thin LTO, one codegen unit, `panic = "abort"`
and no symbols. Dependencies are built at `opt-level = 2` even in development, so
decoding isn't painfully slow there.

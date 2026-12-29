# Design

How Still's window works and why. The look it is drawn in (colors, type,
corners, icons, motion), the shared keys and the theme file are in
[`src/family/README.md`](../src/family/README.md). This file has what is
Still's own.

Three things decide most of it:

1. **The picture gets the window.** The dock holds what is used all the time;
   the rest is one click away in its More menu, or on a right click.
2. **Nothing in the dock moves under the pointer.** Buttons keep their place,
   and numbers have room for their longest value.
3. **The file is safe until you save.** What was done to it, and Save, stand at
   its name, and only while there is something to undo or save.

## Title bar

- **The file's name**, a button. The panel under it (`I`) has the name, its
  folder on one line, the dimensions, format and size, what the camera wrote
  (when, with what, the exposure) where it did, whether there are unsaved edits,
  Copy path and Show in folder. A file that can't be opened has
  one too. A long name is shortened, so that some of the bar is left to move
  the window by.
- **Undo, redo and Save**, right beside it. They come with the first edit and go
  when there is nothing left to undo, redo or save. Save is the one accent
  button. Where Still can't write over the file (HEIC, an animation), it says
  Save as… from the start. After a delete, undo brings the file back, and its
  tooltip names the file.
- At the right: the update button when there is an update, then Open, Shortcuts
  and Settings.

## The dock

| Group | Controls |
| --- | --- |
| Browse | previous, the place in the folder, next. Only when the folder has other images |
| Tools | rotate left, rotate right, crop, More |
| View | zoom out, the zoom level, zoom in, actual size or fit, full screen |

- **More** has both flips, Copy, Print, Save as, Images to PDF and Delete, with
  their keys. A right click on the picture opens much the same menu where the
  pointer is.
- **Actual size and fit** are one button that does whichever is the other one.
  It is dimmed for a small image, where both are the same.
- For an animation, Pause takes the place of rotate left, which moves to More.
- Click the zoom level to type a percentage; Enter applies it, Esc backs out.
- With islands each group is one of its own; with one bar, View goes to the far
  end. Where the window is too narrow, the groups wrap onto more rows.
- The empty screen has no dock. On the error screen only Browse is left.

## The picture

`Clear` in `src/viewer/zoom.rs` decides what a fitted picture keeps clear of:

| | Margin | Keeps clear of |
| --- | --- | --- |
| Islands | 14 px | the dock, all its rows |
| One bar | none | nothing: the bar takes its own room |
| Full screen | none | nothing: the controls come and go |
| Crop mode | 28 px | everything that floats, the full-screen title bar too |

What is left is the free area. A picture is centered on it at every zoom, and
once larger than it, runs on under the islands to the window's edges and can
be dragged out from under them.

A transparent picture stands on quiet squares, mixed from the theme's
background and foreground. They don't grow with the zoom. The Images page of
Settings (`src/prefs.rs`), Still's only one of its own, turns them off, for who
wants to see a picture on a plain ground.

**Zooming** glides to where it ends, fast at first and easing out, and looks
done after about 150 ms. Zooming again on the way carries on from what is on
screen.

## Crop mode

The dock's groups give way to crop's own: rotate and flip, the aspect ratios
with the portrait and landscape swap, the size in pixels with Reset, then Cancel
and Apply. Undo and Save are gone until the crop is finished.

Width and height are typed like the zoom level: a click or `S`, Tab for the other
one, Enter to set it, and Enter again to crop. What is typed is what is cut, to
the pixel. The frame grows or shrinks about its middle. With a ratio the other
side follows, without one it stays. More than the image has becomes all there is,
and a message says how much that is.

The frame has a thin line, a bracket at each corner and a short bar on each edge,
white with a dark edge so that they show on any picture. The one under the
pointer has the accent. Outside the crop the picture is dimmed. While the crop is
dragged it is dimmed less, to show what is being left out, and the
rule-of-thirds lines appear.

These colors (`src/theme.rs`) lie on the picture and not on the interface, so
they are the same on every theme.

## Full screen

The title bar's contents and the dock float over the picture, on islands or on
two bars, and fade out with the cursor after about 2 s without the pointer
moving. They stay while the pointer is over them, while something is open and
while cropping.

## Questions

Still asks in a dialog of its own: a title naming the file, one sentence, and
the answers. The one that loses something stands at the left, away from Cancel
(Esc) and the usual one (Enter) at the right. It needs an answer: a press beside
it does nothing.

It asks before unsaved edits are left, before it replaces a file that another
program changed or that has no Recycle Bin to go to, and before a delete that
can't be undone.

## States

- **Empty:** the app's icon, "Open an image", one button, and a card with the
  other ways to start: paste, several images to one PDF, all shortcuts. The
  formats are one quiet line at the end.
- **Loading:** a line along the top edge, while the picture before stays. The
  file's name in the middle if there was none and it takes a moment.
- **Error:** what happened, the file's name, the reason, Show in folder and Open
  another file.
- **A file held over the window:** a rounded frame in the accent, inside the
  edges. It can be dropped anywhere.

## The app icon

`assets/brand/logo.svg` is a glass sun on a white water line, mirrored in slices
below, on a near-black tile lit from above. `logo-small.svg` is a simpler drawing
for 16 to 32 px. `build.rs` renders both.

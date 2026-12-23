# Design

How Still looks and why. It follows the house design, the same in Still,
[Reel](https://github.com/vyeos/reel) and [Leaf](https://github.com/vyeos/leaf):
soft panels, thin borders, quiet fills, islands floating over the content, and
one accent. The first part of this file is what all three share; the second,
from [Still's window](#stills-window) on, is Still's own.

## Principles

1. **The content is the interface.** The window is mostly the picture. The
   controls float over it on small islands and get out of the way in full
   screen.
2. **Quiet.** Everything is a thin veil of the foreground over the
   background. The accent is the only color, and it means something: this is
   on, this is selected, this is the one thing to do.
3. **Soft, not decorated.** Rounded panels, one hairline border, one shadow
   under what floats. No gradients, glows or tracked capitals. The app icon is
   the one thing with depth.
4. **Everything has a key.** Every action has a shortcut, tooltips name it,
   and `?` lists them all. Tab goes through the controls, Enter or Space
   presses the one with the ring, and Esc goes back to the content.
5. **Few settings.** Settings offers what most people would look for; the
   theme file has the rest.

## Shared keys

The apps answer the same keys for the actions they share. On macOS, Ctrl is
Cmd.

| Action | Keys |
| --- | --- |
| Full screen | `F` or `F11` |
| Leave full screen | `Esc`, once nothing else is open to close |
| Shortcuts | `?` |
| Settings | `Ctrl ,` |
| Zoom in / out | `Ctrl =` / `Ctrl -` |
| Fit | `Ctrl 0` |
| Actual size | `Ctrl 1` |

A shared action gets one key (two at most), not a key for every habit.

## The theme file

One file sets the look of every app: `theme.toml` in the folder the apps share
(`%APPDATA%\vyeos`, `~/Library/Application Support/vyeos`,
`~/.config/vyeos`). Open apps pick up a change within two seconds.

```toml
[look]                   # every app
background = "#141417"
foreground = "#fafafa"   # every grey, border and fill is mixed from these two
accent = ""              # "" = each app's own
corners = "soft"         # sharp, soft, round
bars = "islands"         # islands, bar
font = ""                # "" = Segoe UI Variable on Windows
mono_font = ""           # "" = JetBrains Mono
text_size = 100          # percent, 80 to 130

[still]                  # only what is different in Still
bars = "bar"
```

Settings > Look changes the same file, for all apps or only this one: the
fonts too, from what is installed, and the text size. Any other color is for
the file. Everything drawn has to
work in all of it: light and dark, each kind of corners, 80 to 130% text,
islands and one bar, and a change between them while the app runs.

## Color

Worked out in `src/family/look.rs` from the background, the foreground and the
accent. Drawing code calls `theme::*` and never names a color itself.

| Function | What it is | Use |
| --- | --- | --- |
| `window` | the background | title bar, empty and error screens |
| `stage` | background toward black, solid | behind the picture |
| `elevated` | a step above the background, solid | islands, messages, menus, dialogs, tooltips |
| `scrim` | black at 50% | behind a dialog |
| `border`, `border_strong` | foreground at 8%, 14% | dividers and controls; things that float |
| `fill`, `hover`, `active` | foreground at 6%, 9%, 14% | at rest; under the pointer; selected, open or pressed |
| `text`, `text_muted`, `text_faint` | foreground, 30% and up to 48% toward the background, `text_faint` never below 4.5 to 1 | main text; labels and idle icons; details and hints |
| `accent`, `accent_hover` | Still's is `#55b4d4`, a clear cyan | what is on, the primary button |
| `accent_subtle` | accent at 16% | behind something that is on |
| `on_accent` | near-black or white, whichever reads | text on the accent |
| `danger`, `on_danger` | `#f87171`, and what reads on it | errors; the close button under the pointer |

On a light background the accent is darkened until it reads. Something that is
on has the accent on `accent_subtle`; one choice among several has `active`
behind it and plain text.

## Type

| Role | Size | Weight |
| --- | --- | --- |
| Interface text | 13 | Regular; Medium for names and buttons |
| Buttons, tooltips, messages | 12.5 | Medium |
| Group heading | 12.5 | SemiBold, `text_muted` |
| Numbers that change, paths, keys | 11–12, mono | Regular |
| Page or dialog title | 16–17 | SemiBold |
| Empty screen headline | 22 | SemiBold |

- Windows' own Segoe UI Variable, and JetBrains Mono for numbers and keys, as in
  Hull, until other fonts are chosen in Settings. macOS and Linux get Barlow Semi
  Condensed for Segoe. The apps carry JetBrains Mono and Barlow (`assets/fonts`,
  SIL Open Font License).
- Every size goes through `fs()`, which applies the theme's text size.
- Sentence case everywhere. Short, plain copy: "Open an image". An error says
  what happened and stops.

## Shape and spacing

| Element | Size | Radius |
| --- | --- | --- |
| Dialog, Settings | 20 px inside | 16 |
| Island, on-screen message | 42 px tall, 5 px inside | 14 |
| Menu, file info | 5 px inside | 12 |
| Title bar cluster | 32 px tall | 10 |
| Button, icon button, field, segments | 30 px tall | 9 |
| Menu row, chip | 30, 28 px tall | 8 |
| Key cap | 20 px tall | 5 |

- Every radius goes through `r()`, which applies the theme's corners; full
  rounds through `pill()`.
- Spacing steps: 2, 4, 6, 8, 10, 14, 20 px. Islands stand 14 px from the edge
  and 8 px apart.

## Icons

- 24 × 24 view box, shown at 16 px. Strokes 1.7, round caps and joins, 2–3 px
  corners on boxes.
- They are in `src/family/icons`, the same files in every app, and Hull draws
  the same shapes. The same action has the same icon everywhere.
- Color comes from the element, never from the SVG.
- The window's buttons are drawn like the rest: 31 px boxes with the same
  hover, in the title bar's row. Close turns `danger`, with `on_danger` on it.
- **The app icon** (`assets/brand/logo.svg`) is a glass sun on a white water
  line, mirrored in slices below, on a near-black tile lit from above.
  `logo-small.svg` is a simpler drawing for 16–32 px. `build.rs` renders both.

## Motion

- Ease-out, 180 ms for what appears, 160 ms for a switch. What a key opens
  many times a day (Settings, dialogs) doesn't animate, and hover is instant.
- With Windows' animation effects off, nothing moves (`theme::still()`).

## Keys and focus

- What is open over the content has the keys: a menu, a dialog or Settings.
  Behind Settings only its own keys, `?` and `Esc` still work; behind a dialog
  or a menu nothing does. A picture never turns because someone typed in Settings.
- A dialog takes the keys as it opens, Tab stays inside it, and what had them
  gets them back.
- The ring is 2 px of the accent (of the text on an accent button), inside the
  control, so nothing moves. It shows only after Tab: a click presses a button
  but leaves the keys with the content.
- A right click opens a menu of what can be done there, the shortcut beside
  each row. What can't be done now is dimmed, not left out.

The widgets that follow all this are in `src/family/kit.rs`. Use them before
drawing something new, and change them in every app or in none.

## Still's window

**Title bar.** At the left, the file's name. It is a button: the panel under
it has the full path, the dimensions, format and size (and "Edited"), Copy path
and Show in folder. At the right, the update button when there is an update,
then Open, Shortcuts and Settings.

**The dock** has three groups:

| Group | Controls |
| --- | --- |
| Browse | previous, the place in the folder, next |
| Edit | rotate left and right, flip both ways, crop, undo, redo; then Save and Save as… |
| View | zoom out, the zoom level, zoom in, actual size, fit, full screen |

- Save fills with the accent while there are unsaved edits and is dimmed
  otherwise. It is as wide either way, and numbers have room for their longest
  value, so nothing in the dock moves under the pointer.
- Click the zoom level to type a percentage; Enter applies it, Esc backs out.
- With islands each group is one of its own; with one bar, View goes to the
  far end. In a window too narrow for all three (it goes down to 560 × 360)
  they wrap onto more rows.
- The empty screen has no dock. On the error screen only Browse is left, when
  the folder has other images.

**The picture.** `Clear` in `src/viewer/zoom.rs` decides what a fitted picture
keeps clear of:

| | Margin | Keeps clear of |
| --- | --- | --- |
| Islands | 14 px | the dock, all its rows |
| One bar | none | nothing: the bar takes its own room |
| Full screen | none | nothing: the controls come and go |
| Crop mode | 28 px | everything that floats, the full-screen title bar too |

What is left is the free area. A picture is centered on it at every zoom, and
once larger than it, runs on under the islands to the window's edges and can
be dragged out from under them.

**Crop mode** replaces the groups with the aspect ratios and the orientation
swap, the crop's size in pixels, and Cancel and Apply. The picture is dimmed
outside the crop; inside are rule-of-thirds lines. The frame is a hairline,
with a round handle at each corner and a short bar on each edge. These colors
(`src/theme.rs`) sit on the picture, so they are the same on every theme: the
accent is kept light even where a light theme darkens it.

**Full screen.** The title bar's contents and the dock float over the picture,
on islands or on two bars, and fade out after 2 s without the pointer moving,
with the cursor. They stay while the pointer is over them, while something is
open and while cropping.

**The unsaved-edits dialog** is Still's own, never the system's: a title
naming the file, one sentence, Don't save at the left, and Cancel (Esc),
Save as… and the primary Save (Enter) at the right. It needs an answer: a
press beside it does nothing.

**Zooming** glides to where it ends, fast at first and easing out, and looks
done after about 150 ms. Zooming again on the way carries on from what is on
screen.

**States.** Empty: the app's icon, "Open an image", one sentence, Open file
and Shortcuts, the formats. Loading: a line along the top edge while the
picture before stays; the file's name in the middle if there was none and it
takes a moment. Error: a red mark, what happened, the file's name, the reason,
and Open another file.

**Drag and drop.** A file dropped anywhere opens. While it is held over the
picture, that has an accent border and `accent_subtle` over it.

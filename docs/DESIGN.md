# Design

How Still looks and why. Still follows the same design guide as
[Reel](https://github.com/vyeos/reel/blob/main/docs/DESIGN.md), the video
player, and changes only the parts marked as per-app: the accent and the
brand mark. This copy describes the rules as Still uses them.

## Principles

1. **The content is the interface.** The window is mostly the user's image.
   Chrome sits in two thin bars, top and bottom, and disappears in full
   screen.
2. **Small and quiet.** 16 px icons in 30 px hit areas, 14 px text. Nothing
   competes with the image for attention. One accent color, used sparingly.
3. **Made, not generated.** No stock icon set, no system font, no default
   radius. The fonts are bundled and the icons are drawn for the app.
4. **Hardware, not web.** Think camera menus and broadcast gear: narrow type,
   thin lines, square corners, numbers in a mono with a fixed width. No
   gradients, glows, glass or bouncy motion.
5. **Everything has a key.** Every action has a shortcut. Tooltips name the
   shortcut, and `?` opens the full list. Keys shared with the sibling apps
   are the same in all of them (see Shared keys).
6. **One self-contained binary.** Icons and fonts are compiled in. The app
   looks the same on every machine and needs no installed fonts.

## Shared keys

Still, Reel and Leaf answer the same keys for the actions they share, so
moving between them needs no relearning. A new app binds these too, for
whichever of the actions it has. On macOS, Ctrl is Cmd.

| Action | Keys | Apps |
| --- | --- | --- |
| Full screen | `F` or `F11` | All |
| Leave full screen | `Esc`, once nothing else is open to close | All |
| Shortcuts panel | `?` | All |
| Zoom in / out | `Ctrl =` / `Ctrl -` | Still, Leaf |
| Fit (to window, or the page) | `Ctrl 0` | Still, Leaf |
| Actual size | `Ctrl 1` | Still, Leaf |
| Fit width | `Ctrl 2` | Leaf |

Tooltips and the shortcuts panel show these keys. Keep this list short: a
shared action gets one key (two at most), not a key for every habit.

## Type

| Role | Face | Size | Notes |
| --- | --- | --- | --- |
| Interface text | Barlow Semi Condensed | 14 px | Regular. Medium on buttons, SemiBold for headings. |
| Numbers, file details, keys | Azeret Mono | 11.5–12 px | Dimensions, zoom, file size, crop size, keyboard keys. |
| Small labels | Barlow Semi Condensed | 12 px SemiBold, capitals, tracked | "NO IMAGE", "CROP", group headings. |
| Headline | Barlow Semi Condensed | 26–28 px SemiBold | At most one per screen. |

- Both fonts are under the SIL Open Font License, bundled in `assets/fonts`
  and registered at startup with `cx.text_system().add_fonts(...)`.
- **Windows quirk:** DirectWrite lists the semi-condensed cut under the
  family "Barlow" with a narrower stretch, and GPUI looks fonts up at normal
  stretch. Ask for `"Barlow"` on Windows and `"Barlow Semi Condensed"`
  elsewhere (see `src/theme.rs`).
- GPUI has no letter spacing, so tracked capitals are built letter by letter
  (`label()` in `src/ui/widgets.rs`: 1.5 px between letters, 6 px between words).
- Sentence case everywhere except small labels. Short, plain copy: "Open an
  image to view it", not "Get started with your photo journey".

## Icons

Drawn for the app in a hairline style, in `assets/icons`.

- 24 × 24 view box, shown at 16 px.
- `stroke-width="1.5"`, `stroke-linecap="square"`, `stroke-linejoin="miter"`,
  `fill="none"`. Corners are sharp. Curves only where the object is round
  (the rotate arrows, the magnifier).
- Colors come from the element (`text_color`), never from the SVG.
- The window caption buttons (minimize, maximize, close) are thinner still
  (1 px) and follow the platform's look.
- The app icon (`assets/brand/logo.svg`) is the one place with gradients and
  depth: the same sun in glass on a white water line, mirrored in slices
  below, lit from above on a dark tile. Reel and Leaf are drawn the same way:
  a metal film reel, and a folded leaf. `logo-small.svg` is a simpler drawing
  for 16–32 px. The same icon is the mark
  in the title bar, at 16 px, and fills the empty screen beside the text, at
  240 px. Both are rendered from the SVGs by `build.rs`.

## Color

Cool charcoal surfaces with one cool accent, a clear cyan. The neutrals are
shared with Reel.

| Token | Hex | Use |
| --- | --- | --- |
| stage | `#111317` | Behind the image |
| chrome | `#1d2026` | Title bar and control bar |
| elevated | `#262a32` | Panels, tooltips |
| border | `#30353e` | Bar edges, dividers |
| border strong | `#3d434e` | Button and key outlines |
| hover | `#2a2e36` | Hover fill |
| active | `#343a44` | Pressed fill |
| text | `#dce0e5` | Main text |
| text muted | `#a2a8b5` | Secondary text, idle icons |
| text faint | `#6b7280` | Details, separators, hints |
| **accent** | `#55b4d4` | Crop frame, selected aspect, primary button, labels. **Per app.** |
| accent hover | `#7cc6e0` | |
| accent subtle | accent at 14% | Selected chip fill |
| on accent | `#0c1a20` | Text on the accent |
| crop shade | `#0b0c0f` at 72% | Outside the crop rectangle |
| danger | `#c42b1c` | Close button hover only |

The accent marks state ("this is on", "this is selected", "you are here").
Don't use it for decoration.

### Themes

The values above are **Charcoal**, the default theme. The Settings panel
(`Ctrl ,`, the sliders button in the title bar) offers three more built in
(Midnight, Graphite and the light Paper) and an accent on top of any of
them: the app's own, or one of seven shared ones (Cyan, Blue, Violet, Rose,
Orange, Amber, Green). A theme can apply to all three apps or to this one
only.

- **Saving** a theme puts it in the shared library, so Still, Reel and Leaf
  all list it. An accent picked on top of a theme isn't saved until you
  save it.
- **Export** writes the theme as a plain-text `.theme` file to send to
  someone; **Import** adds one to the library. The format is in
  `src/family/palette.rs`.
- Light themes darken the accent to keep it readable on light surfaces.
  Code never names a color itself: it calls `theme::*`, which reads the
  theme in use, so a new color goes in `Palette` (or is worked out in
  `Look::new`) for every app at once.

## Shape and spacing

- **The main window keeps the system's corner radius.**
- Everything inside is nearly square: panels 4 px; buttons, tooltips and
  on-screen messages 3 px; chips and keyboard keys 2 px.
- Title bar 34 px (38 px on macOS for the traffic lights), control bar 44 px.
  Icon buttons are 30 × 30 with a 16 px icon. Primary and secondary buttons
  are 32 px tall with 12 px padding.
- Spacing steps: 2, 4, 6, 8, 10, 12, 16 px. The empty state is one column
  centered in the window (at most 880 px): the text left, the mark right.

## Layout

- **Top bar:** brand mark, the file name, then app actions (open,
  shortcuts), then caption buttons. The name is a button: it opens the
  file-info panel (full path; dimensions, format, file size, "Edited"; Copy
  path, Show in folder).
- **Bottom bar:** browse and edit controls on the left (previous, next, the
  position in the folder, rotate, flip, crop, undo, redo, then the text buttons Save and
  Save as…), view controls on the right (zoom out, zoom level, zoom in, actual
  size, fit, full screen). Save fills with the accent while there are unsaved
  edits and is dimmed otherwise; bar text buttons are 28 px tall with 10 px
  padding. In a window too narrow for both groups, the right one moves to a
  second row, in crop mode too, so nothing is cut off. Click the zoom level to type a percentage; Enter applies it, Esc
  backs out.
- **Crop mode** swaps the bottom bar for the crop controls: label, aspect
  chips, orientation swap, the crop size in pixels, Cancel and Apply. The
  image gets a margin so every handle can be reached; outside the crop is
  shaded, inside shows rule-of-thirds lines, and the frame and its eight
  square handles are drawn in the accent.
- **Empty state:** small accent label, one headline, one sentence, a primary
  button with its shortcut inside, a secondary button, and the Still mark,
  large and faint, to the right and centered vertically.
- **Panels** (shortcuts) slide over the content from the right edge, with a
  scrim behind.
- **The unsaved-edits dialog** is Still's own, never the system's: a 440 px
  panel centered over a scrim covering the whole window, with the accent
  label "Unsaved edits", a headline naming the file, one sentence, and a
  footer with Don't save on the left and Cancel (Esc), Save as… and the
  primary Save (Enter) on the right.
- In full screen, both bars hide after a moment of no mouse movement, and
  the cursor hides with them. They stay while cropping.

## Motion

- Short and functional: 140 ms ease-out for on-screen messages.
- Zooming glides to where it ends, fast at first and easing out, and looks
  done after about 150 ms. Zooming again on the way carries on from what is on screen.
- Hover changes are instant (color only). Controls never move: no scaling, sliding or bouncing.
- One indeterminate loading line along the top edge while a file opens or an
  edit runs.

## States

Empty, loading, error, and the main working state. Each uses the same
pattern: accent label in capitals, a headline, one line of explanation and
one action.

<p align="center"><img src="assets/brand/logo.svg" width="96" alt="Still logo"></p>

# Still

A minimal, fast image viewer for the desktop, written in Rust with
[GPUI](https://gpui.rs). Runs on Windows, macOS and Linux.

<p align="center">
  <img src="docs/screenshots/viewing.png" alt="Still showing a dusk landscape, with the file's name in the title bar and a short row of controls below" width="900">
</p>

## Features

| Feature | Details |
| --- | --- |
| Open | File picker, drag and drop, paste, `still photo.jpg`, Open with. Left and Right step through the folder, and notice files that come and go |
| Formats | PNG, JPEG, HEIC, AVIF, WebP, GIF, TIFF, BMP, ICO. Camera rotation (EXIF) and color profiles are applied. [HEIC](#heic-photos) uses the system's decoder |
| Animations | GIF, WebP and APNG play; `Space` pauses |
| Zoom | Fit to window, actual size, and smooth zoom up to 3200%: with the keys (hold to keep going), the wheel or a pinch at the pointer. Drag or scroll with two fingers to pan, right out to the corners |
| Rotate and flip | 90° either way, mirrored horizontally or vertically |
| Crop | Freeform, the original ratio, 1:1, 4:3, 3:2 or 16:9, in portrait or landscape, or type the width and height in pixels. Rotate, flip or start again without leaving it |
| File info | Click the file's name, or press `I`, for its folder, dimensions, format and size, and when, with which camera and at what exposure a photo was taken. Copy path and Show in folder are there too |
| Transparency | Transparent images stand on quiet squares, which can be turned off |
| Save | Edits never touch the file until you save: **Save** (`Ctrl S`) writes them over it, **Save as** (`Ctrl Shift S`) writes a new file (PNG, JPEG, WebP, BMP, TIFF, GIF or ICO). Camera details and the color profile stay, and most JPEGs are rotated without any loss. The original goes to the Recycle Bin or Trash the first time. Leaving an edited image or closing the window without saving asks first |
| Undo and redo | Every rotate, flip and crop, back to the original and forward again, after a save too. The buttons stand at the file's name once there is something to undo |
| Images to PDF | `Ctrl Shift P` puts the images you pick into one PDF, each on an A4 page of its own, in the order of their names. Large photos are made smaller, so a stack of notes stays small enough to send |
| Copy and print | `Ctrl C` copies the image as shown, `Ctrl P` prints it on one page |
| Delete | `Delete` moves the file to the Recycle Bin or Trash and shows the next; `Ctrl Z` brings it back |
| Windows | Opening an image while Still runs shows it at once in a window of the running Still |
| Shortcuts | Press `?` in the app for the full list |
| Look | Dark or light, the accent, the fonts, the text size, the corners, and the controls as floating islands or one bar (`Ctrl ,`). The [theme file](src/family/README.md#the-theme-file) holds it all, with any other color; [Reel](https://github.com/vyeos/reel) and [Leaf](https://github.com/vyeos/leaf) follow the same one |
| Updates | Looks for a new release when it starts and every six hours, downloads it in the background, and installs it when you click **Update** in the title bar. Can be turned off in Settings |

<p align="center">
  <img src="docs/screenshots/crop.png" alt="Cropping at 16:9: the frame over the landscape, dimmed outside it, with the aspect ratios and the crop's size below" width="900">
</p>

<p align="center">
  <img src="docs/screenshots/edited.png" alt="After the crop: undo, redo, Save and Save as beside the file's name in the title bar" width="900">
</p>

## Shortcuts

On macOS, Ctrl is ⌘.

| Key | Action |
| --- | --- |
| `Ctrl O` | Open file |
| `Ctrl V` | Open the copied image |
| `←` `→` | Previous / next image in the folder |
| `Ctrl =` `Ctrl -` / wheel | Zoom in / out |
| `Ctrl 0` / `Ctrl 1` | Fit to window / actual size (double-click toggles) |
| `R` / `Shift R` | Rotate right / left |
| `H` / `V` | Flip horizontally / vertically |
| `C` | Crop: drag to move, resize or redraw the frame |
| `A` / `X` | While cropping: next aspect ratio / portrait or landscape |
| `S` | While cropping: type the width, `Tab` for the height |
| `Backspace` | While cropping: back to the whole image |
| `Enter` / `Esc` | Apply / cancel the crop |
| `Space` | Pause / play an animation |
| `Ctrl Z` | Undo, or bring back a deleted file |
| `Ctrl Y` or `Ctrl Shift Z` | Redo (⌘ Shift Z on macOS) |
| `Ctrl S` | Save the edits over the file |
| `Ctrl Shift S` | Save as a new file |
| `Ctrl C` | Copy the image |
| `Ctrl P` | Print |
| `Ctrl Shift P` | Several images to one PDF |
| `Delete` | Move to the Recycle Bin or Trash (⌘ Backspace on macOS too) |
| `I` | File info |
| Right click | The menu for this image |
| `F` / `F11` | Full screen (`Esc` leaves it) |
| `?` | All shortcuts |
| `Ctrl ,` | Settings |
| `Ctrl W` / `Ctrl Q` | Close the window / quit |
| `Tab` | Go through the controls; `Enter` or `Space` presses one, `Esc` goes back to the image |

## Large photos

Images open in the background and are drawn from a set of scaled copies, so a
50-megapixel photo in a small window draws as fast as a small one. A JPEG shows
at screen size first and in full once you zoom in. Rotating, flipping and
cropping always work on the full image. The images either side are read ahead at
screen size, so Left and Right are instant and a folder of large photos stays
light on memory.

## Install

Download the installer for your system from the
[latest release](https://github.com/vyeos/still/releases/latest):

| System | Download | |
| --- | --- | --- |
| Windows (x64) | [still-windows-x64-setup.exe](https://github.com/vyeos/still/releases/latest/download/still-windows-x64-setup.exe) | Run it. No admin rights needed. |
| macOS (Apple Silicon and Intel) | [still-macos.dmg](https://github.com/vyeos/still/releases/latest/download/still-macos.dmg) | Open it and drag Still to Applications. |
| Ubuntu, Debian | [still-linux-x64.deb](https://github.com/vyeos/still/releases/latest/download/still-linux-x64.deb) | `sudo apt install ./still-linux-x64.deb` |
| Fedora, openSUSE | [still-linux-x64.rpm](https://github.com/vyeos/still/releases/latest/download/still-linux-x64.rpm) | `sudo dnf install ./still-linux-x64.rpm` |

Or from a terminal (run again to update):

```powershell
irm https://raw.githubusercontent.com/vyeos/still/main/scripts/install.ps1 | iex
```

```sh
curl -fsSL https://raw.githubusercontent.com/vyeos/still/main/scripts/install.sh | sh
```

The macOS app isn't notarized, so the first time, open **System Settings →
Privacy & Security** and click **Open Anyway** next to Still (the terminal
install skips this).

### HEIC photos

HEIC is patented, so Still uses the decoder your system has:

- **macOS** has one.
- **Windows**: install *HEIF Image Extensions* and *HEVC Video Extensions* from
  the Microsoft Store.
- **Linux**: libheif and its HEVC plugin, which come along with Still where the
  system offers them. Otherwise install `libheif1` and `libheif-plugin-libde265`
  on Ubuntu and Debian, `libheif-freeworld` from RPM Fusion on Fedora.

Still says so when one is missing. AVIF needs nothing.

## Build

```sh
cargo run --release -- path/to/photo.jpg
```

Linux needs GPUI's usual X11/Wayland development packages; see
[`release.yml`](.github/workflows/release.yml). The screenshots use an image
from `cargo run --release --example make_demo_image -- dusk.jpg`.

## Status

Windows is the platform Still is developed and tested on. The macOS and Linux
builds run in CI but haven't had much real-world use yet; issues welcome.

[DESIGN.md](docs/DESIGN.md) says how the window works and why,
[ARCHITECTURE.md](docs/ARCHITECTURE.md) how the code is laid out and what keeps
it fast, and [RELEASE.md](docs/RELEASE.md) how releases are built.

Still is MIT licensed, and its icons are its own. It bundles
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) and, on macOS and
Linux, [Barlow Semi Condensed](https://github.com/jpt/barlow) (on Windows it uses
the system's Segoe UI Variable), both under the SIL Open Font
License (see `assets/fonts`).

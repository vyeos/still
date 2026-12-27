# Patched dependencies

- `xattr` 0.2.3 (pulled in by GPUI's HTTP client through `zed-async-tar`)
  uses `libc::ENOATTR`, which libc 0.2.190 removed on Linux and Android.
  This copy uses `ENODATA` there, the value `ENOATTR` always aliased. The only
  change is in `src/sys/mod.rs`. Drop the patch once GPUI moves to xattr 1.x.
- `avif-decode` 3.0.0 builds its AV1 decoder, `rav1d`, with hand-written
  assembly on x86, which needs the NASM assembler on the building machine. This
  copy leaves the assembly out everywhere (decoding is slower, the pixels are
  the same) and drops the command-line program. Only `Cargo.toml` differs. Drop
  the patch once the crate has a feature for it.
- `gpui` 0.2.2, only its Windows part (`src/platform/windows/`):
  - Pictures go to the graphics card through a few buffers of its own
    (`staging.rs`) instead of the driver's, and `release_upload_memory` gives
    back what they and freed pictures took. GPUI's own way left hundreds of
    megabytes behind after looking through large photos. A freed picture's
    texture is kept for the next one of the same size (what Reel needs for
    video). Changed: `upload`, `remove` and `push_texture` in `directx_atlas.rs`.
  - The textures curves are drawn in (`directx_renderer.rs`) are made for the
    first curve. Still draws none, and they took 65 MB of graphics memory.
  - The Direct3D device is made once instead of twice, and `start_graphics`
    makes it on a thread of its own while the rest of the app starts
    (`directx_devices.rs`, `platform.rs`). The driver takes 130 to 160 ms for it.
  - The list of system fonts isn't checked for changes at the start
    (`direct_write.rs`), which took 50 ms.

  Also: the two functions are exported, two numbers in `taffy.rs` have their
  type written out, and the examples, tests and docs are left out. Drop the
  patch with GPUI 0.3, which does the second and the fourth, and takes the
  first and `start_graphics` as Leaf has them.

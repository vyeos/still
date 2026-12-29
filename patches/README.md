# Patched dependencies

- `avif-decode` 3.0.0 builds its AV1 decoder, `rav1d`, with hand-written
  assembly on x86, which needs the NASM assembler on the building machine. This
  copy leaves the assembly out everywhere (decoding is slower, the pixels are
  the same) and drops the command-line program. Only `Cargo.toml` differs. Drop
  the patch once the crate has a feature for it.
- `gpui_renderer_d3d11` 0.3.0, which draws on Windows:
  - Pictures go to the graphics card through a few buffers of its own
    (`src/staging.rs`) instead of the driver's, and `release_upload_memory`
    gives back what they and freed pictures took. GPUI's own way left hundreds
    of megabytes behind after looking through large photos. Changed: `upload`
    and `remove` in `directx_atlas.rs`.
  - Large pictures without any color, like a scan, are stored at one
    byte a pixel instead of four (`is_gray` in `directx_atlas.rs`), with a
    shader of their own (`gray_sprite` in `shaders.hlsl` and `build.rs`).
  - No depth buffer, and no pass of its own for opaque rectangles
    (`directx_renderer.rs`, `shaders.hlsl`): they are drawn in order like
    everything else, as in GPUI 0.2. It took four bytes for every pixel of the
    window.
  - `start_graphics` makes the Direct3D device on a thread of its own while the
    rest of the app starts (`directx_devices.rs`). The driver takes 130 to
    160 ms for it.

  The copy is the same as in Leaf. Drop the patch once GPUI does this itself.

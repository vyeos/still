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

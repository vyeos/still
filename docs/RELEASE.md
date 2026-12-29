# Releasing

How Still is built, packaged and published.

- **One tag, one release.** Pushing a tag like `v2.3.0` builds every platform in
  CI, tests each installer and publishes a GitHub release. Nothing is built or
  uploaded by hand.
- **Fixed file names**, so `releases/latest/download/<name>` always points at the
  newest build. The README, the install scripts and the updater rely on them.
- **No admin rights.** Every installer works for the current user, or can, and
  uninstalls cleanly.

## Cutting a release

1. Bump `version` in `Cargo.toml`, the only place it is written, and run
   `cargo build` so `Cargo.lock` follows. Builds use `--locked`.
2. Commit, push to `main`, and wait for CI and the Release workflow (which runs
   when `Cargo.toml` or `Cargo.lock` changed) to pass. That Release run publishes nothing: it saves the build
   cache the tag's run starts from, so a tag pushed before it is done builds
   everything again.
3. Tag and push the tag, `v` plus the version:

   ```sh
   git tag v2.3.0
   git push origin v2.3.0
   ```

4. The workflow builds the platforms in parallel, tests each installer, and
   publishes the release with notes made from the commits since the last tag.

To try the packaging without publishing, run the Release workflow by hand from
the Actions tab. It keeps the files as workflow artifacts.

## Release files

| File | What it is |
| --- | --- |
| `still-windows-x64-setup.exe` | Inno Setup installer: Start menu, Open with, `PATH`, an entry in Settings > Apps |
| `still-windows-x64.zip` | Portable: unzip and run |
| `still-linux-x64.deb` | Debian, Ubuntu; installs to `/usr` |
| `still-linux-x64.rpm` | Fedora, openSUSE; the same contents |
| `still-linux-x64.tar.gz` | Any Linux: the binary, `.desktop` file and icon, used by `install.sh` |
| `still-macos.dmg` | Universal `.app` (Apple Silicon and Intel), ad-hoc signed |
| `SHA256SUMS` | The checksums the updater checks a download against |

When a name changes, change it here, in the header of `release.yml`, in the
install scripts, in `src/family/update.rs` and in the README's download links.

## Where things are

```text
.github/workflows/ci.yml        build and test on all three systems, every push to main and PR
.github/workflows/release.yml   build, package and test; publish on a version tag
installer/windows/still.iss     Inno Setup script
installer/linux/nfpm.yaml       .deb and .rpm definition
assets/linux/still.desktop      Linux launcher entry, with MimeType= for Open with
assets/brand/                   the app icon, see below
scripts/install.ps1             Windows install, update and uninstall from a terminal
scripts/install.sh              the same for Linux and macOS
scripts/macos-bundle.sh         builds the .app from a binary
```

## What each job does

Every job installs what it just built, checks the result, uninstalls it, and
checks that nothing is left.

**Windows** (`windows-latest`)
- Builds, zips the exe with the font license, and compiles the installer with a
  pinned Inno Setup.
- Installs with `scripts/install.ps1 -Installer <file>`, checks the exe, the
  Start menu shortcut, the Open with registry entry and `PATH`, and launches the
  app. If it exits that is only a warning, since runners may have no GPU.

**Linux** (`ubuntu-22.04`, whose older glibc lets the binary run on more
distributions)
- Builds, then packages `.deb` and `.rpm` with a pinned nfpm, and a `.tar.gz`.
- Installs the `.deb` with apt, checks the binary, the desktop entry and that
  `ldd` finds every library. Then the tarball, through `install.sh --archive`.

**macOS** (`macos-latest`)
- Builds for both processors and joins them with `lipo`.
- `scripts/macos-bundle.sh` makes the `.app`, `hdiutil` the `.dmg`.
- Installs the `.dmg` through `install.sh --archive`.

**Release** (`ubuntu-latest`, tags only) collects the files, writes `SHA256SUMS`
and publishes with `gh release create`.

## Installers

**Windows.** Per user by default, into `%LOCALAPPDATA%\Programs\Still`, with a
choice to install for everyone. The `AppId` in `still.iss` must **never change**:
Windows finds the installed app by it. `CloseApplications=yes` lets an update
replace a running exe.

**Linux.** `/usr/bin`, `/usr/share/applications` and `/usr/share/icons/hicolor`.
Libraries Still needs are under `depends`, optional ones under `recommends`,
separately for deb and rpm since the package names differ.

**macOS.** Not notarized, which needs a paid developer account, so the README
tells people to click Open Anyway once. Files the install script copies aren't
quarantined, so it isn't needed there.

**The install scripts** are piped from the `main` branch, so a change to them is
live as soon as it is pushed. They download the newest release and install it
for the current user, without `sudo`:

- Windows: runs the setup silently. `-Uninstall` removes it again.
- Linux: the binary to `~/.local/bin`, the launcher and icon to `~/.local/share`.
  Names the system packages that are missing.
- macOS: the app to `~/Applications`, with a link in `~/.local/bin`.

## Updates

Still updates itself from these releases (`src/family/update.rs`):

1. A few seconds after starting, then every six hours, it asks where
   `github.com/vyeos/still/releases/latest` leads and reads the version from the
   tag. The request goes through the system's `curl`, so Still carries no TLS
   library.
2. If the release is newer, it downloads the file for the way it was installed
   (the setup, the zip, the dmg or the tar.gz) into a folder only this user can
   get into, and checks it against `SHA256SUMS`. Without that file a release
   can't be installed by the app.
3. The title bar shows **Update to x.y.z**. A click checks the download once more
   and asks every window whether it may close. Then the setup runs silently with
   `/RELAUNCH=1`, which starts Still again; the other kinds are swapped in place,
   all or nothing, and restarted.

The checksums come from the same release as the files. They catch a broken or
changed download, not a release someone else published: that would take a
signature, made with a key only the owner has.

Copies from a package manager (.deb, .rpm) and development builds only announce
a release, with a link to its page. Settings has a switch to turn the checks off.

## App icon

`build.rs` renders `assets/brand/logo.svg` with `resvg`: a PNG for the window on
Linux and the Dock on macOS, and on Windows an `.ico` of 16 to 256 px, which the
installer uses too. Up to 32 px it is drawn from `logo-small.svg`. The macOS
bundle and the Linux packages take `assets/brand/icon-512.png`, which is in the
repository: make it again when the logo changes.

## Good to know

- A dependency can break on a new `libc` or runner image. Patch it under
  `patches/` with `[patch.crates-io]`, and say in
  [`patches/README.md`](../patches/README.md) why, and when to drop the patch.
- `.gitattributes` keeps images and fonts binary and shell and YAML files
  `eol=lf`. Without it, Windows checkouts break the scripts.
- Release builds on Windows have no console, which also hides `eprintln!`. Debug
  with a development build.

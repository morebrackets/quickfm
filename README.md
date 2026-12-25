# QuickFM

A modern, clean-room, blazing-fast Rust file manager with a refined COSMIC/Adwaita-inspired desktop UI, zero-delay hover directory prefetching, and power-user workflows.

Built with [Iced 0.14](https://iced.rs/) (pure Rust, GPU-accelerated `wgpu` + `tiny-skia` software fallback, native Wayland & X11) and strictly separated platform-agnostic core crates.

![QuickFM Detailed List View](docs/screenshot.png)

<details>
<summary>Thumbnail Grid View (SVG, WebP & PNG previews)</summary>

![QuickFM Thumbnail View](docs/screenshot-thumbnails.png)

</details>

## Highlights

- **Virtualized 100k+ File Viewport:** Custom `VirtualList` and `VirtualGrid` viewports with rubber-band marquee selection instantiate only visible widgets.
- **All 5 View Modes:** Icon (`Ctrl+1`), Compact (`Ctrl+2`), Thumbnail (`Ctrl+3`), Detailed List (`Ctrl+4` with toggleable Type/Permissions/Owner columns and grouping), and Miller Columns (`Ctrl+5`).
- **Dual-Pane & Power Navigation:** Dual-pane split (`F3`, H/V toggle, `Tab` focus switch, Commander `F5` copy / `F6` move), multi-tab browsing with pinned tabs & reopen closed (`Ctrl+Shift+T`), saved named workspaces, Places + GTK Bookmarks + lazy Directory Tree sidebar (`F9`), live debounced `notify` 9.0 watching, and optional Vim keybindings.
- **Transactional File Operations:** Non-blocking job queue with pause/resume/cancel, speed/ETA, smart conflict compare modal, `~/Templates` integration, freedesktop clipboard (`x-special/gnome-copied-files` + `text/uri-list`), inline smart rename (`F2`), and Undo/Redo journal (`Ctrl+Z` / `Ctrl+Shift+Z`).
- **Instant Search, Command Palette & Quick Look:** Live `nucleo-matcher` fuzzy/glob/regex filter (`Ctrl+F`), parallel `ignore` + content regex Find Files (`Ctrl+Shift+F`), Command Palette (`Ctrl+Shift+P`), zoxide-style Frecency Jump (`Ctrl+P`), XDG-cached thumbnails across List/Compact/Icon/Thumbnail views (PNG, JPEG, WebP, GIF, BMP, ICO, and `resvg`-rendered SVG/SVGZ), Quick Look (`Space` with EXIF images, vector SVGs, `syntect` highlighting, archive peek), and toggleable Inspector pane (`Ctrl+I`).
- **Power Utilities:** Interactive Bulk Rename Studio (regex capture groups, counters, case styles, date tokens, live diff & atomic rollback), 4-tab Properties modal (`Alt+Enter` with async recursive size, Unix `rwx`/octal chmod, Open With default MIME app, and BLAKE3/SHA-256/MD5 checksum verification), DES-EMA `.desktop` & TOML custom actions, async Git branch & file status badges, Disk Usage Analyzer with treemap canvas, and 3-stage BLAKE3 Duplicate Finder.
- **Unified Async VFS & Desktop Integration:** Native ZIP/TAR/TAR.GZ/TAR.ZST browsing, extraction & compression, browsable `trash:///`, pure-Rust `sftp://` (`~/.ssh/config` + SSH agent), Linux GVfs/FUSE bridge (`smb://`, `dav://`), `/etc/fstab` NFS/network shares and UDisks2 drive mount/unmount/eject with free-space bars, `org.freedesktop.FileManager1` D-Bus service (*"Show in Folder"*), native `xdg-desktop-portal` FileChooser backend (`--portal` for system-wide Open/Save dialogs in browsers & apps), `xdg-desktop-portal` theme sync, Wayland `xdg_activation_v1` window activation, single-instance Unix-socket IPC (`--daemon-mode`, `--new-win`, `--profile`, `--find-files`), 6 built-in + custom TOML theme packs, and optional embedded PTY terminal drawer (`--features terminal`).

## Footprint & Measurements

Measured on Ubuntu 26.04 LTS (`x86_64`, default release build with LTO + strip):

| Metric | QuickFM |
|---|---|
| Compressed `.deb` download | **5.29 MiB** (`15.1 MiB` installed binary) |
| Linked shared libraries (`ldd`) | **3** (`libc`, `libm`, `libgcc_s` — vs. 148 on GNOME Files) |
| Headless `--portal` daemon idle RSS | **10.3 MiB** |
| Idle GUI window RSS (`tiny-skia` / `wgpu` GPU) | **52.7 MiB** / **225 MiB** (includes Vulkan GPU driver pages) |
| Process launch (`--version` avg) | **1.6 ms** |

## Workspace Layout

```text
crates/
├── quickfm-core/     # Entry, natural sort, selection, jobs, undo, config, bulk rename, properties, git, vim, watcher, IPC, platform adapters
├── quickfm-vfs/      # Unified Location & VfsProvider (Local, Archive ZIP/TAR/ZST, Trash, pure-Rust SFTP, GVfs)
├── quickfm-search/   # nucleo fuzzy filter, parallel ignore/regex search, frecency index, disk usage analyzer, 3-stage BLAKE3 dedup
├── quickfm-preview/  # Bounded XDG thumbnail pool + Quick Look (EXIF images, syntect code, archive peek)
├── quickfm-linux/    # XDG MIME, Freedesktop icon themes, .desktop Open With & custom actions, GTK bookmarks, UDisks2, FileManager1, Portal
└── quickfm/          # Iced 0.14 desktop GUI binary (optional `--features gpu,sftp,terminal`)
packaging/            # .desktop, SVG icon, AppStream metainfo, man page, AUR, Flatpak, .deb, .rpm
```

## Install via APT (Ubuntu / Debian)

Available for Ubuntu 24.04 LTS+, 25.x, 26.04 LTS+, and Debian 13+ (`amd64`) via the signed [MoreBrackets APT repository](https://morebrackets.github.io/apt/) (GPG fingerprint: `313C BACF A5C7 679F 8FE0 B8C2 FA52 F9BB D7C4 337A`):

```bash
# 1. Add the MoreBrackets archive signing keyring once
curl -fsSL https://morebrackets.github.io/apt/morebrackets-archive-keyring.gpg \
  | sudo tee /usr/share/keyrings/morebrackets-archive-keyring.gpg >/dev/null

# 2. Add the APT repository (DEB822 format)
cat <<'EOF' | sudo tee /etc/apt/sources.list.d/morebrackets.sources >/dev/null
Types: deb
URIs: https://morebrackets.github.io/apt
Suites: stable
Components: main
Signed-By: /usr/share/keyrings/morebrackets-archive-keyring.gpg
EOF

# 3. Install QuickFM (and optionally QuickView from the same repo)
sudo apt update && sudo apt install quickfm

# 4. Optional: set QuickFM as your default file manager & system Open/Save file chooser
quickfm --set-default
```

Updates arrive automatically with `sudo apt update && sudo apt upgrade`. You can also download standalone `.deb` packages directly from [GitHub Releases](https://github.com/morebrackets/quickfm/releases).

## Build from Source

```bash
# Default release build (GPU-accelerated wgpu + tiny-skia fallback)
cargo run --release

# Enable optional pure-Rust SFTP or embedded PTY terminal drawer
cargo run --release --features sftp,terminal
# Or enable everything:
cargo run --release --all-features

# Minimal software-only build (tiny-skia only, no wgpu)
cargo run --release --no-default-features

# Install for the current user (binary, desktop entry, default folder handler,
# FileManager1 "Show in Folder" D-Bus service, and XDG FileChooser portal backend)
./scripts/install.sh

# Register the system-wide XDG FileChooser portal descriptor (Open/Save dialogs in other apps)
sudo ./scripts/install.sh --portal-system && systemctl --user restart xdg-desktop-portal

# Run all workspace tests & Clippy checks
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

> **Tip for non-sandboxed browsers & GTK/Qt apps:** `./scripts/install.sh` writes `GTK_USE_PORTAL=1` and `QT_QPA_PLATFORMTHEME=xdgdesktopportal` to `~/.config/environment.d/60-quickfm-portal.conf`. Log out and back in once (or launch `.deb` Chrome/Brave with `GTK_USE_PORTAL=1`) so Open/Save dialogs route through QuickFM's XDG FileChooser portal.

## Key Shortcuts

| Shortcut | Action |
|---|---|
| `Alt+Left` / `Alt+Right` / `Alt+Up` | Back / Forward / Parent directory |
| `Ctrl+1` .. `Ctrl+5` | Icon / Compact / Thumbnail / List / Miller Columns |
| `Ctrl+L` | Edit path / URI bar with `Tab` auto-complete |
| `F3` / `Shift+F3` / `Tab` | Toggle Dual-Pane / H-V Split / Switch active pane |
| `F5` / `F6` | Cross-pane Copy / Move (`F5` refreshes single-pane; `Ctrl+R` refreshes) |
| `F9` | Toggle sidebar (Places + Bookmarks / Directory Tree) |
| `Ctrl+Shift+P` / `Ctrl+P` | Command Palette / Frecency Jump & Tab Switcher |
| `Ctrl+F` / `Ctrl+Shift+F` | Focus fuzzy filter / Parallel recursive Find Files |
| `Space` / `Ctrl+I` / `Alt+Enter` | Quick Look / Toggle Inspector / Properties & Checksums |
| `F2` / `F4` / `` Ctrl+` `` | Inline Smart Rename / External Terminal / Embedded PTY Drawer |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / Cut / Paste (Freedesktop URI-list compatible) |
| `Delete` / `Shift+Delete` | Move to Trash / Permanent Delete |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / Redo |
| `Ctrl+T` / `Ctrl+W` / `Ctrl+Shift+T` | New Tab / Close Tab / Reopen Closed Tab |
| `Ctrl+H` / `Ctrl+D` / `Ctrl+S` | Toggle Hidden / Bookmark Folder / Select by Pattern |

## Publishing a New Release to APT

1. Bump `version` in `Cargo.toml`, commit, and push `main`.
2. Tag and push the release:
   ```bash
   git tag -a v1.0.1 -m "QuickFM v1.0.1"
   git push origin v1.0.1
   ```
   GitHub Actions ([release.yml](.github/workflows/release.yml)) builds an `ubuntu-24.04` `.deb` package and attaches it to the GitHub Release.
3. Republish the signed APT repository immediately (or let its daily scheduled sync pick it up automatically):
   ```bash
   gh workflow run publish-apt.yml -R morebrackets/apt
   ```
   *(Optional: add a fine-grained GitHub PAT with `Contents: Read & Write` on `morebrackets/apt` as repository secret `APT_DISPATCH_TOKEN` so tagged releases automatically trigger `publish-apt.yml` right away.)*

## License

Released into the public domain under [The Unlicense](LICENSE). Do anything you want with it—zero requirements.

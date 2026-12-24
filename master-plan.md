# QuickFM Master Plan

> **Vision:** Build a modern, clean-room, blazing-fast Rust file manager inspired by [PCManFM](https://github.com/lxde/pcmanfm) (`lxde/pcmanfm` + `libfm`) and elevated with the best modern features from Dolphin, COSMIC Files, Yazi, Directory Opus, macOS Finder, and Everything.

- **Repository:** `morebrackets/quickfm`
- **License:** The Unlicense (Public Domain — zero requirements)
- **UI Toolkit:** [Iced](https://iced.rs/) `0.14` (pure Rust, GPU-accelerated `wgpu` + `tiny-skia` software fallback, native Wayland & X11)
- **Platform Scope:** Linux-first with strict platform-agnostic core crates for future macOS and Windows parity

---

## 1. Core Ethos & Non-Negotiable Performance Budgets

PCManFM earned decades of loyalty for one reason above all else: **it respects your machine.** QuickFM preserves that zero-bloat discipline while eliminating C/GTK memory hazards, synchronous stalls, and dated UX friction.

### Design Tenets

1. **Zero UI-Thread Blocking:** Never execute synchronous `std::fs`, archive decompression, thumbnail decoding, Git queries, D-Bus calls, or network I/O on the Iced UI thread.
2. **Core / UI Separation:** All filesystem state, VFS providers, search, thumbnails, sorting, undo journals, and job scheduling live in GUI-independent crates that can be unit-tested and benchmarked headlessly.
3. **Clean-Room & Standards-Compliant:** Interoperate seamlessly with existing Linux desktop conventions (Freedesktop MIME, Icon Themes, Thumbnail Managing Standard, Trash, `FileManager1` D-Bus, UDisks2, GTK bookmarks, `~/Templates`, and `~/.local/share/file-manager/actions/*.desktop`) without depending on GLib/GTK.
4. **Progressive Complexity:** Out of the box, QuickFM looks and feels as clean and immediate as PCManFM. Power features (dual-pane, Miller columns, command palette, Quick Look, bulk rename, Vim keymap, disk analyzer, duplicates) are 1 keystroke away and cost zero resources when unused.

### Performance & Quality Budgets

| Metric | Target Budget | Verification Method |
|---|---|---|
| Cold startup to first interactive frame | **< 40 ms** (warm filesystem cache) | Automated startup timing harness |
| Idle memory footprint (single tab) | **< 35 MB RSS** | `/proc/self/status` `VmRSS` benchmark |
| 100,000-file directory load | **< 150 ms** to first interactive paint | Synthetic benchmark dir + virtualized Iced list |
| Scroll & transfer frame rate | **60–120 FPS** (0 dropped UI frames during copy) | Iced frame timing during active 10 GB transfer |
| Release binary size (LTO + strip) | **< 12 MB** (default features) | CI release artifact check |
| Encoding & permission safety | **0 panics** on non-UTF-8 Linux paths, broken symlinks, or `EACCES` | Property & edge-case integration tests |

---

## 2. Complete PCManFM (`lxde/pcmanfm` + `libfm`) Feature Parity Matrix

Every major capability from `lxde/pcmanfm`, `libfm`, and `pcmanfm-qt` audited and mapped to QuickFM:

| Domain | PCManFM / LibFM Feature | QuickFM Design | Target |
|---|---|---|---|
| **Tabs** | Multi-tab browsing, middle-click open in tab, drag-to-tab | Full tab strip + tab pinning + reopen closed tab (`Ctrl+Shift+T`) + drag-to-tab | v0.1 / v0.4 |
| **Split View** | Dual-panel mode (`F3`), horizontal or vertical | Independent tab stacks per pane, `Tab` focus toggle, Commander-style `F5` copy / `F6` move across panes | v0.4 |
| **Location Bar** | Toggleable editable path entry & clickable breadcrumb buttons | Interactive breadcrumb bar that flips to editable path bar on click or `Ctrl+L` with Tab auto-completion | v0.3 |
| **History** | Back (`Alt+Left`), Forward (`Alt+Right`), Up (`Alt+Up`), Home, Reload (`F5`) | Implemented in v0.1; add back/forward history dropdown menus | v0.1 / v0.4 |
| **Sidebar** | Switchable **Places/Bookmarks** and **Directory Tree** modes; collapsible (`F9`) | Places + Devices + shared XDG Bookmarks (`Ctrl+D`) + lazy-expanded Directory Tree view | v0.1 / v0.4 |
| **View Modes** | Icon (`Ctrl+1`), Compact (`Ctrl+2`), Thumbnail (`Ctrl+3`), Detailed List (`Ctrl+4`) | All 4 classic views + **Miller Columns (`Ctrl+5`)** — all viewport-virtualized | v0.3 / v0.4 |
| **Sorting & Filtering** | Name, Size, Type/MIME, Modified, Owner, Permissions; dirs-first; case sensitivity; natural sort | Natural alphanumeric sort (`natord`), configurable dirs-first, column visibility/widths, optional Group-By | v0.1 / v0.3 |
| **Hidden / Backup** | Toggle hidden dotfiles (`Ctrl+H`) and backup files (`~`) | Implemented hidden toggle; add backup-file filter toggle | v0.1 / v0.3 |
| **Per-Folder Settings** | Remember view mode, sort order, and hidden toggle per directory | Stored cleanly in `~/.local/state/quickfm/` (avoids littering folders with `.directory` files unless opted in) | v0.3 |
| **Selection** | Single/double-click activation, `Shift`/`Ctrl` multi-select, marquee drag-select, `Ctrl+A`, Invert, Select by Pattern (`Ctrl+S`) | Full multi-selection state + keyboard cursor navigation + rubber-band marquee selection | v0.2 / v0.3 |
| **Clipboard & DnD** | Copy/Cut/Paste + Drag & Drop across tabs, panes, and external apps (including `text/uri-list` / XDS) | Cross-app freedesktop clipboard (`x-special/gnome-copied-files` + `text/uri-list`) + internal/external DnD | v0.2 / v0.3 |
| **Trash** | Safe delete (`Delete` → Trash), permanent delete (`Shift+Delete`), restore, empty trash | Native `trash` crate + browsable `trash:///` virtual view with original location & deletion timestamp | v0.2 / v0.7 |
| **Create New** | New Folder (`Ctrl+Shift+N`), Empty File, **`~/Templates`** integration | Scans XDG `Templates` directory for right-click *Create New* menu + inline naming | v0.2 |
| **Rename & Symlinks** | Rename (`F2`), Create Symlink, Copy Path | Smart inline rename (pre-selects filename stem before extension) + Create Symlink dialog | v0.2 |
| **Progress & Conflicts** | Transfer progress dialog + overwrite/skip/rename conflict prompt | Non-blocking multi-job queue drawer with pause/resume/cancel, speed/ETA, & visual conflict compare | v0.2 |
| **Batch Rename** | Pattern-based bulk file renaming | Full interactive Bulk Rename Studio (regex, capture groups, counters, case, date/EXIF tokens, live diff & rollback) | v0.6 |
| **Properties** | General info, MIME type, symlink target, recursive dir size, `chmod` permissions, `chown`, default app | Multi-tab Properties modal with async recursive dir size, octal + `rwx` permission editor, Open With default, & Checksums tab | v0.6 |
| **MIME & Icons** | Freedesktop MIME types, icon themes, `.desktop` *Open With* associations | Pure-Rust `xdg-mime`, `freedesktop-icons`, and `freedesktop-desktop-entry` | v0.3 |
| **Thumbnails** | Image/video thumbnails with EXIF orientation, max file-size limit, local-only option | Bounded async worker pool using shared `~/.cache/thumbnails/{normal,large}` (XDG Thumbnail Managing Standard) | v0.3 |
| **Live Watch** | Automatic refresh via `GFileMonitor` / `inotify` | Debounced `notify` 9.0 filesystem watcher per active directory | v0.4 |
| **Removable Media** | Auto-mount, mount/unmount/eject USB & external volumes via UDisks2 + PolicyKit | Pure-Rust `udisks2` + `zbus` async device monitor with eject safety & notifications | v0.7 |
| **Custom Actions** | User-defined context menu extensions in `~/.local/share/file-manager/actions/*.desktop` | Full `.desktop` action compatibility + modern TOML custom action definitions | v0.6 |
| **Terminal** | *Open Current Folder in Terminal* (`F4`) with configurable terminal emulator | Auto-detects `$TERMINAL` / installed terminals + user override in config (plus optional PTY drawer in v0.8) | v0.2 / v0.8 |
| **Archives** | Context menu extract/compress integration (`file-roller`/`xarchiver`) | **Native built-in** ZIP / TAR / `.tar.gz` / `.tar.zst` browsing, extraction, & compression + external tool fallback (7z/RAR) | v0.7 |
| **Find Files** | Integrated search (`--find-files`: name, content, size, date, MIME) | Multi-threaded `ignore` + `nucleo-matcher` + regex content search rendered in an interactive result tab | v0.5 |
| **Virtual / Remote FS** | `trash:///`, `archive://`, `sftp://`, `smb://`, `dav://`, `computer:///` | Native async `VfsProvider` trait (Local, Archive, Trash, pure-Rust `sftp://`) + optional Linux GVfs/FUSE bridge for SMB/WebDAV | v0.7 |
| **CLI & Daemon** | `--daemon-mode`, `--new-win`, `--profile=<name>`, `--find-files`, positional dir args | Single-instance Unix-socket / D-Bus IPC + `org.freedesktop.FileManager1` (`ShowItems`, `ShowFolders`) + profiles | v0.7 / v0.8 |
| **Non-UTF-8 Paths** | Safe display & operations on arbitrary Linux byte paths | All internal paths stored as `PathBuf`/`OsString`; lossy display only at render boundary | v0.1+ |
| **Desktop / Wallpaper** | `--desktop`, `--desktop-pref`, `--one-screen` (X11 root window wallpapers & desktop icons) | **Intentionally omitted from v1.0** — Wayland compositors own desktop surfaces; may live in an optional future `quickfm-desktop` crate | Out of scope (v1.0) |

---

## 3. Modern Differentiators ("Super Modern, Fast, and Better")

Beyond matching PCManFM feature-for-feature, QuickFM incorporates the highest-leverage modern workflows from **Dolphin, COSMIC Files, Yazi, Directory Opus, macOS Finder, Zed, and Everything**:

### 3.1 Virtualized Viewport Engine (100k+ Files at 60–120 FPS)
Standard Iced `column!`/`scrollable` creates widgets for every entry, degrading past ~5,000 items. QuickFM will implement custom **`VirtualList`** and **`VirtualGrid`** viewports that compute `[first_visible..last_visible]` from scroll offset + viewport height + overscan buffer, instantiating only ~40–100 widgets regardless of whether a directory has 50 files or 250,000 files.

### 3.2 Command Palette (`Ctrl+P` / `Ctrl+Shift+P`) & Frecency Jump
- **`Ctrl+Shift+P`:** Fuzzy-search any command, view mode, bookmark, theme, custom action, or preference.
- **`Ctrl+P`:** Instant frecency-ranked directory teleport (inspired by `zoxide`) + open-tab switcher so power users jump anywhere on disk in 3 keystrokes.

### 3.3 Quick Look (`Space`) & Toggleable Inspector/Preview Pane (`Ctrl+I`)
- **Images:** Fast async decode (`image`), EXIF auto-orientation, dimensions/color-depth metadata, zoom & pan.
- **Code, Config & Markdown:** Syntax-highlighted preview (`syntect`) with line numbers and safe head-buffering (never OOMs on multi-GB log files).
- **Archives:** Instant tree peek of `.zip` / `.tar.*` contents without extracting.
- **Metadata & Checksums:** File type, permissions, symlink target, media dimensions, and on-demand `BLAKE3` / `SHA-256` hashes.

### 3.4 Transactional Async Job Engine & Undo/Redo (`Ctrl+Z` / `Ctrl+Shift+Z`)
- All mutating operations (Copy, Move, Rename, Mkdir, Trash, Extract) execute through a dedicated async `JobManager` with live progress, transfer speed (MB/s), ETA, pause/resume, and cancellation.
- **Smart Conflict Resolution:** Side-by-side comparison of source vs. destination (size, modified timestamp, thumbnail, optional hash match) with *Overwrite*, *Overwrite if newer*, *Skip*, *Auto-rename*, and *Apply to all*.
- **Undo/Redo Journal:** Reversible moves, renames, folder creations, copies, and trash restores recorded in a bounded transaction log.

### 3.5 Miller Columns (`Ctrl+5`), Pinned Tabs & Saved Workspaces
- **Miller Columns:** macOS Finder / Dolphin-style multi-column hierarchy browser for rapid deep-tree exploration.
- **Pinned Tabs & Saved Workspaces:** Pin frequently used directories to the tab bar and save/switch named tab+pane layouts (e.g., *Dev*, *Media*, *Ops*) persisted across restarts.

### 3.6 Interactive Bulk Rename Studio
- Rename hundreds or thousands of selected files with composable rules: Find/Replace (plain & regex with capture groups), Sequential Numbering (padding/step/start), Case Conversion (snake/kebab/title/lower/upper), Insert/Trim, and Date/Metadata tokens.
- Live **Before → After diff preview** highlighting collisions before execution, plus **atomic rollback** if any rename fails mid-batch.

### 3.7 Developer & Power-User Native Features
- **Async Git Status Badges:** When browsing inside a Git worktree, displays the current branch pill and lightweight modified/untracked/ignored file badges on a background thread (zero overhead outside Git repos).
- **Optional Vim Keymap Mode:** Toggleable in `config.toml` — enables `j`/`k`/`h`/`l`, `gg`/`G`, `v` visual range selection, `/` live filter, `yy`/`dd`/`pp`, and `:` command bar while keeping standard desktop bindings as the default.
- **Terminal Integration:** Instant external *Open in Terminal* (`F4`) from v0.2, plus an optional **feature-gated embedded PTY terminal drawer** (`--features terminal`, v0.8) so minimal builds keep zero extra overhead.
- **Built-in Disk Usage Analyzer & Duplicate Finder:**
  - Async per-folder recursive size visualization (inline proportional bars & treemap view) to spot disk hogs without leaving QuickFM.
  - Fast duplicate finder using a 3-stage pipeline: group by exact file size → hash first/last 4 KiB → full `BLAKE3` hash.

### 3.8 First-Class Modern Linux Desktop Integration
- **`org.freedesktop.FileManager1` D-Bus Service:** Lets browsers (Firefox, Chromium), IDEs, and desktop apps call *"Show in Folder"* and have QuickFM focus and select the exact target file.
- **`xdg-desktop-portal` Theme Sync:** Automatically follows system dark/light preference and accent color, alongside customizable TOML themes (Adwaita-inspired, Catppuccin, Gruvbox, Tokyo Night).

---

## 4. Modular Workspace & System Architecture

### Crate Dependency Graph

```mermaid
flowchart TB
    subgraph UI["crates/quickfm (Iced 0.14 Binary)"]
        App["App State, Router & Keymaps"]
        Views["Virtualized Views\n(List / Icon / Compact / Thumb / Miller)"]
        Layout["Dual-Pane, Tabs, Sidebar & Workspaces"]
        Modals["Command Palette / Quick Look / Properties\nBulk Rename / Job Queue / Disk Analyzer"]
    end

    subgraph Core["Platform-Agnostic Core Crates"]
        QFCore["quickfm-core\nEntry, Natural Sort, History, Selection, Config,\nJob Queue, Undo Journal, Bulk Rename"]
        QFVfs["quickfm-vfs\nVfsProvider Trait: Local, Archive (ZIP/TAR/ZST),\nTrash, Pure-Rust SFTP"]
        QFSearch["quickfm-search\nnucleo Fuzzy, ignore Parallel Walk,\nContent Grep, Frecency, Disk Usage, BLAKE3 Dedup"]
        QFPreview["quickfm-preview\nXDG Thumbnail Pool, Image/EXIF,\nsyntect Code Highlight, Head-Buffered Text"]
    end

    subgraph Platform["Platform Adapters"]
        QFLinux["quickfm-linux (cfg target_os = linux)\nUDisks2/zbus, FileManager1 D-Bus, XDG MIME/Icons/.desktop,\nnotify Watcher, GTK Bookmarks, Portal Theme"]
        QFFuture["macOS / Windows Adapters (Post-v1.0)\nNative Volumes, Icons, Shell Integration"]
    end

    UI --> QFCore
    UI --> QFVfs
    UI --> QFSearch
    UI --> QFPreview
    UI --> QFLinux
    QFCore --> QFVfs
    QFVfs --> QFLinux
    QFLinux -. "portable trait boundary" .-> QFFuture
```

### Core Architectural Interfaces

1. **Unified Virtual Path & `VfsProvider` (`quickfm-vfs`):**
   ```rust
   #[derive(Debug, Clone, PartialEq, Eq, Hash)]
   pub enum Location {
       Local(PathBuf),
       Archive { archive: PathBuf, inner: PathBuf },
       Trash,
       Remote { scheme: String, authority: String, path: String },
       Search { query_id: u64, root: PathBuf },
   }

   #[async_trait]
   pub trait VfsProvider: Send + Sync {
       async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError>;
       async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError>;
       async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError>;
       async fn create_dir(&self, parent: &Location, name: &str) -> Result<Location, VfsError>;
       async fn rename(&self, from: &Location, to: &Location) -> Result<(), VfsError>;
       async fn remove(&self, loc: &Location, permanent: bool) -> Result<(), VfsError>;
   }
   ```
2. **Stale-Response Guarding:** Every tab/pane increments a monotonic `request_id: u64` on navigation; async results carry `(pane_id, tab_id, request_id)` and are discarded if superseded.
3. **Bounded Worker Pools:** Thumbnails, recursive folder sizing, Git status, and preview decoding run on dedicated bounded `tokio` semaphores with automatic cancellation tokens when the user navigates away.
4. **Incremental Crate Creation:** Crates are introduced only in the milestone that needs them (keeping the workspace clean and fast to compile).

### Verified Rust Crate Stack

| Subsystem | Crate(s) | Role |
|---|---|---|
| GUI & Async Runtime | `iced` (`0.14`), `tokio` (`1.55`) | Native GPU/software GUI + async multi-threaded runtime |
| Sorting & Formatting | `natord` (`1.0`), `humansize` (`2.1`), `chrono` (`0.4`) | Natural sorting, human sizes, local timestamps |
| Config & Serialization | `serde` (`1.0`), `toml` (`1.2`), `dirs` (`7.0`) | XDG config, profiles, workspaces, keymaps, themes |
| File Ops & Watching | `trash` (`5.4`), `notify` (`9.0`), `arboard` (`3.7`), `open` (`5.4`) | Trash, live `inotify` watch, clipboard, default launch |
| Search & Deduplication | `ignore` (`0.4`), `nucleo-matcher` (`0.3`), `regex` (`1.13`), `blake3` (`1.8`) | Parallel `.gitignore`-aware search, fuzzy scoring, fast hashing |
| Preview & Thumbnails | `image` (`0.25`), `syntect` (`5.3`) | Image decode/thumbnails + syntax-highlighted code previews |
| Archives & Remote VFS | `zip` (`9.10`), `tar` (`0.4`), `zstd` (`0.14`), `russh-sftp` (`4.0`) | Native archive browsing/packing & pure-Rust SFTP |
| Linux Desktop & Storage | `zbus` (`6.8`), `udisks2` (`0.4`), `freedesktop-icons` (`0.4`), `freedesktop-desktop-entry` (`0.8`), `xdg-mime` (`0.4`) | D-Bus `FileManager1`, drive mounting, icon themes, `.desktop` Open With & custom actions, MIME types |

---

## 5. XDG Standards & Configuration Layout

QuickFM strictly respects the XDG Base Directory Specification and interoperates cleanly with existing Linux desktop tools:

| Purpose | Path | Notes |
|---|---|---|
| Main config | `~/.config/quickfm/config.toml` | Human-editable TOML; hot-reloaded |
| Named profiles | `~/.config/quickfm/profiles/<name>/config.toml` | Selected via `quickfm --profile=<name>` |
| Keybindings | `~/.config/quickfm/keybindings.toml` | Overrides + `keymap = "default" \| "vim"` |
| Custom actions (TOML) | `~/.config/quickfm/actions.toml` | MIME/glob filters + shell command templates |
| Custom actions (PCManFM) | `~/.local/share/file-manager/actions/*.desktop` | Direct compatibility with existing PCManFM actions |
| Bookmarks | `~/.config/gtk-3.0/bookmarks` | Shared read/write with GTK dialogs & PCManFM |
| File templates | `~/Templates` (via XDG `TEMPLATES`) | Populates *Create New* context menu |
| Persistent state | `~/.local/state/quickfm/` | Open sessions/workspaces, per-folder view settings, frecency DB |
| Thumbnail cache | `~/.cache/thumbnails/{normal,large}/` | Shared XDG Thumbnail Managing Standard cache |

---

## 6. Phased Implementation Roadmap (v0.1 → v1.0)

### Phase 0 — Foundation *(Completed — v0.1)*
- [x] Workspace split (`quickfm-core` + `quickfm` Iced 0.14)
- [x] Async directory listing, tilde expansion, symlink-aware metadata
- [x] Multi-tab browsing, per-tab back/forward/up history, editable location bar
- [x] Places sidebar + Linux `/proc/mounts` discovery
- [x] Sortable columns (`Name`, `Size`, `Modified`), live filter, hidden toggle, dark/light toggle
- [x] Unit tests + Clippy `-D warnings` + GitHub Actions CI

---

### Phase 1 — Daily-Driver File Operations (`v0.2`)
**Goal:** Make QuickFM genuinely usable as a daily file manager for everyday file manipulation.

- **Selection Engine (`quickfm-core::selection`):**
  - Multi-selection with `Click`, `Ctrl+Click`, `Shift+Click` range, `Ctrl+A`, keyboard arrow/Home/End/PageUp/PageDown cursor movement, and type-ahead jump.
- **Async Job Queue & Conflict Resolution (`quickfm-core::jobs`):**
  - Copy, Move, Trash (`trash` crate), Permanent Delete, Create Directory, Create File from `~/Templates`, Create Symlink.
  - Non-blocking bottom/drawer job progress indicator (percent, current file, speed, ETA, cancel/pause).
  - Conflict resolution modal (Overwrite / Overwrite Newer / Skip / Auto-Rename / Apply to All).
- **Undo / Redo Journal (`quickfm-core::undo`):**
  - Reversible transaction stack (`Ctrl+Z` / `Ctrl+Shift+Z`) for rename, move, mkdir, copy, and trash operations.
- **Clipboard & Context Menu:**
  - Copy (`Ctrl+C`), Cut (`Ctrl+X`), Paste (`Ctrl+V`) with Linux freedesktop URI-list clipboard compatibility (`x-special/gnome-copied-files`, `text/uri-list`).
  - Right-click context menu on entries and empty space (*Open*, *Open in New Tab*, *Open in Terminal*, *Cut/Copy/Paste*, *Rename*, *Create New → Folder / File / Templates*, *Move to Trash*, *Delete Permanently*, *Copy Path*).
- **Inline Smart Rename (`F2`):**
  - Edits filename inline and automatically selects only the stem before the extension (preserving `.rs`, `.tar.gz`, etc.).
- **External Terminal (`F4`) & TOML Config (`quickfm-core::config`):**
  - Auto-detect system terminal (`$TERMINAL`, `ghostty`, `alacritty`, `kitty`, `wezterm`, `gnome-terminal`, `konsole`, `xterm`) + configurable override.
  - Persistent `~/.config/quickfm/config.toml` + session tab restore on startup.

**Exit Criteria:** Full copy/cut/paste/rename/trash/undo workflows verified via automated integration tests in temporary directories with zero UI freezes.

---

### Phase 2 — Virtualized Views, Icons, Thumbnails & Desktop Look (`v0.3`)
**Goal:** Achieve PCManFM's visual polish and 100k-file speed.

- **Virtualized Iced Viewports (`crates/quickfm/src/widgets/virtual_view.rs`):**
  - `VirtualList` (Detailed List) and `VirtualGrid` (Icon / Compact / Thumbnail views) rendering only visible items + small overscan buffer.
  - Rubber-band marquee drag-selection across items.
- **All 4 Classic PCManFM View Modes:**
  - Icon View (`Ctrl+1`), Compact View (`Ctrl+2`), Thumbnail View (`Ctrl+3`), Detailed List (`Ctrl+4`) with resizable/toggleable columns (`Name`, `Size`, `Type`, `Modified`, `Permissions`, `Owner`).
- **Breadcrumb + Editable Location Bar (`Ctrl+L`):**
  - Clickable path segment buttons that switch to an auto-completing path text input on `Ctrl+L` or empty-area click.
- **Linux Desktop Integration Crate (`crates/quickfm-linux`):**
  - MIME detection (`xdg-mime`), system icon theme resolution (`freedesktop-icons` with SVG/PNG rendering and LRU cache), and `.desktop` *Open With* submenu (`freedesktop-desktop-entry`).
- **Preview & Thumbnail Crate (`crates/quickfm-preview`):**
  - Bounded async thumbnail worker pool (`image`) honoring EXIF orientation, max file-size limits, local-only option, and shared `~/.cache/thumbnails/`.
- **Sorting, Per-Folder Settings & Drag-and-Drop:**
  - Natural alphanumeric sorting (`natord`), backup-file (`~`) toggle, optional grouping, per-folder view/sort persistence in `~/.local/state/quickfm/`, and internal/external drag-and-drop.

**Exit Criteria:** Synthetic 100,000-file directory opens in **< 150 ms**, scrolls smoothly at 60+ FPS, and stays under **35 MB idle RSS**.

---

### Phase 3 — Power Navigation: Dual-Pane, Tree, Live Watch & Workspaces (`v0.4`)
**Goal:** Deliver effortless multi-folder workflows and real-time responsiveness.

- **Dual-Pane Mode (`F3`):**
  - Horizontal or vertical split with independent tab stacks per pane, active-pane indicator, `Tab` focus switch, and one-key cross-pane Copy (`F5`) / Move (`F6`).
- **Miller Columns View (`Ctrl+5`):**
  - Multi-column hierarchical browser for fast deep-directory navigation.
- **Sidebar Modes & Bookmarks (`F9`):**
  - Switchable **Places + Bookmarks** and lazy-loaded **Directory Tree** sidebar modes.
  - Full read/write sync with `~/.config/gtk-3.0/bookmarks` (`Ctrl+D` to bookmark current folder).
- **Live Directory Monitoring:**
  - Debounced `notify` 9.0 watchers per open tab/pane so external filesystem changes update the listing automatically within ~150 ms without losing selection or scroll position.
- **Tabs, Workspaces & Optional Vim Mode:**
  - Pinned tabs, reopen closed tab (`Ctrl+Shift+T`), back/forward history dropdowns, and saved named workspaces.
  - Optional Vim keybinding preset (`keymap = "vim"` in `config.toml`: `j/k/h/l`, `gg/G`, `v`, `/`, `yy/dd/pp`).

**Exit Criteria:** External `touch`/`mv`/`rm` reflects in UI within 150 ms; dual-pane cross-copy/move and Vim navigation verified.

---

### Phase 4 — Instant Search, Command Palette & Quick Look (`v0.5`)
**Goal:** Eliminate hunting through nested folders and opening heavyweight apps just to inspect a file.

- **Search Crate (`crates/quickfm-search`):**
  - Live fuzzy/glob/regex filter bar (`/` or `Ctrl+F`) powered by `nucleo-matcher`.
  - Parallel recursive **Find Files** (`Ctrl+Shift+F` & CLI `--find-files`) powered by `ignore` + `nucleo-matcher` + optional content grep (`regex`), with filters for size range, modified date, MIME type, and `.gitignore` toggle.
  - Results open directly in a first-class **Search Results tab** supporting selection, preview, copy, and *"Open Containing Folder"*.
  - Lightweight **Frecency Index** tracking visited directories for instant `Ctrl+P` teleporting.
- **Command Palette (`Ctrl+Shift+P`):**
  - Fuzzy-searchable command launcher covering all actions, views, bookmarks, workspaces, and settings.
- **Quick Look (`Space`) & Toggleable Preview/Inspector Pane (`Ctrl+I`):**
  - High-speed image preview (EXIF, zoom/pan), syntax-highlighted source/config/Markdown (`syntect`), safe head-buffered text/log preview, archive listing peek, and metadata card.

**Exit Criteria:** Recursive search over a 50k-file source tree streams initial matches in **< 100 ms**; Quick Look opens images/code without blocking navigation.

---

### Phase 5 — Power Tools, Properties, Custom Actions & Dev Badges (`v0.6`)
**Goal:** Match and exceed PCManFM's power-user utilities without bloating the core UI.

- **Interactive Bulk Rename Studio:**
  - Multi-rule pipeline (Find/Replace + Regex capture groups, Sequential Counter, Case transform, Trim/Insert, Date/EXIF tokens) with live Before → After diff table, collision detection, and atomic rollback.
- **Properties Dialog (`Alt+Enter`):**
  - General tab (icon, name, MIME, symlink target, async recursive directory size & item count).
  - Permissions tab (Unix owner/group, `rwx` checkboxes + live octal editor, recursive apply option).
  - Open With tab (view/set default MIME application).
  - Checksums tab (async `BLAKE3`, `SHA-256`, `MD5` with verify-against-clipboard).
- **Custom Actions:**
  - Load PCManFM/DES-EMA actions from `~/.local/share/file-manager/actions/*.desktop` plus clean `~/.config/quickfm/actions.toml` definitions with MIME/selection filters.
- **Developer Ergonomics:**
  - Non-blocking Git branch pill & file status badges (modified/staged/untracked/ignored) when inside a repository.
  - *Select by Pattern* (`Ctrl+S`) and *Invert Selection*.

**Exit Criteria:** Bulk rename dry-run/rollback tests, `.desktop` custom action parser tests, and `chmod`/checksum verification pass in CI.

---

### Phase 6 — Native VFS, Archives, UDisks2 & Freedesktop D-Bus (`v0.7`)
**Goal:** Unify local files, archives, trash, removable drives, and remote servers under one clean async VFS.

- **VFS Crate (`crates/quickfm-vfs`):**
  - Refactor `quickfm-core` & UI onto the unified `Location` / `VfsProvider` trait.
  - **Native Archive VFS:** Browse `.zip`, `.tar`, `.tar.gz`, and `.tar.zst` read-only like ordinary folders; right-click *Extract Here*, *Extract To...*, and *Compress...* built-in (with optional fallback to external CLI tools for `.7z`/`.rar`).
  - **Browsable Trash (`trash:///`):** View original path & deletion date, restore individual items, or empty trash.
  - **Native SFTP (`sftp://`):** Pure-Rust `russh-sftp` provider reading `~/.ssh/config` and SSH agent keys.
  - **Optional Linux GVfs/FUSE Bridge:** Seamless access to `smb://`, `dav://`, and MTP phone mounts without pulling GLib into `quickfm-core`.
- **UDisks2 Volume Management (`quickfm-linux`):**
  - Live drive plug/unplug events via `udisks2` + `zbus`, one-click mount/unmount/safe eject, and free-space indicator bars in the sidebar.
- **`org.freedesktop.FileManager1` & Desktop Portal:**
  - Expose `ShowFolders`, `ShowItems`, and `ShowItemProperties` over session D-Bus so browsers and IDEs open and select files in QuickFM.
  - Sync system dark/light preference & accent colors via `xdg-desktop-portal`.

**Exit Criteria:** Browse inside `.zip`/`.tar.zst` seamlessly; mount/unmount USB device via UDisks2; `dbus-send` to `FileManager1.ShowItems` focuses and highlights target file.

---

### Phase 7 — Utilities, Daemon/IPC, Profiles & Optional Terminal (`v0.8`)
**Goal:** Complete the power-user toolkit and PCManFM's CLI/daemon workflow.

- **Built-In Disk Usage Analyzer:** Async recursive folder size bars & interactive treemap overlay to find large files/folders instantly.
- **Fast Duplicate Finder:** 3-stage pipeline (size grouping → edge-byte hash → full `BLAKE3` verification) with safe bulk selection (*keep newest/oldest/shortest path*).
- **Single-Instance IPC & CLI Parity:**
  - Unix domain socket IPC + `--daemon-mode` (instant window summon + background volume/D-Bus handling), `--new-win`, `--profile=<name>`, `--find-files`.
- **Optional Embedded Terminal Drawer (`--features terminal`):**
  - Feature-gated collapsible PTY drawer synced with the active pane's working directory (disabled by default in minimal builds).
- **Theme Packs:** Built-in & user-definable TOML themes (Adwaita-inspired, Catppuccin, Gruvbox, Tokyo Night).

**Exit Criteria:** Second `quickfm /path` invocation opens a tab in the running instance in **< 20 ms**; multi-profile isolation tests pass.

---

### Phase 8 — Hardening, Packaging & Cross-Platform Parity (`v1.0`)
**Goal:** Production polish, verified budgets, effortless installation, and portable adapters.

- **Performance & Memory Audit:** Profile cold start, RSS, and 100k-dir scrolling against every budget in Section 1; fix all regressions.
- **Wayland / Accessibility Polish:** Fractional scaling audit, keyboard-only full-app traversal audit, high-contrast theme verification.
- **Desktop Metadata & Packaging:**
  - `org.morebrackets.QuickFM.desktop`, SVG application icon, AppStream metainfo XML, man page (`quickfm.1`).
  - Packaging recipes for `crates.io`, AUR (`quickfm` / `quickfm-bin`), Flatpak (Flathub manifest), `.deb`, and `.rpm`.
- **Cross-Platform Parity (macOS & Windows):**
  - Implement platform volume discovery, native icon lookup, and trash/clipboard bridges behind the existing platform trait boundaries.

---

## 7. Testing & Benchmarking Strategy

1. **Headless Core Tests (`cargo test --workspace`):**
   - Every core feature (sorting, selection, job execution, conflict handling, undo/redo, bulk rename rules, archive VFS, search filters, `.desktop` action parsing, `/proc/mounts` parsing) MUST have deterministic unit & temp-dir integration tests with zero GUI dependency.
2. **Performance Benchmarks (`cargo bench` / synthetic fixtures):**
   - Generate deterministic 10k and 100k file fixtures to guard directory scan latency, natural sort speed, fuzzy filter latency, and memory usage on every release.
3. **CI Gates (`.github/workflows/ci.yml`):**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - Release binary size tracking & cross-platform compile checks (Linux + macOS + Windows for core crates).

---

## 8. Immediate Next Step (Phase 1 / v0.2 Kickoff)

When starting implementation of **v0.2**, execute in this order:
1. Add `quickfm-core::selection` (cursor + multi-select + range/select-all) + unit tests.
2. Add `quickfm-core::jobs` + `quickfm-core::undo` (async copy/move/trash/mkdir/rename/templates + conflict types + undo journal) + integration tests.
3. Add `quickfm-core::config` (TOML config load/save + session persistence + terminal detection).
4. Wire multi-select, inline `F2` rename, context menu, freedesktop clipboard (`Ctrl+C`/`X`/`V`), `F4` external terminal, undo (`Ctrl+Z`), and the non-blocking job progress drawer into `crates/quickfm`.

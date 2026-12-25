# QuickFM Architecture

QuickFM is a clean-room, modular Rust file manager built on [Iced 0.14](https://iced.rs/) with strict separation between GUI rendering and headless core/VFS/search/preview/platform crates.

## Core Design Principles

1. **Zero UI-Thread Blocking**
   - Directory scans, VFS operations, thumbnail decoding, Quick Look syntax highlighting, parallel recursive search, Git status queries, disk usage analysis, BLAKE3 deduplication, and UDisks2/D-Bus calls all run asynchronously on Tokio worker pools.
   - Tabs and preview requests carry monotonic `request_id` tokens so superseded async responses are safely discarded.
2. **Strict Core / UI Separation**
   - Every core crate (`quickfm-core`, `quickfm-vfs`, `quickfm-search`, `quickfm-preview`, `quickfm-linux`) has zero GUI dependencies and is unit- and integration-tested headlessly.
3. **Virtualized Viewport Engine**
   - `VirtualList` and `VirtualGrid` calculate `[first..last]` visible windows from scroll offsets and viewport bounds so 100,000+ file directories instantiate only ~40–80 Iced widgets per frame.
4. **Portable Platform Boundary**
   - `quickfm-core::platform::PlatformAdapter` isolates OS volume discovery, terminal defaults, hidden-file checks, and trash capabilities cleanly for Linux, macOS, and Windows while keeping Linux-specific D-Bus/XDG integrations inside `quickfm-linux`.

## Workspace Crates

- **`quickfm-core`**: `FileEntry`, natural sorting (`natord`), `NavigationHistory`, `SelectionState`, `JobSpec`/`spawn_job` with pause/cancel/conflict resolution, `UndoJournal`, `AppConfig`/`SessionState`/`FolderPreferencesStore`, Freedesktop URI-list `clipboard`, `BulkRenameSpec` atomic two-phase renamer, `properties` (recursive stats, Unix chmod, BLAKE3/SHA-256/MD5 checksums), async `git` status badges, `VimState`, debounced `DirectoryWatcher` (`notify` 9.0), Unix-socket `ipc`, and `platform` adapters.
- **`quickfm-vfs`**: Unified `Location` (`Local`, `Archive`, `Trash`, `Remote`, `Search`) and `VfsProvider` / `VfsRouter` covering local disk, native ZIP/TAR/TAR.GZ/TAR.ZST browsing & packing (with zip-slip protection), browsable `trash:///`, pure-Rust `sftp://` (`russh` + `russh-sftp` + `~/.ssh/config`), and Linux GVfs FUSE bridging (`smb://`, `dav://`).
- **`quickfm-search`**: `nucleo-matcher` fuzzy/glob/regex filtering, parallel `ignore` + `regex` Find Files, persisted `FrecencyIndex`, recursive `disk_usage` analyzer with treemap layout, and 3-stage `BLAKE3` duplicate finder with keep strategies.
- **`quickfm-preview`**: Bounded `ThumbnailPool` adhering to the XDG Thumbnail Managing Standard (`~/.cache/thumbnails/{normal,large}/`, EXIF orientation) and `quicklook` engine (`syntect` syntax highlighting with safe head-buffering, image metadata/zoom, archive peek, binary hex dump).
- **`quickfm-linux`**: XDG Shared MIME (`xdg-mime`), Freedesktop icon theme resolver (`freedesktop-icons`), `.desktop` *Open With* discovery & `mimeapps.list` defaults, DES-EMA `.desktop` + TOML custom actions, shared GTK 3 bookmarks, UDisks2 mount/unmount/eject + `statvfs` free space, `/etc/fstab` & `/proc/mounts` NFS/network share discovery, `org.freedesktop.FileManager1` D-Bus service, and `xdg-desktop-portal` appearance sync.
- **`quickfm`**: Iced 0.14 Elm-architecture desktop application with dual-pane split, tabs, Miller columns, lazy Directory Tree, Command Palette, Inspector pane, built-in/custom TOML themes, `clap` CLI + IPC client, and feature-gated `gpu` (`wgpu`), `sftp` (`russh`), and embedded PTY `terminal` drawer options.

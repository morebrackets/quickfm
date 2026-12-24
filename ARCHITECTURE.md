# QuickFM Architecture

QuickFM is a clean-room implementation of a lightweight graphical file manager inspired by PCManFM's speed and simplicity.

## Core Principles

1. **Core / UI Separation**
   - `quickfm-core` contains all filesystem logic, sorting, filtering, navigation history, places/volume discovery, and (planned) file transfer jobs. It has zero GUI dependencies so it remains easy to unit test and reuse across platforms or frontends.
   - `quickfm` is a thin Iced 0.14 Elm-architecture frontend (`State`, `Message`, `update`, `view`, `subscription`).

2. **Non-Blocking I/O**
   - Every directory scan runs asynchronously via `tokio` / `iced::Task`.
   - Each tab tracks a monotonic `request_id` so out-of-order responses from rapid navigation are safely discarded.

3. **Linux-First, Portable Core**
   - Platform-specific integrations (e.g., `/proc/mounts`, XDG bookmarks, Freedesktop icon themes, trash/udisks2) are isolated behind `#[cfg(target_os = "linux")]` modules inside `quickfm-core`, with cross-platform fallbacks so macOS and Windows can be added cleanly later.

## Roadmap (PCManFM Feature Parity & Beyond)

- **v0.1 (Current Foundation)**
  - Multi-tab browsing, history (Back/Forward/Up), editable path bar
  - Places sidebar + Linux mounted volumes discovery
  - Sortable columns (Name, Size, Modified) with directories-first ordering
  - Inline live filter, hidden-file toggle, keyboard shortcuts, open with default system app
- **v0.2 — Core File Operations**
  - Copy / Cut / Paste clipboard (including freedesktop `x-special/gnome-copied-files` / `text/uri-list`)
  - Async file operation queue with progress bar, conflict resolution, and cancellation
  - Create folder/file, inline rename (`F2`), move to Trash (`Delete`) and permanent delete (`Shift+Delete`)
  - Context menu & properties dialog
- **v0.3 — PCManFM Power Features**
  - Dual-pane mode (`F3`) with independent tabs/history per pane
  - Live directory watching via `notify` (auto-refresh on external changes)
  - Icon / Compact / Detailed List view modes
  - XDG bookmarks (`~/.config/gtk-3.0/bookmarks`) and removable media mounting
- **v0.4 — Polish & Speed**
  - Freedesktop icon theme lookup + asynchronous image thumbnail cache (XDG Thumbnail Managing Standard)
  - Recursive fast search (respecting `.gitignore` optionally)
  - Archive browsing (ZIP / TAR) and customizable user actions

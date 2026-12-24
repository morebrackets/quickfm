# QuickFM

A modern, clean-room, lightweight Rust file manager inspired by [PCManFM](https://github.com/lxde/pcmanfm).

Built with [Iced](https://iced.rs/) and a platform-agnostic Rust core (`quickfm-core`), targeting Linux first with portability to macOS and Windows in mind.

## Design Goals

- **Instant & lightweight:** Fast startup, low memory footprint, zero Electron/WebView overhead.
- **Never blocks the UI:** All directory reads and filesystem operations run asynchronously off the UI thread.
- **Classic desktop ergonomics:** Places sidebar, mounted volumes, tabs, editable path bar, sortable columns, and keyboard shortcuts.
- **Clean-room architecture:** Strict split between `quickfm-core` (filesystem, sorting, history, places, jobs) and `quickfm` (Iced GUI).

## Workspace Layout

```text
crates/
├── quickfm-core/   # Platform-agnostic file management engine (no GUI dependencies)
└── quickfm/        # Iced desktop GUI application
```

See [master-plan.md](master-plan.md) for the full PCManFM feature parity matrix, modern capabilities, and v0.1–v1.0 roadmap, and [ARCHITECTURE.md](ARCHITECTURE.md) for the high-level architecture summary.

## Getting Started

```bash
cargo run
```

Run tests:

```bash
cargo test
```

## Keyboard Shortcuts (v0.1)

| Shortcut | Action |
|---|---|
| `Alt+Left` | Back |
| `Alt+Right` | Forward |
| `Alt+Up` | Parent directory |
| `F5` | Refresh current directory |
| `Ctrl+H` | Toggle hidden files |
| `Ctrl+T` | Open new tab |
| `Ctrl+W` | Close active tab |
| `Escape` | Clear filter / selection |

## License

Released into the public domain under [The Unlicense](LICENSE). Do anything you want with it—zero requirements.

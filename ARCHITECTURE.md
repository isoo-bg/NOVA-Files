# NOVA Files — Architecture

## Module Separation

- `src/app.rs` — `gtk::Application` lifecycle, CSS theme provider, CLI URI open handling.
- `src/fs/` — Filesystem abstraction (`model.rs`, `ops.rs`, `conflict.rs`, `clipboard.rs`, `undo.rs`, `archive.rs`).
- `src/nav/` — Per-tab navigation history (`history.rs`) and XDG GTK bookmarks (`bookmarks.rs`).
- `src/search/` — Cancellable directory/recursive search engine with extension filters.
- `src/settings/` — XDG JSON config (`$XDG_CONFIG_HOME/nova-files/settings.json`).
- `src/sys/` — XDG user dirs, MIME default app launch, terminal fallback, disk free space.
- `src/ui/` — GTK4 window assembly using virtualized `gtk::ListView` + `SignalListItemFactory`.

## Key Trade-offs

- **GTK4 + GIO/GLib over Tauri/Electron**: Zero WebView/Chromium overhead (~35–50 MB target RSS vs 250+ MB).
- **No `libadwaita` hard dependency**: Ensures clean coexistence on LXQt, XFCE, and KDE without forcing GNOME HIG chrome.
- **System CLI wrappers for archives (`zip`, `tar`, `7z`)**: Smaller binary and battle-tested decompression without heavy Rust C bindings.

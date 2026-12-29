# NOVA Files (v0.2.1)

A fast, low-memory native Linux file manager written in **Rust** with **GTK4** and **GIO/GLib**, designed for older Linux computers (target reference: Intel Pentium E5400, 2 GB RAM, Intel G41, Lubuntu 24.04 / LXQt, X11).

## Implemented in v0.2.1
- **Virtualized Views (`src/ui/window.rs`, `src/fs/file_object.rs`)**: `gtk::GridView` and `gtk::ColumnView` (Name, Size, Type, Modified, Permissions) sharing a single `gio::ListStore` backed by `FileObject`.
- **Tab Isolation (`src/nav/request.rs`)**: Per-tab `NavHistory` and monotonic `RequestTracker` IDs for directory loads and searches; stale or closed-tab background results are discarded.
- **Bounded Background Worker Pool (`src/worker.rs`)**: 2-thread pool with `mpsc::sync_channel(16)` and non-blocking `try_spawn()`, surfacing clear status errors when saturated.
- **Off-Thread File Operations (`src/fs/ops.rs`, `src/ui/window.rs`)**: Directory listing, recursive search, folder/file creation, rename, XDG Trash, permanent deletion, copy/move, text preview reading (capped at 16 KiB), archive creation/extraction, and undo execution all run off the GTK main thread.
- **Validated Undo (`src/fs/undo.rs`)**: Checks preconditions before reversing `Rename`, `Move`, or empty-dir/file `Create`. Refuses silent overwrites, refuses non-empty folder removal, and preserves the action on queue saturation.
- **Hardened Archive Handling (`src/fs/archive.rs`)**:
  - Pre-checks `tar`/`tar.gz`/`tar.xz` (`-tv`), `zip` (`unzip -Z` + `-Z1`), and `7z` (`7z l -slt`) for path traversal (`..`), absolute paths, backslashes, null bytes, symlinks, hard links, and device/FIFO nodes.
  - Rejects destinations that are symlinks or contain pre-existing symlinks.
  - Extracts into a fresh private (`0700`) staging directory before publishing.
  - `create_archive()` stages sources from multiple parent directories into a private staging directory with non-colliding names before invoking `zip`/`tar`/`7z`.
  - **Residual security caveat**: Because external CLI extractors (`unzip`, `tar`, `7z`) are used, a TOCTOU window remains if the *archive file itself* is modified concurrently between inspection and extraction.
- **Linux Integration (`src/sys/mod.rs`, `src/nav/bookmarks.rs`, `data/`)**: XDG user directories, persistent GTK bookmarks (`~/.config/gtk-3.0/bookmarks`), mounted/removable volumes (`gio::VolumeMonitor`), `trash:///`, default app launch (`gio::AppInfo`), terminal fallback launcher, `.desktop` entry, AppStream metadata, SVG icon, and Debian packaging script.
- **Dialogs & Preview (`src/ui/dialogs.rs`)**: Properties dialog with POSIX `rwx` permission editor, text prompt dialogs, permanent deletion confirmation, and lazy preview panel (16 KiB text cap, 10 MiB image cap).

## Not Yet Implemented in the Native GTK4 App
- Interactive conflict-resolution modal (paste currently uses safe auto-rename).
- Drag-and-drop `DragSource`/`DropTarget` controllers.
- Dedicated GTK4 Settings dialog window.
- `org.freedesktop.FileManager1` D-Bus service.
- Multi-selection (`MultiSelection`).

## Interactive Web Prototype
The standalone interactive HTML prototype (`nova-files-prototype.html`) is **not** bundled inside this Rust source archive; see `DEPLOY_PROTOTYPE.md` for static hosting notes if you have exported it separately.

## Prerequisites (Ubuntu / Lubuntu 24.04)

```bash
sudo apt update
sudo apt install -y build-essential pkg-config libgtk-4-dev libglib2.0-dev zip unzip tar
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

## Build, Test & Run

```bash
cargo fmt --check
cargo check
cargo test
cargo build --release --jobs 2
./target/release/nova-files
```

On Intel G41 integrated graphics (X11), compare against the Cairo software renderer:

```bash
GSK_RENDERER=cairo ./target/release/nova-files
```

## Install / Uninstall

```bash
sudo install -Dm755 target/release/nova-files /usr/local/bin/nova-files
sudo install -Dm644 data/io.github.novafiles.NovaFiles.desktop /usr/local/share/applications/
sudo install -Dm644 data/io.github.novafiles.NovaFiles.svg /usr/local/share/icons/hicolor/scalable/apps/

# Uninstall
sudo rm -f /usr/local/bin/nova-files
sudo rm -f /usr/local/share/applications/io.github.novafiles.NovaFiles.desktop
sudo rm -f /usr/local/share/icons/hicolor/scalable/apps/io.github.novafiles.NovaFiles.svg
```

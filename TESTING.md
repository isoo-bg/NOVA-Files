# Testing & Performance Plan

## Automated Unit Tests

Run on a machine with `rustc` and `libgtk-4-dev`:

```bash
cargo test
```

Included unit tests cover:
- `fs::model`: size formatting, POSIX mode formatting, folders-first sorting.
- `fs::conflict`: automatic non-conflicting filename numbering.
- `nav::history`: back/forward stack and branch truncation.
- `search`: recursive search with extension filter and cancellation flag.

## Performance Benchmark Plan (Reference Hardware: E5400 / 2 GB RAM)

1. **Cold startup**: `/usr/bin/time -v ./target/release/nova-files`
2. **Idle RSS**: open `/home/$USER`, wait 5s, inspect `ps -o rss,comm -p $(pgrep nova-files)`.
3. **Large directory responsiveness**: open a folder with 5,000 files; verify smooth scrolling with `SignalListItemFactory` recycling.
4. **Renderer check**: compare default GL vs `GSK_RENDERER=cairo` on Intel G41 X11.

use std::path::{Path, PathBuf};

/// Reads/writes standard GTK bookmark format (~/.config/gtk-3.0/bookmarks)
/// so bookmarks interoperate cleanly with GNOME Files, PCManFM-Qt, and Thunar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub label: String,
    pub path: PathBuf,
}

pub fn bookmarks_file() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("gtk-3.0").join("bookmarks"))
}

pub fn load_bookmarks() -> Vec<Bookmark> {
    let Some(path) = bookmarks_file() else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    parse_bookmarks(&text)
}

pub fn parse_bookmarks(text: &str) -> Vec<Bookmark> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let mut parts = line.splitn(2, ' ');
            let uri = parts.next()?;
            let raw_path = uri.strip_prefix("file://")?;
            let path = PathBuf::from(raw_path);
            let label = parts
                .next()
                .map(str::to_string)
                .or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_else(|| raw_path.to_string());
            Some(Bookmark { label, path })
        })
        .collect()
}

pub fn save_bookmarks(bookmarks: &[Bookmark]) -> std::io::Result<()> {
    let Some(path) = bookmarks_file() else { return Ok(()) };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = String::new();
    for bm in bookmarks {
        out.push_str(&format!("file://{} {}
", bm.path.display(), bm.label));
    }
    std::fs::write(path, out)
}

pub fn add_bookmark(folder: &Path) -> std::io::Result<Vec<Bookmark>> {
    let mut list = load_bookmarks();
    if !list.iter().any(|b| b.path == folder) {
        let label = folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| folder.display().to_string());
        list.push(Bookmark {
            label,
            path: folder.to_path_buf(),
        });
        save_bookmarks(&list)?;
    }
    Ok(list)
}

pub fn remove_bookmark(folder: &Path) -> std::io::Result<Vec<Bookmark>> {
    let mut list = load_bookmarks();
    list.retain(|b| b.path != folder);
    save_bookmarks(&list)?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gtk_bookmark_lines() {
        let sample = "file:///home/user/Projects Projects
file:///mnt/usb
";
        let bms = parse_bookmarks(sample);
        assert_eq!(bms.len(), 2);
        assert_eq!(bms[0].label, "Projects");
        assert_eq!(bms[1].label, "usb");
    }
}

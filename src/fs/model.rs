use std::cmp::Ordering;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SortKey {
    Name,
    Size,
    Type,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SortOrder {
    Ascending,
    Descending,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub symlink_target: Option<String>,
    pub is_hidden: bool,
    pub size: u64,
    pub modified_unix: i64,
    pub content_type: String,
    pub permissions: String,
    pub mode: u32,
    pub icon_name: String,
}

impl FileEntry {
    pub fn extension(&self) -> Option<&str> {
        if self.is_dir {
            return None;
        }
        self.path.extension().and_then(|e| e.to_str())
    }
}

pub fn format_size(bytes: u64, is_dir: bool) -> String {
    if is_dir {
        return "—".to_string();
    }
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KiB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MiB", b / MIB)
    } else {
        format!("{:.2} GiB", b / GIB)
    }
}

pub fn format_mode_rwx(mode: u32) -> String {
    let mut s = String::with_capacity(9);
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        s.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        s.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        s.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }
    s
}

pub fn icon_for_entry(is_dir: bool, content_type: &str, name: &str) -> String {
    if is_dir {
        return "folder".to_string();
    }
    let lc = name.to_lowercase();
    if content_type.starts_with("image/") {
        "image-x-generic".into()
    } else if content_type.starts_with("audio/") {
        "audio-x-generic".into()
    } else if content_type.starts_with("video/") {
        "video-x-generic".into()
    } else if content_type == "application/pdf" || lc.ends_with(".pdf") {
        "application-pdf".into()
    } else if lc.ends_with(".zip")
        || lc.ends_with(".tar")
        || lc.ends_with(".tar.gz")
        || lc.ends_with(".tgz")
        || lc.ends_with(".tar.xz")
        || lc.ends_with(".7z")
    {
        "package-x-generic".into()
    } else if content_type.starts_with("text/")
        || lc.ends_with(".rs")
        || lc.ends_with(".toml")
        || lc.ends_with(".json")
        || lc.ends_with(".md")
    {
        "text-x-generic".into()
    } else {
        "application-x-generic".into()
    }
}

pub fn sort_entries(entries: &mut [FileEntry], key: SortKey, order: SortOrder, folders_first: bool) {
    entries.sort_by(|a, b| {
        if folders_first && a.is_dir != b.is_dir {
            return if a.is_dir { Ordering::Less } else { Ordering::Greater };
        }
        let ord = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Type => a.content_type.cmp(&b.content_type),
            SortKey::Modified => a.modified_unix.cmp(&b.modified_unix),
        };
        match order {
            SortOrder::Ascending => ord,
            SortOrder::Descending => ord.reverse(),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool, size: u64, modified: i64) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/tmp/{name}")),
            is_dir,
            is_symlink: false,
            symlink_target: None,
            is_hidden: name.starts_with('.'),
            size,
            modified_unix: modified,
            content_type: if is_dir { "inode/directory" } else { "text/plain" }.into(),
            permissions: "rw-r--r--".into(),
            mode: if is_dir { 0o755 } else { 0o644 },
            icon_name: icon_for_entry(is_dir, "text/plain", name),
        }
    }

    #[test]
    fn formats_sizes_cleanly() {
        assert_eq!(format_size(0, true), "—");
        assert_eq!(format_size(512, false), "512 B");
        assert_eq!(format_size(2048, false), "2.0 KiB");
        assert_eq!(format_size(5 * 1024 * 1024, false), "5.0 MiB");
    }

    #[test]
    fn formats_posix_mode() {
        assert_eq!(format_mode_rwx(0o755), "rwxr-xr-x");
        assert_eq!(format_mode_rwx(0o644), "rw-r--r--");
        assert_eq!(format_mode_rwx(0o600), "rw-------");
    }

    #[test]
    fn sorts_folders_first_then_name() {
        let mut items = vec![
            entry("zeta.txt", false, 10, 1),
            entry("docs", true, 0, 2),
            entry("alpha.txt", false, 20, 3),
        ];
        sort_entries(&mut items, SortKey::Name, SortOrder::Ascending, true);
        assert_eq!(items[0].name, "docs");
        assert_eq!(items[1].name, "alpha.txt");
        assert_eq!(items[2].name, "zeta.txt");
    }
}

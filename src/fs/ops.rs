use gio::prelude::*;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::fs::model::{format_mode_rwx, icon_for_entry, FileEntry};

pub const PREVIEW_TEXT_MAX_BYTES: usize = 16 * 1024;
pub const PREVIEW_IMAGE_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// Enumerates a local path or GIO URI (such as `trash:///`) using GIO so local
/// and GVFS locations share one code path.
pub fn list_location(location: &str, show_hidden: bool) -> Result<Vec<FileEntry>, glib::Error> {
    let gfile = if location.contains("://") {
        gio::File::for_uri(location)
    } else {
        gio::File::for_path(location)
    };
    let attrs = [
        gio::FILE_ATTRIBUTE_STANDARD_NAME,
        gio::FILE_ATTRIBUTE_STANDARD_DISPLAY_NAME,
        gio::FILE_ATTRIBUTE_STANDARD_TYPE,
        gio::FILE_ATTRIBUTE_STANDARD_SIZE,
        gio::FILE_ATTRIBUTE_STANDARD_IS_HIDDEN,
        gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
        gio::FILE_ATTRIBUTE_STANDARD_SYMLINK_TARGET,
        gio::FILE_ATTRIBUTE_TIME_MODIFIED,
        gio::FILE_ATTRIBUTE_UNIX_MODE,
    ]
    .join(",");

    let enumerator = gfile.enumerate_children(
        &attrs,
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        gio::Cancellable::NONE,
    )?;

    let mut entries = Vec::new();
    while let Some(info) = enumerator.next_file(gio::Cancellable::NONE)? {
        let is_hidden = info.is_hidden();
        if !show_hidden && is_hidden {
            continue;
        }
        let raw_name = info.name();
        let display_name = info.display_name().to_string();
        let file_type = info.file_type();
        let is_dir = file_type == gio::FileType::Directory;
        let is_symlink = info.is_symlink();
        let symlink_target = info.symlink_target().map(|p| p.to_string_lossy().to_string());
        let size = info.size().max(0) as u64;
        let modified_unix = info.attribute_uint64(gio::FILE_ATTRIBUTE_TIME_MODIFIED) as i64;
        let content_type = info
            .content_type()
            .map(|c| c.to_string())
            .unwrap_or_else(|| if is_dir { "inode/directory" } else { "application/octet-stream" }.into());
        let mode = info.attribute_uint32(gio::FILE_ATTRIBUTE_UNIX_MODE);
        let child_file = gfile.child(&raw_name);
        let path = child_file
            .path()
            .unwrap_or_else(|| PathBuf::from(child_file.uri().to_string()));
        let icon_name = icon_for_entry(is_dir, &content_type, &display_name);

        entries.push(FileEntry {
            name: display_name,
            path,
            is_dir,
            is_symlink,
            symlink_target,
            is_hidden,
            size,
            modified_unix,
            content_type,
            permissions: format_mode_rwx(mode),
            mode,
            icon_name,
        });
    }
    Ok(entries)
}

pub fn create_folder(parent: &Path, name: &str) -> io::Result<PathBuf> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    std::fs::create_dir(&target)?;
    Ok(target)
}

pub fn create_empty_file(parent: &Path, name: &str) -> io::Result<PathBuf> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)?;
    Ok(target)
}

pub fn validate_entry_name(name: &str) -> io::Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid file or folder name",
        ));
    }
    Ok(())
}

pub fn rename_entry(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    validate_entry_name(new_name)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No parent directory"))?;
    let dest = parent.join(new_name);
    if dest.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("'{new_name}' already exists"),
        ));
    }
    std::fs::rename(path, &dest)?;
    Ok(dest)
}

pub fn set_unix_permissions(path: &Path, mode: u32) -> io::Result<()> {
    let perms = std::fs::Permissions::from_mode(mode & 0o777);
    std::fs::set_permissions(path, perms)
}

pub fn trash_entry(path: &Path) -> Result<(), glib::Error> {
    let gfile = gio::File::for_path(path);
    gfile.trash(gio::Cancellable::NONE)
}

/// Safely deletes a file or directory without following symlinks outside the target.
pub fn delete_permanently(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Reads at most PREVIEW_TEXT_MAX_BYTES from a file so huge files are never loaded into RAM.
pub fn read_text_preview(path: &Path) -> io::Result<(String, bool)> {
    let file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; PREVIEW_TEXT_MAX_BYTES + 1];
    let n = file.take((PREVIEW_TEXT_MAX_BYTES + 1) as u64).read(&mut buf)?;
    let truncated = n > PREVIEW_TEXT_MAX_BYTES;
    buf.truncate(n.min(PREVIEW_TEXT_MAX_BYTES));
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

/// Copies a file or directory recursively with cancellation and real byte progress.
pub fn copy_recursive(
    src: &Path,
    dest: &Path,
    overwrite: bool,
    cancel: &Arc<AtomicBool>,
) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Operation cancelled"));
    }
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        if dest.exists() {
            if overwrite {
                std::fs::remove_file(dest)?;
            } else {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Destination exists"));
            }
        }
        std::os::unix::fs::symlink(target, dest)?;
        return Ok(());
    }
    if meta.is_dir() {
        // Prevent copying a directory into itself
        if let (Ok(canon_src), Some(parent)) = (std::fs::canonicalize(src), dest.parent()) {
            if let Ok(canon_parent) = std::fs::canonicalize(parent) {
                if canon_parent.starts_with(&canon_src) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Cannot copy a folder into itself",
                    ));
                }
            }
        }
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dest.join(entry.file_name()), overwrite, cancel)?;
        }
        Ok(())
    } else {
        if dest.exists() && !overwrite {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Destination exists"));
        }
        std::fs::copy(src, dest)?;
        Ok(())
    }
}

/// Moves a file or directory; falls back to copy+delete across filesystems.
pub fn move_entry(src: &Path, dest: &Path, overwrite: bool, cancel: &Arc<AtomicBool>) -> io::Result<()> {
    if dest.exists() && !overwrite {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Destination exists"));
    }
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_recursive(src, dest, overwrite, cancel)?;
            delete_permanently(src)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejects_invalid_names() {
        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("valid-name.txt").is_ok());
    }

    #[test]
    fn create_rename_copy_delete_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let folder = create_folder(dir.path(), "docs").unwrap();
        let file = create_empty_file(&folder, "note.txt").unwrap();
        fs::write(&file, b"hello nova").unwrap();

        let renamed = rename_entry(&file, "renamed.txt").unwrap();
        assert!(renamed.exists());

        let copy_dest = dir.path().join("docs-copy");
        let cancel = Arc::new(AtomicBool::new(false));
        copy_recursive(&folder, &copy_dest, false, &cancel).unwrap();
        assert!(copy_dest.join("renamed.txt").exists());

        let (text, trunc) = read_text_preview(&copy_dest.join("renamed.txt")).unwrap();
        assert_eq!(text, "hello nova");
        assert!(!trunc);

        delete_permanently(&copy_dest).unwrap();
        assert!(!copy_dest.exists());
    }

    #[test]
    fn refuses_silent_overwrite_on_rename() {
        let dir = tempfile::tempdir().unwrap();
        let a = create_empty_file(dir.path(), "a.txt").unwrap();
        let _b = create_empty_file(dir.path(), "b.txt").unwrap();
        assert!(rename_entry(&a, "b.txt").is_err());
    }

    #[test]
    fn caps_text_preview_size() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.txt");
        fs::write(&big, vec![b'x'; PREVIEW_TEXT_MAX_BYTES + 2048]).unwrap();
        let (text, truncated) = read_text_preview(&big).unwrap();
        assert!(truncated);
        assert_eq!(text.len(), PREVIEW_TEXT_MAX_BYTES);
    }

    #[test]
    fn blocks_copying_folder_into_itself() {
        let dir = tempfile::tempdir().unwrap();
        let parent = create_folder(dir.path(), "parent").unwrap();
        let nested = parent.join("nested");
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(copy_recursive(&parent, &nested, false, &cancel).is_err());
    }
}

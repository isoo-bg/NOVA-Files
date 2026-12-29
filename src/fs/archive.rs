use std::ffi::OsString;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::fs::conflict::unique_destination;
use crate::fs::ops::copy_recursive;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    SevenZ,
}

pub fn is_supported_archive(path: &Path) -> bool {
    let lc = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    lc.ends_with(".zip")
        || lc.ends_with(".tar")
        || lc.ends_with(".tar.gz")
        || lc.ends_with(".tgz")
        || lc.ends_with(".tar.xz")
        || lc.ends_with(".txz")
        || lc.ends_with(".7z")
}

/// Validates archive member paths against path traversal ("zip slip"),
/// backslashes, null bytes, and absolute paths.
pub fn is_safe_archive_member(member: &str) -> bool {
    if member.contains('\0') || member.contains('\\') {
        return false;
    }
    let p = Path::new(member);
    if p.is_absolute() {
        return false;
    }
    for comp in p.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
            _ => {}
        }
    }
    true
}

/// Verifies that `dir` itself is not a symlink and contains no pre-existing symlinks.
/// Checks recursively without following symlinks so symlinked subdirectories are caught safely.
pub fn ensure_no_symlinks_in_dir(dir: &Path) -> Result<(), String> {
    let root_meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("Cannot inspect directory '{}': {e}", dir.display()))?;
    if root_meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing to extract through symbolic link destination: {}",
            dir.display()
        ));
    }
    if !root_meta.is_dir() {
        return Err(format!("Destination '{}' is not a directory", dir.display()));
    }

    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = std::fs::read_dir(&current)
            .map_err(|e| format!("Cannot scan directory '{}': {e}", current.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Directory read error: {e}"))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("Cannot inspect '{}': {e}", path.display()))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Refusing to use path containing symbolic link: {}",
                    path.display()
                ));
            }
            if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

/// Creates a private (0700) unique sibling directory using atomic `create_dir`.
/// Fails if the directory already exists, eliminating pre-existing symlink risks in staging.
fn create_private_staging_dir(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();

    for attempt in 0..100u32 {
        let candidate = parent.join(format!(".{prefix}-{pid}-{nanos}-{attempt}"));
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Cannot create private staging directory: {e}")),
        }
    }
    Err("Failed to allocate unique staging directory after 100 attempts".into())
}

/// Parses `tar -tv` output to reject symlinks (`l`), hard links (`h`),
/// device nodes (`b`/`c`), FIFOs (`p`), and unsafe paths.
pub fn validate_tar_verbose_listing(listing: &str) -> Result<(), String> {
    for line in listing.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let type_char = trimmed.chars().next().unwrap_or('-');
        if matches!(type_char, 'l' | 'h' | 'b' | 'c' | 'p') {
            return Err(format!("Blocked unsafe archive entry type '{type_char}': {trimmed}"));
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 6 {
            let member = parts[5..].join(" ");
            if member.contains(" -> ") || member.contains(" link to ") {
                return Err(format!("Blocked archive link entry: {member}"));
            }
            if !is_safe_archive_member(&member) {
                return Err(format!("Blocked unsafe archive path: {member}"));
            }
        }
    }
    Ok(())
}

/// Parses `unzip -Z` output to reject symlinks (`l`) and unsafe paths.
pub fn validate_zip_verbose_listing(listing: &str) -> Result<(), String> {
    for line in listing.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Archive:") || trimmed.starts_with("Zip file") {
            continue;
        }
        let type_char = trimmed.chars().next().unwrap_or('-');
        if type_char == 'l' {
            return Err(format!("Blocked symlink inside ZIP archive: {trimmed}"));
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 9 {
            let member = parts[8..].join(" ");
            if !is_safe_archive_member(&member) {
                return Err(format!("Blocked unsafe ZIP member path: {member}"));
            }
        }
    }
    Ok(())
}

/// Parses `7z l -slt` technical listing to reject symlinks, hard links,
/// and unsafe paths. Never silently trusts 7z archives.
pub fn validate_7z_slt_listing(listing: &str) -> Result<(), String> {
    for line in listing.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("Symbolic Link =") {
            if !val.trim().is_empty() {
                return Err(format!("Blocked symbolic link in 7z archive: {}", val.trim()));
            }
        } else if let Some(val) = trimmed.strip_prefix("Hard Link =") {
            if !val.trim().is_empty() {
                return Err(format!("Blocked hard link in 7z archive: {}", val.trim()));
            }
        } else if let Some(val) = trimmed.strip_prefix("Path =") {
            let p = val.trim();
            if !p.is_empty() && !is_safe_archive_member(p) {
                return Err(format!("Blocked unsafe 7z member path: {p}"));
            }
        }
    }
    Ok(())
}

fn verify_archive_members(archive: &Path) -> Result<(), String> {
    let name = archive.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    if name.ends_with(".zip") {
        let out_z = Command::new("unzip")
            .arg("-Z")
            .arg(archive)
            .output()
            .map_err(|e| format!("Archive inspection tool unavailable: {e}"))?;
        if !out_z.status.success() {
            return Err("Failed to inspect ZIP archive contents before extraction".into());
        }
        validate_zip_verbose_listing(&String::from_utf8_lossy(&out_z.stdout))?;

        let out_names = Command::new("unzip")
            .arg("-Z1")
            .arg(archive)
            .output()
            .map_err(|e| format!("Archive inspection tool unavailable: {e}"))?;
        if !out_names.status.success() {
            return Err("Failed to list ZIP archive member paths".into());
        }
        for line in String::from_utf8_lossy(&out_names.stdout).lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !is_safe_archive_member(trimmed) {
                return Err(format!("Blocked unsafe ZIP member path: {trimmed}"));
            }
        }
        Ok(())
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let out = Command::new("tar")
            .arg("-tvzf")
            .arg(archive)
            .output()
            .map_err(|e| format!("Archive inspection tool unavailable: {e}"))?;
        if !out.status.success() {
            return Err("Failed to inspect tar.gz archive before extraction".into());
        }
        validate_tar_verbose_listing(&String::from_utf8_lossy(&out.stdout))
    } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        let out = Command::new("tar")
            .arg("-tvJf")
            .arg(archive)
            .output()
            .map_err(|e| format!("Archive inspection tool unavailable: {e}"))?;
        if !out.status.success() {
            return Err("Failed to inspect tar.xz archive before extraction".into());
        }
        validate_tar_verbose_listing(&String::from_utf8_lossy(&out.stdout))
    } else if name.ends_with(".tar") {
        let out = Command::new("tar")
            .arg("-tvf")
            .arg(archive)
            .output()
            .map_err(|e| format!("Archive inspection tool unavailable: {e}"))?;
        if !out.status.success() {
            return Err("Failed to inspect tar archive before extraction".into());
        }
        validate_tar_verbose_listing(&String::from_utf8_lossy(&out.stdout))
    } else if name.ends_with(".7z") {
        let out = Command::new("7z")
            .arg("l")
            .arg("-slt")
            .arg(archive)
            .output()
            .map_err(|e| format!("7z inspection tool unavailable; refusing extraction: {e}"))?;
        if !out.status.success() {
            return Err("Failed to inspect 7z archive contents before extraction".into());
        }
        validate_7z_slt_listing(&String::from_utf8_lossy(&out.stdout))
    } else {
        Err("Unsupported archive format".into())
    }
}

/// Safely extracts an archive by:
/// 1. Rejecting any pre-existing symlink at or inside `dest_dir`.
/// 2. Inspecting archive members for traversal, absolute paths, symlinks, hard links, and devices.
/// 3. Extracting into a fresh private (0700) staging directory so no pre-existing symlinks exist.
/// 4. Post-checking the staging directory for any extracted symlinks before publishing to `dest_dir`.
///
/// NOTE: Because external CLI tools (`unzip`, `tar`, `7z`) are used, a residual TOCTOU window
/// remains if the *archive file itself* is concurrently replaced by another process between step 2
/// and step 3. Do not treat CLI-based extraction as mathematically immune to hostile local writers.
pub fn extract_archive(archive: &Path, dest_dir: &Path) -> Result<(), String> {
    if dest_dir.exists() || std::fs::symlink_metadata(dest_dir).is_ok() {
        ensure_no_symlinks_in_dir(dest_dir)?;
    }

    let parent = dest_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = create_private_staging_dir(parent, "nova-extract")?;

    let result = (|| -> Result<(), String> {
        verify_archive_members(archive)?;

        let name = archive.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
        let status = if name.ends_with(".zip") {
            Command::new("unzip").arg("-n").arg(archive).arg("-d").arg(&staging).status()
        } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
            Command::new("tar").arg("--keep-old-files").arg("-xzf").arg(archive).arg("-C").arg(&staging).status()
        } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
            Command::new("tar").arg("--keep-old-files").arg("-xJf").arg(archive).arg("-C").arg(&staging).status()
        } else if name.ends_with(".tar") {
            Command::new("tar").arg("--keep-old-files").arg("-xf").arg(archive).arg("-C").arg(&staging).status()
        } else if name.ends_with(".7z") {
            Command::new("7z")
                .arg("x")
                .arg("-aos")
                .arg(format!("-o{}", staging.display()))
                .arg(archive)
                .status()
        } else {
            return Err("Unsupported archive format".into());
        };

        match status {
            Ok(s) if s.success() => {}
            Ok(s) => return Err(format!("Extractor exited with status {s}")),
            Err(e) => return Err(format!("Required system tool unavailable: {e}")),
        }

        // Post-extraction check: refuse to publish if extractor somehow produced a symlink
        ensure_no_symlinks_in_dir(&staging)?;

        // Publish safely without overwriting existing destination files
        if !dest_dir.exists() {
            std::fs::rename(&staging, dest_dir)
                .map_err(|e| format!("Failed to finalize extracted folder: {e}"))?;
        } else {
            ensure_no_symlinks_in_dir(dest_dir)?;
            let cancel = Arc::new(AtomicBool::new(false));
            for entry in std::fs::read_dir(&staging)
                .map_err(|e| format!("Failed to read staging directory: {e}"))?
            {
                let entry = entry.map_err(|e| format!("Staging read error: {e}"))?;
                let target_name = entry.file_name().to_string_lossy().to_string();
                let target = unique_destination(dest_dir, &target_name);
                copy_recursive(&entry.path(), &target, false, &cancel)
                    .map_err(|e| format!("Failed to move extracted item '{target_name}': {e}"))?;
            }
            let _ = std::fs::remove_dir_all(&staging);
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Copies selected sources (even from different parent directories) into a single
/// private staging directory using non-colliding names, returning the staged entry names.
pub fn stage_sources_for_archive(sources: &[&Path], staging_dir: &Path) -> Result<Vec<OsString>, String> {
    let mut staged_names = Vec::with_capacity(sources.len());
    let cancel = Arc::new(AtomicBool::new(false));

    for src in sources {
        if !src.exists() && std::fs::symlink_metadata(src).is_err() {
            return Err(format!("Source does not exist: {}", src.display()));
        }
        let raw_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("Invalid source filename: {}", src.display()))?;
        let dest = unique_destination(staging_dir, raw_name);
        copy_recursive(src, &dest, false, &cancel)
            .map_err(|e| format!("Failed to stage '{}': {e}", src.display()))?;
        if let Some(name) = dest.file_name() {
            staged_names.push(name.to_os_string());
        }
    }
    Ok(staged_names)
}

/// Creates an archive from selected sources, properly handling files from multiple
/// different parent directories via a private staging directory (fixes the v0.2.0/v0.2.1
/// `current_dir` overwrite bug).
pub fn create_archive(sources: &[&Path], output: &Path, format: ArchiveFormat) -> Result<(), String> {
    if sources.is_empty() {
        return Err("No source files selected for archive creation.".into());
    }
    let out_parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let abs_output = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("Cannot resolve current directory: {e}"))?
            .join(output)
    };
    let staging = create_private_staging_dir(out_parent, "nova-archive")?;

    let result = (|| -> Result<(), String> {
        let names = stage_sources_for_archive(sources, &staging)?;
        let mut cmd = match format {
            ArchiveFormat::Zip => {
                let mut c = Command::new("zip");
                c.arg("-r").arg(&abs_output);
                c
            }
            ArchiveFormat::Tar => {
                let mut c = Command::new("tar");
                c.arg("-cf").arg(&abs_output);
                c
            }
            ArchiveFormat::TarGz => {
                let mut c = Command::new("tar");
                c.arg("-czf").arg(&abs_output);
                c
            }
            ArchiveFormat::TarXz => {
                let mut c = Command::new("tar");
                c.arg("-cJf").arg(&abs_output);
                c
            }
            ArchiveFormat::SevenZ => {
                let mut c = Command::new("7z");
                c.arg("a").arg(&abs_output);
                c
            }
        };
        cmd.current_dir(&staging);
        for name in &names {
            cmd.arg(name);
        }
        match cmd.status() {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("Archive tool exited with status {s}")),
            Err(e) => Err(format!("Required archive tool unavailable: {e}")),
        }
    })();

    let _ = std::fs::remove_dir_all(&staging);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn rejects_zip_slip_absolute_and_backslash_paths() {
        assert!(!is_safe_archive_member("../etc/passwd"));
        assert!(!is_safe_archive_member("subdir/../../escape.sh"));
        assert!(!is_safe_archive_member("/etc/shadow"));
        assert!(!is_safe_archive_member("foo\\..\\bar"));
        assert!(is_safe_archive_member("project/src/main.rs"));
        assert!(is_safe_archive_member("notes.txt"));
    }

    #[test]
    fn blocks_tar_symlinks_hardlinks_and_devices() {
        let sym = "lrwxrwxrwx user/user 0 2026-12-28 12:00 evil -> /etc/passwd";
        let hard = "hrw-r--r-- user/user 0 2026-12-28 12:00 hl link to target";
        let dev = "crw-rw-rw- root/root 1,3 2026-12-28 12:00 null";
        let ok = "-rw-r--r-- user/user 42 2026-12-28 12:00 docs/readme.md";
        assert!(validate_tar_verbose_listing(sym).is_err());
        assert!(validate_tar_verbose_listing(hard).is_err());
        assert!(validate_tar_verbose_listing(dev).is_err());
        assert!(validate_tar_verbose_listing(ok).is_ok());
    }

    #[test]
    fn blocks_zip_symlinks_and_unsafe_paths() {
        let sym = "lrwxrwxrwx  3.0 unx        11 bx stor 26-Dec-28 12:00 link_out";
        let trav = "-rw-r--r--  3.0 unx        10 tx defN 26-Dec-28 12:00 ../../bad.sh";
        let ok = "-rw-r--r--  3.0 unx       120 tx defN 26-Dec-28 12:00 src/main.rs";
        assert!(validate_zip_verbose_listing(sym).is_err());
        assert!(validate_zip_verbose_listing(trav).is_err());
        assert!(validate_zip_verbose_listing(ok).is_ok());
    }

    #[test]
    fn blocks_7z_symlinks_hardlinks_and_traversal() {
        let sym = "Path = bad
Symbolic Link = /etc/passwd
";
        let hard = "Path = bad2
Hard Link = other
";
        let trav = "Path = ../outside.txt
";
        let ok = "Path = notes.txt
Size = 10
";
        assert!(validate_7z_slt_listing(sym).is_err());
        assert!(validate_7z_slt_listing(hard).is_err());
        assert!(validate_7z_slt_listing(trav).is_err());
        assert!(validate_7z_slt_listing(ok).is_ok());
    }

    #[test]
    fn rejects_destination_with_preexisting_symlink() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("outside");
        fs::create_dir(&target).unwrap();

        let dest_dir = root.path().join("extract_here");
        fs::create_dir(&dest_dir).unwrap();
        symlink(&target, dest_dir.join("preexisting_link")).unwrap();

        assert!(ensure_no_symlinks_in_dir(&dest_dir).is_err());

        let dest_link = root.path().join("dest_is_link");
        symlink(&target, &dest_link).unwrap();
        assert!(extract_archive(Path::new("dummy.zip"), &dest_link).is_err());
    }

    #[test]
    fn stages_files_from_different_parent_directories_without_collision() {
        let root = tempfile::tempdir().unwrap();
        let dir_a = root.path().join("dir_a");
        let dir_b = root.path().join("dir_b");
        let staging = root.path().join("staging");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::create_dir_all(&staging).unwrap();

        let file_a = dir_a.join("notes.txt");
        let file_b = dir_b.join("notes.txt");
        let file_c = dir_b.join("report.md");
        fs::write(&file_a, b"from A").unwrap();
        fs::write(&file_b, b"from B").unwrap();
        fs::write(&file_c, b"report").unwrap();

        let staged = stage_sources_for_archive(&[&file_a, &file_b, &file_c], &staging).unwrap();
        assert_eq!(staged.len(), 3);
        assert!(staging.join("notes.txt").exists());
        assert!(staging.join("notes (1).txt").exists());
        assert!(staging.join("report.md").exists());
    }
}

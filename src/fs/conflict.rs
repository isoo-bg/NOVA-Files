use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAction {
    Replace,
    Skip,
    RenameAuto,
    Cancel,
}

/// Computes a non-conflicting destination path using "name (1).ext" numbering.
pub fn unique_destination(dest_dir: &Path, desired_name: &str) -> PathBuf {
    let candidate = dest_dir.join(desired_name);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(desired_name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(desired_name);
    let ext = path.extension().and_then(|e| e.to_str());

    for n in 1..=10_000 {
        let next_name = match ext {
            Some(e) if !stem.is_empty() => format!("{stem} ({n}).{e}"),
            _ => format!("{desired_name} ({n})"),
        };
        let next = dest_dir.join(next_name);
        if !next.exists() {
            return next;
        }
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn appends_counter_when_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("report.pdf"), b"a").unwrap();
        let next = unique_destination(dir.path(), "report.pdf");
        assert_eq!(next.file_name().unwrap(), "report (1).pdf");
    }

    #[test]
    fn handles_files_without_extension() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("README"), b"a").unwrap();
        let next = unique_destination(dir.path(), "README");
        assert_eq!(next.file_name().unwrap(), "README (1)");
    }
}

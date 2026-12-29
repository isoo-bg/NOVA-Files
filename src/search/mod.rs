use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct SearchOptions {
    pub query: String,
    pub recursive: bool,
    pub extension: Option<String>,
    pub include_hidden: bool,
    pub max_results: usize,
}

pub fn run_search(root: &Path, opts: &SearchOptions, cancel: Arc<AtomicBool>) -> Vec<PathBuf> {
    let query_lc = opts.query.to_lowercase();
    let ext_lc = opts.extension.as_ref().map(|e| e.trim_start_matches('.').to_lowercase());
    let mut results = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) || results.len() >= opts.max_results {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            if cancel.load(Ordering::Relaxed) || results.len() >= opts.max_results {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if !opts.include_hidden && name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let matches_name = query_lc.is_empty() || name.to_lowercase().contains(&query_lc);
            let matches_ext = match &ext_lc {
                Some(e) if !e.is_empty() => path
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case(e))
                    .unwrap_or(false),
                _ => true,
            };
            if matches_name && matches_ext {
                results.push(path.clone());
            }
            if opts.recursive {
                if let Ok(ft) = entry.file_type() {
                    if ft.is_dir() && !ft.is_symlink() {
                        stack.push(path);
                    }
                }
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn searches_recursively_with_extension_filter() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(dir.path().join("main.rs"), b"fn main(){}").unwrap();
        fs::write(sub.join("notes.md"), b"# hi").unwrap();

        let opts = SearchOptions {
            query: "".into(),
            recursive: true,
            extension: Some("md".into()),
            include_hidden: false,
            max_results: 100,
        };
        let found = run_search(dir.path(), &opts, Arc::new(AtomicBool::new(false)));
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("notes.md"));
    }

    #[test]
    fn respects_cancellation_flag() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"x").unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let opts = SearchOptions {
            query: "a".into(),
            recursive: true,
            extension: None,
            include_hidden: false,
            max_results: 10,
        };
        assert!(run_search(dir.path(), &opts, cancel).is_empty());
    }
}

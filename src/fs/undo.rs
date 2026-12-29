use std::fmt;
use std::path::PathBuf;

/// Only genuinely reversible operations are recorded here.
/// Permanent deletion is never pushed onto the undo stack.
#[derive(Debug, Clone)]
pub enum UndoAction {
    Rename { from: PathBuf, to: PathBuf },
    Move { from: PathBuf, to: PathBuf },
    Create { path: PathBuf, is_dir: bool },
}

#[derive(Debug, Clone)]
pub enum UndoError {
    Empty,
    TargetMissing(String),
    DestinationExists(String),
    Io(String),
}

impl fmt::Display for UndoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UndoError::Empty => write!(f, "Nothing to undo."),
            UndoError::TargetMissing(p) => write!(f, "Cannot undo: '{p}' no longer exists."),
            UndoError::DestinationExists(p) => write!(f, "Cannot undo: '{p}' already exists."),
            UndoError::Io(e) => write!(f, "Undo failed: {e}"),
        }
    }
}

impl std::error::Error for UndoError {}

#[derive(Debug, Default)]
pub struct UndoStack {
    items: Vec<UndoAction>,
    max_len: usize,
}

impl UndoStack {
    pub fn new(max_len: usize) -> Self {
        Self { items: Vec::new(), max_len: max_len.max(1) }
    }

    pub fn push(&mut self, action: UndoAction) {
        if self.items.len() >= self.max_len {
            self.items.remove(0);
        }
        self.items.push(action);
    }

    pub fn pop(&mut self) -> Option<UndoAction> {
        self.items.pop()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Validates preconditions before reversing an action so undo never silently
/// overwrites data, recursively deletes non-empty directories, or swallows errors.
pub fn execute_undo_action(action: &UndoAction) -> Result<String, UndoError> {
    match action {
        UndoAction::Rename { from, to } | UndoAction::Move { from, to } => {
            if !to.exists() {
                return Err(UndoError::TargetMissing(to.display().to_string()));
            }
            if from.exists() {
                return Err(UndoError::DestinationExists(from.display().to_string()));
            }
            std::fs::rename(to, from).map_err(|e| UndoError::Io(e.to_string()))?;
            let label = to.file_name().and_then(|n| n.to_str()).unwrap_or("item");
            let restored = from.file_name().and_then(|n| n.to_str()).unwrap_or("item");
            Ok(format!("Undid change: '{label}' → '{restored}'"))
        }
        UndoAction::Create { path, is_dir } => {
            if !path.exists() {
                return Err(UndoError::TargetMissing(path.display().to_string()));
            }
            if *is_dir {
                // Only remove empty directories; refuse to recursively delete user data on undo.
                std::fs::remove_dir(path)
                    .map_err(|e| UndoError::Io(format!("Folder is not empty or locked ({e})")))?;
            } else {
                std::fs::remove_file(path).map_err(|e| UndoError::Io(e.to_string()))?;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("item");
            Ok(format!("Undid create: removed '{name}'"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn bounds_undo_history_length() {
        let mut stack = UndoStack::new(2);
        stack.push(UndoAction::Create { path: PathBuf::from("/a"), is_dir: false });
        stack.push(UndoAction::Create { path: PathBuf::from("/b"), is_dir: false });
        stack.push(UndoAction::Create { path: PathBuf::from("/c"), is_dir: false });
        match stack.pop() {
            Some(UndoAction::Create { path, .. }) => assert_eq!(path, PathBuf::from("/c")),
            _ => panic!("expected /c"),
        }
        match stack.pop() {
            Some(UndoAction::Create { path, .. }) => assert_eq!(path, PathBuf::from("/b")),
            _ => panic!("expected /b"),
        }
        assert!(stack.is_empty());
    }

    #[test]
    fn refuses_undo_rename_when_destination_exists() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("orig.txt");
        let to = dir.path().join("renamed.txt");
        fs::write(&from, b"existing").unwrap();
        fs::write(&to, b"renamed").unwrap();
        let err = execute_undo_action(&UndoAction::Rename { from, to }).unwrap_err();
        assert!(matches!(err, UndoError::DestinationExists(_)));
    }

    #[test]
    fn refuses_undo_create_on_non_empty_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("newdir");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("keep.txt"), b"user data").unwrap();
        let err = execute_undo_action(&UndoAction::Create { path: folder.clone(), is_dir: true }).unwrap_err();
        assert!(matches!(err, UndoError::Io(_)));
        assert!(folder.join("keep.txt").exists());
    }

    #[test]
    fn reports_error_when_undo_target_missing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone.txt");
        let err = execute_undo_action(&UndoAction::Create { path: missing, is_dir: false }).unwrap_err();
        assert!(matches!(err, UndoError::TargetMissing(_)));
    }
}

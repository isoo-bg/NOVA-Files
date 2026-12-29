use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Debug, Clone, Default)]
pub struct FileClipboard {
    pub mode: Option<ClipboardMode>,
    pub paths: Vec<PathBuf>,
}

impl FileClipboard {
    pub fn set(&mut self, mode: ClipboardMode, paths: Vec<PathBuf>) {
        self.mode = Some(mode);
        self.paths = paths;
    }

    pub fn clear(&mut self) {
        self.mode = None;
        self.paths.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
}

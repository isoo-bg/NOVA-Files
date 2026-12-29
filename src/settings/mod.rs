use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::fs::model::{SortKey, SortOrder};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    Grid,
    List,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub default_view: ViewMode,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
    pub folders_first: bool,
    pub show_hidden: bool,
    pub single_click: bool,
    pub show_thumbnails: bool,
    pub sidebar_visible: bool,
    pub preview_visible: bool,
    pub confirm_permanent_delete: bool,
    pub animations: bool,
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            default_view: ViewMode::Grid,
            sort_key: SortKey::Name,
            sort_order: SortOrder::Ascending,
            folders_first: true,
            show_hidden: false,
            single_click: false,
            show_thumbnails: true,
            sidebar_visible: true,
            preview_visible: true,
            confirm_permanent_delete: true,
            animations: true,
            language: "en".into(),
        }
    }
}

impl Settings {
    pub fn config_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("nova-files").join("settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else { return Self::default() };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::config_path() else { return Ok(()) };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, json)
    }
}

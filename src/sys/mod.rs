use gio::prelude::*;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct SidebarLocation {
    pub label: String,
    pub location: String,
    pub icon: String,
}

pub fn xdg_user_dirs() -> Vec<SidebarLocation> {
    let home = glib::home_dir();
    let candidates = [
        ("Home", Some(home), "user-home-symbolic"),
        ("Desktop", glib::user_special_dir(glib::UserDirectory::Desktop), "user-desktop-symbolic"),
        ("Documents", glib::user_special_dir(glib::UserDirectory::Documents), "folder-documents-symbolic"),
        ("Downloads", glib::user_special_dir(glib::UserDirectory::Downloads), "folder-download-symbolic"),
        ("Music", glib::user_special_dir(glib::UserDirectory::Music), "folder-music-symbolic"),
        ("Pictures", glib::user_special_dir(glib::UserDirectory::Pictures), "folder-pictures-symbolic"),
        ("Videos", glib::user_special_dir(glib::UserDirectory::Videos), "folder-videos-symbolic"),
    ];
    candidates
        .into_iter()
        .filter_map(|(label, path, icon)| {
            path.map(|p| SidebarLocation {
                label: label.to_string(),
                location: p.to_string_lossy().to_string(),
                icon: icon.to_string(),
            })
        })
        .collect()
}

/// Detects mounted partitions and removable volumes via GIO/GVFS VolumeMonitor.
pub fn mounted_volumes() -> Vec<SidebarLocation> {
    let monitor = gio::VolumeMonitor::get();
    let mut out = Vec::new();
    for mount in monitor.mounts() {
        let name = mount.name().to_string();
        let root = mount.root();
        let location = root
            .path()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| root.uri().to_string());
        out.push(SidebarLocation {
            label: name,
            location,
            icon: "drive-removable-media-symbolic".into(),
        });
    }
    out
}

pub fn open_with_default_app(path: &Path) -> Result<(), glib::Error> {
    let gfile = gio::File::for_path(path);
    let uri = gfile.uri();
    gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE)
}

/// Launches the user's available terminal emulator (LXQt/XFCE/GNOME/KDE compatible).
pub fn open_terminal_in(dir: &Path) -> Result<(), String> {
    let terminals = ["qterminal", "xfce4-terminal", "gnome-terminal", "konsole", "x-terminal-emulator"];
    for term in terminals {
        let mut cmd = Command::new(term);
        cmd.current_dir(dir);
        if cmd.spawn().is_ok() {
            return Ok(());
        }
    }
    Err("No supported terminal emulator found in PATH".into())
}

pub fn free_disk_space(location: &str) -> Option<u64> {
    let gfile = if location.contains("://") {
        gio::File::for_uri(location)
    } else {
        gio::File::for_path(location)
    };
    let info = gfile
        .query_filesystem_info(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE, gio::Cancellable::NONE)
        .ok()?;
    Some(info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE))
}

pub fn is_local_dir(location: &str) -> Option<PathBuf> {
    if location.contains("://") {
        None
    } else {
        let p = PathBuf::from(location);
        if p.is_dir() { Some(p) } else { None }
    }
}

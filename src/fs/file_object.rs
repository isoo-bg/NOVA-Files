use glib::prelude::*;
use glib::subclass::prelude::*;
use std::cell::RefCell;

use crate::fs::model::{format_size, FileEntry};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FileObject {
        pub entry: RefCell<Option<FileEntry>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileObject {
        const NAME: &'static str = "NovaFileObject";
        type Type = super::FileObject;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for FileObject {}
}

glib::wrapper! {
    /// Lightweight GObject wrapper enabling virtualized GTK4 GridView & ColumnView
    /// backed by a single gio::ListStore without duplicating widget trees.
    pub struct FileObject(ObjectSubclass<imp::FileObject>);
}

impl FileObject {
    pub fn new(entry: FileEntry) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().entry.replace(Some(entry));
        obj
    }

    pub fn entry(&self) -> FileEntry {
        self.imp()
            .entry
            .borrow()
            .clone()
            .expect("FileObject always holds a FileEntry")
    }

    pub fn name(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| e.name.clone())
            .unwrap_or_default()
    }

    pub fn size_display(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| format_size(e.size, e.is_dir))
            .unwrap_or_default()
    }

    pub fn type_display(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| {
                if e.is_dir {
                    "Folder".to_string()
                } else {
                    e.extension()
                        .map(|x| x.to_uppercase())
                        .unwrap_or_else(|| e.content_type.clone())
                }
            })
            .unwrap_or_default()
    }

    pub fn modified_display(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| format_unix_date(e.modified_unix))
            .unwrap_or_default()
    }

    pub fn permissions(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| e.permissions.clone())
            .unwrap_or_default()
    }

    pub fn icon_name(&self) -> String {
        self.imp()
            .entry
            .borrow()
            .as_ref()
            .map(|e| e.icon_name.clone())
            .unwrap_or_else(|| "text-x-generic".into())
    }
}

pub fn format_unix_date(secs: i64) -> String {
    if secs <= 0 {
        return "—".to_string();
    }
    if let Ok(dt) = glib::DateTime::from_unix_local(secs) {
        if let Ok(s) = dt.format("%Y-%m-%d %H:%M") {
            return s.to_string();
        }
    }
    "—".to_string()
}

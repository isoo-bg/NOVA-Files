use gtk::prelude::*;
use gtk::{
    Box as GtkBox, Button, CheckButton, Entry, Grid, Label, Orientation, Window,
};
use std::path::Path;

use crate::fs::model::{format_size, FileEntry};
use crate::fs::ops::set_unix_permissions;

pub fn prompt_text<F>(
    parent: &Window,
    title: &str,
    label_text: &str,
    initial: &str,
    confirm_label: &str,
    on_confirm: F,
) where
    F: Fn(String) + 'static,
{
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(title)
        .default_width(360)
        .resizable(false)
        .build();

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(16);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let lbl = Label::new(Some(label_text));
    lbl.set_xalign(0.0);
    let entry = Entry::builder().text(initial).activates_default(true).build();

    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let btn_cancel = Button::with_label("Cancel");
    let btn_ok = Button::with_label(confirm_label);
    btn_ok.add_css_class("suggested-action");
    buttons.append(&btn_cancel);
    buttons.append(&btn_ok);

    root.append(&lbl);
    root.append(&entry);
    root.append(&buttons);
    dialog.set_child(Some(&root));

    let d_cancel = dialog.clone();
    btn_cancel.connect_clicked(move |_| d_cancel.close());

    let d_ok = dialog.clone();
    let e_ok = entry.clone();
    btn_ok.connect_clicked(move |_| {
        let val = e_ok.text().trim().to_string();
        if !val.is_empty() {
            on_confirm(val);
        }
        d_ok.close();
    });

    dialog.present();
    entry.grab_focus();
}

pub fn confirm_destructive<F>(parent: &Window, title: &str, message: &str, on_confirm: F)
where
    F: Fn() + 'static,
{
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(title)
        .default_width(380)
        .resizable(false)
        .build();

    let root = GtkBox::new(Orientation::Vertical, 12);
    root.set_margin_top(16);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let lbl = Label::new(Some(message));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);

    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let btn_cancel = Button::with_label("Cancel");
    let btn_del = Button::with_label("Delete Permanently");
    btn_del.add_css_class("destructive-action");
    buttons.append(&btn_cancel);
    buttons.append(&btn_del);

    root.append(&lbl);
    root.append(&buttons);
    dialog.set_child(Some(&root));

    let d_c = dialog.clone();
    btn_cancel.connect_clicked(move |_| d_c.close());

    let d_o = dialog.clone();
    btn_del.connect_clicked(move |_| {
        on_confirm();
        d_o.close();
    });

    dialog.present();
}

pub fn show_message(parent: &Window, title: &str, message: &str) {
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(title)
        .default_width(380)
        .resizable(false)
        .build();

    let root = GtkBox::new(Orientation::Vertical, 12);
    root.set_margin_top(16);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let lbl = Label::new(Some(message));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);

    let btn_ok = Button::with_label("Close");
    btn_ok.set_halign(gtk::Align::End);
    let d_c = dialog.clone();
    btn_ok.connect_clicked(move |_| d_c.close());

    root.append(&lbl);
    root.append(&btn_ok);
    dialog.set_child(Some(&root));
    dialog.present();
}

pub fn show_properties(parent: &Window, entry: &FileEntry, on_saved: impl Fn() + 'static) {
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(&format!("Properties — {}", entry.name))
        .default_width(420)
        .resizable(false)
        .build();

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(16);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let info_grid = Grid::new();
    info_grid.set_column_spacing(14);
    info_grid.set_row_spacing(6);

    let rows = [
        ("Name", entry.name.clone()),
        ("Location", entry.path.parent().unwrap_or(Path::new("/")).display().to_string()),
        ("Type", entry.content_type.clone()),
        ("Size", format_size(entry.size, entry.is_dir)),
        ("Permissions", entry.permissions.clone()),
        ("Symlink target", entry.symlink_target.clone().unwrap_or_else(|| "—".into())),
    ];
    for (i, (k, v)) in rows.iter().enumerate() {
        let kl = Label::new(Some(k));
        kl.set_xalign(0.0);
        kl.add_css_class("nova-muted");
        let vl = Label::new(Some(v));
        vl.set_xalign(0.0);
        vl.set_selectable(true);
        vl.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        info_grid.attach(&kl, 0, i as i32, 1, 1);
        info_grid.attach(&vl, 1, i as i32, 1, 1);
    }

    let perm_lbl = Label::new(Some("Access permissions"));
    perm_lbl.set_xalign(0.0);
    perm_lbl.set_margin_top(6);

    let pgrid = Grid::new();
    pgrid.set_column_spacing(12);
    pgrid.set_row_spacing(4);
    let bits = entry.mode & 0o777;
    let mut checks: Vec<(u32, CheckButton)> = Vec::new();
    for (row_idx, (role, shift)) in [("Owner", 6), ("Group", 3), ("Others", 0)].iter().enumerate() {
        let rl = Label::new(Some(role));
        rl.set_xalign(0.0);
        pgrid.attach(&rl, 0, row_idx as i32, 1, 1);
        for (col_idx, (lbl, mask)) in [("Read", 0o4), ("Write", 0o2), ("Exec", 0o1)].iter().enumerate() {
            let bit = mask << shift;
            let cb = CheckButton::with_label(lbl);
            cb.set_active(bits & bit != 0);
            pgrid.attach(&cb, (col_idx + 1) as i32, row_idx as i32, 1, 1);
            checks.push((bit, cb));
        }
    }

    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let btn_close = Button::with_label("Close");
    let btn_save = Button::with_label("Apply Permissions");
    btn_save.add_css_class("suggested-action");
    buttons.append(&btn_close);
    buttons.append(&btn_save);

    root.append(&info_grid);
    root.append(&perm_lbl);
    root.append(&pgrid);
    root.append(&buttons);
    dialog.set_child(Some(&root));

    let d_c = dialog.clone();
    btn_close.connect_clicked(move |_| d_c.close());

    let path = entry.path.clone();
    let d_s = dialog.clone();
    let p_err = parent.clone();
    btn_save.connect_clicked(move |_| {
        let mut mode = 0u32;
        for (bit, cb) in &checks {
            if cb.is_active() {
                mode |= *bit;
            }
        }
        match set_unix_permissions(&path, mode) {
            Ok(()) => {
                on_saved();
                d_s.close();
            }
            Err(e) => {
                show_message(&p_err, "Permission Error", &format!("Failed to update permissions: {e}"));
            }
        }
    });

    dialog.present();
}

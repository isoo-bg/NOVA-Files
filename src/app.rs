use gtk::prelude::*;
use gtk::{gdk, gio, Application, CssProvider};
use std::path::PathBuf;

use crate::settings::Settings;
use crate::ui::window::NovaWindow;

pub const APP_ID: &str = "io.github.novafiles.NovaFiles";

pub fn run() -> gtk::glib::ExitCode {
    let app = Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    app.connect_startup(|_| {
        load_css();
    });

    app.connect_activate(|app| {
        let settings = Settings::load();
        let initial_path = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let win = NovaWindow::new(app, settings, initial_path);
        win.present();
    });

    app.connect_open(|app, files, _| {
        let settings = Settings::load();
        let initial_path = files
            .first()
            .and_then(|f| f.path())
            .map(|p| if p.is_file() { p.parent().map(|d| d.to_path_buf()).unwrap_or(p) } else { p })
            .unwrap_or_else(|| PathBuf::from("/"));
        let win = NovaWindow::new(app, settings, initial_path);
        win.present();
    });

    app.run()
}

fn load_css() {
    let provider = CssProvider::new();
    provider.load_from_string(include_str!("../resources/style.css"));

    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

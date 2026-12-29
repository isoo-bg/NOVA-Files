mod app;
mod fs;
mod nav;
mod search;
mod settings;
mod sys;
mod ui;
mod worker;

fn main() -> gtk::glib::ExitCode {
    app::run()
}

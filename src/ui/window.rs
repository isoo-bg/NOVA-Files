use gtk::prelude::*;
use gtk::{
    gdk, gio, glib, Align, Application, ApplicationWindow, Box as GtkBox, Button, ColumnView,
    ColumnViewColumn, DropDown, Entry, EventControllerKey, GestureClick, GridView, HeaderBar,
    Image, Label, ListBox, ListBoxRow, Notebook, Orientation, Picture, ScrolledWindow,
    SearchEntry, SignalListItemFactory, SingleSelection, Stack, StringList,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use crate::fs::archive::{create_archive, extract_archive, is_supported_archive, ArchiveFormat};
use crate::fs::clipboard::{ClipboardMode, FileClipboard};
use crate::fs::conflict::unique_destination;
use crate::fs::file_object::FileObject;
use crate::fs::model::{format_size, sort_entries, FileEntry, SortKey, SortOrder};
use crate::fs::ops::{
    copy_recursive, create_empty_file, create_folder, delete_permanently, list_location,
    move_entry, read_text_preview, rename_entry, trash_entry, PREVIEW_IMAGE_MAX_BYTES,
};
use crate::fs::undo::{execute_undo_action, UndoAction, UndoStack};
use crate::nav::bookmarks::{add_bookmark, load_bookmarks};
use crate::nav::history::NavHistory;
use crate::nav::request::RequestTracker;
use crate::search::{run_search, SearchOptions};
use crate::settings::{Settings, ViewMode};
use crate::sys::{
    free_disk_space, is_local_dir, mounted_volumes, open_terminal_in, open_with_default_app,
    xdg_user_dirs, SidebarLocation,
};
use crate::ui::dialogs::{confirm_destructive, prompt_text, show_message, show_properties};
use crate::worker::WorkerPool;

struct TabContext {
    id: u64,
    history: NavHistory,
    nav_tracker: RequestTracker,
    search_tracker: RequestTracker,
    search_cancel: Option<Arc<AtomicBool>>,
    store: gio::ListStore,
    selection: SingleSelection,
    view_stack: Stack,
    label: Label,
}

enum BgResult {
    DirLoaded {
        tab_id: u64,
        request_id: u64,
        location: String,
        free_bytes: Option<u64>,
        result: Result<Vec<FileEntry>, String>,
    },
    SearchDone {
        tab_id: u64,
        request_id: u64,
        query: String,
        results: Vec<PathBuf>,
    },
    PreviewLoaded {
        request_id: u64,
        result: Result<(String, bool), String>,
    },
    OpDone {
        origin_tab_id: u64,
        result: Result<String, String>,
        undo_entry: Option<UndoAction>,
        refresh: bool,
    },
}

pub struct NovaWindow {
    window: ApplicationWindow,
}

impl NovaWindow {
    pub fn new(app: &Application, settings: Settings, initial_path: PathBuf) -> Self {
        let window = ApplicationWindow::builder()
            .application(app)
            .title("NOVA Files")
            .default_width(1140)
            .default_height(700)
            .build();

        // Bounded background pool: 2 threads, max 16 queued jobs (non-blocking try_spawn).
        let worker = WorkerPool::new(2, 16);
        let settings = Rc::new(RefCell::new(settings));
        let clipboard = Rc::new(RefCell::new(FileClipboard::default()));
        let undo = Rc::new(RefCell::new(UndoStack::new(32)));
        let preview_tracker = Rc::new(RefCell::new(RequestTracker::new()));
        let next_tab_id = Rc::new(RefCell::new(1u64));
        let tabs: Rc<RefCell<Vec<Rc<RefCell<TabContext>>>>> = Rc::new(RefCell::new(Vec::new()));
        let (tx, rx) = mpsc::channel::<BgResult>();
        let rx = Rc::new(RefCell::new(rx));

        // ---- Header Bar ----
        let header = HeaderBar::new();
        let btn_sidebar = Button::from_icon_name("sidebar-show-symbolic");
        btn_sidebar.set_tooltip_text(Some("Toggle Sidebar"));
        let btn_back = Button::from_icon_name("go-previous-symbolic");
        let btn_fwd = Button::from_icon_name("go-next-symbolic");
        let btn_up = Button::from_icon_name("go-up-symbolic");
        let btn_refresh = Button::from_icon_name("view-refresh-symbolic");
        let btn_new_tab = Button::from_icon_name("tab-new-symbolic");
        btn_new_tab.set_tooltip_text(Some("New Tab (Ctrl+T)"));
        let btn_view = Button::from_icon_name("view-grid-symbolic");
        btn_view.set_tooltip_text(Some("Toggle Grid / List view"));
        let btn_preview = Button::from_icon_name("document-properties-symbolic");
        btn_preview.set_tooltip_text(Some("Toggle Preview Panel"));

        let sort_model = StringList::new(&["Name", "Size", "Type", "Modified"]);
        let sort_dropdown = DropDown::new(Some(sort_model), gtk::Expression::NONE);
        sort_dropdown.set_tooltip_text(Some("Sort by"));

        let location_entry = Entry::builder()
            .hexpand(true)
            .text(initial_path.to_string_lossy())
            .build();
        let search_entry = SearchEntry::builder()
            .placeholder_text("Search folder…")
            .width_chars(18)
            .build();

        header.pack_start(&btn_sidebar);
        header.pack_start(&btn_back);
        header.pack_start(&btn_fwd);
        header.pack_start(&btn_up);
        header.pack_start(&btn_refresh);
        header.set_title_widget(Some(&location_entry));
        header.pack_end(&btn_preview);
        header.pack_end(&btn_view);
        header.pack_end(&sort_dropdown);
        header.pack_end(&btn_new_tab);
        header.pack_end(&search_entry);
        window.set_titlebar(Some(&header));

        // ---- Action Toolbar ----
        let action_bar = GtkBox::new(Orientation::Horizontal, 4);
        action_bar.add_css_class("nova-action-bar");
        let btn_new_folder = Button::with_label("New Folder");
        let btn_new_file = Button::with_label("New File");
        let btn_copy = Button::with_label("Copy");
        let btn_cut = Button::with_label("Cut");
        let btn_paste = Button::with_label("Paste");
        let btn_rename = Button::with_label("Rename");
        let btn_trash = Button::with_label("Trash");
        let btn_extract = Button::with_label("Extract");
        let btn_zip = Button::with_label("Zip");
        let btn_bookmark = Button::with_label("Bookmark");
        let btn_hidden = Button::with_label("Hidden");
        for b in [
            &btn_new_folder, &btn_new_file, &btn_copy, &btn_cut, &btn_paste,
            &btn_rename, &btn_trash, &btn_extract, &btn_zip, &btn_bookmark, &btn_hidden,
        ] {
            b.add_css_class("flat");
            action_bar.append(b);
        }

        // ---- Layout: Sidebar | Tabs | Preview ----
        let root_box = GtkBox::new(Orientation::Vertical, 0);
        let content_box = GtkBox::new(Orientation::Horizontal, 0);
        content_box.set_vexpand(true);

        let sidebar_list = ListBox::new();
        sidebar_list.add_css_class("nova-sidebar");
        sidebar_list.set_size_request(210, -1);
        let sidebar_paths: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

        let populate_sidebar = {
            let sidebar_list = sidebar_list.clone();
            let sidebar_paths = sidebar_paths.clone();
            Rc::new(move || {
                while let Some(child) = sidebar_list.first_child() {
                    sidebar_list.remove(&child);
                }
                let mut locs: Vec<SidebarLocation> = xdg_user_dirs();
                for bm in load_bookmarks() {
                    locs.push(SidebarLocation {
                        label: bm.label,
                        location: bm.path.to_string_lossy().to_string(),
                        icon: "user-bookmarks-symbolic".into(),
                    });
                }
                locs.extend(mounted_volumes());
                locs.push(SidebarLocation {
                    label: "Trash".into(),
                    location: "trash:///".into(),
                    icon: "user-trash-symbolic".into(),
                });

                let mut paths = sidebar_paths.borrow_mut();
                paths.clear();
                for loc in locs {
                    let row = ListBoxRow::new();
                    let hbox = GtkBox::new(Orientation::Horizontal, 8);
                    hbox.set_margin_top(6);
                    hbox.set_margin_bottom(6);
                    hbox.set_margin_start(10);
                    hbox.set_margin_end(10);
                    let icon = Image::from_icon_name(&loc.icon);
                    let lbl = Label::new(Some(&loc.label));
                    lbl.set_xalign(0.0);
                    lbl.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    hbox.append(&icon);
                    hbox.append(&lbl);
                    row.set_child(Some(&hbox));
                    sidebar_list.append(&row);
                    paths.push(loc.location);
                }
            })
        };
        populate_sidebar();

        let sidebar_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&sidebar_list)
            .build();
        sidebar_scroll.set_visible(settings.borrow().sidebar_visible);

        let notebook = Notebook::new();
        notebook.set_hexpand(true);
        notebook.set_vexpand(true);
        notebook.set_scrollable(true);

        // Preview panel
        let preview_box = GtkBox::new(Orientation::Vertical, 8);
        preview_box.add_css_class("nova-preview");
        preview_box.set_size_request(256, -1);
        preview_box.set_margin_top(10);
        preview_box.set_margin_bottom(10);
        preview_box.set_margin_start(12);
        preview_box.set_margin_end(12);

        let preview_title = Label::new(Some("Preview"));
        preview_title.set_xalign(0.0);
        preview_title.add_css_class("nova-preview-title");
        let preview_picture = Picture::new();
        preview_picture.set_can_shrink(true);
        preview_picture.set_visible(false);
        preview_picture.set_size_request(-1, 160);
        let preview_text = Label::new(Some("Select a file to inspect its preview and metadata."));
        preview_text.set_xalign(0.0);
        preview_text.set_wrap(true);
        preview_text.set_selectable(true);
        preview_text.add_css_class("nova-preview-text");
        let preview_meta = Label::new(None);
        preview_meta.set_xalign(0.0);
        preview_meta.set_wrap(true);
        preview_meta.add_css_class("nova-muted");
        let preview_props_btn = Button::with_label("Properties…");
        preview_props_btn.set_visible(false);

        let preview_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&preview_text)
            .build();

        preview_box.append(&preview_title);
        preview_box.append(&preview_picture);
        preview_box.append(&preview_scroll);
        preview_box.append(&preview_meta);
        preview_box.append(&preview_props_btn);
        preview_box.set_visible(settings.borrow().preview_visible);

        let status_label = Label::new(Some("Ready"));
        status_label.set_xalign(0.0);
        status_label.add_css_class("nova-status");

        content_box.append(&sidebar_scroll);
        content_box.append(&notebook);
        content_box.append(&preview_box);

        root_box.append(&action_bar);
        root_box.append(&content_box);
        root_box.append(&status_label);
        window.set_child(Some(&root_box));

        // ---- Lookup Helpers ----
        let active_tab = {
            let notebook = notebook.clone();
            let tabs = tabs.clone();
            Rc::new(move || -> Option<Rc<RefCell<TabContext>>> {
                let idx = notebook.current_page()? as usize;
                tabs.borrow().get(idx).cloned()
            })
        };

        let find_tab_by_id = {
            let tabs = tabs.clone();
            Rc::new(move |tab_id: u64| -> Option<Rc<RefCell<TabContext>>> {
                tabs.borrow().iter().find(|t| t.borrow().id == tab_id).cloned()
            })
        };

        let selected_entry = {
            let active_tab = active_tab.clone();
            Rc::new(move || -> Option<FileEntry> {
                let tab = active_tab()?;
                let item = tab.borrow().selection.selected_item()?;
                item.downcast_ref::<FileObject>().map(|fo| fo.entry())
            })
        };

        let update_preview = {
            let preview_title = preview_title.clone();
            let preview_picture = preview_picture.clone();
            let preview_text = preview_text.clone();
            let preview_meta = preview_meta.clone();
            let preview_props_btn = preview_props_btn.clone();
            let settings = settings.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let preview_tracker = preview_tracker.clone();
            let status_label = status_label.clone();
            Rc::new(move |entry: Option<FileEntry>| {
                preview_tracker.borrow_mut().invalidate();
                let Some(e) = entry else {
                    preview_title.set_text("Preview");
                    preview_picture.set_visible(false);
                    preview_text.set_text("Select a file to inspect its preview and metadata.");
                    preview_meta.set_text("");
                    preview_props_btn.set_visible(false);
                    return;
                };
                preview_title.set_text(&e.name);
                preview_meta.set_text(&format!(
                    "Type: {}
Size: {}
Permissions: {}",
                    e.content_type,
                    format_size(e.size, e.is_dir),
                    e.permissions
                ));
                preview_props_btn.set_visible(true);

                if !e.is_dir
                    && settings.borrow().show_thumbnails
                    && e.content_type.starts_with("image/")
                    && e.size <= PREVIEW_IMAGE_MAX_BYTES
                {
                    preview_picture.set_filename(Some(&e.path));
                    preview_picture.set_visible(true);
                    preview_text.set_text("");
                } else if !e.is_dir && e.content_type.starts_with("text/") {
                    preview_picture.set_visible(false);
                    preview_text.set_text("Loading preview…");
                    let req_id = preview_tracker.borrow_mut().begin();
                    let path = e.path.clone();
                    let tx_p = tx.clone();
                    if let Err(err) = worker.try_spawn(move || {
                        let result = read_text_preview(&path).map_err(|e| e.to_string());
                        let _ = tx_p.send(BgResult::PreviewLoaded { request_id: req_id, result });
                    }) {
                        preview_text.set_text(&err.to_string());
                        status_label.set_text(&err.to_string());
                    }
                } else {
                    preview_picture.set_visible(false);
                    preview_text.set_text(if e.is_dir { "Folder selected." } else { "Binary or unsupported preview." });
                }
            })
        };

        // Tab-scoped directory loader: cancels prior search in that tab and tags result with (tab_id, request_id)
        let request_load = {
            let worker = worker.clone();
            let tx = tx.clone();
            let settings = settings.clone();
            let status_label = status_label.clone();
            let location_entry = location_entry.clone();
            let active_tab = active_tab.clone();
            Rc::new(move |tab: &Rc<RefCell<TabContext>>, location: String| {
                let (tab_id, req_id) = {
                    let mut t = tab.borrow_mut();
                    if let Some(cancel) = t.search_cancel.take() {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    t.search_tracker.invalidate();
                    let id = t.id;
                    let req = t.nav_tracker.begin();
                    (id, req)
                };

                if active_tab().map(|a| a.borrow().id) == Some(tab_id) {
                    location_entry.set_text(&location);
                    status_label.set_text("Loading…");
                }
                let show_hidden = settings.borrow().show_hidden;
                let tx_bg = tx.clone();
                let loc_bg = location.clone();
                if let Err(err) = worker.try_spawn(move || {
                    let result = list_location(&loc_bg, show_hidden).map_err(|e| e.to_string());
                    let free_bytes = free_disk_space(&loc_bg);
                    let _ = tx_bg.send(BgResult::DirLoaded {
                        tab_id,
                        request_id: req_id,
                        location: loc_bg,
                        free_bytes,
                        result,
                    });
                }) {
                    status_label.set_text(&err.to_string());
                }
            })
        };

        // Sync location bar when switching tabs
        {
            let tabs_sw = tabs.clone();
            let loc_sw = location_entry.clone();
            notebook.connect_switch_page(move |_, _, page_num| {
                if let Some(tab) = tabs_sw.borrow().get(page_num as usize) {
                    loc_sw.set_text(tab.borrow().history.current());
                }
            });
        }

        // ---- Tab Factory ----
        let create_tab = {
            let notebook = notebook.clone();
            let tabs = tabs.clone();
            let next_tab_id = next_tab_id.clone();
            let settings = settings.clone();
            let request_load = request_load.clone();
            let update_preview = update_preview.clone();
            let window = window.clone();
            Rc::new(move |start_location: String| {
                let tab_id = {
                    let mut n = next_tab_id.borrow_mut();
                    let id = *n;
                    *n += 1;
                    id
                };
                let store = gio::ListStore::new::<FileObject>();
                let selection = SingleSelection::new(Some(store.clone()));

                let grid_factory = SignalListItemFactory::new();
                grid_factory.connect_setup(|_, obj| {
                    let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
                    let vbox = GtkBox::new(Orientation::Vertical, 4);
                    vbox.set_halign(Align::Center);
                    vbox.set_size_request(108, 86);
                    vbox.set_margin_top(6);
                    vbox.set_margin_bottom(6);
                    vbox.set_margin_start(6);
                    vbox.set_margin_end(6);
                    let icon = Image::new();
                    icon.set_pixel_size(40);
                    let lbl = Label::new(None);
                    lbl.set_max_width_chars(14);
                    lbl.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                    lbl.set_lines(2);
                    lbl.set_wrap(true);
                    vbox.append(&icon);
                    vbox.append(&lbl);
                    item.set_child(Some(&vbox));
                });
                grid_factory.connect_bind(|_, obj| {
                    let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
                    let fo = item.item().and_downcast::<FileObject>().unwrap();
                    let vbox = item.child().and_downcast::<GtkBox>().unwrap();
                    let icon = vbox.first_child().and_downcast::<Image>().unwrap();
                    let lbl = icon.next_sibling().and_downcast::<Label>().unwrap();
                    icon.set_icon_name(Some(&fo.icon_name()));
                    lbl.set_text(&fo.name());
                });
                let grid_view = GridView::new(Some(selection.clone()), Some(grid_factory));
                grid_view.set_max_columns(10);
                grid_view.set_min_columns(2);

                let col_view = ColumnView::new(Some(selection.clone()));
                col_view.set_show_row_separators(false);
                let mk_col = |title: &str, mode: u8, expand: bool| -> ColumnViewColumn {
                    let f = SignalListItemFactory::new();
                    f.connect_setup(move |_, obj| {
                        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
                        if mode == 0 {
                            let h = GtkBox::new(Orientation::Horizontal, 8);
                            let ico = Image::new();
                            ico.set_pixel_size(16);
                            let l = Label::new(None);
                            l.set_xalign(0.0);
                            l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                            h.append(&ico);
                            h.append(&l);
                            item.set_child(Some(&h));
                        } else {
                            let l = Label::new(None);
                            l.set_xalign(if mode == 1 { 1.0 } else { 0.0 });
                            item.set_child(Some(&l));
                        }
                    });
                    f.connect_bind(move |_, obj| {
                        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
                        let fo = item.item().and_downcast::<FileObject>().unwrap();
                        match mode {
                            0 => {
                                let h = item.child().and_downcast::<GtkBox>().unwrap();
                                let ico = h.first_child().and_downcast::<Image>().unwrap();
                                let l = ico.next_sibling().and_downcast::<Label>().unwrap();
                                ico.set_icon_name(Some(&fo.icon_name()));
                                l.set_text(&fo.name());
                            }
                            1 => item.child().and_downcast::<Label>().unwrap().set_text(&fo.size_display()),
                            2 => item.child().and_downcast::<Label>().unwrap().set_text(&fo.type_display()),
                            3 => item.child().and_downcast::<Label>().unwrap().set_text(&fo.modified_display()),
                            _ => item.child().and_downcast::<Label>().unwrap().set_text(&fo.permissions()),
                        }
                    });
                    ColumnViewColumn::builder().title(title).factory(&f).expand(expand).build()
                };
                col_view.append_column(&mk_col("Name", 0, true));
                col_view.append_column(&mk_col("Size", 1, false));
                col_view.append_column(&mk_col("Type", 2, false));
                col_view.append_column(&mk_col("Modified", 3, false));
                col_view.append_column(&mk_col("Permissions", 4, false));

                let grid_scroll = ScrolledWindow::builder().child(&grid_view).hexpand(true).vexpand(true).build();
                let list_scroll = ScrolledWindow::builder().child(&col_view).hexpand(true).vexpand(true).build();

                let view_stack = Stack::new();
                view_stack.add_named(&grid_scroll, Some("grid"));
                view_stack.add_named(&list_scroll, Some("list"));
                match settings.borrow().default_view {
                    ViewMode::Grid => view_stack.set_visible_child_name("grid"),
                    ViewMode::List => view_stack.set_visible_child_name("list"),
                }

                let tab_title = PathBuf::from(&start_location)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| start_location.clone());
                let tab_hdr = GtkBox::new(Orientation::Horizontal, 4);
                let tab_lbl = Label::new(Some(&tab_title));
                let tab_close = Button::from_icon_name("window-close-symbolic");
                tab_close.add_css_class("flat");
                tab_hdr.append(&tab_lbl);
                tab_hdr.append(&tab_close);

                let ctx = Rc::new(RefCell::new(TabContext {
                    id: tab_id,
                    history: NavHistory::new(start_location.clone()),
                    nav_tracker: RequestTracker::new(),
                    search_tracker: RequestTracker::new(),
                    search_cancel: None,
                    store: store.clone(),
                    selection: selection.clone(),
                    view_stack: view_stack.clone(),
                    label: tab_lbl,
                }));

                let upd_prev = update_preview.clone();
                selection.connect_selection_changed(move |sel, _, _| {
                    let entry = sel.selected_item().and_downcast::<FileObject>().map(|fo| fo.entry());
                    upd_prev(entry);
                });

                let on_activate = {
                    let ctx = ctx.clone();
                    let req = request_load.clone();
                    let win = window.clone();
                    Rc::new(move |pos: u32| {
                        let Some(obj) = ctx.borrow().store.item(pos) else { return };
                        let fo = obj.downcast_ref::<FileObject>().unwrap();
                        let e = fo.entry();
                        if e.is_dir {
                            let target = e.path.to_string_lossy().to_string();
                            ctx.borrow_mut().history.push(target.clone());
                            req(&ctx, target);
                        } else if let Err(err) = open_with_default_app(&e.path) {
                            show_message(&win.clone().upcast(), "Open Failed", &format!("Could not open file: {err}"));
                        }
                    })
                };
                let act_g = on_activate.clone();
                grid_view.connect_activate(move |_, pos| act_g(pos));
                let act_l = on_activate.clone();
                col_view.connect_activate(move |_, pos| act_l(pos));

                let ctx_menu_click = GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
                ctx_menu_click.connect_pressed(move |gesture, _, x, y| {
                    let Some(widget) = gesture.widget() else { return };
                    let menu = gio::Menu::new();
                    menu.append(Some("Open in Terminal"), Some("win.open_terminal"));
                    menu.append(Some("New Folder"), Some("win.new_folder"));
                    menu.append(Some("New File"), Some("win.new_file"));
                    menu.append(Some("Copy"), Some("win.copy"));
                    menu.append(Some("Cut"), Some("win.cut"));
                    menu.append(Some("Paste"), Some("win.paste"));
                    menu.append(Some("Rename"), Some("win.rename"));
                    menu.append(Some("Move to Trash"), Some("win.trash"));
                    menu.append(Some("Delete Permanently"), Some("win.delete"));
                    menu.append(Some("Properties"), Some("win.properties"));

                    let pop = gtk::PopoverMenu::from_model(Some(&menu));
                    pop.set_parent(&widget);
                    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                    pop.popup();
                });
                view_stack.add_controller(ctx_menu_click);

                let page_num = notebook.append_page(&view_stack, Some(&tab_hdr));
                tabs.borrow_mut().push(ctx.clone());
                notebook.set_current_page(Some(page_num));

                let nb_c = notebook.clone();
                let tabs_c = tabs.clone();
                let vs_c = view_stack.clone();
                let ctx_c = ctx.clone();
                tab_close.connect_clicked(move |_| {
                    if nb_c.n_pages() <= 1 {
                        return;
                    }
                    {
                        let mut t = ctx_c.borrow_mut();
                        if let Some(cancel) = t.search_cancel.take() {
                            cancel.store(true, Ordering::Relaxed);
                        }
                        t.nav_tracker.invalidate();
                        t.search_tracker.invalidate();
                    }
                    if let Some(p) = nb_c.page_num(&vs_c) {
                        nb_c.remove_page(Some(p));
                        tabs_c.borrow_mut().remove(p as usize);
                    }
                });

                request_load(&ctx, start_location);
            })
        };

        create_tab(initial_path.to_string_lossy().to_string());

        // ---- Poll background results strictly scoped to originating tab & request ID ----
        let rx_poll = rx.clone();
        let find_poll = find_tab_by_id.clone();
        let active_poll = active_tab.clone();
        let settings_poll = settings.clone();
        let status_poll = status_label.clone();
        let preview_text_poll = preview_text.clone();
        let preview_tracker_poll = preview_tracker.clone();
        let undo_poll = undo.clone();
        let req_poll = request_load.clone();

        glib::timeout_add_local(Duration::from_millis(50), move || {
            while let Ok(msg) = rx_poll.borrow().try_recv() {
                match msg {
                    BgResult::DirLoaded { tab_id, request_id, location, free_bytes, result } => {
                        let Some(tab) = find_poll(tab_id) else { continue };
                        if !tab.borrow().nav_tracker.is_current(request_id) {
                            continue; // Drop stale navigation result
                        }
                        let is_active = active_poll().map(|a| a.borrow().id) == Some(tab_id);
                        match result {
                            Ok(mut entries) => {
                                let cfg = settings_poll.borrow();
                                sort_entries(&mut entries, cfg.sort_key, cfg.sort_order, cfg.folders_first);
                                let count = entries.len();
                                let store = &tab.borrow().store;
                                store.remove_all();
                                for e in entries {
                                    store.append(&FileObject::new(e));
                                }
                                let title = PathBuf::from(&location)
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_else(|| location.clone());
                                tab.borrow().label.set_text(&title);
                                if is_active {
                                    let free_txt = free_bytes
                                        .map(|b| format!(" · Free: {}", format_size(b, false)))
                                        .unwrap_or_default();
                                    status_poll.set_text(&format!("{count} items{free_txt}"));
                                }
                            }
                            Err(err) => {
                                if is_active {
                                    status_poll.set_text(&format!("Error reading folder: {err}"));
                                }
                            }
                        }
                    }
                    BgResult::SearchDone { tab_id, request_id, query, results } => {
                        let Some(tab) = find_poll(tab_id) else { continue };
                        if !tab.borrow().search_tracker.is_current(request_id) {
                            continue; // Drop stale search result
                        }
                        let store = &tab.borrow().store;
                        store.remove_all();
                        let count = results.len();
                        for p in results {
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let is_dir = p.is_dir();
                            let entry = FileEntry {
                                name,
                                path: p,
                                is_dir,
                                is_symlink: false,
                                symlink_target: None,
                                is_hidden: false,
                                size: 0,
                                modified_unix: 0,
                                content_type: if is_dir { "inode/directory" } else { "application/octet-stream" }.into(),
                                permissions: "—".into(),
                                mode: 0,
                                icon_name: if is_dir { "folder" } else { "text-x-generic" }.into(),
                            };
                            store.append(&FileObject::new(entry));
                        }
                        if active_poll().map(|a| a.borrow().id) == Some(tab_id) {
                            status_poll.set_text(&format!("Search '{query}': {count} match(es)"));
                        }
                    }
                    BgResult::PreviewLoaded { request_id, result } => {
                        if !preview_tracker_poll.borrow().is_current(request_id) {
                            continue;
                        }
                        match result {
                            Ok((snippet, truncated)) => {
                                let suffix = if truncated { "

… (truncated at 16 KiB)" } else { "" };
                                preview_text_poll.set_text(&format!("{snippet}{suffix}"));
                            }
                            Err(err) => preview_text_poll.set_text(&format!("Unable to preview: {err}")),
                        }
                    }
                    BgResult::OpDone { origin_tab_id, result, undo_entry, refresh } => {
                        match result {
                            Ok(msg) => {
                                if let Some(u) = undo_entry {
                                    undo_poll.borrow_mut().push(u);
                                }
                                status_poll.set_text(&msg);
                            }
                            Err(err) => {
                                status_poll.set_text(&format!("Operation failed: {err}"));
                            }
                        }
                        if refresh {
                            if let Some(tab) = find_poll(origin_tab_id) {
                                let cur = tab.borrow().history.current().to_string();
                                req_poll(&tab, cur);
                            }
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });

        // ---- Navigation & Toolbar Controls ----
        {
            let sb = sidebar_scroll.clone();
            btn_sidebar.connect_clicked(move |_| sb.set_visible(!sb.is_visible()));
        }
        {
            let pv = preview_box.clone();
            btn_preview.connect_clicked(move |_| pv.set_visible(!pv.is_visible()));
        }
        {
            let at = active_tab.clone();
            btn_view.connect_clicked(move |_| {
                if let Some(tab) = at() {
                    let vs = &tab.borrow().view_stack;
                    if vs.visible_child_name().as_deref() == Some("grid") {
                        vs.set_visible_child_name("list");
                    } else {
                        vs.set_visible_child_name("grid");
                    }
                }
            });
        }
        {
            let ct = create_tab.clone();
            let at = active_tab.clone();
            btn_new_tab.connect_clicked(move |_| {
                let loc = at().map(|t| t.borrow().history.current().to_string()).unwrap_or_else(|| "/".into());
                ct(loc);
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            btn_back.connect_clicked(move |_| {
                if let Some(tab) = at() {
                    if let Some(prev) = tab.borrow_mut().history.go_back() {
                        req(&tab, prev);
                    }
                }
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            btn_fwd.connect_clicked(move |_| {
                if let Some(tab) = at() {
                    if let Some(next) = tab.borrow_mut().history.go_forward() {
                        req(&tab, next);
                    }
                }
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            btn_up.connect_clicked(move |_| {
                if let Some(tab) = at() {
                    let cur = tab.borrow().history.current().to_string();
                    if let Some(parent) = PathBuf::from(&cur).parent().map(|p| p.to_string_lossy().to_string()) {
                        tab.borrow_mut().history.push(parent.clone());
                        req(&tab, parent);
                    }
                }
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            btn_refresh.connect_clicked(move |_| {
                if let Some(tab) = at() {
                    let cur = tab.borrow().history.current().to_string();
                    req(&tab, cur);
                }
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            let st = settings.clone();
            sort_dropdown.connect_selected_notify(move |dd| {
                let key = match dd.selected() {
                    1 => SortKey::Size,
                    2 => SortKey::Type,
                    3 => SortKey::Modified,
                    _ => SortKey::Name,
                };
                st.borrow_mut().sort_key = key;
                if let Some(tab) = at() {
                    let cur = tab.borrow().history.current().to_string();
                    req(&tab, cur);
                }
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            let win = window.clone();
            location_entry.connect_activate(move |entry| {
                let text = entry.text().trim().to_string();
                if text.contains("://") || PathBuf::from(&text).is_dir() {
                    if let Some(tab) = at() {
                        tab.borrow_mut().history.push(text.clone());
                        req(&tab, text);
                    }
                } else if let Err(e) = open_with_default_app(&PathBuf::from(text)) {
                    show_message(&win.clone().upcast(), "Invalid Location", &e.to_string());
                }
            });
        }
        {
            let at = active_tab.clone();
            let req = request_load.clone();
            let sp = sidebar_paths.clone();
            sidebar_list.connect_row_activated(move |_, row| {
                let idx = row.index() as usize;
                if let Some(loc) = sp.borrow().get(idx).cloned() {
                    if let Some(tab) = at() {
                        tab.borrow_mut().history.push(loc.clone());
                        req(&tab, loc);
                    }
                }
            });
        }
        {
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let req = request_load.clone();
            let st = settings.clone();
            let status_s = status_label.clone();
            search_entry.connect_search_changed(move |entry| {
                let Some(tab) = at() else { return };
                let (tab_id, cur, req_id, cancel) = {
                    let mut t = tab.borrow_mut();
                    if let Some(prev) = t.search_cancel.take() {
                        prev.store(true, Ordering::Relaxed);
                    }
                    let q_empty = entry.text().trim().is_empty();
                    if q_empty {
                        t.search_tracker.invalidate();
                        (t.id, t.history.current().to_string(), 0, None)
                    } else {
                        let cancel = Arc::new(AtomicBool::new(false));
                        t.search_cancel = Some(cancel.clone());
                        let rid = t.search_tracker.begin();
                        (t.id, t.history.current().to_string(), rid, Some(cancel))
                    }
                };
                let q = entry.text().trim().to_string();
                if q.is_empty() {
                    req(&tab, cur);
                    return;
                }
                let Some(root) = is_local_dir(&cur) else { return };
                let include_hidden = st.borrow().show_hidden;
                let tx_s = tx.clone();
                if let Err(err) = worker.try_spawn(move || {
                    let opts = SearchOptions {
                        query: q.clone(),
                        recursive: true,
                        extension: None,
                        include_hidden,
                        max_results: 500,
                    };
                    let results = run_search(&root, &opts, cancel.unwrap());
                    let _ = tx_s.send(BgResult::SearchDone {
                        tab_id,
                        request_id: req_id,
                        query: q,
                        results,
                    });
                }) {
                    status_s.set_text(&err.to_string());
                }
            });
        }

        // ---- Off-Thread File Operations (Zero Blocking FS Calls on GTK Main Thread) ----
        {
            let win = window.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_new_folder.connect_clicked(move |_| {
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let cur = tab.borrow().history.current().to_string();
                let Some(parent) = is_local_dir(&cur) else { return };
                let worker_c = worker.clone();
                let tx_c = tx.clone();
                let st_c = status_s.clone();
                prompt_text(&win.clone().upcast(), "New Folder", "Folder name:", "New Folder", "Create", move |name| {
                    let p = parent.clone();
                    let tx_bg = tx_c.clone();
                    if let Err(err) = worker_c.try_spawn(move || {
                        let res = create_folder(&p, &name);
                        let (result, undo_entry) = match res {
                            Ok(created) => (
                                Ok(format!("Created folder '{name}'")),
                                Some(UndoAction::Create { path: created, is_dir: true }),
                            ),
                            Err(e) => (Err(e.to_string()), None),
                        };
                        let _ = tx_bg.send(BgResult::OpDone {
                            origin_tab_id: tab_id,
                            result,
                            undo_entry,
                            refresh: true,
                        });
                    }) {
                        st_c.set_text(&err.to_string());
                    }
                });
            });
        }
        {
            let win = window.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_new_file.connect_clicked(move |_| {
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let cur = tab.borrow().history.current().to_string();
                let Some(parent) = is_local_dir(&cur) else { return };
                let worker_c = worker.clone();
                let tx_c = tx.clone();
                let st_c = status_s.clone();
                prompt_text(&win.clone().upcast(), "New File", "File name:", "untitled.txt", "Create", move |name| {
                    let p = parent.clone();
                    let tx_bg = tx_c.clone();
                    if let Err(err) = worker_c.try_spawn(move || {
                        let res = create_empty_file(&p, &name);
                        let (result, undo_entry) = match res {
                            Ok(created) => (
                                Ok(format!("Created file '{name}'")),
                                Some(UndoAction::Create { path: created, is_dir: false }),
                            ),
                            Err(e) => (Err(e.to_string()), None),
                        };
                        let _ = tx_bg.send(BgResult::OpDone {
                            origin_tab_id: tab_id,
                            result,
                            undo_entry,
                            refresh: true,
                        });
                    }) {
                        st_c.set_text(&err.to_string());
                    }
                });
            });
        }
        {
            let sel = selected_entry.clone();
            let cb = clipboard.clone();
            let st_lbl = status_label.clone();
            btn_copy.connect_clicked(move |_| {
                if let Some(e) = sel() {
                    cb.borrow_mut().set(ClipboardMode::Copy, vec![e.path]);
                    st_lbl.set_text(&format!("Copied '{}'", e.name));
                }
            });
        }
        {
            let sel = selected_entry.clone();
            let cb = clipboard.clone();
            let st_lbl = status_label.clone();
            btn_cut.connect_clicked(move |_| {
                if let Some(e) = sel() {
                    cb.borrow_mut().set(ClipboardMode::Cut, vec![e.path]);
                    st_lbl.set_text(&format!("Cut '{}'", e.name));
                }
            });
        }
        {
            let cb = clipboard.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_paste.connect_clicked(move |_| {
                let clip = cb.borrow().clone();
                if clip.is_empty() {
                    return;
                }
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let cur = tab.borrow().history.current().to_string();
                let Some(dest_dir) = is_local_dir(&cur) else { return };
                let mode = clip.mode.unwrap_or(ClipboardMode::Copy);
                let tx_p = tx.clone();
                let cb_clear = cb.clone();
                if let Err(err) = worker.try_spawn(move || {
                    let cancel = Arc::new(AtomicBool::new(false));
                    let mut failures = Vec::new();
                    let mut ok_count = 0usize;
                    for src in clip.paths {
                        let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "item".into());
                        let target = unique_destination(&dest_dir, &name);
                        let res = match mode {
                            ClipboardMode::Copy => copy_recursive(&src, &target, false, &cancel),
                            ClipboardMode::Cut => move_entry(&src, &target, false, &cancel),
                        };
                        match res {
                            Ok(()) => ok_count += 1,
                            Err(e) => failures.push(format!("{name}: {e}")),
                        }
                    }
                    let result = if failures.is_empty() {
                        Ok(format!(
                            "{} {ok_count} item(s)",
                            if mode == ClipboardMode::Cut { "Moved" } else { "Copied" }
                        ))
                    } else {
                        Err(failures.join("; "))
                    };
                    let _ = tx_p.send(BgResult::OpDone {
                        origin_tab_id: tab_id,
                        result,
                        undo_entry: None,
                        refresh: true,
                    });
                }) {
                    status_s.set_text(&err.to_string());
                    return;
                }
                if mode == ClipboardMode::Cut {
                    cb_clear.borrow_mut().clear();
                }
            });
        }
        {
            let sel = selected_entry.clone();
            let win = window.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_rename.connect_clicked(move |_| {
                let Some(e) = sel() else { return };
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let src = e.path.clone();
                let worker_c = worker.clone();
                let tx_c = tx.clone();
                let st_c = status_s.clone();
                prompt_text(&win.clone().upcast(), "Rename", "New name:", &e.name, "Rename", move |new_name| {
                    let s = src.clone();
                    let tx_bg = tx_c.clone();
                    if let Err(err) = worker_c.try_spawn(move || {
                        let (result, undo_entry) = match rename_entry(&s, &new_name) {
                            Ok(to) => (
                                Ok(format!("Renamed to '{new_name}'")),
                                Some(UndoAction::Rename { from: s, to }),
                            ),
                            Err(e) => (Err(e.to_string()), None),
                        };
                        let _ = tx_bg.send(BgResult::OpDone {
                            origin_tab_id: tab_id,
                            result,
                            undo_entry,
                            refresh: true,
                        });
                    }) {
                        st_c.set_text(&err.to_string());
                    }
                });
            });
        }
        {
            let sel = selected_entry.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_trash.connect_clicked(move |_| {
                let Some(e) = sel() else { return };
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let p = e.path.clone();
                let name = e.name.clone();
                let tx_t = tx.clone();
                if let Err(err) = worker.try_spawn(move || {
                    let result = trash_entry(&p)
                        .map(|()| format!("Moved '{name}' to Trash"))
                        .map_err(|err| err.to_string());
                    let _ = tx_t.send(BgResult::OpDone {
                        origin_tab_id: tab_id,
                        result,
                        undo_entry: None,
                        refresh: true,
                    });
                }) {
                    status_s.set_text(&err.to_string());
                }
            });
        }
        {
            let sel = selected_entry.clone();
            let win = window.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_extract.connect_clicked(move |_| {
                let Some(e) = sel() else { return };
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                if !is_supported_archive(&e.path) {
                    show_message(&win.clone().upcast(), "Extract Archive", "Select a .zip, .tar, .tar.gz, .tar.xz, or .7z file.");
                    return;
                }
                let Some(parent) = e.path.parent() else { return };
                let dest = unique_destination(parent, &format!("{}-extracted", e.path.file_stem().and_then(|s| s.to_str()).unwrap_or("archive")));
                let src = e.path.clone();
                let tx_e = tx.clone();
                if let Err(err) = worker.try_spawn(move || {
                    let result = extract_archive(&src, &dest)
                        .map(|()| "Archive extracted safely".into());
                    let _ = tx_e.send(BgResult::OpDone {
                        origin_tab_id: tab_id,
                        result,
                        undo_entry: None,
                        refresh: true,
                    });
                }) {
                    status_s.set_text(&err.to_string());
                }
            });
        }
        {
            let sel = selected_entry.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            btn_zip.connect_clicked(move |_| {
                let Some(e) = sel() else { return };
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let Some(parent) = e.path.parent() else { return };
                let out = unique_destination(parent, &format!("{}.zip", e.name));
                let src = e.path.clone();
                let out_name = out.file_name().and_then(|n| n.to_str()).unwrap_or("archive").to_string();
                let tx_z = tx.clone();
                if let Err(err) = worker.try_spawn(move || {
                    let result = create_archive(&[src.as_path()], &out, ArchiveFormat::Zip)
                        .map(|()| format!("Created {out_name}"));
                    let _ = tx_z.send(BgResult::OpDone {
                        origin_tab_id: tab_id,
                        result,
                        undo_entry: None,
                        refresh: true,
                    });
                }) {
                    status_s.set_text(&err.to_string());
                }
            });
        }
        {
            let sel = selected_entry.clone();
            let at = active_tab.clone();
            let pop_sb = populate_sidebar.clone();
            let win = window.clone();
            btn_bookmark.connect_clicked(move |_| {
                let target = sel()
                    .filter(|e| e.is_dir)
                    .map(|e| e.path)
                    .or_else(|| at().and_then(|t| is_local_dir(t.borrow().history.current())));
                if let Some(dir) = target {
                    if let Err(err) = add_bookmark(&dir) {
                        show_message(&win.clone().upcast(), "Bookmark Error", &err.to_string());
                    } else {
                        pop_sb();
                    }
                }
            });
        }
        {
            let st = settings.clone();
            let at = active_tab.clone();
            let req = request_load.clone();
            btn_hidden.connect_clicked(move |_| {
                {
                    let mut cfg = st.borrow_mut();
                    cfg.show_hidden = !cfg.show_hidden;
                    let _ = cfg.save();
                }
                if let Some(tab) = at() {
                    let cur = tab.borrow().history.current().to_string();
                    req(&tab, cur);
                }
            });
        }
        {
            let sel = selected_entry.clone();
            let win = window.clone();
            let at = active_tab.clone();
            let req = request_load.clone();
            preview_props_btn.connect_clicked(move |_| {
                if let Some(e) = sel() {
                    let at_c = at.clone();
                    let req_c = req.clone();
                    show_properties(&win.clone().upcast(), &e, move || {
                        if let Some(tab) = at_c() {
                            let cur = tab.borrow().history.current().to_string();
                            req_c(&tab, cur);
                        }
                    });
                }
            });
        }

        // ---- Window Actions for Context Menu ----
        let add_act = |name: &str, f: Box<dyn Fn() + 'static>| {
            let act = gio::SimpleAction::new(name, None);
            act.connect_activate(move |_, _| f());
            window.add_action(&act);
        };
        {
            let at = active_tab.clone();
            let win = window.clone();
            add_act("open_terminal", Box::new(move || {
                if let Some(tab) = at() {
                    if let Some(dir) = is_local_dir(tab.borrow().history.current()) {
                        if let Err(e) = open_terminal_in(&dir) {
                            show_message(&win.clone().upcast(), "Terminal Error", &e);
                        }
                    }
                }
            }));
        }
        { let b = btn_new_folder.clone(); add_act("new_folder", Box::new(move || b.emit_clicked())); }
        { let b = btn_new_file.clone(); add_act("new_file", Box::new(move || b.emit_clicked())); }
        { let b = btn_copy.clone(); add_act("copy", Box::new(move || b.emit_clicked())); }
        { let b = btn_cut.clone(); add_act("cut", Box::new(move || b.emit_clicked())); }
        { let b = btn_paste.clone(); add_act("paste", Box::new(move || b.emit_clicked())); }
        { let b = btn_rename.clone(); add_act("rename", Box::new(move || b.emit_clicked())); }
        { let b = btn_trash.clone(); add_act("trash", Box::new(move || b.emit_clicked())); }
        {
            let sel = selected_entry.clone();
            let win = window.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            add_act("delete", Box::new(move || {
                let Some(e) = sel() else { return };
                let Some(tab) = at() else { return };
                let tab_id = tab.borrow().id;
                let p = e.path.clone();
                let name = e.name.clone();
                let worker_c = worker.clone();
                let tx_c = tx.clone();
                let st_c = status_s.clone();
                confirm_destructive(
                    &win.clone().upcast(),
                    "Delete Permanently",
                    &format!("Permanently delete '{}'? This cannot be undone.", name),
                    move || {
                        let target = p.clone();
                        let nm = name.clone();
                        let tx_bg = tx_c.clone();
                        if let Err(err) = worker_c.try_spawn(move || {
                            let result = delete_permanently(&target)
                                .map(|()| format!("Permanently deleted '{nm}'"))
                                .map_err(|err| err.to_string());
                            let _ = tx_bg.send(BgResult::OpDone {
                                origin_tab_id: tab_id,
                                result,
                                undo_entry: None,
                                refresh: true,
                            });
                        }) {
                            st_c.set_text(&err.to_string());
                        }
                    },
                );
            }));
        }
        { let b = preview_props_btn.clone(); add_act("properties", Box::new(move || b.emit_clicked())); }

        // ---- Keyboard Shortcuts ----
        let key_ctrl = EventControllerKey::new();
        {
            let loc = location_entry.clone();
            let srch = search_entry.clone();
            let b_nt = btn_new_tab.clone();
            let b_hid = btn_hidden.clone();
            let b_ref = btn_refresh.clone();
            let b_ren = btn_rename.clone();
            let b_tr = btn_trash.clone();
            let u = undo.clone();
            let at = active_tab.clone();
            let worker = worker.clone();
            let tx = tx.clone();
            let status_s = status_label.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
                if ctrl && key == gdk::Key::l { loc.grab_focus(); return glib::Propagation::Stop; }
                if ctrl && key == gdk::Key::f { srch.grab_focus(); return glib::Propagation::Stop; }
                if ctrl && key == gdk::Key::t { b_nt.emit_clicked(); return glib::Propagation::Stop; }
                if ctrl && key == gdk::Key::h { b_hid.emit_clicked(); return glib::Propagation::Stop; }
                if ctrl && key == gdk::Key::z {
                    let Some(action) = u.borrow_mut().pop() else {
                        status_s.set_text("Nothing to undo.");
                        return glib::Propagation::Stop;
                    };
                    let tab_id = at().map(|t| t.borrow().id).unwrap_or(0);
                    let tx_u = tx.clone();
                    if let Err(err) = worker.try_spawn(move || {
                        let result = execute_undo_action(&action).map_err(|e| e.to_string());
                        let _ = tx_u.send(BgResult::OpDone {
                            origin_tab_id: tab_id,
                            result,
                            undo_entry: None,
                            refresh: true,
                        });
                    }) {
                        // Push action back if worker queue was full so user does not lose undo state
                        u.borrow_mut().push(action);
                        status_s.set_text(&err.to_string());
                    }
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::F2 { b_ren.emit_clicked(); return glib::Propagation::Stop; }
                if key == gdk::Key::F5 { b_ref.emit_clicked(); return glib::Propagation::Stop; }
                if key == gdk::Key::Delete { b_tr.emit_clicked(); return glib::Propagation::Stop; }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        Self { window }
    }

    pub fn present(&self) {
        self.window.present();
    }
}

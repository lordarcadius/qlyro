use std::cell::{Cell, OnceCell};
use std::rc::Rc;

use anyhow::{Context, Result};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use qlyro_core::{HISTORY_FILE, data_folder};

use crate::popup::Popup;
use crate::reader::Reader;
use crate::worker::Worker;
use crate::writer::Writer;

/// How long the app gathers changes of the history before it reads them, in milliseconds.
const GATHER_MS: i32 = 30;

pub struct App {
    pub reader: Worker<Reader>,
    pub writer: Worker<Writer>,
    pub popup: OnceCell<Popup>,
    monitor: OnceCell<gio::FileMonitor>,
    /// The version of the history that the windows show.
    version: Cell<i64>,
}

pub fn set_up(gtk_app: &gtk::Application) {
    let app: Rc<OnceCell<Rc<App>>> = Rc::default();
    gtk_app.connect_startup(glib::clone!(
        #[strong]
        app,
        move |gtk_app| {
            let started = App::start(gtk_app).unwrap_or_else(|error| {
                eprintln!("qlyro: {error:#}");
                std::process::exit(1);
            });
            let _ = app.set(started);
        }
    ));
    gtk_app.connect_command_line(move |_, line| {
        let app = app.get().expect("the app starts before its first command");
        let arguments = line.arguments();
        let command = arguments.get(1).map(|word| word.to_string_lossy());
        app.obey(command.as_deref().unwrap_or("open"))
    });
}

impl App {
    fn start(gtk_app: &gtk::Application) -> Result<Rc<Self>> {
        let folder = data_folder().context("no home folder")?;
        let history = folder.join(HISTORY_FILE);
        let writer_folder = folder.clone();
        let app = Rc::new(Self {
            reader: Worker::start("reader", move || Reader::open(&history))?,
            writer: Worker::start("writer", move || Writer::open(writer_folder))?,
            popup: OnceCell::new(),
            monitor: OnceCell::new(),
            version: Cell::new(0),
        });
        load_styles();
        std::mem::forget(gtk_app.hold());
        let popup = Popup::new(gtk_app, Rc::downgrade(&app));
        app.popup.set(popup).ok().expect("one popup");
        let monitor = gio::File::for_path(folder)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            .context("cannot watch the history")?;
        monitor.set_rate_limit(GATHER_MS);
        monitor.connect_changed(glib::clone!(
            #[weak]
            app,
            move |_, _, _, _| app.look_for_changes()
        ));
        app.monitor.set(monitor).ok().expect("one monitor");
        app.look_for_changes();
        Ok(app)
    }

    fn obey(self: &Rc<Self>, command: &str) -> glib::ExitCode {
        match command {
            "--background" => {}
            "open" => self.popup().toggle(),
            other => {
                eprintln!("qlyro: unknown command {other}");
                return glib::ExitCode::FAILURE;
            }
        }
        glib::ExitCode::SUCCESS
    }

    pub fn popup(&self) -> &Popup {
        self.popup.get().expect("the popup exists from the start")
    }

    /// Reads the history again if any program has changed it.
    pub fn look_for_changes(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let version = app.reader.run(|reader| Ok(reader.store.version()?)).await;
            if let Some(version) = version
                && app.version.replace(version) != version
            {
                app.popup().refresh();
            }
        });
    }
}

fn load_styles() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    for file in ["dark.css", "style.css"] {
        let styles = gtk::CssProvider::new();
        styles.load_from_resource(&format!("/app/qlyro/{file}"));
        gtk::style_context_add_provider_for_display(
            &display,
            &styles,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

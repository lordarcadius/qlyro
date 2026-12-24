//! Joins the windows, the bar menu, the shortcuts and the history.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use qlyro_core::{HISTORY_FILE, Item, Settings, data_folder};

use crate::bar::{self, Bar, Choice};
use crate::notify::Notifier;
use crate::picture::Pictures;
use crate::popup::Popup;
use crate::preview::grouped;
use crate::reader::Reader;
use crate::rows::line;
use crate::services::Services;
use crate::setup;
use crate::theme::Colours;
use crate::worker::Worker;
use crate::writer::{Copied, Step, Writer};

/// How long the app gathers changes of the history before it reads them, in milliseconds.
const GATHER_MS: i32 = 30;
const UNDO_TIME: Duration = Duration::from_secs(10);
const MESSAGE_TIME: Duration = Duration::from_secs(4);
const REPEAT_TIME: Duration = Duration::from_millis(100);
/// Longer than the usual 500 ms that a key is held before it repeats.
const FIRST_REPEAT_TIME: Duration = Duration::from_millis(800);
const MAX_THUMBNAILS: usize = 500;

pub struct App {
    gtk_app: gtk::Application,
    pub reader: Worker<Reader>,
    pub writer: Worker<Writer>,
    pub pictures: Worker<Pictures>,
    popup: OnceCell<Popup>,
    notifier: OnceCell<Rc<Notifier>>,
    services: Services,
    monitor: OnceCell<gio::FileMonitor>,
    colours: Rc<Colours>,
    bar: Bar,
    /// `None` for a picture that is still loading or cannot be shown.
    thumbnails: RefCell<HashMap<i64, Option<gdk::Texture>>>,
    setup_done: Cell<bool>,
    /// The version of the history that the windows show.
    version: Cell<i64>,
    /// When the newest item was copied. It starts high, because old copies are no news.
    newest: Cell<Option<i64>>,
    removed: RefCell<Removed>,
    /// The last shortcut that switches something, and when it came.
    pressed: Cell<Option<(&'static str, Instant)>>,
}

/// What the person can still undo.
#[derive(Default)]
struct Removed {
    items: usize,
    cleared: bool,
    timer: Option<glib::SourceId>,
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
        let folder = data_folder().context("no folder for the history")?;
        let history = folder.join(HISTORY_FILE);
        let (for_reader, for_pictures) = (history.clone(), history);
        let for_writer = folder.clone();
        let (choices, chosen) = async_channel::unbounded();
        let bus = gtk_app.dbus_connection().context("no message bus")?;
        let app = Rc::new(Self {
            gtk_app: gtk_app.clone(),
            reader: Worker::start("reader", move || Reader::open(&for_reader))?,
            writer: Worker::start("writer", move || Writer::open(for_writer))?,
            pictures: Worker::start("pictures", move || Pictures::open(&for_pictures))?,
            popup: OnceCell::new(),
            notifier: OnceCell::new(),
            services: Services::new(bus.clone()),
            monitor: OnceCell::new(),
            colours: Colours::load(),
            bar: Bar::start(choices)?,
            thumbnails: RefCell::default(),
            setup_done: Cell::new(false),
            version: Cell::new(0),
            newest: Cell::new(Some(i64::MAX)),
            removed: RefCell::default(),
            pressed: Cell::new(None),
        });
        // The app stays when its windows are closed.
        std::mem::forget(gtk_app.hold());
        let popup = Popup::new(gtk_app, Rc::downgrade(&app));
        app.popup.set(popup).ok().expect("one popup");

        let weak = Rc::downgrade(&app);
        let notifier = Notifier::new(bus, move || {
            if let Some(app) = weak.upgrade() {
                app.undo();
            }
        });
        app.notifier.set(notifier).ok().expect("one notifier");

        let monitor = gio::File::for_path(folder)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            .context("cannot watch the history")?;
        monitor.set_rate_limit(GATHER_MS);
        monitor.connect_changed(glib::clone!(
            #[weak]
            app,
            move |_, _, _, _| app.look_for_changes()
        ));
        app.monitor.set(monitor).expect("one monitor");
        app.look_for_changes();
        app.start_recorder();

        glib::spawn_future_local(glib::clone!(
            #[strong]
            app,
            async move {
                while let Ok(choice) = chosen.recv().await {
                    app.choose(choice);
                }
            }
        ));
        Ok(app)
    }

    fn obey(self: &Rc<Self>, command: &str) -> glib::ExitCode {
        match command {
            "--background" => {}
            "open" => self.once_per_press("open", |app| app.open()),
            "settings" => setup::open(self, &self.gtk_app),
            "next" => self.step(false),
            "previous" => self.step(true),
            "clear" => self.popup().ask_to_clear(true),
            "private" => self.once_per_press("private", |app| app.toggle_private(true)),
            other => {
                eprintln!("qlyro: unknown command {other}");
                return glib::ExitCode::FAILURE;
            }
        }
        glib::ExitCode::SUCCESS
    }

    /// GNOME runs a shortcut again and again while its keys are held, which would switch back and forth.
    ///
    /// - The first command acts at once.
    /// - One right after another is a repeat.
    /// - One after a short break can be the first repeat, so it waits for the next one.
    fn once_per_press(self: &Rc<Self>, command: &'static str, act: fn(&Rc<Self>)) {
        let now = Instant::now();
        let last = self.pressed.replace(Some((command, now)));
        let since = last
            .filter(|(before, _)| *before == command)
            .map(|(_, time)| now - time);
        match since {
            Some(since) if since < REPEAT_TIME => {}
            Some(since) if since < FIRST_REPEAT_TIME => {
                let app = self.clone();
                glib::timeout_add_local_once(REPEAT_TIME, move || {
                    if app.pressed.get() == Some((command, now)) {
                        act(&app);
                    }
                });
            }
            _ => act(self),
        }
    }

    /// The popup closed in another way, so the next shortcut is a new press and acts at once.
    pub fn forget_shortcut(&self) {
        self.pressed.set(None);
    }

    fn choose(self: &Rc<Self>, choice: Choice) {
        match choice {
            Choice::Open => self.open(),
            Choice::Copy(id) => self.copy(id, false),
            Choice::Private => self.toggle_private(true),
            Choice::Clear => self.popup().ask_to_clear(true),
            Choice::Settings => setup::open(self, &self.gtk_app),
        }
    }

    /// Shows or hides the popup, or shows the setup until it is done.
    fn open(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            if app.setup_done.get() || app.read_setup_done().await {
                app.popup().toggle();
            } else {
                setup::open(&app, &app.gtk_app);
            }
        });
    }

    async fn read_setup_done(&self) -> bool {
        let settings = self.reader.run(|reader| Ok(reader.store.settings()?)).await;
        let done = settings.is_none_or(|settings| settings.setup_done);
        self.setup_done.set(done);
        done
    }

    /// Systemd starts it at login too, but not if the person turned that off.
    fn start_recorder(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            if let Err(error) = app.services.start_recorder().await {
                eprintln!("qlyro: cannot start the recorder: {error}");
            }
        });
    }

    pub fn services(&self) -> &Services {
        &self.services
    }

    pub fn colours(&self) -> &Colours {
        &self.colours
    }

    pub fn apply_saved_theme(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move { app.refresh_bar().await });
    }

    pub fn popup(&self) -> &Popup {
        self.popup.get().expect("the popup exists from the start")
    }

    fn notifier(&self) -> &Rc<Notifier> {
        self.notifier.get().expect("it exists from the start")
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
                app.refresh_bar().await;
            }
        });
    }

    async fn refresh_bar(self: &Rc<Self>) {
        let news = self.reader.run(|reader| reader.news(bar::RECENT)).await;
        let Some(news) = news else {
            return;
        };
        self.colours.choose(news.settings.theme);
        self.tell_about_copy(news.newest.as_ref(), news.current, &news.settings);
        let entries = |items: &[Item]| {
            let mut entries: Vec<bar::Entry> = items.iter().map(bar::Entry::new).collect();
            for entry in entries.iter_mut().filter(|entry| entry.picture) {
                if let Some(Some(thumbnail)) = self.thumbnails.borrow().get(&entry.id()) {
                    entry.icon = thumbnail.save_to_png_bytes().to_vec();
                }
            }
            entries
        };
        self.bar.show(bar::Shown {
            pinned: entries(&news.pinned),
            recent: entries(&news.recent),
            current: news.current,
            private: news.settings.private,
        });
    }

    fn tell_about_copy(&self, newest: Option<&Item>, current: Option<i64>, settings: &Settings) {
        let copied = newest.map(|item| item.copied);
        let before = self.newest.replace(copied);
        if let Some(item) = newest
            && settings.notify
            && copied > before
            && current == Some(item.id)
        {
            self.notifier().show("Copied", &line(item), false);
        }
    }

    pub fn load_thumbnail(self: &Rc<Self>, id: i64) {
        let known = self.thumbnails.borrow().get(&id).cloned();
        if let Some(thumbnail) = known {
            if let Some(thumbnail) = thumbnail {
                self.popup().list().show_thumbnail(id, &thumbnail);
            }
            return;
        }
        if self.thumbnails.borrow().len() >= MAX_THUMBNAILS {
            self.thumbnails.borrow_mut().clear();
        }
        self.thumbnails.borrow_mut().insert(id, None);
        let app = self.clone();
        glib::spawn_future_local(async move {
            let thumbnail = app.pictures.run(move |pictures| pictures.thumbnail(id));
            let Some(thumbnail) = thumbnail.await.flatten() else {
                return;
            };
            app.popup().list().show_thumbnail(id, &thumbnail);
            app.thumbnails.borrow_mut().insert(id, Some(thumbnail));
            app.refresh_bar().await;
        });
    }

    pub fn copy(self: &Rc<Self>, id: i64, plain: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let copied = app.writer.run(move |writer| writer.copy(id, plain)).await;
            app.tell_if_not_copied(copied);
        });
    }

    fn tell_if_not_copied(&self, copied: Option<Copied>) {
        let reason = match copied {
            Some(Copied::Yes) => return,
            Some(Copied::Gone) => "This item was deleted.",
            Some(Copied::NoRecorder) => "The part of Qlyro that records copies is not running.",
            None => "The history or the clipboard did not answer.",
        };
        self.notifier().show("Not copied", reason, false);
    }

    /// Puts the next older or newer item on the clipboard.
    fn step(self: &Rc<Self>, older: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            match app.writer.run(move |writer| writer.step(older)).await {
                Some(Step::To { item, place, count }) => {
                    let title = format!("Item {} of {}", grouped(place), grouped(count));
                    app.notifier().show(&title, &line(&item), false);
                }
                Some(Step::End) => {
                    let end = if older { "oldest" } else { "newest" };
                    let title = format!("This is the {end} item");
                    app.notifier().show(&title, "", false);
                }
                Some(Step::Failed(copied)) => app.tell_if_not_copied(Some(copied)),
                None => app.tell_if_not_copied(None),
            }
        });
    }

    pub fn toggle_private(self: &Rc<Self>, tell: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let private = app.writer.run(|writer| {
                let mut settings = writer.store.settings()?;
                settings.private = !settings.private;
                writer.store.save_settings(&settings)?;
                Ok(settings.private)
            });
            let private = private.await;
            app.look_for_changes();
            if !tell {
                return;
            }
            match private {
                Some(true) => {
                    let text = "New copies are not saved.";
                    app.notifier().show("Private mode is on", text, false);
                }
                Some(false) => {
                    let text = "New copies are saved again.";
                    app.notifier().show("Private mode is off", text, false);
                }
                None => {}
            }
        });
    }

    pub fn pin(self: &Rc<Self>, id: i64, pinned: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let pin = move |writer: &mut Writer| Ok(writer.store.set_pinned(id, pinned)?);
            if app.writer.run(pin).await.is_none() {
                app.say("This did not work. Please try again.");
            }
            app.look_for_changes();
        });
    }

    pub fn remove(self: &Rc<Self>, id: i64) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let remove = move |writer: &mut Writer| Ok(writer.store.remove(id)?);
            if app.writer.run(remove).await.is_none() {
                return app.say("This did not work. Please try again.");
            }
            app.look_for_changes();
            app.removed.borrow_mut().items += 1;
            let text = match &*app.removed.borrow() {
                Removed { cleared: true, .. } => "History cleared".into(),
                Removed { items: 1, .. } => "Item deleted".into(),
                Removed { items, .. } => format!("{items} items deleted"),
            };
            app.popup().say(&text, true);
            app.wait_for_undo();
        });
    }

    pub fn clear(self: &Rc<Self>, tell: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let clear = |writer: &mut Writer| {
                writer.store.remove_unkept()?;
                Ok(writer.store.kept()?)
            };
            let Some(kept) = app.writer.run(clear).await else {
                return app.say("This did not work. Please try again.");
            };
            app.look_for_changes();
            app.removed.borrow_mut().cleared = true;
            app.popup().say("History cleared", true);
            if tell {
                let text = match kept {
                    0 => String::new(),
                    1 => "Your pinned or tagged item stays.".into(),
                    count => format!("Your {count} pinned and tagged items stay."),
                };
                app.notifier().show("History cleared", &text, true);
            }
            app.wait_for_undo();
        });
    }

    fn wait_for_undo(self: &Rc<Self>) {
        let app = self.clone();
        let timer = glib::timeout_add_local_once(UNDO_TIME, move || {
            app.removed.borrow_mut().timer = None;
            app.end_undo();
            glib::spawn_future_local(async move {
                let purge = |writer: &mut Writer| Ok(writer.store.purge_removed()?);
                app.writer.run(purge).await;
            });
        });
        let before = self.removed.borrow_mut().timer.replace(timer);
        if let Some(before) = before {
            before.remove();
        }
    }

    pub fn undo(self: &Rc<Self>) {
        self.end_undo();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let undo = |writer: &mut Writer| Ok(writer.store.undo_remove()?);
            app.writer.run(undo).await;
            app.look_for_changes();
        });
    }

    fn end_undo(&self) {
        let removed = self.removed.take();
        if let Some(timer) = removed.timer {
            timer.remove();
        }
        if removed.cleared {
            self.notifier().close();
        }
        self.popup().stop_saying();
    }

    fn say(self: &Rc<Self>, text: &str) {
        self.popup().say(text, false);
        let app = self.clone();
        glib::timeout_add_local_once(MESSAGE_TIME, move || {
            if app.removed.borrow().timer.is_none() {
                app.popup().stop_saying();
            }
        });
    }
}

//! Joins the windows, the bar icon, the shortcuts and the history.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use qlyro_core::{HISTORY_FILE, Item, Scope, Settings, data_folder, now_micros};
use qlyro_windows::{Windows, can_paste_on_wayland};

use crate::bar::{Bar, Choice};
use crate::notify::Notifier;
use crate::paste::WaylandPaste;
use crate::picture::Pictures;
use crate::popup::Popup;
use crate::preview::grouped;
use crate::reader::Reader;
use crate::rows::line;
use crate::services::Services;
use crate::setup;
use crate::sidebar::Place;
use crate::theme::Colours;
use crate::transfer;
use crate::updates::{RUNNING, State, Updates};
use crate::window::Window;
use crate::worker::Worker;
use crate::writer::{Copied, Step, Writer};

/// How long the app gathers changes of the history before it reads them, in milliseconds.
const GATHER_MS: i32 = 30;
/// How often the app looks for changes when nothing tells it about them.
const LOOK_TIME: Duration = Duration::from_secs(1);
const UNDO_TIME: Duration = Duration::from_secs(10);
const MESSAGE_TIME: Duration = Duration::from_secs(4);
const REPEAT_TIME: Duration = Duration::from_millis(100);
/// Longer than the usual 500 ms that a key is held before it repeats.
const FIRST_REPEAT_TIME: Duration = Duration::from_millis(800);
const MAX_THUMBNAILS: usize = 500;
/// After a login the system has enough to do.
const FIRST_LOOK_TIME: Duration = Duration::from_secs(60);

pub struct App {
    gtk_app: gtk::Application,
    /// The path of the history.
    history: PathBuf,
    pub reader: Worker<Reader>,
    pub writer: Worker<Writer>,
    pub pictures: Worker<Pictures>,
    popup: OnceCell<Popup>,
    /// Exists while the window is open.
    window: RefCell<Option<Rc<Window>>>,
    notifier: OnceCell<Rc<Notifier>>,
    services: Services,
    updates: OnceCell<Rc<Updates>>,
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
    /// When the app itself last moved an item to the top, which is no news either.
    moved: Cell<Option<i64>>,
    removed: RefCell<Removed>,
    /// The number of the message that shows, or showed last.
    said: Cell<u64>,
    /// Runs while the person wants an item to be pasted, only on Wayland.
    paster: RefCell<Option<WaylandPaste>>,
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

impl Removed {
    fn message(&self) -> Option<String> {
        match self {
            Removed { cleared: true, .. } => Some("History cleared".into()),
            Removed { items: 0, .. } => None,
            Removed { items: 1, .. } => Some("Item deleted".into()),
            Removed { items, .. } => Some(format!("{items} items deleted")),
        }
    }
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
        app.obey(command.as_deref().unwrap_or("window"))
    });
}

impl App {
    fn start(gtk_app: &gtk::Application) -> Result<Rc<Self>> {
        let folder = data_folder().context("no folder for the history")?;
        let history = folder.join(HISTORY_FILE);
        let (for_reader, for_pictures) = (history.clone(), history.clone());
        let for_writer = folder.clone();
        let (choices, chosen) = async_channel::unbounded();
        let bus = gtk_app.dbus_connection().context("no message bus")?;
        let app = Rc::new(Self {
            gtk_app: gtk_app.clone(),
            history: history.clone(),
            reader: Worker::start("reader", move || Reader::open(&for_reader))?,
            writer: Worker::start("writer", move || Writer::open(for_writer))?,
            pictures: Worker::start("pictures", move || Pictures::open(&for_pictures))?,
            popup: OnceCell::new(),
            window: RefCell::default(),
            notifier: OnceCell::new(),
            services: Services::new(bus.clone()),
            updates: OnceCell::new(),
            monitor: OnceCell::new(),
            colours: Colours::load(),
            bar: Bar::start(choices)?,
            thumbnails: RefCell::default(),
            setup_done: Cell::new(false),
            version: Cell::new(0),
            newest: Cell::new(Some(i64::MAX)),
            moved: Cell::new(None),
            removed: RefCell::default(),
            said: Cell::default(),
            paster: RefCell::default(),
            pressed: Cell::new(None),
        });
        // The app stays when its windows are closed.
        std::mem::forget(gtk_app.hold());
        let popup = Popup::new(gtk_app, Rc::downgrade(&app));
        app.popup.set(popup).ok().expect("one popup");

        let with_app = |act: fn(&Rc<App>)| {
            let app = Rc::downgrade(&app);
            move || {
                if let Some(app) = app.upgrade() {
                    act(&app);
                }
            }
        };
        let open_update = with_app(|app| app.open_window(Place::Settings));
        let notifier = Notifier::new(bus, with_app(App::undo), open_update);
        app.notifier.set(notifier).ok().expect("one notifier");
        let updates = Updates::new(with_app(App::update_changed));
        app.updates.set(updates).ok().expect("one updater");

        app.watch(&folder);
        app.look_for_changes();
        app.start_recorder();
        app.start_updates();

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

    /// Notices changes of the history by the recorder.
    fn watch(self: &Rc<Self>, folder: &Path) {
        let monitor = gio::File::for_path(folder)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE);
        match monitor {
            Ok(monitor) => {
                monitor.set_rate_limit(GATHER_MS);
                monitor.connect_changed(glib::clone!(
                    #[weak(rename_to = app)]
                    self,
                    move |_, _, _, _| app.look_for_changes()
                ));
                self.monitor.set(monitor).expect("one monitor");
            }
            // All programs of a person share a small number of these.
            Err(error) => {
                eprintln!("qlyro: cannot watch the history, so it looks once a second: {error}");
                let app = Rc::downgrade(self);
                glib::timeout_add_local(LOOK_TIME, move || match app.upgrade() {
                    Some(app) => {
                        app.look_for_changes();
                        glib::ControlFlow::Continue
                    }
                    None => glib::ControlFlow::Break,
                });
            }
        }
    }

    fn obey(self: &Rc<Self>, command: &str) -> glib::ExitCode {
        match command {
            "--background" => {}
            "open" => self.once_per_press("open", |app| app.open()),
            "window" => self.open_window(Place::Items(Scope::All)),
            "settings" => self.open_window(Place::Settings),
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
            Choice::Settings => self.open_window(Place::Settings),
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

    /// Shows the window, or the setup until it is done.
    fn open_window(self: &Rc<Self>, place: Place) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            if !app.setup_done.get() && !app.read_setup_done().await {
                return setup::open(&app, &app.gtk_app);
            }
            let window = app.window();
            let window = match window {
                Some(window) if place == Place::Settings => {
                    window.show_settings();
                    window
                }
                Some(window) => window,
                None => {
                    let window = Window::new(&app.gtk_app, &app);
                    app.window.replace(Some(window.clone()));
                    window.go(place);
                    window
                }
            };
            window.present();
        });
    }

    pub fn window(&self) -> Option<Rc<Window>> {
        self.window.borrow().clone()
    }

    pub fn forget_window(&self) {
        self.window.take();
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

    pub fn updates(&self) -> &Rc<Updates> {
        self.updates.get().expect("it exists from the start")
    }

    fn start_updates(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let chosen = app
                .remember(|settings| std::mem::take(&mut settings.chosen_update))
                .await;
            if chosen.is_some_and(|version| version == RUNNING) {
                let title = format!("Qlyro {RUNNING} is installed");
                app.notifier().show(&title, "", false);
            }
            app.updates().watch().await;
            glib::timeout_future(FIRST_LOOK_TIME).await;
            app.updates().look().await;
        });
    }

    pub fn look_for_updates(self: &Rc<Self>) {
        let updates = self.updates().clone();
        glib::spawn_future_local(async move { updates.look().await });
    }

    /// Installs the new version that is ready, or looks for one on the internet.
    pub fn check_or_install_update(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let State::Ready(update) = app.updates().state() else {
                return app.updates().check().await;
            };
            let version = update.version.clone();
            app.remember(|settings| settings.chosen_update = version)
                .await;
            if !app.updates().install(update).await {
                app.remember(|settings| settings.chosen_update.clear())
                    .await;
            }
        });
    }

    /// Tells once about each new version, unless the person sees it anyway.
    fn update_changed(self: &Rc<Self>) {
        let state = self.updates().state();
        if let Some(window) = self.window() {
            window.show_update(&state);
        }
        let State::Ready(update) = state else {
            return;
        };
        let app = self.clone();
        glib::spawn_future_local(async move {
            let version = update.version.clone();
            let told = app
                .remember(|settings| std::mem::replace(&mut settings.told_update, version))
                .await;
            let is_new = told.is_some_and(|told| told != update.version);
            if is_new && !app.window().is_some_and(|window| window.shows_settings()) {
                let title = format!("Qlyro {} is ready", update.version);
                app.notifier()
                    .show_update(&title, "Click to see what is new.");
            }
        });
    }

    /// Changes what only the app needs to know, so the recorder hears nothing of it.
    async fn remember<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut Settings) -> T + Send + 'static,
    ) -> Option<T> {
        self.writer
            .run(move |writer| {
                let before = writer.store.settings()?;
                let mut settings = before.clone();
                let answer = change(&mut settings);
                if settings != before {
                    writer.store.save_settings(&settings)?;
                }
                Ok(answer)
            })
            .await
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
                if let Some(window) = app.window() {
                    window.refresh();
                }
                app.refresh_bar().await;
            }
        });
    }

    async fn refresh_bar(self: &Rc<Self>) {
        let news = self.reader.run(|reader| reader.news()).await;
        let Some(news) = news else {
            return;
        };
        self.colours.choose(news.settings.theme);
        self.follow_paste_setting(news.settings.paste);
        self.tell_about_copy(news.newest.as_ref(), news.current, &news.settings);
        self.bar.show(news.settings.private);
    }

    fn follow_paste_setting(&self, on: bool) {
        let on = on && crate::on_wayland() && can_paste_on_wayland();
        let mut paster = self.paster.borrow_mut();
        if on != paster.is_some() {
            let started = on.then(WaylandPaste::start).transpose();
            *paster = started.unwrap_or_else(|error| {
                eprintln!("qlyro: cannot paste: {error:#}");
                None
            });
        }
    }

    fn tell_about_copy(&self, newest: Option<&Item>, current: Option<i64>, settings: &Settings) {
        let copied = newest.map(|item| item.copied);
        let before = self.newest.replace(copied);
        if let Some(item) = newest
            && settings.notify
            && copied > before.max(self.moved.get())
            && current == Some(item.id)
        {
            self.notifier().show("Copied", &line(item), false);
        }
    }

    pub fn load_thumbnail(self: &Rc<Self>, id: i64) {
        let known = self.thumbnails.borrow().get(&id).cloned();
        if let Some(thumbnail) = known {
            if let Some(thumbnail) = thumbnail {
                self.show_thumbnail(id, &thumbnail);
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
            app.show_thumbnail(id, &thumbnail);
            app.thumbnails.borrow_mut().insert(id, Some(thumbnail));
        });
    }

    fn show_thumbnail(&self, id: i64, thumbnail: &gdk::Texture) {
        self.popup().list().show_thumbnail(id, thumbnail);
        if let Some(window) = self.window() {
            window.list().show_thumbnail(id, thumbnail);
        }
    }

    pub fn copy(self: &Rc<Self>, id: i64, plain: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            app.copy_now(id, plain).await;
        });
    }

    /// Copies an item, and pastes it into the app in use before if the person wants that.
    pub fn choose_item(self: &Rc<Self>, id: i64, plain: bool) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            if crate::on_wayland() {
                return app.choose_on_wayland(id, plain).await;
            }
            let asked = now_micros();
            if !app.copy_now(id, plain).await {
                return;
            }
            app.move_to_top(id, asked);
            let pastes = |reader: &mut Reader| Ok(reader.store.settings()?.paste);
            if app.reader.run(pastes).await == Some(true) {
                let paste = || Windows::connect()?.paste();
                match gio::spawn_blocking(paste).await {
                    Ok(Ok(pasted)) => glib::g_debug!("qlyro", "pasted: {pasted}"),
                    Ok(Err(error)) => eprintln!("qlyro: cannot paste: {error:#}"),
                    Err(_) => {}
                }
            }
        });
    }

    pub fn pastes_on_wayland(&self) -> bool {
        self.paster.borrow().is_some()
    }

    /// An app on Wayland sees the held keys only while it has the keyboard, so the popup closes after them.
    async fn choose_on_wayland(self: &Rc<Self>, id: i64, plain: bool) {
        let asked = now_micros();
        let copied = self.copy_now(id, plain).await;
        let paster = self.paster.borrow().clone();
        let mut keys_are_up = true;
        if self.popup().is_open() {
            keys_are_up = self.popup().wait_for_keys().await;
            self.popup().close();
        }
        if copied {
            self.move_to_top(id, asked);
        }
        if let Some(paster) = paster
            && copied
            && keys_are_up
        {
            paster.paste().await;
        }
    }

    /// Returns whether the item is on the clipboard now, and tells the person if it is not.
    pub async fn copy_now(&self, id: i64, plain: bool) -> bool {
        let copied = self.writer.run(move |writer| writer.copy(id, plain)).await;
        self.tell_if_not_copied(copied);
        copied == Some(Copied::Yes)
    }

    /// Moves an item that the person copied from a list, if they want that.
    ///
    /// - `asked` is a moment before the copy, so that anything copied since then stays above.
    /// - It returns at once, because a paste must not wait for it.
    pub fn move_to_top(self: &Rc<Self>, id: i64, asked: i64) {
        self.moved.set(Some(asked));
        let app = self.clone();
        glib::spawn_future_local(async move {
            app.writer
                .run(move |writer| Ok(writer.store.move_to_top(id, asked)?))
                .await;
            app.look_for_changes();
        });
    }

    /// Changes the settings, and lets the recorder know.
    pub async fn change_settings(
        self: &Rc<Self>,
        change: impl FnOnce(&mut Settings) + Send + 'static,
    ) -> bool {
        let changed = self
            .writer
            .run(move |writer| writer.change_settings(change))
            .await;
        self.look_for_changes();
        changed.is_some()
    }

    pub fn remember_taken(self: &Rc<Self>, keys: String) {
        let app = self.clone();
        let add = move |settings: &mut Settings| settings.taken_keys.push(keys);
        glib::spawn_future_local(async move { app.change_settings(add).await });
    }

    /// Returns what to tell the person.
    pub async fn export(&self, path: PathBuf) -> String {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let done = format!("Exported to {name}.");
        let history = self.history.clone();
        match transfer::run(move || transfer::export(&history, &path)).await {
            Ok(()) => done,
            Err(problem) => format!("Not exported. {problem}"),
        }
    }

    /// Asks before it raises limits that are too low for the new items.
    pub async fn import(self: &Rc<Self>, path: PathBuf) -> String {
        let history = self.history.clone();
        let opened = transfer::run(move || transfer::open(&history, &path)).await;
        let (export, higher) = match opened {
            Ok(opened) => opened,
            Err(problem) => return format!("Not imported. {problem}"),
        };
        if let Some(higher) = higher {
            let detail = format!(
                "Your limits are too low for them. They become {} items and {} MB.",
                grouped(higher.max_items.into()),
                grouped(higher.max_total_mb.into())
            );
            let title = format!("Import {} items?", grouped(export.items as i64));
            let agreed = match self.window() {
                Some(window) => {
                    window
                        .ask(&title, &detail, "Raise limits and import", false)
                        .await
                }
                None => false,
            };
            if !agreed {
                return "Not imported.".into();
            }
            let raise = move |settings: &mut Settings| {
                settings.max_items = higher.max_items;
                settings.max_total_mb = higher.max_total_mb;
            };
            if !self.change_settings(raise).await {
                return "Not imported. The limits could not be raised.".into();
            }
        }
        let all = export.items;
        let history = self.history.clone();
        let (progress, done) = async_channel::unbounded();
        let app = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(done) = done.recv().await {
                let (done, all) = (grouped(done as i64), grouped(all as i64));
                app.show_message(&format!("Imported {done} of {all} items"), false);
            }
        });
        let import = move || transfer::import(&history, &export, &progress);
        let result = transfer::run(import).await;
        self.show_removed();
        self.look_for_changes();
        match result {
            Ok(new) => match (new, all - new) {
                (new, 0) => format!("Imported {} items.", grouped(new as i64)),
                (new, known) => format!(
                    "Imported {} items. {} were there already.",
                    grouped(new as i64),
                    grouped(known as i64)
                ),
            },
            Err(problem) => format!("The import stopped. {problem}"),
        }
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
                writer.change_settings(|settings| settings.private = !settings.private)
            });
            let private = async { private.await.map(|settings| settings.private) };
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
            app.show_removed();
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
            app.show_removed();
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

    pub fn can_undo(&self) -> bool {
        self.removed.borrow().message().is_some()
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
        self.show_removed();
    }

    /// Shows a message for a moment.
    pub fn say(self: &Rc<Self>, text: &str) {
        let number = self.show_message(text, false);
        let app = self.clone();
        glib::timeout_add_local_once(MESSAGE_TIME, move || {
            if app.said.get() == number {
                app.show_removed();
            }
        });
    }

    /// Returns the number of this message.
    fn show_message(&self, text: &str, undo: bool) -> u64 {
        self.popup().say(text, undo);
        if let Some(window) = self.window() {
            window.say(text, undo);
        }
        let number = self.said.get() + 1;
        self.said.set(number);
        number
    }

    /// Shows what can be undone, or no message at all.
    fn show_removed(&self) {
        if let Some(text) = self.removed.borrow().message() {
            self.show_message(&text, true);
            return;
        }
        self.popup().stop_saying();
        if let Some(window) = self.window() {
            window.stop_saying();
        }
    }
}

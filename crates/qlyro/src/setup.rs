//! The first-run window.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use anyhow::Result;
use gtk::prelude::*;
use gtk::{gio, glib};
use qlyro_core::{HISTORY_FILE, Store, data_path};

use crate::app::App;
use crate::keys::KeyPicker;
use crate::parts::{ThemeChoice, label, row, switch_row};
use crate::services::Services;
use crate::shortcuts::{self, OPEN, OTHERS, Shortcut, key_names};

const NAME: &str = "setup";
const WIDTH: i32 = 480;

pub struct Setup {
    window: gtk::ApplicationWindow,
    open_keys: Rc<KeyPicker>,
    login: gtk::Switch,
    notify: gtk::Switch,
    theme: ThemeChoice,
    done: gtk::Button,
}

/// Takes back what the setup changed. The package runs this before its removal, without a display.
///
/// - Each step runs even if another one fails, because nothing can do it later.
/// - The first problem is reported at the end.
pub fn undo() -> Result<()> {
    let history = data_path()?.join(HISTORY_FILE);
    let mut taken = Vec::new();
    // Opening the history would create it.
    let forgotten = if history.exists() {
        forget_setup(&history, &mut taken)
    } else {
        Ok(())
    };
    shortcuts::remove_all(&taken);
    let ended = end_start_at_login();
    forgotten.and(ended)
}

/// Lets the setup show again. `taken` gets the keys to give back, even if the history cannot be changed.
fn forget_setup(history: &Path, taken: &mut Vec<String>) -> Result<()> {
    let mut store = Store::open(history)?;
    let mut settings = store.settings()?;
    *taken = std::mem::take(&mut settings.taken_keys);
    settings.setup_done = false;
    Ok(store.save_settings(&settings)?)
}

fn end_start_at_login() -> Result<()> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let services = Services::new(bus);
    Ok(glib::MainContext::default().block_on(services.start_at_login(false))?)
}

pub fn open(app: &Rc<App>, gtk_app: &gtk::Application) {
    let mut windows = gtk_app.windows().into_iter();
    match windows.find(|window| window.widget_name() == NAME) {
        Some(window) => window.present(),
        None => Setup::build(app, gtk_app).window.present(),
    }
}

fn key_caps(keys: &str) -> gtk::Box {
    let caps = gtk::Box::builder()
        .spacing(5)
        .valign(gtk::Align::Center)
        .build();
    for name in key_names(keys) {
        caps.append(&label(&name, "cap"));
    }
    caps
}

impl Setup {
    fn build(app: &Rc<App>, gtk_app: &gtk::Application) -> Rc<Self> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["setup"])
            .build();
        let window = gtk::ApplicationWindow::builder()
            .application(gtk_app)
            .title("Set up Qlyro")
            .name(NAME)
            .icon_name(crate::ID)
            .default_width(WIDTH)
            .resizable(false)
            .child(&content)
            .css_classes(["window"])
            .build();
        let icon = gtk::Image::builder()
            .icon_name(crate::ID)
            .pixel_size(60)
            .halign(gtk::Align::Start)
            .build();
        content.append(&icon);
        content.append(&label("Set up Qlyro", "title"));
        let later = "You can change all of this later in Settings.";
        content.append(&label(later, "detail"));

        let done = gtk::Button::builder()
            .label("Start using Qlyro")
            .css_classes(["done"])
            .build();
        let open_keys = KeyPicker::new(&OPEN, |_| {});
        content.append(&open_keys.widget);
        let (line, login) = switch_row("Start when I log in", true);
        content.append(&line);
        let (line, notify) = switch_row("Show a notification for each copy", false);
        content.append(&line);
        let theme = ThemeChoice::new(glib::clone!(
            #[weak]
            app,
            move |theme| app.colours().choose(theme)
        ));
        content.append(&row(&label("Theme", "name"), &theme.widget));

        let others = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["others"])
            .build();
        for shortcut in &OTHERS {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 16);
            let name = label(shortcut.name, "name");
            name.set_hexpand(true);
            line.append(&name);
            line.append(&key_caps(&shortcut.keys()));
            others.append(&line);
        }
        content.append(&others);
        if shortcuts::clipboard_indicator_is_on() {
            content.append(&label(shortcuts::BOTH_REACT, "note"));
        }
        content.append(&done);
        let setup = Rc::new(Self {
            window,
            open_keys,
            login,
            notify,
            theme,
            done,
        });
        setup.connect(app);
        setup.done.grab_focus();
        setup
    }

    fn connect(self: &Rc<Self>, app: &Rc<App>) {
        self.done.connect_clicked(glib::clone!(
            #[weak(rename_to = setup)]
            self,
            #[weak]
            app,
            move |_| {
                let setup = setup.clone();
                glib::spawn_future_local(async move { setup.finish(&app).await });
            }
        ));
        // The window keeps the setup until it closes, and drops its handlers then.
        let kept = Cell::new(Some(self.clone()));
        self.window.connect_close_request(glib::clone!(
            #[weak]
            app,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                app.apply_saved_theme();
                drop(kept.take());
                glib::Propagation::Proceed
            }
        ));
    }

    async fn finish(&self, app: &Rc<App>) {
        if !self.open_keys.is_free() {
            return;
        }
        self.done.set_sensitive(false);
        let (notify, theme) = (self.notify.is_active(), self.theme.get());
        let saved = app.change_settings(move |settings| {
            settings.notify = notify;
            settings.theme = theme;
            settings.setup_done = true;
        });
        let mut problems = Vec::new();
        if !saved.await {
            problems.push("The settings could not be saved.");
        }
        let program = crate::program();
        let save = |shortcut: &Shortcut| shortcuts::save(shortcut, &shortcut.keys(), &program);
        if !self.open_keys.save(app) || !OTHERS.iter().all(save) {
            problems.push("The shortcuts could not be saved.");
        }
        if let Err(error) = app.services().start_at_login(self.login.is_active()).await {
            eprintln!("qlyro: cannot change the start at login: {error}");
            problems.push("The start at login could not be changed.");
        }
        if problems.is_empty() {
            self.window.close();
            return;
        }
        self.open_keys.say(&problems.join(" "));
        self.done.set_sensitive(true);
    }
}

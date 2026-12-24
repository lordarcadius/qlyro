//! The first-run window, which later shows the same choices as settings.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use qlyro_core::{Settings, Theme};

use crate::app::App;
use crate::shortcuts::{self, OPEN, OTHERS, Owner, Shortcut, key_names};

const NAME: &str = "setup";
const WIDTH: i32 = 480;
const THEMES: [(Theme, &str); 3] = [
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
];

pub struct Setup {
    window: gtk::ApplicationWindow,
    open_keys: RefCell<String>,
    /// The next keys become the shortcut.
    listening: Cell<bool>,
    note: gtk::Label,
    keys: gtk::Button,
    login: gtk::Switch,
    notify: gtk::Switch,
    theme: Rc<Cell<Theme>>,
    done: gtk::Button,
}

pub fn open(app: &Rc<App>, gtk_app: &gtk::Application) {
    let app = app.clone();
    let gtk_app = gtk_app.clone();
    glib::spawn_future_local(async move {
        let settings = app.reader.run(|reader| Ok(reader.store.settings()?)).await;
        let Some(settings) = settings else {
            return;
        };
        // Starting at login is the usual choice, so a new setup begins with it.
        let login = !settings.setup_done || app.services().starts_at_login().await;
        let mut windows = gtk_app.windows().into_iter();
        match windows.find(|window| window.widget_name() == NAME) {
            Some(window) => window.present(),
            None => Setup::build(&app, &gtk_app, &settings, login)
                .window
                .present(),
        }
    });
}

fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .css_classes([class])
        .build()
}

fn row(text: &impl IsA<gtk::Widget>, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::builder().css_classes(["row"]).spacing(16).build();
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    end.set_valign(gtk::Align::Center);
    row.append(text);
    row.append(end);
    row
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
    fn build(
        app: &Rc<App>,
        gtk_app: &gtk::Application,
        settings: &Settings,
        login: bool,
    ) -> Rc<Self> {
        let first = !settings.setup_done;
        let (title, done) = if first {
            ("Set up Qlyro", "Start using Qlyro")
        } else {
            ("Settings", "Save")
        };
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["setup"])
            .build();
        let window = gtk::ApplicationWindow::builder()
            .application(gtk_app)
            .title(title)
            .name(NAME)
            .icon_name(crate::ID)
            .default_width(WIDTH)
            .resizable(false)
            .child(&content)
            .css_classes(["window"])
            .build();
        if first {
            let icon = gtk::Image::builder()
                .icon_name(crate::ID)
                .pixel_size(60)
                .halign(gtk::Align::Start)
                .build();
            content.append(&icon);
        }
        content.append(&label(title, "title"));
        if first {
            let later = "You can change all of this later in Settings.";
            content.append(&label(later, "detail"));
        }

        let note = label("", "note");
        let open_text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        open_text.append(&label(OPEN.name, "name"));
        open_text.append(&note);
        let keys = gtk::Button::builder().css_classes(["keys"]).build();
        content.append(&row(&open_text, &keys));

        let switch = |text: &str, on: bool| {
            let switch = gtk::Switch::builder().active(on).build();
            content.append(&row(&label(text, "name"), &switch));
            switch
        };
        let login = switch("Start when I log in", login);
        let notify = switch("Show a notification for each copy", settings.notify);

        let theme = Rc::new(Cell::new(settings.theme));
        let themes = gtk::Box::builder().css_classes(["choice"]).build();
        let mut group: Option<gtk::ToggleButton> = None;
        for (choice, name) in THEMES {
            let button = gtk::ToggleButton::builder()
                .label(name)
                .active(choice == settings.theme)
                .build();
            button.set_group(group.as_ref());
            group.get_or_insert(button.clone());
            button.connect_toggled(glib::clone!(
                #[strong]
                theme,
                #[weak]
                app,
                move |button| {
                    if button.is_active() {
                        theme.set(choice);
                        app.colours().choose(choice);
                    }
                }
            ));
            themes.append(&button);
        }
        content.append(&row(&label("Theme", "name"), &themes));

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
            let both = "The Clipboard Indicator extension is on and uses some of the same keys. \
                        Turn it off in the Extensions app, or both will react.";
            content.append(&label(both, "note"));
        }
        let done = gtk::Button::builder()
            .label(done)
            .css_classes(["done"])
            .build();
        content.append(&done);

        let setup = Rc::new(Self {
            window,
            open_keys: RefCell::new(OPEN.keys()),
            listening: Cell::new(false),
            note,
            keys,
            login,
            notify,
            theme,
            done,
        });
        setup.show_keys();
        setup.connect(app);
        setup.done.grab_focus();
        setup
    }

    fn connect(self: &Rc<Self>, app: &Rc<App>) {
        self.keys.connect_clicked(glib::clone!(
            #[weak(rename_to = setup)]
            self,
            move |_| {
                setup.listening.set(true);
                setup.keys.set_label("Press the keys");
                setup.note.set_label("Esc keeps the shortcut as it is.");
            }
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = setup)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, held| setup.press(key, held)
        ));
        self.window.add_controller(keys);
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
        self.window.connect_close_request(glib::clone!(
            #[strong(rename_to = setup)]
            self,
            #[weak]
            app,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                setup.listening.set(false);
                app.apply_saved_theme();
                glib::Propagation::Proceed
            }
        ));
    }

    fn press(&self, key: gdk::Key, held: gdk::ModifierType) -> glib::Propagation {
        if !self.listening.get() {
            return glib::Propagation::Proceed;
        }
        let held = held & gtk::accelerator_get_default_mod_mask();
        if key == gdk::Key::Escape && held.is_empty() {
            self.listening.set(false);
            self.show_keys();
        } else if gtk::accelerator_valid(key, held) {
            let is_function_key = key
                .name()
                .is_some_and(|name| name.starts_with('F') && name[1..].parse::<u8>().is_ok());
            if held.difference(gdk::ModifierType::SHIFT_MASK).is_empty() && !is_function_key {
                let text = "Use it together with Super, Ctrl or Alt.";
                self.note.set_label(text);
                return glib::Propagation::Stop;
            }
            self.listening.set(false);
            let keys = gtk::accelerator_name(key.to_lower(), held);
            self.open_keys.replace(keys.into());
            self.show_keys();
        }
        glib::Propagation::Stop
    }

    fn show_keys(&self) {
        let keys = self.open_keys.borrow();
        let name = |keys: &str| key_names(keys).join(" ");
        self.keys.set_label(&name(&keys));
        let owner = shortcuts::owner(&keys);
        let note = match &owner {
            None => String::new(),
            Some(Owner::Notifications) => {
                let left = shortcuts::notification_keys_without(&keys);
                let left = left
                    .first()
                    .map(|keys| format!(" They stay on {}.", name(keys)));
                let left = left.unwrap_or_default();
                format!("{} opens GNOME’s notifications today.{left}", name(&keys))
            }
            Some(Owner::Other(what)) => {
                format!("Already in use: {what}. Click the keys to choose others.")
            }
        };
        self.note.set_label(&note);
        self.note.set_visible(!note.is_empty());
        self.done
            .set_sensitive(!matches!(owner, Some(Owner::Other(_))));
    }

    async fn finish(&self, app: &Rc<App>) {
        self.done.set_sensitive(false);
        let (notify, theme) = (self.notify.is_active(), self.theme.get());
        let saved = app
            .writer
            .run(move |writer| {
                let mut settings = writer.store.settings()?;
                settings.notify = notify;
                settings.theme = theme;
                settings.setup_done = true;
                Ok(writer.store.save_settings(&settings)?)
            })
            .await;
        let keys = self.open_keys.borrow().clone();
        if shortcuts::owner(&keys) == Some(Owner::Notifications) {
            shortcuts::take_from_notifications(&keys);
        }
        let other_keys = OTHERS.each_ref().map(Shortcut::keys);
        let mut all = vec![(&OPEN, keys.as_str())];
        all.extend(OTHERS.iter().zip(other_keys.iter().map(String::as_str)));
        let mut problems = Vec::new();
        if saved.is_none() {
            problems.push("The settings could not be saved.");
        }
        if !shortcuts::save(&all, &crate::program()) {
            problems.push("The shortcuts could not be saved.");
        }
        if let Err(error) = app.services().start_at_login(self.login.is_active()).await {
            eprintln!("qlyro: cannot change the start at login: {error}");
            problems.push("The start at login could not be changed.");
        }
        app.look_for_changes();
        if problems.is_empty() {
            self.window.close();
            return;
        }
        self.note.set_label(&problems.join(" "));
        self.note.set_visible(true);
        self.done.set_sensitive(true);
    }
}

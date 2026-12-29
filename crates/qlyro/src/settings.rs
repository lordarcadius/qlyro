//! The page with all settings. A change applies at once, but a limit waits for the end of typing.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};
use qlyro_core::{IgnoredApp, Settings};
use qlyro_windows::can_paste_on_wayland;

use crate::app::App;
use crate::keys::KeyPicker;
use crate::parts::{Choice, ThemeChoice, button, label, row, switch, text_field};
use crate::preview::grouped;
use crate::programs;
use crate::shortcuts::{self, OPEN, OTHERS};
use crate::sidebar::popover;
use crate::updates::{RUNNING, State};

const DAY: u32 = 24 * 60;
const CLEARS: [(u32, &str); 4] = [
    (0, "Never"),
    (60, "Every hour"),
    (DAY, "Every day"),
    (7 * DAY, "Every week"),
];
/// Above this, a number is a typing mistake.
const MAX_LIMIT: u32 = 10_000_000;
const LAYOUT_TIME: Duration = Duration::from_millis(50);
const LINE_LENGTH: i32 = 60;
const EXTENSION: &str = "qlyro";
const LOGIN: &str = "Start when I log in";
/// The longest line of a note decides the width of the page, so this one has a break.
const UNKNOWN_APPS: &str = "GNOME's accessibility service does not answer.\n\
                            Until it does, copies from ignored Wayland apps are saved.";

const SWITCHED_OFF: &str = "Updates are switched off in Software & Updates.";

type Get<T> = fn(&Settings) -> T;
type Set<T> = fn(&mut Settings, T);

/// A switch and the setting that it changes.
struct Toggle {
    switch: gtk::Switch,
    get: Get<bool>,
}

struct Limit {
    field: gtk::Text,
    get: Get<u32>,
    set: Set<u32>,
}

struct UpdateRow {
    heading: gtk::Label,
    row: gtk::Box,
    name: gtk::Label,
    detail: gtk::Label,
    button: gtk::Button,
}

pub struct SettingsPage {
    app: Weak<App>,
    pub widget: gtk::ScrolledWindow,
    page: gtk::Box,
    login: gtk::Switch,
    theme: ThemeChoice,
    clear: Choice<u32>,
    toggles: RefCell<Vec<Toggle>>,
    limits: RefCell<Vec<Limit>>,
    keys: Vec<Rc<KeyPicker>>,
    ignored: gtk::Box,
    unknown_apps: gtk::Label,
    /// How the last export or import ended.
    result: gtk::Label,
    updates: UpdateRow,
    settings: RefCell<Settings>,
    /// The widgets follow the settings now, so their changes are not the person's.
    showing: Cell<bool>,
}

impl SettingsPage {
    pub fn new(app: &Rc<App>) -> Rc<Self> {
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["setup", "settings"])
            .halign(gtk::Align::Center)
            .build();
        let widget = gtk::ScrolledWindow::builder()
            .child(&page)
            .focusable(false)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let theme = ThemeChoice::new(change_with(app, |settings, theme| settings.theme = theme));
        let clear = Choice::from(
            &CLEARS,
            change_with(app, |settings, minutes| {
                settings.clear_every_minutes = minutes;
            }),
        );
        let weak = Rc::downgrade(app);
        let save = move |picker: &KeyPicker| {
            if !weak.upgrade().is_some_and(|app| picker.save(&app)) {
                picker.say("The shortcut could not be saved.");
            }
        };
        let shortcuts = std::iter::once(&OPEN).chain(&OTHERS);
        let settings = Rc::new(Self {
            app: Rc::downgrade(app),
            widget,
            page,
            login: switch(LOGIN, false),
            theme,
            clear,
            toggles: RefCell::default(),
            limits: RefCell::default(),
            keys: shortcuts
                .map(|one| KeyPicker::new(one, save.clone()))
                .collect(),
            ignored: gtk::Box::new(gtk::Orientation::Vertical, 0),
            unknown_apps: label(UNKNOWN_APPS, "note"),
            result: label("", "note"),
            updates: UpdateRow::new(),
            settings: RefCell::default(),
            showing: Cell::new(false),
        });
        settings.build();
        settings.read_login();
        settings
    }

    fn build(self: &Rc<Self>) {
        self.heading("General");
        self.add(LOGIN, "", &self.login);
        self.login.connect_state_set(glib::clone!(
            #[weak(rename_to = page)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, on| {
                if !page.showing.get() {
                    page.start_at_login(on);
                }
                glib::Propagation::Proceed
            }
        ));
        self.toggle(
            "Show a notification for each copy",
            "",
            |settings| settings.notify,
            |settings, on| settings.notify = on,
        );
        let can_paste = !crate::on_wayland() || can_paste_on_wayland();
        let into = if can_paste {
            "Into the app that you used before, from the popup."
        } else {
            "On Wayland, only the installed app can do this."
        };
        let paste = self.toggle(
            "Paste an item when I choose it",
            into,
            |settings| settings.paste,
            |settings, on| settings.paste = on,
        );
        paste.set_sensitive(can_paste);
        self.add("Theme", "", &self.theme.widget);

        self.heading("Shortcuts");
        for picker in &self.keys {
            self.page.append(&picker.widget);
        }
        if shortcuts::clipboard_indicator_is_on() {
            self.page.append(&label(shortcuts::BOTH_REACT, "note"));
        }

        self.heading("History");
        let stays = "Older items go first. Pinned and tagged items always stay.";
        self.limit(
            "Keep at most",
            stays,
            "items",
            |settings| settings.max_items,
            |settings, count| settings.max_items = count,
        );
        self.limit(
            "Use at most",
            "",
            "MB",
            |settings| settings.max_total_mb,
            |settings, size| settings.max_total_mb = size,
        );
        self.limit(
            "Skip copies larger than",
            "",
            "MB",
            |settings| settings.max_copy_mb,
            |settings, size| settings.max_copy_mb = size,
        );
        self.add("Clear by itself", "", &self.clear.widget);
        self.toggle(
            "Clear after a restart",
            "",
            |settings| settings.clear_after_reboot,
            |settings, on| settings.clear_after_reboot = on,
        );
        self.toggle(
            "Remove spaces around copied text",
            "",
            |settings| settings.trim,
            |settings, on| settings.trim = on,
        );
        self.toggle(
            "Move an item to the top when I copy it",
            "",
            |settings| settings.to_top,
            |settings, on| settings.to_top = on,
        );

        self.heading("Privacy");
        self.toggle(
            "Private mode",
            "New copies are not saved while it is on.",
            |settings| settings.private,
            |settings, on| settings.private = on,
        );
        let detail = if crate::on_wayland() {
            "Copies from these apps are never saved. On Wayland this does not work for some apps, \
             such as Chrome and VS Code."
        } else {
            "Copies from these apps are never saved."
        };
        let add = button("Add app", "Choose one of the open apps");
        add.connect_clicked(glib::clone!(
            #[weak(rename_to = page)]
            self,
            move |add| page.choose_app(add)
        ));
        self.add("Ignored apps", detail, &add);
        self.unknown_apps.set_visible(false);
        self.page.append(&self.unknown_apps);
        self.page.append(&self.ignored);

        self.heading("Data");
        let export = button("Export", "Save the history in a file");
        self.on_click(&export, |page| page.choose_file(true));
        let what = "All items, pins and tags. Anyone with the file can read them.";
        self.add("Export the history", what, &export);
        let import = button("Import", "Add the items of an exported file");
        self.on_click(&import, |page| page.choose_file(false));
        self.add("Import a history", "Your own items stay.", &import);
        self.result.set_visible(false);
        self.page.append(&self.result);

        self.page.append(&self.updates.heading);
        self.page.append(&self.updates.row);
        self.on_click(&self.updates.button, |page| {
            if let Some(app) = page.app.upgrade() {
                app.check_or_install_update();
            }
        });
    }

    fn heading(&self, text: &str) {
        self.page.append(&label(text, "group"));
    }

    fn add(&self, name: &str, detail: &str, end: &impl IsA<gtk::Widget>) {
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.append(&label(name, "name"));
        if !detail.is_empty() {
            text.append(&label(detail, "note"));
        }
        self.page.append(&row(&text, end));
    }

    fn on_click(self: &Rc<Self>, button: &gtk::Button, act: fn(&Rc<Self>)) {
        button.connect_clicked(glib::clone!(
            #[weak(rename_to = page)]
            self,
            move |_| act(&page)
        ));
    }

    fn toggle(
        self: &Rc<Self>,
        name: &str,
        detail: &str,
        get: Get<bool>,
        set: Set<bool>,
    ) -> gtk::Switch {
        let switch = switch(name, false);
        self.add(name, detail, &switch);
        switch.connect_state_set(glib::clone!(
            #[weak(rename_to = page)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, on| {
                if !page.showing.get() {
                    page.change(move |settings| set(settings, on));
                }
                glib::Propagation::Proceed
            }
        ));
        let toggle = Toggle {
            switch: switch.clone(),
            get,
        };
        self.toggles.borrow_mut().push(toggle);
        switch
    }

    fn limit(self: &Rc<Self>, name: &str, detail: &str, unit: &str, get: Get<u32>, set: Set<u32>) {
        let field = text_field(name);
        field.set_input_purpose(gtk::InputPurpose::Digits);
        field.set_max_length(10);
        field.set_width_chars(7);
        field.set_max_width_chars(7);
        let end = gtk::Box::builder()
            .css_classes(["number"])
            .spacing(6)
            .build();
        end.append(&field);
        end.append(&label(unit, "unit"));
        self.add(name, detail, &end);
        let place = self.limits.borrow().len();
        field.connect_activate(glib::clone!(
            #[weak(rename_to = page)]
            self,
            move |_| page.apply_limit(place)
        ));
        let leave = gtk::EventControllerFocus::new();
        leave.connect_leave(glib::clone!(
            #[weak(rename_to = page)]
            self,
            move |_| page.apply_limit(place)
        ));
        field.add_controller(leave);
        self.limits.borrow_mut().push(Limit { field, get, set });
    }

    pub fn focus(self: &Rc<Self>) {
        self.warn_if_apps_are_unknown();
        if let Some(app) = self.app.upgrade() {
            app.look_for_updates();
            self.place_updates(&app.updates().state());
        }
        self.login.grab_focus();
        self.widget.vadjustment().set_value(0.0);
    }

    pub fn show(self: &Rc<Self>, settings: &Settings) {
        let before = self.settings.replace(settings.clone());
        self.showing.set(true);
        self.theme.set(settings.theme);
        self.clear.set(settings.clear_every_minutes);
        for toggle in self.toggles.borrow().iter() {
            turn(&toggle.switch, (toggle.get)(settings));
        }
        for limit in self.limits.borrow().iter() {
            if !limit.field.has_focus() {
                limit.show(settings);
            }
        }
        // New rows would take the focus from the old ones.
        if settings.ignored != before.ignored {
            while let Some(old) = self.ignored.first_child() {
                self.ignored.remove(&old);
            }
            for app in &settings.ignored {
                self.ignored.append(&self.ignored_row(app));
            }
            self.warn_if_apps_are_unknown();
        }
        self.showing.set(false);
    }

    /// An update that waits comes first, where the person sees it at once.
    fn place_updates(&self, state: &State) {
        let is_ready = matches!(state, State::Ready(_));
        let before = (!is_ready).then_some(&self.result);
        self.page.reorder_child_after(&self.updates.heading, before);
        self.page
            .reorder_child_after(&self.updates.row, Some(&self.updates.heading));
    }

    /// Changes the text where it is, because the person may be looking at it.
    pub fn show_update(&self, state: &State) {
        self.updates.show(state);
    }

    fn change(&self, change: impl FnOnce(&mut Settings) + Send + 'static) {
        if let Some(app) = self.app.upgrade() {
            apply(app, change);
        }
    }

    /// Without the accessibility service, copies from ignored Wayland apps are saved.
    fn warn_if_apps_are_unknown(self: &Rc<Self>) {
        let is_needed = crate::on_wayland() && !self.settings.borrow().ignored.is_empty();
        let page = self.clone();
        glib::spawn_future_local(async move {
            let answers =
                !is_needed || matches!(gio::spawn_blocking(programs::are_known).await, Ok(true));
            page.unknown_apps.set_visible(!answers);
        });
    }

    fn read_login(self: &Rc<Self>) {
        let (Some(app), page) = (self.app.upgrade(), self.clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            let on = app.services().starts_at_login().await;
            page.showing.set(true);
            turn(&page.login, on);
            page.showing.set(false);
        });
    }

    fn start_at_login(self: &Rc<Self>, on: bool) {
        let (Some(app), page) = (self.app.upgrade(), self.clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            if let Err(error) = app.services().start_at_login(on).await {
                eprintln!("qlyro: cannot change the start at login: {error}");
                app.say("The start at login could not be changed.");
                page.read_login();
            }
        });
    }

    /// Asks first when a new limit removes items, because that cannot be undone.
    fn apply_limit(self: &Rc<Self>, place: usize) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (typed, get, set, field) = {
            let limits = self.limits.borrow();
            let limit = &limits[place];
            let typed: String = limit.field.text().chars().filter(|c| *c != ',').collect();
            (typed, limit.get, limit.set, limit.field.clone())
        };
        let before = self.settings.borrow().clone();
        let number = typed.trim().parse().ok();
        let number = number.filter(|number| (1..=MAX_LIMIT).contains(number));
        let Some(number) = number.filter(|number| *number != get(&before)) else {
            return self.limits.borrow()[place].show(&before);
        };
        let mut wanted = before.clone();
        set(&mut wanted, number);
        // Leaving the field for the question must not ask again.
        self.settings.replace(wanted.clone());
        let page = self.clone();
        glib::spawn_future_local(async move {
            let count = app
                .reader
                .run(move |reader| Ok(reader.store.over_limits(&wanted)?))
                .await;
            let agreed = match (count, app.window()) {
                (Some(0), _) => true,
                (Some(count), Some(window)) => {
                    let title = match count {
                        1 => "Remove the oldest item?".into(),
                        _ => format!("Remove the {} oldest items?", grouped(count)),
                    };
                    let detail = "They do not fit into the new limit, and this cannot be undone. \
                                  Pinned and tagged items stay.";
                    window.ask(&title, detail, "Remove", true).await
                }
                _ => false,
            };
            if agreed {
                apply(app, move |settings| set(settings, number));
            } else {
                page.settings.replace(before.clone());
                field.set_text(&grouped(get(&before).into()));
            }
        });
    }

    fn ignored_row(self: &Rc<Self>, app: &IgnoredApp) -> gtk::Box {
        let remove = button("Remove", "Save copies from this app again");
        let program = app.program.clone();
        remove.connect_clicked(glib::clone!(
            #[weak(rename_to = page)]
            self,
            move |_| {
                let program = program.clone();
                page.change(move |settings| settings.ignored.retain(|app| app.program != program));
            }
        ));
        let name = label(&app.name, "name");
        name.set_tooltip_text(Some(&app.program));
        let row = row(&name, &remove);
        row.add_css_class("ignored");
        row
    }

    /// Shows the open apps, to ignore one of them.
    fn choose_app(self: &Rc<Self>, add: &gtk::Button) {
        let (page, add) = (self.clone(), add.clone());
        glib::spawn_future_local(async move {
            let open = gio::spawn_blocking(programs::open).await;
            let open = open
                .ok()
                .and_then(|open| open.inspect_err(|error| eprintln!("qlyro: {error:#}")).ok());
            let open = open.unwrap_or_default();
            let known = page.settings.borrow().ignored.clone();
            let new = |app: &&IgnoredApp| known.iter().all(|old| old.program != app.program);
            let content = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["names"])
                .build();
            let popover = popover(&add, &content);
            for app in open.iter().filter(new) {
                let choice = button(&app.name, &app.program);
                let app = app.clone();
                choice.connect_clicked(glib::clone!(
                    #[weak]
                    page,
                    #[weak]
                    popover,
                    move |_| {
                        popover.popdown();
                        let app = app.clone();
                        page.change(move |settings| settings.ignored.push(app));
                    }
                ));
                content.append(&choice);
            }
            if content.first_child().is_none() {
                let text = "Open the app first, then choose it here.";
                content.append(&label(text, "note"));
            }
            popover.popup();
        });
    }

    fn choose_file(self: &Rc<Self>, export: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (title, action, yes) = if export {
            ("Export the history", gtk::FileChooserAction::Save, "Export")
        } else {
            ("Import a history", gtk::FileChooserAction::Open, "Import")
        };
        let window = app.window();
        let parent = window.as_ref().map(|window| window.gtk());
        let chooser =
            gtk::FileChooserNative::new(Some(title), parent, action, Some(yes), Some("Cancel"));
        if export {
            let day = glib::DateTime::now_local().and_then(|now| now.format("%Y-%m-%d"));
            let day = day.unwrap_or_default();
            chooser.set_current_name(&format!("Clipboard history {day}.{EXTENSION}"));
        }
        chooser.connect_response(glib::clone!(
            // The dialog has no window of its own that keeps it.
            #[strong]
            chooser,
            #[weak(rename_to = page)]
            self,
            move |_, response| {
                let path = chooser.file().and_then(|file| file.path());
                if response == gtk::ResponseType::Accept
                    && let Some(path) = path
                {
                    page.transfer(path, export);
                }
                chooser.destroy();
            }
        ));
        chooser.show();
    }

    fn transfer(self: &Rc<Self>, path: PathBuf, export: bool) {
        let (Some(app), page) = (self.app.upgrade(), self.clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            page.result.set_visible(false);
            let result = if export {
                app.export(path).await
            } else {
                app.import(path).await
            };
            page.result.set_label(&result);
            page.result.set_visible(true);
            // The page is longer only after its next layout.
            glib::timeout_add_local_once(LAYOUT_TIME, move || {
                let place = page.widget.vadjustment();
                place.set_value(place.upper());
            });
        });
    }
}

/// Setting a switch stops a click that GTK still animates, so one that is right stays alone.
fn turn(switch: &gtk::Switch, on: bool) {
    if switch.is_active() != on {
        switch.set_active(on);
    }
}

impl UpdateRow {
    fn new() -> Self {
        let (name, detail) = (label("", "name"), label("", "note"));
        // A long line of the news must not make the page wider.
        detail.set_max_width_chars(LINE_LENGTH);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.append(&name);
        text.append(&detail);
        let button = button("", "");
        Self {
            heading: label("Updates", "group"),
            row: row(&text, &button),
            name,
            detail,
            button,
        }
    }

    fn show(&self, state: &State) {
        let own = format!("Qlyro {RUNNING}");
        let (name, detail) = match state {
            State::Unknown => (own, String::new()),
            State::Current => (own, "This is the newest version.".into()),
            State::Checking => (own, "Looking for a new version…".into()),
            State::Ready(update) => {
                let news = update.news.iter().map(|line| format!("•  {line}"));
                let news = news.collect::<Vec<_>>().join("\n");
                (format!("Qlyro {} is ready", update.version), news)
            }
            State::Updating => (own, "Installing the new version…".into()),
            State::Failed(reason) => (own, reason.clone()),
            State::Off => (own, SWITCHED_OFF.into()),
        };
        self.name.set_label(&name);
        self.detail.set_label(&detail);
        self.detail.set_visible(!detail.is_empty());
        let (text, tip) = match state {
            State::Ready(_) => (
                "Update",
                "Asks for your password. Qlyro starts again after it",
            ),
            _ => (
                "Check for updates",
                "Look on the internet for a new version",
            ),
        };
        self.button.set_label(text);
        self.button.set_tooltip_text(Some(tip));
        self.button.set_visible(*state != State::Off);
        let class = match state {
            State::Ready(_) => "update",
            State::Checking | State::Updating => "busy",
            _ => "",
        };
        self.button.set_css_classes(&[class]);
    }
}

impl Limit {
    fn show(&self, settings: &Settings) {
        self.field.set_text(&grouped((self.get)(settings).into()));
    }
}

fn apply(app: Rc<App>, change: impl FnOnce(&mut Settings) + Send + 'static) {
    glib::spawn_future_local(async move {
        if !app.change_settings(change).await {
            app.say("This did not work. Please try again.");
        }
    });
}

/// A handler that puts a chosen value into the settings.
fn change_with<T: Send + 'static>(app: &Rc<App>, set: Set<T>) -> impl Fn(T) + Clone + 'static {
    let app = Rc::downgrade(app);
    move |value| {
        if let Some(app) = app.upgrade() {
            apply(app, move |settings| set(settings, value));
        }
    }
}

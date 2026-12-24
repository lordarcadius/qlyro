//! A row that shows the keys of a shortcut and lets the person press other ones.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::app::App;
use crate::parts::{label, named, row};
use crate::shortcuts::{self, Owner, Shortcut, key_names};

pub struct KeyPicker {
    pub widget: gtk::Box,
    shortcut: &'static Shortcut,
    keys: RefCell<String>,
    /// The next keys become the shortcut.
    listening: Cell<bool>,
    button: gtk::Button,
    /// Inside the button. A label of the button itself would replace its name for screen readers.
    caption: gtk::Label,
    note: gtk::Label,
}

fn names(keys: &str) -> String {
    key_names(keys).join(" ")
}

impl KeyPicker {
    /// `chosen` runs after the person pressed other keys that are free.
    pub fn new(shortcut: &'static Shortcut, chosen: impl Fn(&Self) + 'static) -> Rc<Self> {
        let note = label("", "note");
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.append(&label(shortcut.name, "name"));
        text.append(&note);
        let button: gtk::Button = named(shortcut.name);
        button.add_css_class("keys");
        let caption = gtk::Label::new(None);
        button.set_child(Some(&caption));
        let picker = Rc::new(Self {
            widget: row(&text, &button),
            shortcut,
            keys: RefCell::new(shortcut.keys()),
            listening: Cell::new(false),
            button,
            caption,
            note,
        });
        picker.show();
        picker.button.connect_clicked(glib::clone!(
            #[weak]
            picker,
            move |button| {
                picker.listening.set(true);
                button.grab_focus();
                picker.caption.set_label("Press the keys");
                picker.say("Esc keeps the shortcut as it is.");
            }
        ));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            picker,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, held| {
                if !picker.listening.get() {
                    return glib::Propagation::Proceed;
                }
                if picker.press(key, held) && picker.is_free() {
                    chosen(&picker);
                }
                glib::Propagation::Stop
            }
        ));
        picker.button.add_controller(keys);
        let leave = gtk::EventControllerFocus::new();
        leave.connect_leave(glib::clone!(
            #[weak]
            picker,
            move |_| {
                // The keys can take the focus from the whole window for a moment.
                let focus = picker.button.root().and_then(|root| root.focus());
                if focus.is_none_or(|focus| focus != picker.button) {
                    picker.stop();
                }
            }
        ));
        picker.button.add_controller(leave);
        picker
    }

    pub fn keys(&self) -> String {
        self.keys.borrow().clone()
    }

    pub fn is_free(&self) -> bool {
        !matches!(self.owner(), Some(Owner::Other(_)))
    }

    /// Takes the keys from GNOME's notifications if they have them, and saves the shortcut.
    pub fn save(&self, app: &Rc<App>) -> bool {
        let keys = self.keys();
        if self.owner() == Some(Owner::Notifications) {
            shortcuts::take_from_notifications(&keys);
            app.remember_taken(keys.clone());
        }
        shortcuts::save(self.shortcut, &keys, &crate::program())
    }

    pub fn say(&self, note: &str) {
        self.note.set_label(note);
        self.note.set_visible(!note.is_empty());
    }

    fn owner(&self) -> Option<Owner> {
        shortcuts::owner(&self.keys.borrow(), self.shortcut)
    }

    fn stop(&self) {
        if self.listening.replace(false) {
            self.show();
        }
    }

    /// Returns true once the person has chosen other keys.
    fn press(&self, key: gdk::Key, held: gdk::ModifierType) -> bool {
        let held = held & gtk::accelerator_get_default_mod_mask();
        if key == gdk::Key::Escape && held.is_empty() {
            self.stop();
            return false;
        }
        if !gtk::accelerator_valid(key, held) {
            return false;
        }
        let is_function_key = key
            .name()
            .is_some_and(|name| name.starts_with('F') && name[1..].parse::<u8>().is_ok());
        if held.difference(gdk::ModifierType::SHIFT_MASK).is_empty() && !is_function_key {
            self.say("Use it together with Super, Ctrl or Alt.");
            return false;
        }
        self.listening.set(false);
        let keys = gtk::accelerator_name(key.to_lower(), held);
        self.keys.replace(keys.into());
        self.show();
        true
    }

    fn show(&self) {
        let keys = self.keys.borrow();
        self.caption.set_label(&names(&keys));
        self.button.set_tooltip_text(Some(&names(&keys)));
        self.say(&match shortcuts::owner(&keys, self.shortcut) {
            None => String::new(),
            Some(Owner::Notifications) => {
                let left = shortcuts::notification_keys_without(&keys);
                let left = left
                    .first()
                    .map(|keys| format!(" They stay on {}.", names(keys)));
                let left = left.unwrap_or_default();
                format!("{} opens GNOME’s notifications today.{left}", names(&keys))
            }
            Some(Owner::Other(what)) => {
                format!("Already in use: {what}. Click the keys to choose others.")
            }
        });
    }
}

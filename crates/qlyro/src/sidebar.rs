//! The places of the window: all items, the pinned ones, the tags, and the settings.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use qlyro_core::{Scope, Tag};

use crate::parts::{icon_button, label, named, text_field};

const MAX_NAME: i32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Items(Scope),
    Settings,
}

/// What the person asks for in the sidebar.
pub enum TagAct {
    Go(Place),
    New(String),
    Rename(i64, String),
    Delete(Tag),
}

type Handler = Rc<dyn Fn(TagAct)>;

pub struct Sidebar {
    pub widget: gtk::Box,
    act: Handler,
    /// One group, so that only one place is active.
    fixed: [(Place, gtk::ToggleButton); 3],
    list: gtk::Box,
    scroll: gtk::ScrolledWindow,
    /// Shows at Settings while an update waits there.
    dot: gtk::Box,
    tags: RefCell<Vec<(Tag, gtk::ToggleButton, gtk::Button)>>,
    place: Cell<Place>,
}

fn place_button(name: &str) -> gtk::ToggleButton {
    let text = label(name, "name");
    text.set_wrap(false);
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let button: gtk::ToggleButton = named(name);
    button.set_child(Some(&text));
    button.set_focus_on_click(false);
    button.set_hexpand(true);
    button.add_css_class("place");
    button
}

/// A field for the name of a tag. `done` gets the name when it is not empty.
pub fn name_field(hint: &str, done: impl Fn(String) + 'static) -> gtk::Text {
    let field = text_field(hint);
    field.set_placeholder_text(Some(hint));
    field.set_max_length(MAX_NAME);
    field.connect_activate(move |field| {
        let name = field.text().trim().to_string();
        if !name.is_empty() {
            done(name);
        }
    });
    field
}

/// A small box above the window, which belongs to `button`. The focus goes back to where it was.
pub fn popover(button: &impl IsA<gtk::Widget>, content: &impl IsA<gtk::Widget>) -> gtk::Popover {
    let popover = gtk::Popover::builder()
        .child(content)
        .has_arrow(false)
        .build();
    popover.set_parent(button);
    let before = button.root().and_then(|root| root.focus());
    popover.connect_closed(move |popover| {
        if let Some(before) = &before {
            before.grab_focus();
        }
        let popover = popover.clone();
        // Later, because GTK still uses it now.
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover
}

impl Sidebar {
    pub fn new(act: impl Fn(TagAct) + 'static) -> Self {
        let act: Handler = Rc::new(act);
        let place = |name: &str, place: Place| (place, place_button(name));
        let fixed = [
            place("All", Place::Items(Scope::All)),
            place("Pinned", Place::Items(Scope::Pinned)),
            place("Settings", Place::Settings),
        ];
        for (place, button) in &fixed {
            Self::connect(&act, *place, button);
            if button != &fixed[0].1 {
                button.set_group(Some(&fixed[0].1));
            }
        }
        let title = label("Tags", "title");
        title.set_hexpand(true);
        let new = icon_button("qlyro-add-symbolic", "New tag");
        new.connect_clicked(glib::clone!(
            #[strong]
            act,
            move |new| {
                let content = gtk::Box::builder().css_classes(["names"]).build();
                let popover = popover(new, &content);
                content.append(&name_field(
                    "Name of the new tag",
                    glib::clone!(
                        #[strong]
                        act,
                        #[weak]
                        popover,
                        move |name| {
                            popover.popdown();
                            act(TagAct::New(name));
                        }
                    ),
                ));
                popover.popup();
            }
        ));
        let heading = gtk::Box::builder().css_classes(["tags"]).build();
        heading.append(&title);
        heading.append(&new);
        let dot = gtk::Box::builder()
            .css_classes(["dot"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .can_target(false)
            .visible(false)
            .build();
        let settings = gtk::Overlay::builder().child(&fixed[2].1).build();
        settings.add_overlay(&dot);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .can_focus(false)
            .focusable(false)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .css_classes(["sidebar"])
            .hexpand(false)
            .build();
        widget.append(&fixed[0].1);
        widget.append(&fixed[1].1);
        widget.append(&heading);
        widget.append(&scroll);
        widget.append(&settings);
        Self {
            widget,
            act,
            fixed,
            list,
            scroll,
            dot,
            tags: RefCell::default(),
            place: Cell::new(Place::Items(Scope::All)),
        }
    }

    pub fn mark_settings(&self, on: bool) {
        self.dot.set_visible(on);
        let tip = on.then_some("A new version is ready");
        self.fixed[2].1.set_tooltip_text(tip);
    }

    fn connect(act: &Handler, place: Place, button: &gtk::ToggleButton) {
        // A click on the active place keeps it, because the others in the group are off.
        button.connect_clicked(glib::clone!(
            #[strong]
            act,
            move |_| act(TagAct::Go(place))
        ));
    }

    pub fn show(&self, tags: &[Tag], place: Place) {
        let known = |(old, _, _): &(Tag, _, _), new: &Tag| old == new;
        let same = {
            let old = self.tags.borrow();
            old.len() == tags.len() && old.iter().zip(tags).all(|(old, new)| known(old, new))
        };
        if !same {
            self.fill(tags);
        }
        self.place.set(place);
        for (own, button) in &self.fixed {
            button.set_active(*own == place);
        }
        for (tag, button, edit) in self.tags.borrow().iter() {
            let active = place == Place::Items(Scope::Tag(tag.id));
            button.set_active(active);
            edit.set_visible(active);
        }
    }

    fn fill(&self, tags: &[Tag]) {
        while let Some(old) = self.list.first_child() {
            self.list.remove(&old);
        }
        let rows = tags.iter().map(|tag| {
            let button = place_button(&tag.name);
            button.set_group(Some(&self.fixed[0].1));
            Self::connect(&self.act, Place::Items(Scope::Tag(tag.id)), &button);
            let edit = icon_button("qlyro-edit-symbolic", "Rename or delete this tag");
            let (act, for_edit) = (self.act.clone(), tag.clone());
            edit.connect_clicked(move |edit| change_tag(edit, &for_edit, &act));
            let row = gtk::Overlay::builder().child(&button).build();
            edit.set_halign(gtk::Align::End);
            row.add_overlay(&edit);
            self.list.append(&row);
            (tag.clone(), button, edit)
        });
        let rows = rows.collect();
        self.tags.replace(rows);
        // The Tab key would get stuck in an empty one.
        self.scroll.set_can_focus(!tags.is_empty());
    }
}

fn change_tag(edit: &gtk::Button, tag: &Tag, act: &Handler) {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["names"])
        .build();
    let popover = popover(edit, &content);
    let name = name_field(
        "Name of the tag",
        glib::clone!(
            #[strong]
            act,
            #[strong(rename_to = id)]
            tag.id,
            #[weak]
            popover,
            move |name| {
                popover.popdown();
                act(TagAct::Rename(id, name));
            }
        ),
    );
    name.set_text(&tag.name);
    let delete = gtk::Button::with_label("Delete tag");
    delete.connect_clicked(glib::clone!(
        #[strong]
        act,
        #[strong]
        tag,
        #[weak]
        popover,
        move |_| {
            popover.popdown();
            act(TagAct::Delete(tag.clone()));
        }
    ));
    content.append(&name);
    content.append(&delete);
    popover.popup();
}

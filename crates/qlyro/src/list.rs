//! The list of items. The search field keeps the keyboard, so the list never takes it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::app::App;
use crate::rows::{Entry, Look, Row};

/// How many rows fit without scrolling, with two headings.
const ROWS_IN_VIEW: u32 = 9;

/// What a click in the list asks for.
#[derive(Clone, Copy, Debug)]
pub enum Act {
    Copy(i64),
    Pin(i64),
    Delete(i64),
    /// The end of the listed items is near.
    More,
    /// The selection moved.
    Selected,
}

/// Which item to select after the rows changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    /// The first unpinned item, or else the first one.
    Newest,
    First,
    /// The same item, or the one that took its place.
    Same,
}

type Handler = Rc<dyn Fn(Act)>;
type Lines = Rc<RefCell<HashMap<gtk::ListItem, Rc<Line>>>>;

pub struct List {
    pub widget: gtk::ScrolledWindow,
    view: gtk::ListView,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    rows: RefCell<Vec<Row>>,
    lines: Lines,
}

impl List {
    pub fn new(app: Weak<App>) -> Self {
        let act: Handler = {
            let app = app.clone();
            Rc::new(move |act| {
                if let Some(app) = app.upgrade() {
                    app.popup().act(act);
                }
            })
        };
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::SingleSelection::builder()
            .model(&store)
            .autoselect(false)
            .can_unselect(true)
            .build();
        let factory = gtk::SignalListItemFactory::new();
        let pointer = Rc::new(Cell::new((-1.0, -1.0)));
        let lines = Lines::default();
        factory.connect_setup(glib::clone!(
            #[strong]
            act,
            #[strong]
            lines,
            #[weak]
            selection,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let line = Rc::new(Line::set_up(item, &selection, &act, &pointer));
                let of_item = Rc::downgrade(&line);
                item.connect_selected_notify(move |item| {
                    if let Some(line) = of_item.upgrade() {
                        line.show_selected(item.is_selected());
                    }
                });
                lines.borrow_mut().insert(item.clone(), line);
            }
        ));
        factory.connect_teardown(glib::clone!(
            #[strong]
            lines,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                lines.borrow_mut().remove(item);
            }
        ));
        factory.connect_bind(glib::clone!(
            #[strong]
            lines,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let line = lines.borrow().get(item).cloned();
                let picture = line.expect("a row that was set up").bind(item);
                if let Some((app, id)) = app.upgrade().zip(picture) {
                    app.load_thumbnail(id);
                }
            }
        ));
        let view = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .can_focus(false)
            .build();
        let widget = gtk::ScrolledWindow::builder()
            .can_focus(false)
            .child(&view)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        widget.vadjustment().connect_value_changed(move |place| {
            if place.value() + 2.0 * place.page_size() > place.upper() {
                act(Act::More);
            }
        });
        Self {
            widget,
            view,
            store,
            selection,
            rows: RefCell::default(),
            lines,
        }
    }

    pub fn show_thumbnail(&self, picture: i64, thumbnail: &gdk::Texture) {
        for (item, line) in self.lines.borrow().iter() {
            if id(item) == Some(picture) {
                line.kind.set_paintable(Some(thumbnail));
                line.kind.set_pixel_size(32);
            }
        }
    }

    /// Replaces only the rows that differ, so that the others stay in place.
    pub fn show(&self, rows: Vec<Row>, select: Select) {
        let was = self.selected().map(|entry| entry.id);
        let place = self.selection.selected();
        let (start, removed, added) = difference(&self.rows.borrow(), &rows);
        if removed + added > 0 {
            let new: Vec<glib::BoxedAnyObject> = rows[start..start + added]
                .iter()
                .cloned()
                .map(glib::BoxedAnyObject::new)
                .collect();
            self.rows.replace(rows);
            self.store.splice(start as u32, removed as u32, &new);
        }
        let rows = self.rows.borrow();
        let find = |fits: &dyn Fn(&Entry) -> bool| {
            rows.iter()
                .position(|row| matches!(row, Row::Item(entry) if fits(entry)))
        };
        let first = || find(&|_| true);
        let at = match select {
            Select::First => first(),
            Select::Newest => find(&|entry| !entry.pinned).or_else(first),
            Select::Same => {
                find(&|entry| Some(entry.id) == was).or_else(|| nearest_item(&rows, place as usize))
            }
        };
        let at = at.map_or(gtk::INVALID_LIST_POSITION, |at| at as u32);
        drop(rows);
        self.selection.set_selected(at);
        if select != Select::Same {
            self.widget.vadjustment().set_value(0.0);
            if at > ROWS_IN_VIEW {
                self.scroll_to(at);
            }
        }
    }

    pub fn selected(&self) -> Option<Entry> {
        match self.rows.borrow().get(self.selection.selected() as usize) {
            Some(Row::Item(entry)) => Some(entry.clone()),
            _ => None,
        }
    }

    /// Moves the selection over `by` items, up when negative, and stops at the ends.
    pub fn step(&self, by: i32) {
        let rows = self.rows.borrow();
        let items: Vec<usize> = (0..rows.len())
            .filter(|&at| rows[at].id().is_some())
            .collect();
        drop(rows);
        if items.is_empty() {
            return;
        }
        let from = items.partition_point(|&at| at < self.selection.selected() as usize) as i32;
        let to = (from + by).clamp(0, items.len() as i32 - 1) as usize;
        self.selection.set_selected(items[to] as u32);
        // The heading above the first item comes into view as well.
        let shown = if to == 0 { 0 } else { items[to] };
        self.scroll_to(shown as u32);
    }

    fn scroll_to(&self, at: u32) {
        if at != gtk::INVALID_LIST_POSITION {
            let _ = self
                .view
                .activate_action("list.scroll-to-item", Some(&at.to_variant()));
        }
    }
}

/// The item at `place`, or the closest one after or before it.
fn nearest_item(rows: &[Row], place: usize) -> Option<usize> {
    let is_item = |at: &usize| rows[*at].id().is_some();
    let place = place.min(rows.len());
    (place..rows.len())
        .find(is_item)
        .or_else(|| (0..place).rev().find(is_item))
}

/// Where two lists start to differ, how many rows go and how many come.
fn difference(old: &[Row], new: &[Row]) -> (usize, usize, usize) {
    let same = |pairs: &mut dyn Iterator<Item = (&Row, &Row)>| {
        pairs.take_while(|(old, new)| old == new).count()
    };
    let start = same(&mut old.iter().zip(new));
    let end = same(&mut old[start..].iter().rev().zip(new[start..].iter().rev()));
    (start, old.len() - start - end, new.len() - start - end)
}

/// The widgets of one row, which shows a heading or an item.
struct Line {
    heading: gtk::Box,
    title: gtk::Label,
    pin_mark: gtk::Image,
    body: gtk::Box,
    rule: gtk::Box,
    item: gtk::Box,
    kind: gtk::Image,
    text: gtk::Label,
    time: gtk::Label,
    buttons: gtk::Box,
    pin: gtk::Button,
}

impl Line {
    fn set_up(
        item: &gtk::ListItem,
        selection: &gtk::SingleSelection,
        act: &Handler,
        pointer: &Rc<Cell<(f64, f64)>>,
    ) -> Self {
        let label = |class: &str| gtk::Label::builder().css_classes([class]).build();
        let row = |class: &str| gtk::Box::builder().css_classes([class]).build();
        let button = |icon: &str, tip: &str| {
            gtk::Button::builder()
                .child(&gtk::Image::from_icon_name(icon))
                .tooltip_text(tip)
                .focusable(false)
                .build()
        };
        let line = Line {
            heading: row("heading"),
            title: label("title"),
            pin_mark: gtk::Image::from_icon_name("qlyro-pinned-symbolic"),
            body: row("body"),
            rule: row("rule"),
            item: row("item"),
            kind: gtk::Image::builder().css_classes(["kind"]).build(),
            text: label("text"),
            time: label("time"),
            buttons: row("buttons"),
            pin: button("qlyro-pin-symbolic", "Pin (Ctrl P)"),
        };
        line.heading.set_spacing(6);
        line.pin_mark.set_pixel_size(13);
        line.heading.append(&line.title);
        line.heading.append(&line.pin_mark);

        line.kind.set_overflow(gtk::Overflow::Hidden);
        line.kind.set_valign(gtk::Align::Center);
        line.text.set_hexpand(true);
        line.text.set_xalign(0.0);
        line.text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.text.set_single_line_mode(true);
        line.text.set_margin_start(10);
        line.text.set_margin_end(12);
        let delete = button("qlyro-delete-symbolic", "Delete (Delete)");
        line.buttons.append(&line.pin);
        line.buttons.append(&delete);
        line.item.append(&line.kind);
        line.item.append(&line.text);
        line.item.append(&line.time);
        line.item.append(&line.buttons);
        line.body.set_orientation(gtk::Orientation::Vertical);
        line.body.append(&line.rule);
        line.body.append(&line.item);

        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.append(&line.heading);
        all.append(&line.body);
        item.set_child(Some(&all));

        let on_click = |button: &gtk::Button, make: fn(i64) -> Act| {
            button.connect_clicked(glib::clone!(
                #[strong]
                act,
                #[weak]
                item,
                move |_| {
                    if let Some(id) = id(&item) {
                        act(make(id));
                    }
                }
            ));
        };
        on_click(&line.pin, Act::Pin);
        on_click(&delete, Act::Delete);

        let click = gtk::GestureClick::new();
        click.connect_released(glib::clone!(
            #[strong]
            act,
            #[weak]
            item,
            move |_, _, _, _| {
                if let Some(id) = id(&item) {
                    act(Act::Copy(id));
                }
            }
        ));
        line.body.add_controller(click);

        // Rows that move under a still pointer must not change the selection.
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[strong]
            pointer,
            #[strong]
            act,
            #[weak]
            item,
            #[weak]
            selection,
            move |motion, _, _| {
                let Some(at) = motion.current_event().and_then(|event| event.position()) else {
                    return;
                };
                let was = pointer.replace(at);
                if was != at && was.0 >= 0.0 && selection.selected() != item.position() {
                    selection.set_selected(item.position());
                    act(Act::Selected);
                }
            }
        ));
        line.body.add_controller(motion);

        line
    }

    /// Returns the id of a picture, which needs its thumbnail.
    fn bind(&self, item: &gtk::ListItem) -> Option<i64> {
        let row = item.item().and_downcast::<glib::BoxedAnyObject>()?;
        let row = row.borrow::<Row>();
        let is_item = row.id().is_some();
        self.heading.set_visible(!is_item);
        self.body.set_visible(is_item);
        item.set_selectable(is_item);
        match &*row {
            Row::Heading { text, pinned } => {
                self.title.set_label(text);
                self.pin_mark.set_visible(*pinned);
                None
            }
            Row::Item(entry) => {
                self.bind_item(item, entry);
                (entry.look == Look::Picture).then_some(entry.id)
            }
        }
    }

    fn bind_item(&self, item: &gtk::ListItem, entry: &Entry) {
        set_class(&self.body, "block", entry.in_block);
        set_class(&self.body, "first", entry.first);
        set_class(&self.body, "last", entry.last);
        self.kind.set_css_classes(&["kind", entry.look.style()]);
        self.kind
            .set_icon_name(Some(&format!("qlyro-{}-symbolic", entry.look.style())));
        self.kind.set_pixel_size(18);
        self.kind.set_tooltip_text(Some(entry.look.name()));
        self.text.set_label(&entry.text);
        self.time.set_label(&entry.time);
        set_class(&self.time, "now", entry.now);
        let (icon, tip) = if entry.pinned {
            ("qlyro-pinned-symbolic", "Unpin (Ctrl P)")
        } else {
            ("qlyro-pin-symbolic", "Pin (Ctrl P)")
        };
        self.pin.set_child(Some(&gtk::Image::from_icon_name(icon)));
        self.pin.set_tooltip_text(Some(tip));
        set_class(&self.pin, "pinned", entry.pinned);
        self.show_selected(item.is_selected());
    }

    fn show_selected(&self, selected: bool) {
        self.buttons.set_visible(selected);
        let time = self.time.label();
        let now = self.time.has_css_class("now");
        self.time
            .set_visible(!time.is_empty() && (now || !selected));
    }
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn id(item: &gtk::ListItem) -> Option<i64> {
    let row = item.item().and_downcast::<glib::BoxedAnyObject>()?;
    row.borrow::<Row>().id()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(text: &str) -> Row {
        Row::Heading {
            text: text.into(),
            pinned: false,
        }
    }

    fn item(id: i64) -> Row {
        Row::Item(Entry {
            id,
            look: Look::Text,
            text: String::new(),
            time: String::new(),
            now: false,
            pinned: false,
            first: false,
            last: false,
            in_block: false,
        })
    }

    #[test]
    fn replaces_only_the_rows_that_differ() {
        let old = [heading("a"), item(1), item(2), item(3)];
        let cases = [
            (&old[..], (4, 0, 0)),
            (&[], (0, 4, 0)),
            (
                &[heading("a"), item(9), item(1), item(2), item(3)],
                (1, 0, 1),
            ),
            (&[heading("a"), item(1), item(3)], (2, 1, 0)),
            (&[heading("a"), item(3), item(1), item(2)], (1, 3, 3)),
            (
                &[heading("a"), item(1), item(2), item(3), item(3)],
                (4, 0, 1),
            ),
        ];
        for (new, expected) in cases {
            assert_eq!(difference(&old, new), expected);
        }
    }

    #[test]
    fn selects_the_item_that_took_the_place_of_a_deleted_one() {
        let rows = [heading("a"), item(1), heading("b"), item(2)];
        assert_eq!(nearest_item(&rows, 2), Some(3));
        assert_eq!(nearest_item(&rows, 4), Some(3));
        assert_eq!(nearest_item(&rows, 0), Some(1));
        assert_eq!(nearest_item(&rows[..3], 2), Some(1));
        assert_eq!(nearest_item(&rows[..1], 1), None);
        assert_eq!(nearest_item(&[], usize::MAX), None);
    }
}

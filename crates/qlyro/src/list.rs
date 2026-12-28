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
/// With more changes than this, one large change costs less.
const MAX_CHANGES: usize = 20;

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
    /// A row came into view whose item was not read yet.
    Unread,
}

/// What the mouse does in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouse {
    /// Pointing selects an item and shows its buttons. A click copies it.
    Points,
    /// A click selects an item, and a double click copies it.
    Clicks,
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

pub type Handler = Rc<dyn Fn(Act)>;
type Rows = Rc<RefCell<Vec<Row>>>;
type Lines = Rc<RefCell<HashMap<gtk::ListItem, Rc<Line>>>>;

pub struct List {
    app: Weak<App>,
    pub widget: gtk::ScrolledWindow,
    view: gtk::ListView,
    places: Places,
    selection: gtk::SingleSelection,
    rows: Rows,
    lines: Lines,
}

glib::wrapper! {
    /// Knows only how many rows there are, so a very long history needs no object for each item.
    pub struct Places(ObjectSubclass<imp::Places>) @implements gio::ListModel;
}

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Places(pub Cell<u32>);

    #[glib::object_subclass]
    impl ObjectSubclass for Places {
        const NAME: &'static str = "QlyroPlaces";
        type Type = super::Places;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for Places {}

    impl ListModelImpl for Places {
        fn item_type(&self) -> glib::Type {
            glib::Object::static_type()
        }

        fn n_items(&self) -> u32 {
            self.0.get()
        }

        fn item(&self, place: u32) -> Option<glib::Object> {
            (place < self.0.get()).then(glib::Object::new)
        }
    }
}

impl Places {
    fn change(&self, start: usize, removed: usize, added: usize) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let count = &self.imp().0;
        count.set(count.get() - removed as u32 + added as u32);
        self.items_changed(start as u32, removed as u32, added as u32);
    }
}

impl List {
    pub fn new(app: Weak<App>, mouse: Mouse, act: Handler) -> Self {
        let for_bind = app.clone();
        let places: Places = glib::Object::new();
        let rows = Rows::default();
        let selection = gtk::SingleSelection::builder()
            .model(&places)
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
            #[strong]
            rows,
            #[weak]
            selection,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let line = Rc::new(Line::set_up(item, mouse, &rows, &act));
                match mouse {
                    Mouse::Points => line.follow(item, &selection, &act, &pointer),
                    Mouse::Clicks => line.select_on_click(item, &selection, &act),
                }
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
            #[strong]
            rows,
            #[strong]
            act,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let line = lines.borrow().get(item).cloned();
                let line = line.expect("a row that was set up");
                line.shown.take();
                if line.show(item, &rows.borrow()) == Needs::Item {
                    act(Act::Unread);
                }
                if let Some((app, id)) = for_bind.upgrade().zip(line.picture()) {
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
            app,
            widget,
            view,
            places,
            selection,
            rows,
            lines,
        }
    }

    pub fn show_thumbnail(&self, picture: i64, thumbnail: &gdk::Texture) {
        for line in self.lines.borrow().values() {
            if line.picture() == Some(picture) {
                line.kind.set_paintable(Some(thumbnail));
                line.kind.set_pixel_size(32);
            }
        }
    }

    /// Replaces only the rows that differ, so that the others stay in place.
    pub fn show(&self, rows: Vec<Row>, select: Select) {
        let at_top = self.widget.vadjustment().value() == 0.0;
        let place = self.selection.selected();
        let was = self.rows.borrow().get(place as usize).cloned();
        let changes = differences(&self.rows.borrow(), &rows);
        self.rows.replace(rows);
        for (start, removed, added) in changes {
            self.places.change(start, removed, added);
        }
        self.show_changes();
        let rows = self.rows.borrow();
        let find = |fits: &dyn Fn(&Entry) -> bool| {
            rows.iter()
                .position(|row| matches!(row, Row::Item(entry) if fits(entry)))
        };
        let first = || rows.iter().position(|row| row.copied().is_some());
        let at = match select {
            Select::First => first(),
            Select::Newest => find(&|entry| !entry.pinned).or_else(first),
            Select::Same => was
                .and_then(|was| {
                    let same_id = |entry: &Entry| Some(entry.id) == was.id();
                    find(&same_id).or_else(|| rows.iter().position(|row| row.is_same(&was)))
                })
                .or_else(|| nearest_item(&rows, place as usize)),
        };
        let at = at.map_or(gtk::INVALID_LIST_POSITION, |at| at as u32);
        drop(rows);
        self.selection.set_selected(at);
        if select != Select::Same {
            self.scroll_to(if at > ROWS_IN_VIEW { at } else { 0 });
        } else if at_top {
            // GTK keeps the first row in view where it is, so a new one above it would stay hidden.
            self.scroll_to(0);
        }
    }

    /// Shows the rows of a long history that were read meanwhile.
    pub fn fill(&self, read: Vec<Row>) {
        let mut rows = self.rows.borrow_mut();
        for row in read {
            let copied = row.copied();
            // From new to old, like the rows of every long history.
            let place = rows.binary_search_by(|known| copied.cmp(&known.copied()));
            if let Ok(place) = place {
                rows[place] = row;
            }
        }
        drop(rows);
        self.show_changes();
    }

    fn show_changes(&self) {
        let rows = self.rows.borrow();
        for (item, line) in self.lines.borrow().iter() {
            if line.show(item, &rows) == Needs::Nothing
                && let Some((app, picture)) = self.app.upgrade().zip(line.picture())
            {
                app.load_thumbnail(picture);
            }
        }
    }

    /// The first and the last moment of the items around the view that were not read yet.
    pub fn unread(&self) -> Option<(i64, i64)> {
        let lines = self.lines.borrow();
        let shown = lines.values().map(|line| line.shown.borrow());
        let unread: Vec<i64> = shown
            .filter_map(|row| match row.as_ref() {
                Some(Row::Unread(copied)) => Some(*copied),
                _ => None,
            })
            .collect();
        Some((*unread.iter().min()?, *unread.iter().max()?))
    }

    /// When the first and the last item around the view were copied.
    pub fn in_view(&self) -> Option<(i64, i64)> {
        let lines = self.lines.borrow();
        let shown = lines.values().map(|line| line.shown.borrow());
        let copied: Vec<i64> = shown
            .filter_map(|row| row.as_ref().and_then(Row::copied))
            .collect();
        Some((*copied.iter().min()?, *copied.iter().max()?))
    }

    pub fn selected(&self) -> Option<Entry> {
        match self.rows.borrow().get(self.selection.selected() as usize) {
            Some(Row::Item(entry)) => Some(Entry::clone(entry)),
            _ => None,
        }
    }

    /// Moves the selection over `by` items, up when negative, and stops at the ends.
    pub fn step(&self, by: i32) {
        let rows = self.rows.borrow();
        let items: Vec<usize> = (0..rows.len())
            .filter(|&at| rows[at].copied().is_some())
            .collect();
        drop(rows);
        if items.is_empty() {
            return;
        }
        let from = items.partition_point(|&at| at < self.selection.selected() as usize) as i32;
        let to = from.saturating_add(by).clamp(0, items.len() as i32 - 1) as usize;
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
    let is_item = |at: &usize| rows[*at].copied().is_some();
    let place = place.min(rows.len());
    (place..rows.len())
        .find(is_item)
        .or_else(|| (0..place).rev().find(is_item))
}

/// A place in the new list, how many rows go there and how many come.
type Change = (usize, usize, usize);

/// Finds the changes from the start to the end.
///
/// - A long history has one order, so each place is found. A full one changes at both ends at once.
/// - Other lists give one place, with all rows between the first and the last change.
fn differences(old: &[Row], new: &[Row]) -> Vec<Change> {
    let is_long = |rows: &[Row]| {
        rows.is_sorted_by(|one, next| one.copied() > next.copied())
            && rows.last().is_none_or(|row| row.copied().is_some())
    };
    if is_long(old) && is_long(new) {
        let changes = ordered_differences(old, new);
        if changes.len() <= MAX_CHANGES {
            return changes;
        }
    }
    let (start, removed, added) = difference(old, new);
    let is_change = removed + added > 0;
    Vec::from_iter(is_change.then_some((start, removed, added)))
}

fn ordered_differences(old: &[Row], new: &[Row]) -> Vec<Change> {
    let mut changes = Vec::new();
    let (mut from, mut to) = (0, 0);
    let mut change = (0, 0, 0);
    while from < old.len() || to < new.len() {
        // `None` after the last row is less than every moment.
        let [was, is] = [old.get(from), new.get(to)].map(|row| row.and_then(Row::copied));
        if was == is {
            if change.1 + change.2 > 0 {
                changes.push(change);
            }
            (from, to) = (from + 1, to + 1);
            change = (to, 0, 0);
        } else if was > is {
            (from, change.1) = (from + 1, change.1 + 1);
        } else {
            (to, change.2) = (to + 1, change.2 + 1);
        }
    }
    if change.1 + change.2 > 0 {
        changes.push(change);
    }
    changes
}

fn difference(old: &[Row], new: &[Row]) -> Change {
    let same = |pairs: &mut dyn Iterator<Item = (&Row, &Row)>| {
        pairs.take_while(|(old, new)| old.is_same(new)).count()
    };
    let start = same(&mut old.iter().zip(new));
    let end = same(&mut old[start..].iter().rev().zip(new[start..].iter().rev()));
    (start, old.len() - start - end, new.len() - start - end)
}

#[derive(PartialEq, Eq)]
enum Needs {
    Nothing,
    /// The item of the row was not read yet.
    Item,
    /// The line showed this row already, or none.
    NoChange,
}

/// The widgets of one row, which shows a heading or an item.
struct Line {
    shown: RefCell<Option<Row>>,
    mouse: Mouse,
    heading: gtk::Box,
    title: gtk::Label,
    pin_mark: gtk::Image,
    body: gtk::Box,
    rule: gtk::Box,
    item: gtk::Box,
    kind: gtk::Image,
    text: gtk::Label,
    /// Tells that an item is pinned where the button for it does not show.
    pinned: gtk::Image,
    time: gtk::Label,
    buttons: gtk::Box,
    pin: gtk::Button,
}

impl Line {
    fn set_up(item: &gtk::ListItem, mouse: Mouse, rows: &Rows, act: &Handler) -> Self {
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
            shown: RefCell::default(),
            mouse,
            heading: row("heading"),
            title: label("title"),
            pin_mark: gtk::Image::from_icon_name("qlyro-pinned-symbolic"),
            body: row("body"),
            rule: row("rule"),
            item: row("item"),
            kind: gtk::Image::builder().css_classes(["kind"]).build(),
            text: label("text"),
            pinned: gtk::Image::from_icon_name("qlyro-pinned-symbolic"),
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
        line.pinned.set_pixel_size(13);
        line.pinned.add_css_class("mark");
        line.item.append(&line.pinned);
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
                #[strong]
                rows,
                #[weak]
                item,
                move |_| {
                    if let Some(id) = id(&rows, &item) {
                        act(make(id));
                    }
                }
            ));
        };
        on_click(&line.pin, Act::Pin);
        on_click(&delete, Act::Delete);

        let clicks = if mouse == Mouse::Points { 1 } else { 2 };
        let click = gtk::GestureClick::new();
        click.connect_released(glib::clone!(
            #[strong]
            act,
            #[strong]
            rows,
            #[weak]
            item,
            move |_, count, _, _| {
                if let Some(id) = id(&rows, &item).filter(|_| count == clicks) {
                    act(Act::Copy(id));
                }
            }
        ));
        line.body.add_controller(click);
        line
    }

    fn select_on_click(
        &self,
        item: &gtk::ListItem,
        selection: &gtk::SingleSelection,
        act: &Handler,
    ) {
        let press = gtk::GestureClick::new();
        press.connect_pressed(glib::clone!(
            #[strong]
            act,
            #[weak]
            item,
            #[weak]
            selection,
            move |_, _, _, _| {
                selection.set_selected(item.position());
                act(Act::Selected);
            }
        ));
        self.body.add_controller(press);
    }

    fn follow(
        &self,
        item: &gtk::ListItem,
        selection: &gtk::SingleSelection,
        act: &Handler,
        pointer: &Rc<Cell<(f64, f64)>>,
    ) {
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
        self.body.add_controller(motion);
    }

    /// Shows the row that belongs to the place of `item` now.
    fn show(&self, item: &gtk::ListItem, rows: &[Row]) -> Needs {
        let Some(row) = rows.get(item.position() as usize) else {
            return Needs::NoChange;
        };
        if self.shown.borrow().as_ref() == Some(row) {
            return Needs::NoChange;
        }
        self.shown.replace(Some(row.clone()));
        let is_item = row.copied().is_some();
        self.heading.set_visible(!is_item);
        self.body.set_visible(is_item);
        item.set_selectable(is_item);
        match row {
            Row::Heading { text, pinned } => {
                self.title.set_label(text);
                self.pin_mark.set_visible(*pinned);
                Needs::Nothing
            }
            Row::Item(entry) => {
                self.show_item(item, entry);
                Needs::Nothing
            }
            Row::Unread(_) => {
                self.kind.set_paintable(gdk::Paintable::NONE);
                self.text.set_label("");
                self.time.set_label("");
                self.pinned.set_visible(false);
                self.buttons.set_visible(false);
                Needs::Item
            }
        }
    }

    /// The id of the picture that this line shows.
    fn picture(&self) -> Option<i64> {
        match self.shown.borrow().as_ref() {
            Some(Row::Item(entry)) => (entry.look == Look::Picture).then_some(entry.id),
            _ => None,
        }
    }

    fn show_item(&self, item: &gtk::ListItem, entry: &Entry) {
        set_class(&self.body, "block", entry.in_block);
        set_class(&self.body, "first", entry.first);
        set_class(&self.body, "last", entry.last);
        self.kind.set_css_classes(&["kind", entry.look.style()]);
        self.kind
            .set_icon_name(Some(&format!("qlyro-{}-symbolic", entry.look.style())));
        self.kind.set_pixel_size(18);
        self.kind.set_tooltip_text(Some(entry.look.name()));
        self.text.set_label(&entry.text);
        self.pinned
            .set_visible(entry.pinned && self.mouse == Mouse::Clicks);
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
        let selected = selected && self.mouse == Mouse::Points;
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

fn id(rows: &Rows, item: &gtk::ListItem) -> Option<i64> {
    rows.borrow().get(item.position() as usize)?.id()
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
        Row::Item(Box::new(Entry {
            id,
            copied: id,
            look: Look::Text,
            text: String::new(),
            time: String::new(),
            now: false,
            pinned: false,
            first: false,
            last: false,
            in_block: false,
        }))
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
    fn finds_every_change_of_a_long_history() {
        let rows = |ids: &[i64]| ids.iter().map(|&id| item(id)).collect::<Vec<Row>>();
        let old = rows(&[9, 8, 6, 5, 3]);
        let cases: [(&[i64], &[Change]); 7] = [
            (&[9, 8, 6, 5, 3], &[]),
            (&[10, 9, 8, 6, 5], &[(0, 0, 1), (5, 1, 0)]),
            (&[9, 7, 6, 4, 3], &[(1, 1, 1), (3, 1, 1)]),
            (&[8, 6, 5, 3, 2, 1], &[(0, 1, 0), (4, 0, 2)]),
            (&[], &[(0, 5, 0)]),
            (&[12, 11], &[(0, 5, 2)]),
            (&[9, 3], &[(1, 3, 0)]),
        ];
        for (new, expected) in cases {
            assert_eq!(differences(&old, &rows(new)), expected);
        }
        assert_eq!(differences(&[], &old), [(0, 0, 5)]);
        let (even, odd) = ((0..60).rev().map(|id| item(id * 2)), (0..60).rev());
        let odd: Vec<Row> = odd.map(|id| item(id * 2 + 1)).collect();
        assert_eq!(differences(&Vec::from_iter(even), &odd), [(0, 60, 60)]);
        assert_eq!(differences(&[item(1), item(2)], &[item(2)]), [(0, 1, 0)]);
        assert_eq!(differences(&[heading("a")], &[heading("b")]), [(0, 1, 1)]);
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

//! Shows one item large.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use qlyro_core::{Item, Kind};

use crate::app::App;
use crate::picture::Pictures;
use crate::reader::Detail;
use crate::rows::{Look, copied_when};

/// A longer text would make the window wait.
const MAX_CHARS: usize = 100_000;
/// Without a break, the window would lay out the whole text at once.
const MAX_LINE: usize = 4_000;

pub struct Preview {
    pub widget: gtk::Box,
    pages: gtk::Stack,
    text: gtk::TextView,
    scroll: gtk::ScrolledWindow,
    picture_page: gtk::Overlay,
    picture: gtk::Picture,
    problem: gtk::Label,
    info: gtk::Label,
    /// The largest size of a picture, in pixels.
    room: (u32, u32),
    /// The item to show.
    item: RefCell<Option<Item>>,
    /// The number of the newest question to the workers. Answers to older ones are dropped.
    asked: Cell<u64>,
}

impl Preview {
    pub fn new(room: (u32, u32)) -> Rc<Self> {
        let text = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .can_focus(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .pixels_above_lines(3)
            .pixels_below_lines(3)
            .pixels_inside_wrap(6)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .can_focus(false)
            .child(&text)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        // A picture asks for more height than it needs, and an overlay ignores that.
        let picture_page = gtk::Overlay::new();
        picture_page.add_overlay(&picture);
        let problem = gtk::Label::new(None);
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_child(&scroll);
        pages.add_child(&picture_page);
        pages.add_child(&problem);
        let info = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["info"])
            .build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("preview");
        widget.append(&pages);
        widget.append(&info);
        Rc::new(Self {
            widget,
            pages,
            text,
            scroll,
            picture_page,
            picture,
            problem,
            info,
            room,
            item: RefCell::default(),
            asked: Cell::default(),
        })
    }

    pub fn show(self: &Rc<Self>, app: &Rc<App>, item: &Item, now: i64) {
        let before = self.item.replace(Some(item.clone()));
        if before.as_ref() == Some(item) {
            return;
        }
        if before.is_none_or(|before| before.id != item.id) {
            self.text.buffer().set_text("");
            self.picture.set_paintable(gdk::Paintable::NONE);
            self.info.set_label("");
        }
        let (id, kind, room) = (item.id, item.kind, self.room);
        self.pages.set_visible_child(if kind == Kind::Image {
            self.picture_page.upcast_ref::<gtk::Widget>()
        } else {
            self.scroll.upcast_ref()
        });
        let number = self.asked.get() + 1;
        self.asked.set(number);
        let (preview, app, item) = (self.clone(), app.clone(), item.clone());
        glib::spawn_future_local(async move {
            let detail = app.reader.run(move |reader| reader.detail(id)).await;
            let Some(detail) = detail.filter(|_| preview.asked.get() == number) else {
                return;
            };
            preview.info.set_label(&about(&item, &detail, now));
            if kind != Kind::Image {
                preview.text.buffer().set_text(&start_of(&detail.text));
                preview.scroll.vadjustment().set_value(0.0);
                return;
            }
            let fitted = move |all: &mut Pictures| all.fitted(id, room.0, room.1);
            let picture = app.pictures.run(fitted).await.flatten();
            if preview.asked.get() == number {
                preview.show_picture(picture);
            }
        });
    }

    pub fn close(&self) {
        self.item.take();
        self.asked.set(self.asked.get() + 1);
        self.text.buffer().set_text("");
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.info.set_label("");
    }

    /// Lets the next `show` read the item again, because it changed.
    pub fn forget(&self) {
        if let Some(item) = self.item.borrow_mut().as_mut() {
            item.size = -1;
        }
    }

    /// Lets the person select a part of the text with the mouse or the keyboard.
    pub fn let_select(&self) {
        self.scroll.set_can_focus(true);
        self.scroll.set_focusable(false);
        self.text.set_can_focus(true);
        self.text.set_accepts_tab(false);
        // For good, because GTK 4.6 can abort when a text loses its cursor again.
        self.text.set_cursor_visible(true);
    }

    /// Lets the person change `text`, which is all of the item's text.
    pub fn edit(&self, text: &str) {
        let buffer = self.text.buffer();
        buffer.set_enable_undo(false);
        buffer.set_text(text);
        buffer.set_enable_undo(true);
        buffer.set_modified(false);
        buffer.place_cursor(&buffer.start_iter());
        self.text.set_editable(true);
        self.text.set_accepts_tab(true);
        self.text.grab_focus();
    }

    pub fn edited(&self) -> glib::GString {
        let buffer = self.text.buffer();
        let (start, end) = buffer.bounds();
        buffer.text(&start, &end, true)
    }

    pub fn is_changed(&self) -> bool {
        self.text.buffer().is_modified()
    }

    pub fn connect_changed(&self, act: impl Fn() + 'static) {
        self.text.buffer().connect_changed(move |_| act());
    }

    pub fn stop_editing(&self) {
        self.text.set_editable(false);
        self.text.set_accepts_tab(false);
        self.forget();
    }

    pub fn scroll(&self, pages: f64) {
        let place = self.scroll.vadjustment();
        place.set_value(place.value() + pages * place.page_increment());
    }

    fn show_picture(&self, picture: Option<gdk::Texture>) {
        if picture.is_none() {
            self.problem
                .set_label("Qlyro cannot show this kind of picture.");
            self.pages.set_visible_child(&self.problem);
        }
        self.picture.set_paintable(picture.as_ref());
    }
}

/// The line below an item.
fn about(item: &Item, detail: &Detail, now: i64) -> String {
    let name = Look::of(item).name();
    let size = glib::format_size(item.size as u64);
    let text = &detail.text;
    let what = match item.kind {
        Kind::Image if item.text.is_empty() => format!("{name}, {size}"),
        Kind::Image => format!("{name}, {}, {size}", item.text),
        Kind::Files => match text.lines().count() {
            1 => "1 file".into(),
            count => format!("{count} files"),
        },
        Kind::Text => match text.chars().count() {
            count if count > MAX_CHARS => format!("{name}, {size}. This is the start of it"),
            1 => format!("{name}, 1 character"),
            count => format!("{name}, {} characters", grouped(count as i64)),
        },
    };
    let mut about = format!("{what}. {}.", copied_when(item.copied, now));
    if !detail.tags.is_empty() {
        about += &format!(" Tagged {}.", detail.tags.join(", "));
    }
    about
}

/// The first part of a text, with breaks in lines that are too long.
pub fn start_of(text: &str) -> String {
    let mut start = String::new();
    let mut line = 0;
    for letter in text.chars().take(MAX_CHARS) {
        line = if letter == '\n' { 0 } else { line + 1 };
        if line > MAX_LINE {
            start.push('\n');
            line = 1;
        }
        // GTK ends a text at this character.
        start.push(if letter == '\0' { ' ' } else { letter });
    }
    start
}

/// Writes 1234567 as 1,234,567.
pub fn grouped(number: i64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_long_lines_and_stops_at_the_limit() {
        assert_eq!(start_of("a\0b\nc"), "a b\nc");
        let long = start_of(&"é".repeat(MAX_CHARS + 5));
        assert_eq!(long.chars().filter(|&c| c == 'é').count(), MAX_CHARS);
        assert!(long.lines().all(|line| line.chars().count() <= MAX_LINE));
        let short = "x\n".repeat(MAX_LINE);
        assert_eq!(start_of(&short), short);
    }

    #[test]
    fn groups_digits() {
        let all = [0, 999, 1_000, 1_234_567].map(grouped);
        assert_eq!(all, ["0", "999", "1,000", "1,234,567"]);
    }
}

//! Shows one item large, in place of the list.

use std::cell::Cell;

use gtk::prelude::*;
use gtk::{gdk, glib};
use qlyro_core::{Item, Kind};

use crate::app::App;
use crate::picture::Pictures;
use crate::rows::{Look, copied_when};

/// A longer text would make the window wait.
const MAX_CHARS: usize = 100_000;
/// Without a break, the window would lay out the whole text at once.
const MAX_LINE: usize = 4_000;
/// The room for a picture between the search field and the line about it.
const PICTURE_WIDTH: u32 = 640;
const PICTURE_HEIGHT: u32 = 370;

pub struct Preview {
    pub widget: gtk::Box,
    pages: gtk::Stack,
    text: gtk::TextView,
    scroll: gtk::ScrolledWindow,
    picture_page: gtk::Overlay,
    picture: gtk::Picture,
    problem: gtk::Label,
    info: gtk::Label,
    /// The item to show. An answer for another one is dropped.
    id: Cell<Option<i64>>,
}

impl Preview {
    pub fn new() -> Self {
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
            .css_classes(["info"])
            .build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("preview");
        widget.append(&pages);
        widget.append(&info);
        Self {
            widget,
            pages,
            text,
            scroll,
            picture_page,
            picture,
            problem,
            info,
            id: Cell::new(None),
        }
    }

    pub fn show(&self, app: &std::rc::Rc<App>, item: &Item, now: i64) {
        if self.id.replace(Some(item.id)) == Some(item.id) {
            return;
        }
        self.text.buffer().set_text("");
        self.picture.set_paintable(gdk::Paintable::NONE);
        let when = copied_when(item.copied, now);
        let size = glib::format_size(item.size as u64);
        let (id, kind) = (item.id, item.kind);
        let name = Look::of(item).name();
        if kind == Kind::Image {
            self.pages.set_visible_child(&self.picture_page);
            let dimensions = &item.text;
            self.info
                .set_label(&format!("{name}, {dimensions}, {size}. {when}."));
        } else {
            self.pages.set_visible_child(&self.scroll);
            self.info.set_label("");
        }
        let app = app.clone();
        glib::spawn_future_local(async move {
            if kind == Kind::Image {
                let fitted =
                    move |all: &mut Pictures| all.fitted(id, PICTURE_WIDTH, PICTURE_HEIGHT);
                let picture = app.pictures.run(fitted).await.flatten();
                app.popup().preview().show_picture(id, picture);
                return;
            }
            let text = app
                .reader
                .run(move |reader| Ok(reader.store.text(id)?))
                .await;
            let text = text.flatten().unwrap_or_default();
            let info = match kind {
                Kind::Files => match text.lines().count() {
                    1 => "1 file".into(),
                    count => format!("{count} files"),
                },
                _ if text.chars().nth(MAX_CHARS).is_some() => {
                    format!("{name}, {size}. This is the start of it")
                }
                _ => match text.chars().count() {
                    1 => format!("{name}, 1 character"),
                    count => format!("{name}, {} characters", grouped(count as i64)),
                },
            };
            app.popup()
                .preview()
                .show_text(id, &start_of(&text), &format!("{info}. {when}."));
        });
    }

    pub fn close(&self) {
        self.id.set(None);
        self.text.buffer().set_text("");
        self.picture.set_paintable(gdk::Paintable::NONE);
    }

    pub fn scroll(&self, pages: f64) {
        let place = self.scroll.vadjustment();
        place.set_value(place.value() + pages * place.page_increment());
    }

    fn show_text(&self, id: i64, text: &str, info: &str) {
        if self.id.get() == Some(id) {
            self.text.buffer().set_text(text);
            self.scroll.vadjustment().set_value(0.0);
            self.info.set_label(info);
        }
    }

    fn show_picture(&self, id: i64, picture: Option<gdk::Texture>) {
        if self.id.get() != Some(id) {
            return;
        }
        if picture.is_none() {
            self.problem
                .set_label("Qlyro cannot show this kind of picture.");
            self.pages.set_visible_child(&self.problem);
        }
        self.picture.set_paintable(picture.as_ref());
    }
}

/// The first part of a text, with breaks in lines that are too long.
fn start_of(text: &str) -> String {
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

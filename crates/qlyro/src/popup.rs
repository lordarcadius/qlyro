//! The centred popup, inside a transparent window as large as the screen.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, glib};
use qlyro_core::{SearchOptions, now_micros};

use crate::app::App;
use crate::list::{Act, List, Select};
use crate::reader::{Ask, Content, Listing, PAGE};
use crate::rows;
use crate::writer::Copied;

const WIDTH: i32 = 680;
const HEIGHT: i32 = 568;
const PAGE_STEP: i32 = 8;

pub struct Popup {
    app: Weak<App>,
    window: gtk::ApplicationWindow,
    panel: gtk::Overlay,
    search: gtk::Text,
    pages: gtk::Stack,
    list: List,
    empty: (gtk::Label, gtk::Label),
    state: Rc<State>,
}

#[derive(Default)]
struct State {
    /// The number of the newest question to the reader. Answers to older ones are dropped.
    asked: Cell<u64>,
    items: Cell<usize>,
    more: Cell<bool>,
    /// The arrow keys were used since the last typed letter.
    moved: Cell<bool>,
    /// An input method is composing a word, so all keys belong to it.
    composing: Cell<bool>,
    was_active: Cell<bool>,
    options: Cell<SearchOptions>,
    listing: RefCell<Listing>,
}

impl Popup {
    pub fn new(gtk_app: &gtk::Application, app: Weak<App>) -> Self {
        let act = {
            let app = app.clone();
            Rc::new(move |act| {
                if let Some(app) = app.upgrade()
                    && app.popup.get().is_some()
                {
                    app.popup().act(act);
                }
            })
        };
        let list = List::new(act, Rc::new(|_, _| {}));
        let search = gtk::Text::builder()
            .placeholder_text("Search your clipboard")
            .hexpand(true)
            .build();
        let top = gtk::Box::builder()
            .css_classes(["search"])
            .spacing(12)
            .build();
        let icon = gtk::Image::from_icon_name("qlyro-search-symbolic");
        icon.set_pixel_size(20);
        top.append(&icon);
        top.append(&search);

        let label = |class: &str| gtk::Label::builder().css_classes([class]).build();
        let empty = (label("title"), label("detail"));
        let nothing = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .spacing(6)
            .css_classes(["empty"])
            .build();
        nothing.append(&empty.0);
        nothing.append(&empty.1);
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_named(&list.widget, Some("list"));
        pages.add_named(&nothing, Some("empty"));

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&top);
        content.append(&pages);
        let panel = gtk::Overlay::builder()
            .child(&content)
            .css_classes(["panel"])
            .overflow(gtk::Overflow::Hidden)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(WIDTH)
            .height_request(HEIGHT)
            .build();
        let window = gtk::ApplicationWindow::builder()
            .application(gtk_app)
            .title("Qlyro")
            .icon_name("app.qlyro")
            .decorated(false)
            .child(&panel)
            .css_classes(["popup"])
            .build();
        window.maximize();

        let popup = Self {
            app,
            window,
            panel,
            search,
            pages,
            list,
            empty,
            state: Rc::default(),
        };
        popup.state.items.set(PAGE);
        popup.connect();
        popup
    }

    fn connect(&self) {
        // Every closure finds the popup through the app, so nothing keeps itself alive.
        let app = self.app.clone();
        let with = move |act: &dyn Fn(&Popup)| {
            if let Some(app) = app.upgrade() {
                act(app.popup());
            }
        };
        let with = Rc::new(with);

        self.search.connect_changed(glib::clone!(
            #[strong]
            with,
            move |_| with(&|popup| {
                popup.state.moved.set(false);
                popup.state.items.set(PAGE);
                popup.load(popup.first_choice());
            })
        ));
        self.search.connect_preedit_changed(glib::clone!(
            #[strong(rename_to = state)]
            self.state,
            move |_, text| state.composing.set(!text.is_empty())
        ));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[strong(rename_to = app)]
            self.app,
            move |_, key, _, state| match app.upgrade() {
                Some(app) => app.popup().press(key, state),
                None => glib::Propagation::Proceed,
            }
        ));
        self.window.add_controller(keys);

        let outside = gtk::GestureClick::new();
        outside.set_button(0);
        outside.connect_pressed(glib::clone!(
            #[strong]
            with,
            move |_, _, x, y| with(&|popup| {
                let panel = popup.panel.compute_bounds(&popup.window);
                let point = gtk::graphene::Point::new(x as f32, y as f32);
                if panel.is_some_and(|panel| !panel.contains_point(&point)) {
                    popup.close();
                }
            })
        ));
        self.window.add_controller(outside);

        self.window.connect_is_active_notify(glib::clone!(
            #[strong]
            with,
            move |window| with(&|popup| {
                let active = window.is_active();
                if popup.state.was_active.replace(active) && !active {
                    popup.close();
                }
            })
        ));
        self.window.connect_realize(|window| {
            if let Some(surface) = window.surface().and_downcast::<gdk_x11::X11Surface>() {
                surface.set_skip_taskbar_hint(true);
                surface.set_skip_pager_hint(true);
            }
        });
        self.window.connect_close_request(glib::clone!(
            #[strong]
            with,
            move |_| {
                with(&Popup::close);
                glib::Propagation::Stop
            }
        ));
    }

    pub fn toggle(&self) {
        if self.window.is_visible() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn open(&self) {
        // Closing has already prepared the list. This picks up later copies and the time.
        self.load(self.first_choice());
        self.window.present();
        self.search.grab_focus();
        self.log_first_frame();
    }

    fn log_first_frame(&self) {
        let Some(clock) = self.window.frame_clock() else {
            return;
        };
        let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let id = clock.connect_after_paint(glib::clone!(
            #[strong]
            handler,
            move |clock| {
                glib::g_debug!("qlyro", "first frame at {}", glib::monotonic_time());
                if let Some(id) = handler.take() {
                    clock.disconnect(id);
                }
            }
        ));
        handler.set(Some(id));
    }

    pub fn close(&self) {
        self.window.set_visible(false);
        self.state.was_active.set(false);
        self.state.items.set(PAGE);
        self.search.set_text("");
        self.load(Select::Newest);
    }

    /// Shows changes that were made meanwhile.
    pub fn refresh(&self) {
        let open = self.window.is_visible();
        self.load(if open { Select::Same } else { Select::Newest });
    }

    fn first_choice(&self) -> Select {
        if self.search.text().trim().is_empty() {
            Select::Newest
        } else {
            Select::First
        }
    }

    fn load(&self, select: Select) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = self.state.clone();
        let number = state.asked.get() + 1;
        state.asked.set(number);
        let ask = Ask {
            query: self.search.text().into(),
            options: state.options.get(),
            items: state.items.get(),
        };
        glib::spawn_future_local(async move {
            let listing = app.reader.run(|reader| reader.list(ask)).await;
            if let Some(listing) = listing
                && state.asked.get() == number
            {
                app.popup().show(listing, select);
            }
        });
    }

    fn show(&self, listing: Listing, select: Select) {
        let rows = rows::build(&listing, now_micros());
        let page = if rows.is_empty() { "empty" } else { "list" };
        let (title, detail) = match &listing.content {
            Content::History { .. } => (
                "Copy something",
                "It shows up here right away: text, pictures and files.",
            ),
            Content::Results { .. } => ("Nothing found", "Try fewer letters or another word."),
            Content::BadPattern => (
                "This pattern is not complete",
                "Check its brackets and slashes.",
            ),
        };
        self.empty.0.set_label(title);
        self.empty.1.set_label(detail);
        self.list.show(rows, select);
        self.pages.set_visible_child_name(page);
        self.state.more.set(listing.more);
        self.state.listing.replace(listing);
    }

    fn act(&self, act: Act) {
        match act {
            Act::Copy(id) => self.copy(id, false),
            Act::Pin(_) | Act::Delete(_) => {}
            Act::Selected => self.state.moved.set(true),
            Act::More => {
                if self.state.more.replace(false) {
                    self.state.items.set(self.state.items.get() + PAGE);
                    self.load(Select::Same);
                }
            }
        }
    }

    fn copy(&self, id: i64, plain: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        glib::spawn_future_local(async move {
            match app.writer.run(move |writer| writer.copy(id, plain)).await {
                Some(Copied::Yes) => app.popup().close(),
                Some(Copied::Gone) | Some(Copied::NoRecorder) | None => {}
            }
        });
    }

    fn press(&self, key: gdk::Key, held: gdk::ModifierType) -> glib::Propagation {
        let proceed = glib::Propagation::Proceed;
        if self.state.composing.get() {
            return proceed;
        }
        let on_button = gtk::prelude::RootExt::focus(&self.window)
            .is_some_and(|widget| widget.is::<gtk::Button>());
        let shift = held.contains(gdk::ModifierType::SHIFT_MASK);
        match key {
            gdk::Key::Escape if self.search.text().is_empty() => self.close(),
            gdk::Key::Escape => self.search.set_text(""),
            gdk::Key::Down => self.step(1),
            gdk::Key::Up => self.step(-1),
            gdk::Key::Page_Down => self.step(PAGE_STEP),
            gdk::Key::Page_Up => self.step(-PAGE_STEP),
            gdk::Key::Return | gdk::Key::KP_Enter if !on_button => {
                if let Some(entry) = self.list.selected() {
                    self.copy(entry.id, shift);
                }
            }
            _ => return proceed,
        }
        glib::Propagation::Stop
    }

    fn step(&self, by: i32) {
        self.state.moved.set(true);
        self.list.step(by);
    }
}

//! The centred popup, inside a transparent window as large as the screen.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib};
use qlyro_core::{Item, Scope, now_micros};

use crate::app::App;
use crate::list::{Act, List, Mouse, Select};
use crate::parts::{Message, Question, SearchField, button, label, toggle};
use crate::preview::Preview;
use crate::reader::{Ask, Content, Listing, PAGE};
use crate::rows;

const WIDTH: i32 = 680;
const HEIGHT: i32 = 568;
const PAGE_STEP: i32 = 8;
/// Between the search field and the line about the picture.
const PICTURE_ROOM: (u32, u32) = (640, 370);
/// On X11, a global shortcut takes the focus while its keys are down.
const SHORTCUT_TIME: Duration = Duration::from_millis(300);
/// Longer than a normal key press. After this the item is only copied.
const MAX_HOLD: Duration = Duration::from_secs(1);
const LOOK_TIME: Duration = Duration::from_millis(10);
const LIST: &str = "list";
const EMPTY: &str = "empty";
const PREVIEW: &str = "preview";

pub struct Popup {
    app: Weak<App>,
    window: gtk::ApplicationWindow,
    panel: gtk::Overlay,
    /// Everything except the message and the question that can lie above it.
    content: gtk::Box,
    search: SearchField,
    private: gtk::Button,
    pages: gtk::Stack,
    list: List,
    preview: Rc<Preview>,
    empty: (gtk::Label, gtk::Label),
    hints: gtk::Box,
    space_hint: gtk::Label,
    private_switch: gtk::ToggleButton,
    message: Message,
    question: Question,
    state: Rc<State>,
}

#[derive(Default)]
struct State {
    /// The number of the newest question to the reader. Answers to older ones are dropped.
    asked: Cell<u64>,
    items: Cell<usize>,
    /// The arrow keys were used since the last typed letter.
    moved: Cell<bool>,
    /// An input method is composing a word, so all keys belong to it.
    composing: Cell<bool>,
    previewing: Cell<bool>,
    /// The person asked to clear from outside, so the popup leaves after the answer.
    only_question: Cell<bool>,
    /// An item is chosen, but the popup stays until all keys are up.
    choosing: Cell<bool>,
    listing: RefCell<Listing>,
}

impl Popup {
    pub fn new(gtk_app: &gtk::Application, app: Weak<App>) -> Self {
        let search = SearchField::new("Search your clipboard");
        let private = button(
            "Private mode is on",
            "New copies are not saved. Click to turn it off",
        );
        private.set_css_classes(&["private"]);
        private.set_valign(gtk::Align::Center);
        search
            .widget
            .insert_child_after(&private, Some(&search.text));

        let empty = (label("", "title"), label("", "detail"));
        empty.0.set_xalign(0.5);
        empty.1.set_xalign(0.5);
        let nothing = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .spacing(6)
            .css_classes(["empty"])
            .build();
        nothing.append(&empty.0);
        nothing.append(&empty.1);
        let for_list = app.clone();
        let act = Rc::new(move |act| {
            if let Some(app) = for_list.upgrade() {
                app.popup().act(act);
            }
        });
        let list = List::new(app.clone(), Mouse::Points, act);
        let preview = Preview::new(PICTURE_ROOM);
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_named(&list.widget, Some(LIST));
        pages.add_named(&nothing, Some(EMPTY));
        pages.add_named(&preview.widget, Some(PREVIEW));

        let hints = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let space_hint = gtk::Label::new(None);
        let private_switch = toggle("Private mode (Ctrl F8)");
        let footer = gtk::Box::builder()
            .css_classes(["footer"])
            .spacing(8)
            .build();

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&search.widget);
        content.append(&pages);
        content.append(&footer);
        let message = Message::new();
        let question = Question::new();
        let panel = gtk::Overlay::builder()
            .child(&content)
            .css_classes(["panel"])
            .overflow(gtk::Overflow::Hidden)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(WIDTH)
            .height_request(HEIGHT)
            .build();
        panel.add_overlay(&message.widget);
        panel.add_overlay(&question.veil);
        let window = gtk::ApplicationWindow::builder()
            .application(gtk_app)
            .title("Clipboard history")
            .icon_name(crate::ID)
            .decorated(false)
            .child(&panel)
            .css_classes(["popup"])
            .build();
        window.maximize();

        let popup = Self {
            app,
            window,
            panel,
            content,
            search,
            private,
            pages,
            list,
            preview,
            empty,
            hints,
            space_hint,
            private_switch,
            message,
            question,
            state: Rc::default(),
        };
        popup.state.items.set(PAGE);
        popup.fill_footer(&footer);
        popup.connect();
        popup
    }

    fn fill_footer(&self, footer: &gtk::Box) {
        let hint = |key: &str, text: &gtk::Label, tip: &str| {
            let key = gtk::Label::builder()
                .label(key)
                .css_classes(["key"])
                .build();
            let both = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            both.append(&key);
            both.append(text);
            let button = button("", tip);
            button.set_child(Some(&both));
            self.hints.append(&button);
            button
        };
        let copy = hint(
            "↵",
            &gtk::Label::new(Some("Copy")),
            "Shift Enter copies as plain text",
        );
        self.on_click(&copy, |popup| popup.copy_selected(false));
        let space = hint("Space", &self.space_hint, "Show the whole item");
        self.on_click(&space, Popup::toggle_preview);
        footer.append(&self.hints);
        footer.append(&gtk::Box::builder().hexpand(true).build());
        let icon = gtk::Image::from_icon_name("qlyro-private-symbolic");
        icon.set_pixel_size(18);
        self.private_switch.set_child(Some(&icon));
        self.private_switch.set_css_classes(&["private"]);
        footer.append(&self.private_switch);
        let clear = button("Clear", "Clear history (Ctrl F10)");
        clear.set_css_classes(&["clear"]);
        clear.set_valign(gtk::Align::Center);
        self.on_click(&clear, |popup| popup.ask_to_clear(false));
        footer.append(&clear);
    }

    /// Finds the popup through the app, so that no widget keeps itself alive.
    fn with(&self, act: impl Fn(&Popup) + 'static) -> impl Fn() + 'static {
        let app = self.app.clone();
        move || {
            if let Some(app) = app.upgrade() {
                act(app.popup());
            }
        }
    }

    fn on_click(&self, button: &impl IsA<gtk::Button>, act: impl Fn(&Popup) + 'static) {
        let act = self.with(act);
        button.connect_clicked(move |_| act());
    }

    fn connect(&self) {
        let typed = self.with(|popup| {
            popup.state.moved.set(false);
            popup.state.items.set(PAGE);
            popup.leave_preview();
            popup.load(popup.first_choice());
        });
        self.search.text.connect_changed(move |_| typed());
        self.search.text.connect_preedit_changed(glib::clone!(
            #[strong(rename_to = state)]
            self.state,
            move |_, text| state.composing.set(!text.is_empty())
        ));
        for option in [&self.search.match_case, &self.search.regex] {
            self.on_click(option, |popup| popup.load(popup.first_choice()));
        }
        let turn_private = |popup: &Popup| popup.with_app(|app| app.toggle_private(false));
        self.on_click(&self.private, turn_private);
        self.on_click(&self.private_switch, turn_private);
        self.on_click(&self.message.undo, |popup| popup.with_app(App::undo));
        self.on_click(&self.question.cancel, Popup::cancel_clear);
        self.on_click(&self.question.yes, Popup::clear);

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
            #[strong(rename_to = app)]
            self.app,
            move |_, _, x, y| {
                if let Some(app) = app.upgrade()
                    && !app.popup().is_inside(x, y)
                {
                    app.popup().close();
                }
            }
        ));
        self.window.add_controller(outside);

        let leave = Rc::new(self.with(|popup| {
            if popup.is_open() && !popup.window.is_active() {
                popup.close();
            }
        }));
        self.window.connect_is_active_notify(move |window| {
            if !window.is_active() {
                let leave = leave.clone();
                glib::timeout_add_local_once(SHORTCUT_TIME, move || leave());
            }
        });
        self.window.connect_realize(|window| {
            if let Some(surface) = window.surface().and_downcast::<gdk_x11::X11Surface>() {
                surface.set_skip_taskbar_hint(true);
                surface.set_skip_pager_hint(true);
            }
        });
        let close = self.with(Popup::close);
        self.window.connect_close_request(move |_| {
            close();
            glib::Propagation::Stop
        });
    }

    fn can_undo(&self) -> bool {
        self.app.upgrade().is_some_and(|app| app.can_undo())
    }

    fn with_app(&self, act: impl FnOnce(&Rc<App>)) {
        if let Some(app) = self.app.upgrade() {
            act(&app);
        }
    }

    fn is_inside(&self, x: f64, y: f64) -> bool {
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        self.panel
            .compute_bounds(&self.window)
            .is_some_and(|panel| panel.contains_point(&point))
    }

    /// What the shortcut does.
    pub fn toggle(&self) {
        if self.window.is_visible() {
            self.hide();
        } else {
            self.open();
        }
    }

    pub fn open(&self) {
        // Closing has already prepared the list. This picks up later copies and the time.
        self.load(self.first_choice());
        self.window.present();
        self.search.text.grab_focus();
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
                glib::g_debug!("qlyro", "popup shown at {}", glib::monotonic_time());
                if let Some(id) = handler.take() {
                    clock.disconnect(id);
                }
            }
        ));
        handler.set(Some(id));
    }

    pub fn close(&self) {
        self.with_app(|app| app.forget_shortcut());
        self.hide();
    }

    fn hide(&self) {
        if self.is_open() {
            glib::g_debug!("qlyro", "popup hidden");
        }
        self.window.set_visible(false);
        self.state.choosing.set(false);
        self.state.items.set(PAGE);
        self.show_question(false);
        self.leave_preview();
        self.search.clear();
        self.load(Select::Newest);
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    pub fn list(&self) -> &List {
        &self.list
    }

    /// Shows changes that were made meanwhile.
    pub fn refresh(&self) {
        self.load(if self.is_open() {
            Select::Same
        } else {
            Select::Newest
        });
    }

    fn first_choice(&self) -> Select {
        if self.search.text.text().trim().is_empty() {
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
            query: self.search.text.text().into(),
            options: self.search.options(Scope::All),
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
        let (title, detail) = match &listing.content {
            Content::History { .. } => (
                "Copy something",
                "It shows up here right away: text, pictures and files.",
            ),
            Content::Results { .. } => ("Nothing found", "Try fewer letters or another word."),
            Content::Long { .. } | Content::BadPattern => (
                "This pattern is not complete",
                "Check its brackets and slashes.",
            ),
        };
        self.empty.0.set_label(title);
        self.empty.1.set_label(detail);
        self.private.set_visible(listing.settings.private);
        self.private_switch.set_active(listing.settings.private);
        self.list.show(rows, select);
        self.state.listing.replace(listing);
        self.show_page();
        if !self.window.is_realized() {
            // The first open is too slow unless this is done ahead of it.
            WidgetExt::realize(&self.window);
            self.window.preferred_size();
        }
    }

    fn show_page(&self) {
        let selected = self.list.selected();
        let listing = self.state.listing.borrow();
        let previewed = selected
            .as_ref()
            .filter(|_| self.state.previewing.get())
            .and_then(|entry| listing.item(entry.id));
        let page = match (previewed, &selected) {
            (Some(item), _) => {
                self.with_app(|app| self.preview.show(app, item, now_micros()));
                PREVIEW
            }
            (None, Some(_)) => LIST,
            (None, None) => EMPTY,
        };
        if page != PREVIEW {
            self.leave_preview();
        }
        self.pages.set_visible_child_name(page);
        self.hints.set_visible(selected.is_some());
        let hint = if page == PREVIEW { "Back" } else { "Preview" };
        self.space_hint.set_label(hint);
    }

    fn toggle_preview(&self) {
        self.state.previewing.set(!self.state.previewing.get());
        self.show_page();
    }

    fn leave_preview(&self) {
        self.state.previewing.set(false);
        self.preview.close();
    }

    pub fn act(&self, act: Act) {
        match act {
            Act::Copy(id) => self.copy(id, false),
            Act::Pin(id) => self.pin(id),
            Act::Delete(id) => self.with_app(|app| app.remove(id)),
            Act::Selected => self.state.moved.set(true),
            Act::Unread => {}
            Act::More => {
                if self.state.listing.borrow().more {
                    self.state.items.set(self.state.items.get() + PAGE);
                    self.state.listing.borrow_mut().more = false;
                    self.load(Select::Same);
                }
            }
        }
    }

    fn copy_selected(&self, plain: bool) {
        if let Some(entry) = self.list.selected() {
            self.copy(entry.id, plain);
        }
    }

    fn copy(&self, id: i64, plain: bool) {
        if self.state.choosing.replace(true) {
            return;
        }
        self.with_app(|app| {
            if !app.pastes_on_wayland() {
                self.close();
            }
            app.choose_item(id, plain);
        });
    }

    /// Returns false if the person holds a key such as Shift for too long. It would change the paste shortcut.
    pub async fn wait_for_keys(&self) -> bool {
        let seat = WidgetExt::display(&self.window).default_seat();
        let keyboard = seat.and_then(|seat| seat.keyboard());
        let start = Instant::now();
        while keyboard.as_ref().is_some_and(|keyboard| {
            let held = keyboard.modifier_state() & gtk::accelerator_get_default_mod_mask();
            !held.is_empty()
        }) {
            if start.elapsed() > MAX_HOLD {
                return false;
            }
            glib::timeout_future(LOOK_TIME).await;
        }
        true
    }

    fn pin(&self, id: i64) {
        let pinned = self.item(id).is_some_and(|item| item.pinned);
        self.with_app(|app| app.pin(id, !pinned));
    }

    fn item(&self, id: i64) -> Option<Item> {
        self.state.listing.borrow().item(id).cloned()
    }

    fn step(&self, by: i32) {
        self.state.moved.set(true);
        self.list.step(by);
        if self.state.previewing.get() {
            self.show_page();
        }
    }

    fn press(&self, key: gdk::Key, held: gdk::ModifierType) -> glib::Propagation {
        let proceed = glib::Propagation::Proceed;
        if self.state.composing.get() {
            return proceed;
        }
        if self.question.veil.is_visible() {
            if key == gdk::Key::Escape {
                self.cancel_clear();
                return glib::Propagation::Stop;
            }
            return proceed;
        }
        let ctrl = held.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = held.contains(gdk::ModifierType::SHIFT_MASK);
        let on_button = gtk::prelude::RootExt::focus(&self.window)
            .is_some_and(|widget| widget.is::<gtk::Button>());
        let previewing = self.state.previewing.get();
        let selected = self.list.selected();
        let query = self.search.text.text();
        // With a search text, these keys belong to it until the arrow keys choose an item.
        let for_item =
            selected.is_some() && (query.is_empty() || self.state.moved.get() || previewing);
        match key {
            gdk::Key::Escape if previewing => self.toggle_preview(),
            gdk::Key::Escape if query.is_empty() => self.close(),
            gdk::Key::Escape => self.search.text.set_text(""),
            gdk::Key::Down => self.step(1),
            gdk::Key::Up => self.step(-1),
            gdk::Key::Page_Down if previewing => self.preview.scroll(1.0),
            gdk::Key::Page_Up if previewing => self.preview.scroll(-1.0),
            gdk::Key::Page_Down => self.step(PAGE_STEP),
            gdk::Key::Page_Up => self.step(-PAGE_STEP),
            gdk::Key::Return | gdk::Key::KP_Enter if !on_button => self.copy_selected(shift),
            gdk::Key::space if for_item && !on_button && !ctrl => self.toggle_preview(),
            gdk::Key::Delete if for_item => {
                self.with_app(|app| app.remove(selected.expect("an item").id));
            }
            gdk::Key::p if ctrl => {
                if let Some(entry) = selected {
                    self.pin(entry.id);
                }
            }
            gdk::Key::z if ctrl && self.can_undo() => {
                self.with_app(App::undo);
            }
            _ => return proceed,
        }
        glib::Propagation::Stop
    }

    /// Shows a short message above the list.
    pub fn say(&self, text: &str, undo: bool) {
        self.message.show(text, undo);
    }

    pub fn stop_saying(&self) {
        self.message.hide();
    }

    /// With `only_question`, the popup leaves again after the answer.
    pub fn ask_to_clear(&self, only_question: bool) {
        self.state
            .only_question
            .set(only_question && !self.is_open());
        if !self.is_open() {
            self.open();
        }
        let detail = match self.state.listing.borrow().kept {
            0 => "Everything is removed.".into(),
            1 => "Everything except your pinned or tagged item is removed.".into(),
            kept => format!("Everything except your {kept} pinned and tagged items is removed."),
        };
        let (title, clear) = ("Clear your history?", "Clear history");
        self.question.set(title, &detail, clear, true);
        self.show_question(true);
    }

    fn show_question(&self, shown: bool) {
        self.question.veil.set_visible(shown);
        self.content.set_can_focus(!shown);
        if shown {
            self.question.yes.grab_focus();
        } else {
            self.search.text.grab_focus();
        }
    }

    fn cancel_clear(&self) {
        if self.state.only_question.get() {
            self.close();
        } else {
            self.show_question(false);
        }
    }

    fn clear(&self) {
        let only_question = self.state.only_question.get();
        self.show_question(false);
        self.search.text.set_text("");
        if only_question {
            self.close();
        }
        self.with_app(|app| app.clear(only_question));
    }
}

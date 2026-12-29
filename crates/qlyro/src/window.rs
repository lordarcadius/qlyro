//! The window with the whole history, the tags and the settings.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use qlyro_core::{Item, Kind, Scope, Tag, now_micros};

use crate::app::App;
use crate::list::{Act, List, Mouse, Select};
use crate::parts::{Message, Question, SearchField, button, icon_button, label};
use crate::preview::{Preview, grouped};
use crate::reader::{Content, Listing};
use crate::rows;
use crate::settings::SettingsPage;
use crate::sidebar::{Place, Sidebar, TagAct, name_field, popover};
use crate::updates::State as UpdateState;
use crate::writer::Writer;

const WIDTH: i32 = 980;
const HEIGHT: i32 = 640;
const LIST_WIDTH: i32 = 360;
const PAGE_STEP: i32 = 10;
/// Enough for a large window. The picture shrinks to the room that there is.
const PICTURE_ROOM: (u32, u32) = (1400, 1000);
const HISTORY: &str = "history";
const SETTINGS: &str = "settings";
const LIST: &str = "list";
const EMPTY: &str = "empty";

pub struct Window {
    app: Weak<App>,
    window: gtk::ApplicationWindow,
    /// Everything except the message and the question that can lie above it.
    content: gtk::Box,
    sidebar: Sidebar,
    pages: gtk::Stack,
    /// The search field and the list.
    items: gtk::Box,
    search: SearchField,
    lists: gtk::Stack,
    list: List,
    empty: (gtk::Label, gtk::Label),
    detail: gtk::Box,
    preview: Rc<Preview>,
    actions: Actions,
    settings: Rc<SettingsPage>,
    message: Message,
    question: Question,
    answer: RefCell<Option<async_channel::Sender<bool>>>,
    /// What had the focus before the question.
    asked_from: RefCell<Option<gtk::Widget>>,
    state: State,
}

/// The buttons above an item.
struct Actions {
    shown: gtk::Stack,
    copy: gtk::Button,
    edit: gtk::Button,
    tags: gtk::Button,
    pin: gtk::Button,
    delete: gtk::Button,
    save: gtk::Button,
    cancel: gtk::Button,
}

struct State {
    place: Cell<Place>,
    /// The number of the newest question to the reader. Answers to older ones are dropped.
    asked: Cell<u64>,
    /// Rows that came into view are being read.
    reading: Cell<bool>,
    /// The arrow keys were used since the last typed letter.
    moved: Cell<bool>,
    /// An input method is composing a word, so all keys belong to it.
    composing: Cell<bool>,
    listing: RefCell<Listing>,
    chosen: RefCell<Option<Item>>,
    editing: Cell<Option<i64>>,
}

impl Actions {
    fn new() -> Self {
        let copy = button("Copy", "Copy (Enter). Shift Enter copies as plain text");
        copy.add_css_class("main-action");
        let edit = icon_button("qlyro-edit-symbolic", "Edit (Ctrl E)");
        let tags = icon_button("qlyro-tag-symbolic", "Tags (Ctrl T)");
        let pin = icon_button("qlyro-pin-symbolic", "Pin (Ctrl P)");
        let delete = icon_button("qlyro-delete-symbolic", "Delete (Delete)");
        let save = button("Save", "Save (Ctrl S)");
        save.add_css_class("main-action");
        let cancel = button("Cancel", "Keep the text as it was (Esc)");
        for button in [&copy, &edit, &tags, &pin, &delete, &save, &cancel] {
            button.set_valign(gtk::Align::Center);
        }
        let usual = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        usual.append(&copy);
        usual.append(&gtk::Box::builder().hexpand(true).build());
        for button in [&edit, &tags, &pin, &delete] {
            usual.append(button);
        }
        let editing = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        editing.append(&save);
        editing.append(&cancel);
        let shown = gtk::Stack::builder().css_classes(["actions"]).build();
        shown.add_named(&usual, Some("usual"));
        shown.add_named(&editing, Some("editing"));
        Self {
            shown,
            copy,
            edit,
            tags,
            pin,
            delete,
            save,
            cancel,
        }
    }
}

impl Window {
    /// Shows nothing until `go`.
    pub fn new(gtk_app: &gtk::Application, app: &Rc<App>) -> Rc<Self> {
        let weak = Rc::downgrade(app);
        let search = SearchField::new("Search");
        let for_list = weak.clone();
        let act = Rc::new(move |act| {
            if let Some(window) = for_list.upgrade().and_then(|app| app.window()) {
                window.act(act);
            }
        });
        let list = List::new(weak.clone(), Mouse::Clicks, act);
        let empty = (label("", "title"), label("", "detail"));
        let nothing = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .spacing(6)
            .css_classes(["empty"])
            .build();
        for text in [&empty.0, &empty.1] {
            text.set_xalign(0.5);
            text.set_justify(gtk::Justification::Center);
            nothing.append(text);
        }
        let lists = gtk::Stack::builder().vexpand(true).build();
        lists.add_named(&list.widget, Some(LIST));
        lists.add_named(&nothing, Some(EMPTY));
        let items = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .width_request(LIST_WIDTH)
            .hexpand(false)
            .css_classes(["items"])
            .build();
        items.append(&search.widget);
        items.append(&lists);

        let preview = Preview::new(PICTURE_ROOM);
        preview.let_select();
        preview.widget.set_hexpand(true);
        let actions = Actions::new();
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        detail.set_hexpand(true);
        detail.append(&actions.shown);
        detail.append(&preview.widget);
        let history = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        history.append(&items);
        history.append(&detail);
        let settings = SettingsPage::new(app);
        let pages = gtk::Stack::builder().hexpand(true).build();
        pages.add_named(&history, Some(HISTORY));
        pages.add_named(&settings.widget, Some(SETTINGS));

        let for_sidebar = weak.clone();
        let sidebar = Sidebar::new(move |act| {
            if let Some(window) = for_sidebar.upgrade().and_then(|app| app.window()) {
                window.act_on_tag(act);
            }
        });
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.append(&sidebar.widget);
        content.append(&pages);
        let message = Message::new();
        let question = Question::new();
        let all = gtk::Overlay::builder()
            .child(&content)
            .css_classes(["main"])
            .build();
        all.add_overlay(&message.widget);
        all.add_overlay(&question.veil);
        let window = gtk::ApplicationWindow::builder()
            .application(gtk_app)
            .title("Qlyro")
            .icon_name(crate::ID)
            .default_width(WIDTH)
            .default_height(HEIGHT)
            .child(&all)
            .css_classes(["window"])
            .build();
        let window = Rc::new(Self {
            app: weak,
            window,
            content,
            sidebar,
            pages,
            items,
            search,
            lists,
            list,
            empty,
            detail,
            preview,
            actions,
            settings,
            message,
            question,
            answer: RefCell::default(),
            asked_from: RefCell::default(),
            state: State {
                place: Cell::new(Place::Items(Scope::All)),
                asked: Cell::default(),
                reading: Cell::default(),
                moved: Cell::default(),
                composing: Cell::default(),
                listing: RefCell::default(),
                chosen: RefCell::default(),
                editing: Cell::default(),
            },
        });
        window.connect();
        window.show_update(&app.updates().state());
        window
    }

    pub fn show_update(&self, state: &UpdateState) {
        let is_ready = matches!(state, UpdateState::Ready(_));
        self.sidebar.mark_settings(is_ready);
        self.settings.show_update(state);
    }

    /// Whether the person looks at the settings now.
    pub fn shows_settings(&self) -> bool {
        self.window.is_active() && self.state.place.get() == Place::Settings
    }

    /// On Wayland, GNOME brings only a window that appears anew to the front from the bar icon.
    pub fn present(&self) {
        if crate::on_wayland() && self.window.is_visible() && !self.window.is_active() {
            self.window.set_visible(false);
        }
        self.window.present();
    }

    pub fn list(&self) -> &List {
        &self.list
    }

    pub fn gtk(&self) -> &gtk::ApplicationWindow {
        &self.window
    }

    /// Finds the window through the app, so that no widget keeps itself alive.
    fn with(&self, act: impl Fn(&Rc<Window>) + 'static) -> impl Fn() + 'static {
        let app = self.app.clone();
        move || {
            if let Some(window) = app.upgrade().and_then(|app| app.window()) {
                act(&window);
            }
        }
    }

    fn on_click(&self, button: &impl IsA<gtk::Button>, act: impl Fn(&Rc<Window>) + 'static) {
        let act = self.with(act);
        button.connect_clicked(move |_| act());
    }

    fn connect(&self) {
        let typed = self.with(|window| {
            window.state.moved.set(false);
            window.load(Select::First);
        });
        self.search.text.connect_changed(move |_| typed());
        let composing = self.app.clone();
        self.search.text.connect_preedit_changed(move |_, text| {
            if let Some(window) = composing.upgrade().and_then(|app| app.window()) {
                window.state.composing.set(!text.is_empty());
            }
        });
        for option in [&self.search.match_case, &self.search.regex] {
            self.on_click(option, |window| window.load(Select::First));
        }
        self.on_click(&self.actions.copy, |window| window.copy_selected(false));
        self.on_click(&self.actions.edit, Window::edit);
        self.on_click(&self.actions.tags, Window::choose_tags);
        self.on_click(&self.actions.pin, Window::pin_selected);
        self.on_click(&self.actions.delete, Window::remove_selected);
        self.on_click(&self.actions.save, Window::save);
        self.on_click(&self.actions.cancel, |window| window.stop_editing());
        self.on_click(&self.message.undo, |window| window.with_app(App::undo));
        self.on_click(&self.question.cancel, |window| window.answer(false));
        self.on_click(&self.question.yes, |window| window.answer(true));
        let changed = self.with(|window| {
            if window.state.editing.get().is_some() {
                let empty = window.preview.edited().is_empty();
                window.actions.save.set_sensitive(!empty);
            }
        });
        self.preview.connect_changed(changed);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = self.app.clone();
        keys.connect_key_pressed(move |_, key, _, held| {
            match app.upgrade().and_then(|app| app.window()) {
                Some(window) => window.press(key, held),
                None => glib::Propagation::Proceed,
            }
        });
        self.window.add_controller(keys);
        let app = self.app.clone();
        self.window.connect_close_request(move |_| {
            let Some(app) = app.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match app.window().filter(|window| window.has_changes()) {
                Some(window) => {
                    window.ask_to_discard();
                    glib::Propagation::Stop
                }
                None => {
                    app.forget_window();
                    glib::Propagation::Proceed
                }
            }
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

    /// Leaves a text that is being changed alone.
    pub fn show_settings(self: &Rc<Self>) {
        if self.state.editing.get().is_none() {
            self.go(Place::Settings);
        }
    }

    pub fn go(self: &Rc<Self>, place: Place) {
        self.state.place.set(place);
        let history = place != Place::Settings;
        let page = if history { HISTORY } else { SETTINGS };
        self.pages.set_visible_child_name(page);
        self.state.moved.set(false);
        self.search.clear();
        self.load(Select::First);
        if history {
            self.search.text.grab_focus();
        } else {
            self.settings.focus();
        }
    }

    fn scope(&self) -> Scope {
        match self.state.place.get() {
            Place::Items(scope) => scope,
            Place::Settings => Scope::All,
        }
    }

    /// Shows changes that were made meanwhile.
    pub fn refresh(self: &Rc<Self>) {
        self.load(Select::Same);
    }

    fn load(self: &Rc<Self>, select: Select) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let number = self.state.asked.get() + 1;
        self.state.asked.set(number);
        let query = self.search.text.text().to_string();
        let options = self.search.options(self.scope());
        let view = self.list.in_view().filter(|_| select == Select::Same);
        let window = self.clone();
        glib::spawn_future_local(async move {
            let listing = app
                .reader
                .run(move |reader| reader.list_all(query, options, view))
                .await;
            if let Some(listing) = listing
                && window.state.asked.get() == number
            {
                window.show(listing, select);
            }
        });
    }

    fn show(self: &Rc<Self>, listing: Listing, select: Select) {
        let place = self.state.place.get();
        if let Place::Items(Scope::Tag(id)) = place
            && !listing.tags.iter().any(|tag| tag.id == id)
        {
            return self.go(Place::Items(Scope::All));
        }
        self.sidebar.show(&listing.tags, place);
        self.settings.show(&listing.settings);
        let (title, detail) = match (&listing.content, self.scope()) {
            (Content::Results { .. }, _) => ("Nothing found", "Try fewer letters or another word."),
            (Content::BadPattern, _) => (
                "This pattern is not complete",
                "Check its brackets and slashes.",
            ),
            (_, Scope::All) => ("Copy something", "It shows up here right away."),
            (_, Scope::Pinned) => ("Nothing pinned", "Choose an item and press Ctrl P."),
            (_, Scope::Tag(_)) => (
                "Nothing here yet",
                "Choose an item in All and press Ctrl T to give it this tag.",
            ),
        };
        self.empty.0.set_label(title);
        self.empty.1.set_label(detail);
        let rows = rows::build(&listing, now_micros());
        let page = if rows.is_empty() { EMPTY } else { LIST };
        self.lists.set_visible_child_name(page);
        self.state.listing.replace(listing);
        self.list.show(rows, select);
        self.show_detail();
    }

    fn show_detail(self: &Rc<Self>) {
        if self.state.editing.get().is_some() {
            return;
        }
        let entry = self.list.selected();
        self.detail.set_visible(entry.is_some());
        let Some(entry) = entry else {
            self.state.chosen.take();
            return self.preview.close();
        };
        let read = self.state.listing.borrow().item(entry.id).cloned();
        if let Some(item) = read {
            self.state.chosen.replace(Some(item));
        }
        let chosen = self.state.chosen.borrow();
        let Some(item) = chosen.as_ref().filter(|item| item.id == entry.id) else {
            return;
        };
        self.with_app(|app| self.preview.show(app, item, now_micros()));
        self.actions.edit.set_sensitive(item.kind == Kind::Text);
        let (icon, tip) = if item.pinned {
            ("qlyro-pinned-symbolic", "Unpin (Ctrl P)")
        } else {
            ("qlyro-pin-symbolic", "Pin (Ctrl P)")
        };
        self.actions
            .pin
            .set_child(Some(&gtk::Image::from_icon_name(icon)));
        self.actions.pin.set_tooltip_text(Some(tip));
        let class = if item.pinned { "pinned" } else { "" };
        self.actions.pin.set_css_classes(&[class]);
    }

    fn act(self: &Rc<Self>, act: Act) {
        match act {
            Act::Copy(id) => self.copy(id, false),
            Act::Pin(_) | Act::Delete(_) | Act::More => {}
            Act::Selected => {
                self.state.moved.set(true);
                self.show_detail();
            }
            Act::Unread => self.read_unread(),
        }
    }

    /// Reads the items that came into view, until all of them are there.
    fn read_unread(self: &Rc<Self>) {
        if self.state.reading.replace(true) {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let window = self.clone();
        glib::spawn_future_local(async move {
            let mut before = None;
            loop {
                // The list is still placing its rows now.
                glib::timeout_future(Duration::ZERO).await;
                let number = window.state.asked.get();
                let unread = window.list.unread();
                let ask = unread.map(|(first, last)| (number, first, last));
                let Some((_, first, last)) = ask.filter(|_| ask != before) else {
                    break;
                };
                before = ask;
                let scope = window.scope();
                let read = app
                    .reader
                    .run(move |reader| reader.between(scope, first, last));
                if let Some(read) = read.await
                    && window.state.asked.get() == number
                {
                    window.fill(read);
                }
            }
            window.state.reading.set(false);
        });
    }

    fn fill(self: &Rc<Self>, items: Vec<Item>) {
        let moments: Vec<i64> = items.iter().map(|item| item.copied).collect();
        let current = self.state.listing.borrow().current;
        self.list
            .fill(rows::long(&moments, &items, current, now_micros()));
        if let Content::Long { read, .. } = &mut self.state.listing.borrow_mut().content {
            read.extend(items);
        }
        self.show_detail();
    }

    fn copy_selected(self: &Rc<Self>, plain: bool) {
        if let Some(entry) = self.list.selected() {
            self.copy(entry.id, plain);
        }
    }

    fn copy(self: &Rc<Self>, id: i64, plain: bool) {
        let (Some(app), window) = (self.app.upgrade(), self.clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            let asked = now_micros();
            if app.copy_now(id, plain).await {
                app.move_to_top(id, asked);
                window.with_app(|app| app.say("Copied"));
            }
        });
    }

    fn pin_selected(self: &Rc<Self>) {
        if let Some(entry) = self.list.selected() {
            self.with_app(|app| app.pin(entry.id, !entry.pinned));
        }
    }

    fn remove_selected(self: &Rc<Self>) {
        if let Some(entry) = self.list.selected() {
            self.with_app(|app| app.remove(entry.id));
        }
    }

    /// Changes the history, and shows what became of it.
    fn change<T: Send + 'static>(
        self: &Rc<Self>,
        change: impl FnOnce(&mut Writer) -> anyhow::Result<T> + Send + 'static,
        then: impl FnOnce(&Rc<Window>, T) + 'static,
    ) {
        let (Some(app), window) = (self.app.upgrade(), self.clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            match app.writer.run(change).await {
                Some(answer) => then(&window, answer),
                None => app.say("This did not work. Please try again."),
            }
            app.look_for_changes();
        });
    }

    fn act_on_tag(self: &Rc<Self>, act: TagAct) {
        match act {
            TagAct::Go(place) => self.go(place),
            TagAct::New(name) => self.change(
                move |writer| Ok(writer.store.add_tag(&name)?),
                |window, id| window.go(Place::Items(Scope::Tag(id))),
            ),
            TagAct::Rename(id, name) => self.change(
                move |writer| Ok(writer.store.rename_tag(id, &name)?),
                |window, renamed| {
                    window.preview.forget();
                    if !renamed {
                        let text = "Another tag has this name already.";
                        window.with_app(|app| app.say(text));
                    }
                },
            ),
            TagAct::Delete(tag) => self.delete_tag(tag),
        }
    }

    fn delete_tag(self: &Rc<Self>, tag: Tag) {
        let (Some(app), window) = (self.app.upgrade(), self.clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            let without =
                move |writer: &mut Writer| Ok(writer.store.over_limits_without_tag(tag.id)?);
            let Some(over) = app.writer.run(without).await else {
                return app.say("This did not work. Please try again.");
            };
            let title = format!("Delete the tag “{}”?", tag.name);
            let detail = match (tag.items, over) {
                (0, _) => "No item has it.".into(),
                (_, 1) => "Its items count for your limits then. The oldest item no longer fits \
                           and is removed, which cannot be undone."
                    .into(),
                (_, 2..) => format!(
                    "Its items count for your limits then. The {} oldest items no longer fit \
                     and are removed, which cannot be undone.",
                    grouped(over)
                ),
                (1, _) => "Its item stays in the history, but a clear can remove it then.".into(),
                (count, _) => format!(
                    "Its {count} items stay in the history, but a clear can remove them then."
                ),
            };
            if window.ask(&title, &detail, "Delete tag", true).await {
                window.change(
                    move |writer| Ok(writer.store.delete_tag(tag.id)?),
                    |window, ()| window.preview.forget(),
                );
            }
        });
    }

    /// Shows the tags of the selected item, to switch them on and off.
    fn choose_tags(self: &Rc<Self>) {
        let (Some(app), Some(entry)) = (self.app.upgrade(), self.list.selected()) else {
            return;
        };
        let window = self.clone();
        glib::spawn_future_local(async move {
            let id = entry.id;
            let tags = app
                .reader
                .run(move |reader| Ok((reader.store.tags()?, reader.store.tags_of(id)?)));
            let Some((tags, own)) = tags.await else {
                return;
            };
            let content = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["names"])
                .build();
            let popover = popover(&window.actions.tags, &content);
            let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let has_tags = !tags.is_empty();
            for tag in tags {
                let choice = gtk::CheckButton::builder()
                    .label(&tag.name)
                    .active(own.contains(&tag.id))
                    .build();
                let set = window.with_value(move |window, on: bool| {
                    window.change(
                        move |writer| Ok(writer.store.set_tag(id, tag.id, on)?),
                        |window, ()| window.preview.forget(),
                    );
                });
                choice.connect_toggled(move |choice| set(choice.is_active()));
                list.append(&choice);
            }
            let scroll = gtk::ScrolledWindow::builder()
                .child(&list)
                .can_focus(has_tags)
                .focusable(false)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(260)
                .build();
            let add = window.with_value(move |window, name: String| {
                window.change(
                    move |writer| {
                        let tag = writer.store.add_tag(&name)?;
                        Ok(writer.store.set_tag(id, tag, true)?)
                    },
                    |window, ()| window.preview.forget(),
                );
            });
            let field = name_field(
                "New tag",
                glib::clone!(
                    #[weak]
                    popover,
                    move |name| {
                        popover.popdown();
                        add(name);
                    }
                ),
            );
            content.append(&scroll);
            content.append(&field);
            popover.popup();
            field.grab_focus();
        });
    }

    fn with_value<T: 'static>(
        &self,
        act: impl Fn(&Rc<Window>, T) + 'static,
    ) -> impl Fn(T) + 'static {
        let app = self.app.clone();
        move |value| {
            if let Some(window) = app.upgrade().and_then(|app| app.window()) {
                act(&window, value);
            }
        }
    }

    fn edit(self: &Rc<Self>) {
        let (Some(app), Some(entry)) = (self.app.upgrade(), self.list.selected()) else {
            return;
        };
        if self.state.editing.get().is_some() || !self.actions.edit.is_sensitive() {
            return;
        }
        let window = self.clone();
        glib::spawn_future_local(async move {
            let id = entry.id;
            let text = app.reader.run(move |reader| reader.editable(id)).await;
            let is_selected = window.list.selected().is_some_and(|entry| entry.id == id);
            if window.state.editing.get().is_some() || !is_selected {
                return;
            }
            match text.flatten() {
                Some(text) => window.start_editing(id, &text),
                None => app.say("This text is too long to edit here."),
            }
        });
    }

    fn start_editing(&self, id: i64, text: &str) {
        self.state.editing.set(Some(id));
        // First, because it takes the focus from the search field, which is switched off then.
        self.preview.edit(text);
        self.show_editing(true);
    }

    fn show_editing(&self, on: bool) {
        let page = if on { "editing" } else { "usual" };
        self.actions.shown.set_visible_child_name(page);
        for widget in [&self.items, &self.sidebar.widget] {
            widget.set_sensitive(!on);
        }
    }

    fn has_changes(&self) -> bool {
        self.state.editing.get().is_some() && self.preview.is_changed()
    }

    fn ask_to_discard(self: &Rc<Self>) {
        let window = self.clone();
        glib::spawn_future_local(async move {
            let detail = "The text you changed is not saved yet.";
            let title = "Close without saving?";
            if window.ask(title, detail, "Close", true).await {
                window.stop_editing();
                window.window.close();
            }
        });
    }

    fn stop_editing(self: &Rc<Self>) {
        self.state.editing.set(None);
        self.show_editing(false);
        self.search.text.grab_focus();
        self.preview.stop_editing();
        self.show_detail();
    }

    fn save(self: &Rc<Self>) {
        let Some(id) = self.state.editing.get() else {
            return;
        };
        let text = self.preview.edited();
        if text.is_empty() {
            return;
        }
        let new = text.clone();
        let save = move |writer: &mut Writer| {
            let saved = writer.store.edit(id, &new)?;
            Ok((saved, writer.store.current()? == Some(id)))
        };
        self.change(save, move |window, (saved, is_current)| {
            if !saved {
                let text = "This item was deleted meanwhile. Copy your text to keep it.";
                return window.with_app(|app| app.say(text));
            }
            // Letters typed during the save wait for the next one.
            if window.state.editing.get() == Some(id) && window.preview.edited() == text {
                window.stop_editing();
            }
            if is_current {
                window.with_app(|app| app.copy(id, false));
            }
        });
    }

    fn press(self: &Rc<Self>, key: gdk::Key, held: gdk::ModifierType) -> glib::Propagation {
        let (proceed, stop) = (glib::Propagation::Proceed, glib::Propagation::Stop);
        let ctrl = held.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = held.contains(gdk::ModifierType::SHIFT_MASK);
        if self.state.composing.get() {
            return proceed;
        }
        if self.question.veil.is_visible() {
            if key == gdk::Key::Escape {
                self.answer(false);
                return stop;
            }
            return proceed;
        }
        if self.state.editing.get().is_some() {
            match key {
                gdk::Key::Escape => self.stop_editing(),
                gdk::Key::s if ctrl => self.save(),
                _ => return proceed,
            }
            return stop;
        }
        let focus = gtk::prelude::RootExt::focus(&self.window);
        let in_popover = |widget: &gtk::Widget| {
            let popover = widget.ancestor(gtk::Popover::static_type());
            popover.is_some()
        };
        if focus.as_ref().is_some_and(in_popover) {
            return proceed;
        }
        if key == gdk::Key::f && ctrl {
            if self.state.place.get() == Place::Settings {
                self.go(Place::Items(Scope::All));
            }
            self.search.text.grab_focus();
            return stop;
        }
        if key == gdk::Key::z && ctrl && self.can_undo() {
            self.with_app(App::undo);
            return stop;
        }
        if self.state.place.get() == Place::Settings {
            return proceed;
        }
        let in_search = focus.is_none_or(|focus| focus == self.search.text);
        let query = self.search.text.text();
        // With a search text, these keys belong to it until the arrow keys choose an item.
        let for_item = in_search && (query.is_empty() || self.state.moved.get());
        match key {
            gdk::Key::Escape if !in_search => {
                self.search.text.grab_focus();
            }
            gdk::Key::Escape if query.is_empty() => self.window.close(),
            gdk::Key::Escape => self.search.text.set_text(""),
            gdk::Key::Down if in_search => self.step(1),
            gdk::Key::Up if in_search => self.step(-1),
            gdk::Key::Page_Down if in_search => self.step(PAGE_STEP),
            gdk::Key::Page_Up if in_search => self.step(-PAGE_STEP),
            gdk::Key::Home if for_item => self.step(i32::MIN),
            gdk::Key::End if for_item => self.step(i32::MAX),
            gdk::Key::Return | gdk::Key::KP_Enter if in_search => self.copy_selected(shift),
            gdk::Key::Delete if for_item => self.remove_selected(),
            gdk::Key::p if ctrl => self.pin_selected(),
            gdk::Key::e if ctrl => self.edit(),
            gdk::Key::t if ctrl => self.choose_tags(),
            _ => return proceed,
        }
        stop
    }

    fn step(self: &Rc<Self>, by: i32) {
        self.state.moved.set(true);
        self.list.step(by);
        self.show_detail();
    }

    pub fn say(&self, text: &str, undo: bool) {
        self.message.show(text, undo);
    }

    pub fn stop_saying(&self) {
        self.message.hide();
    }

    /// Asks a question above everything else, and waits for the answer.
    pub async fn ask(&self, title: &str, detail: &str, yes: &str, removes: bool) -> bool {
        let (sender, answer) = async_channel::bounded(1);
        // A question that was still open counts as answered with no.
        self.answer.replace(Some(sender));
        self.question.set(title, detail, yes, removes);
        if !self.question.veil.is_visible() {
            let focus = gtk::prelude::RootExt::focus(&self.window);
            self.asked_from.replace(focus);
        }
        self.question.veil.set_visible(true);
        self.question.yes.grab_focus();
        self.content.set_can_focus(false);
        answer.recv().await.unwrap_or(false)
    }

    fn answer(&self, yes: bool) {
        self.content.set_can_focus(true);
        if let Some(widget) = self.asked_from.take() {
            widget.grab_focus();
        }
        self.question.veil.set_visible(false);
        if let Some(answer) = self.answer.take() {
            let _ = answer.try_send(yes);
        }
    }
}

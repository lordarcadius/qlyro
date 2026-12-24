//! Widgets that both the popup and the window use.

use gtk::glib;
use gtk::prelude::*;
use qlyro_core::{Scope, SearchOptions, Theme};

pub fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .css_classes([class])
        .build()
}

pub fn button(text: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(text)
        .tooltip_text(tip)
        .focus_on_click(false)
        .build()
}

/// Makes a widget with a name for screen readers, which the widget does not show itself.
/// The Rust binding for GTK 4.6 cannot set that name, but a UI description can.
pub fn named<T: IsA<glib::Object>>(name: &str) -> T {
    let (class, name) = (T::static_type().name(), glib::markup_escape_text(name));
    let description = format!(
        "<interface><object class='{class}' id='widget'>\
         <accessibility><property name='label'>{name}</property></accessibility>\
         </object></interface>"
    );
    let builder = gtk::Builder::from_string(&description);
    builder.object("widget").expect("the description has it")
}

pub fn icon_button(icon: &str, tip: &str) -> gtk::Button {
    let button: gtk::Button = named(tip);
    button.set_child(Some(&gtk::Image::from_icon_name(icon)));
    button.set_tooltip_text(Some(tip));
    button.set_focus_on_click(false);
    button
}

pub fn text_field(name: &str) -> gtk::Text {
    let field: gtk::Text = named(name);
    // Without it, screen readers do not see the field at all.
    field.set_property("accessible-role", gtk::AccessibleRole::TextBox);
    field
}

pub fn toggle(tip: &str) -> gtk::ToggleButton {
    let button: gtk::ToggleButton = named(tip);
    button.set_tooltip_text(Some(tip));
    button.set_focus_on_click(false);
    button.set_valign(gtk::Align::Center);
    button
}

/// A line with a text at its start and something to use at its end.
pub fn row(text: &impl IsA<gtk::Widget>, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::builder().css_classes(["row"]).spacing(16).build();
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    end.set_valign(gtk::Align::Center);
    row.append(text);
    row.append(end);
    row
}

pub fn switch(name: &str, on: bool) -> gtk::Switch {
    let switch: gtk::Switch = named(name);
    switch.set_active(on);
    switch
}

/// A line with a switch and its name.
pub fn switch_row(name: &str, on: bool) -> (gtk::Box, gtk::Switch) {
    let switch = switch(name, on);
    (row(&label(name, "name"), &switch), switch)
}

/// One of a few values, shown side by side.
pub struct Choice<T> {
    pub widget: gtk::Box,
    buttons: Vec<(T, gtk::ToggleButton)>,
}

pub type ThemeChoice = Choice<Theme>;

impl<T: Copy + PartialEq + 'static> Choice<T> {
    /// `chosen` runs when the person clicks another value.
    pub fn from(values: &[(T, &str)], chosen: impl Fn(T) + Clone + 'static) -> Self {
        let widget = gtk::Box::builder().css_classes(["choice"]).build();
        let mut group: Option<gtk::ToggleButton> = None;
        let buttons = values.iter().map(|&(value, name)| {
            let button = gtk::ToggleButton::with_label(name);
            button.set_group(group.as_ref());
            group.get_or_insert(button.clone());
            let chosen = chosen.clone();
            button.connect_clicked(move |_| chosen(value));
            widget.append(&button);
            (value, button)
        });
        Self {
            buttons: buttons.collect(),
            widget,
        }
    }

    /// Without a value that fits, none is shown as chosen.
    pub fn set(&self, value: T) {
        for (own, button) in &self.buttons {
            button.set_active(*own == value);
        }
    }
}

impl ThemeChoice {
    pub fn new(chosen: impl Fn(Theme) + Clone + 'static) -> Self {
        let themes = [
            (Theme::System, "System"),
            (Theme::Light, "Light"),
            (Theme::Dark, "Dark"),
        ];
        let choice = Self::from(&themes, chosen);
        choice.set(Theme::System);
        choice
    }

    pub fn get(&self) -> Theme {
        let active = |(_, button): &&(Theme, gtk::ToggleButton)| button.is_active();
        self.buttons
            .iter()
            .find(active)
            .map_or(Theme::System, |(theme, _)| *theme)
    }
}

/// The search text with its two options, which show only next to a text.
pub struct SearchField {
    pub widget: gtk::Box,
    pub text: gtk::Text,
    pub match_case: gtk::ToggleButton,
    pub regex: gtk::ToggleButton,
}

impl SearchField {
    pub fn new(hint: &str) -> Self {
        let text = text_field(hint);
        text.set_placeholder_text(Some(hint));
        text.set_hexpand(true);
        let match_case = toggle("Match case");
        match_case.set_label("Aa");
        let regex = toggle("Regular expression");
        regex.set_label(".*");
        let options = gtk::Box::builder().spacing(2).visible(false).build();
        options.append(&match_case);
        options.append(&regex);
        let widget = gtk::Box::builder()
            .css_classes(["search"])
            .spacing(12)
            .build();
        let icon = gtk::Image::from_icon_name("qlyro-search-symbolic");
        icon.set_pixel_size(20);
        widget.append(&icon);
        widget.append(&text);
        widget.append(&options);
        text.connect_changed(glib::clone!(
            #[weak]
            options,
            move |text| options.set_visible(!text.text().is_empty())
        ));
        Self {
            widget,
            text,
            match_case,
            regex,
        }
    }

    pub fn options(&self, scope: Scope) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.match_case.is_active(),
            regex: self.regex.is_active(),
            scope,
        }
    }

    pub fn clear(&self) {
        self.match_case.set_active(false);
        self.regex.set_active(false);
        self.text.set_text("");
    }
}

/// A short message above the content.
pub struct Message {
    pub widget: gtk::Box,
    text: gtk::Label,
    pub undo: gtk::Button,
}

impl Message {
    pub fn new() -> Self {
        let widget = gtk::Box::builder()
            .css_classes(["message"])
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(62)
            .visible(false)
            .build();
        let text = gtk::Label::new(None);
        let undo = button("Undo", "Undo (Ctrl Z)");
        widget.append(&text);
        widget.append(&undo);
        Self { widget, text, undo }
    }

    pub fn show(&self, text: &str, undo: bool) {
        self.text.set_label(text);
        self.undo.set_visible(undo);
        self.widget.set_visible(true);
    }

    pub fn hide(&self) {
        self.widget.set_visible(false);
    }

    pub fn offers_undo(&self) -> bool {
        self.widget.is_visible() && self.undo.get_visible()
    }
}

/// A question that lies over the content until it is answered.
pub struct Question {
    pub veil: gtk::Box,
    title: gtk::Label,
    detail: gtk::Label,
    pub cancel: gtk::Button,
    pub yes: gtk::Button,
}

impl Question {
    pub fn new() -> Self {
        let title = label("", "title");
        let detail = label("", "detail");
        let cancel = gtk::Button::with_label("Cancel");
        let yes = gtk::Button::new();
        let buttons = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::End)
            .css_classes(["buttons"])
            .build();
        buttons.append(&cancel);
        buttons.append(&yes);
        let dialog = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .css_classes(["question"])
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        dialog.append(&title);
        dialog.append(&detail);
        dialog.append(&buttons);
        let veil = gtk::Box::builder()
            .css_classes(["veil"])
            .visible(false)
            .build();
        veil.append(&dialog);
        Self {
            veil,
            title,
            detail,
            cancel,
            yes,
        }
    }

    /// Fills in the words. `yes` names what happens, and `removes` tells that it takes something away.
    pub fn set(&self, title: &str, detail: &str, yes: &str, removes: bool) {
        self.title.set_label(title);
        self.detail.set_label(detail);
        self.yes.set_label(yes);
        let class = if removes { "danger" } else { "good" };
        self.yes.set_css_classes(&[class]);
    }
}

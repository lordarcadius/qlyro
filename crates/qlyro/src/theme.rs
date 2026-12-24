use std::cell::Cell;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use qlyro_core::Theme;

const DESKTOP: &str = "org.gnome.desktop.interface";
const SCHEME: &str = "color-scheme";

/// Loads the colours that the person or the desktop chose.
pub struct Colours {
    styles: gtk::CssProvider,
    desktop: Option<gio::Settings>,
    chosen: Cell<Theme>,
    dark: Cell<Option<bool>>,
}

impl Colours {
    pub fn load() -> std::rc::Rc<Self> {
        let styles = gtk::CssProvider::new();
        let shapes = gtk::CssProvider::new();
        shapes.load_from_resource("/app/qlyro/style.css");
        if let Some(display) = gdk::Display::default() {
            let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
            for part in [&styles, &shapes] {
                gtk::style_context_add_provider_for_display(&display, part, priority);
            }
        }
        // Asking for a setting that is not installed would end the app.
        let desktop = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(DESKTOP, true))
            .filter(|schema| schema.has_key(SCHEME))
            .map(|_| gio::Settings::new(DESKTOP));
        let colours = std::rc::Rc::new(Self {
            styles,
            desktop,
            chosen: Cell::default(),
            dark: Cell::default(),
        });
        colours.apply();
        if let Some(desktop) = &colours.desktop {
            desktop.connect_changed(
                Some(SCHEME),
                glib::clone!(
                    #[weak]
                    colours,
                    move |_, _| colours.apply()
                ),
            );
        }
        colours
    }

    pub fn choose(&self, theme: Theme) {
        if self.chosen.replace(theme) != theme {
            self.apply();
        }
    }

    fn apply(&self) {
        let dark = match self.chosen.get() {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => self
                .desktop
                .as_ref()
                .is_some_and(|desktop| desktop.string(SCHEME) == "prefer-dark"),
        };
        if self.dark.replace(Some(dark)) == Some(dark) {
            return;
        }
        let file = if dark { "dark.css" } else { "light.css" };
        self.styles
            .load_from_resource(&format!("/app/qlyro/{file}"));
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(dark);
        }
    }
}

//! Pasting on Wayland: keeps the helper running, and knows whether its shortcut fits the keyboard layout.

use std::rc::Rc;

use anyhow::Result;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use qlyro_windows::Paster;

use crate::shortcuts::is_installed;
use crate::worker::Worker;

const SOURCES: &str = "org.gnome.desktop.input-sources";
/// GNOME gives the first layouts to apps in groups of this size, together with a Latin one.
const GROUP: usize = 3;
/// The key for `v` on most keyboards, which is the only letter that the helper has.
const USUAL_KEY: u32 = 55;

/// Without the helper it does nothing. The reason is in the log.
#[derive(Clone)]
pub struct WaylandPaste(Rc<Worker<Option<Paster>>>);

impl WaylandPaste {
    pub fn start() -> Result<Self> {
        let paster = || {
            let started = Paster::start();
            Ok(started
                .inspect_err(|error| eprintln!("qlyro: cannot paste: {error:#}"))
                .ok())
        };
        Ok(Self(Rc::new(Worker::start("paste", paster)?)))
    }

    /// Runs after the popup closed.
    pub async fn paste(&self) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        if !fits(&places_of_v(&display), layout_in_use()) {
            return glib::g_debug!("qlyro", "pasted: no, `v` is at another place");
        }
        // The app behind the popup has the keyboard after this.
        display.sync();
        let paste = |paster: &mut Option<Paster>| paster.as_mut().map(Paster::paste).transpose();
        if let Some(Some(program)) = self.0.run(paste).await {
            glib::g_debug!("qlyro", "pasted: yes, into {program:?}");
        }
    }
}

/// Each key that types `v`: the key, the layout, and how many of Shift and AltGr it needs.
fn places_of_v(display: &gdk::Display) -> Vec<(u32, i32, i32)> {
    let places = display.map_keyval(gdk::Key::v).unwrap_or_default();
    let places = places.iter();
    places
        .map(|place| (place.keycode(), place.group(), place.level()))
        .collect()
}

/// A layout without `v`, such as a Russian one, leaves the shortcut to another layout.
fn fits(places: &[(u32, i32, i32)], layout: i32) -> bool {
    let alone = || places.iter().filter(|(_, _, level)| *level == 0);
    let mut here = alone().filter(|(_, group, _)| *group == layout).peekable();
    if here.peek().is_some() {
        here.any(|(key, _, _)| *key == USUAL_KEY)
    } else {
        alone().any(|(key, _, _)| *key == USUAL_KEY)
    }
}

/// GNOME keeps the layouts in the order of their last use. No key event tells this when the person uses only the mouse.
fn layout_in_use() -> i32 {
    if !is_installed(SOURCES) {
        return 0;
    }
    let settings = gio::Settings::new(SOURCES);
    let read = |key| settings.value(key).get::<Vec<(String, String)>>();
    let (all, used) = (read("sources"), read("mru-sources"));
    let (all, used) = (all.unwrap_or_default(), used.unwrap_or_default());
    let place = used
        .first()
        .and_then(|used| all.iter().position(|one| one == used));
    (place.unwrap_or(0) % GROUP) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_if_the_usual_key_types_v() {
        let (us, dvorak) = ((USUAL_KEY, 0, 0), (60, 1, 0));
        assert!(fits(&[us], 0));
        assert!(fits(&[us, dvorak], 0));
        assert!(!fits(&[us, dvorak], 1));
        // The second layout is a Cyrillic one, or types `v` only with AltGr.
        assert!(fits(&[us], 1));
        assert!(fits(&[us, (60, 1, 2)], 1));
        assert!(!fits(&[], 0));
    }
}

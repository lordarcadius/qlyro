//! Global shortcuts, kept as custom shortcuts in GNOME's settings.

use std::collections::BTreeSet;

use gtk::gio;
use gtk::prelude::*;

const MEDIA_KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const CUSTOM: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
const LIST: &str = "custom-keybindings";
const FOLDER: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/";
const SHELL_KEYS: &str = "org.gnome.shell.keybindings";
/// Ubuntu opens the notifications with Super V and with Super M.
const NOTIFICATIONS: &str = "toggle-message-tray";
const GNOME_KEYS: [&str; 4] = [
    SHELL_KEYS,
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.mutter.keybindings",
    MEDIA_KEYS,
];

pub struct Shortcut {
    /// The word after `qlyro`.
    pub command: &'static str,
    pub name: &'static str,
    keys: &'static str,
}

pub const OPEN: Shortcut = Shortcut {
    command: "open",
    name: "Open the popup",
    keys: "<Super>v",
};
pub const OTHERS: [Shortcut; 4] = [
    Shortcut {
        command: "previous",
        name: "Previous item",
        keys: "<Control>F11",
    },
    Shortcut {
        command: "next",
        name: "Next item",
        keys: "<Control>F12",
    },
    Shortcut {
        command: "clear",
        name: "Clear history",
        keys: "<Control>F10",
    },
    Shortcut {
        command: "private",
        name: "Private mode",
        keys: "<Control>F8",
    },
];

/// Who has a shortcut already.
#[derive(Debug, PartialEq, Eq)]
pub enum Owner {
    /// GNOME's notifications, which can give it away.
    Notifications,
    Other(String),
}

impl Shortcut {
    fn path(&self) -> String {
        format!("{FOLDER}qlyro-{}/", self.command)
    }

    /// The keys that the person set, or the usual ones.
    pub fn keys(&self) -> String {
        let set = is_installed(CUSTOM)
            .then(|| gio::Settings::with_path(CUSTOM, &self.path()).string("binding"));
        match set {
            Some(keys) if !keys.is_empty() => keys.into(),
            _ => self.keys.into(),
        }
    }
}

/// Adds the shortcut next to the person's own ones. Returns false without GNOME's settings.
pub fn save(shortcut: &Shortcut, keys: &str, program: &str) -> bool {
    if !is_installed(MEDIA_KEYS) || !is_installed(CUSTOM) {
        return false;
    }
    let settings = gio::Settings::new(MEDIA_KEYS);
    let mut paths: Vec<String> = settings
        .strv(LIST)
        .iter()
        .map(|path| path.to_string())
        .collect();
    let path = shortcut.path();
    let one = gio::Settings::with_path(CUSTOM, &path);
    let command = format!("{program} {}", shortcut.command);
    let name = format!("Qlyro: {}", shortcut.name.to_lowercase());
    for (key, value) in [("name", &*name), ("command", &*command), ("binding", keys)] {
        if one.set_string(key, value).is_err() {
            return false;
        }
    }
    let mut saved = true;
    if !paths.contains(&path) {
        paths.push(path);
        saved = settings.set_strv(LIST, paths).is_ok();
    }
    gio::Settings::sync();
    saved
}

/// Removes Qlyro's shortcuts, and gives the notifications the keys back that it took and nobody else has.
pub fn remove_all(taken: &[String]) {
    if is_installed(MEDIA_KEYS) && is_installed(CUSTOM) {
        let settings = gio::Settings::new(MEDIA_KEYS);
        let paths = settings.strv(LIST);
        let own: Vec<String> = std::iter::once(&OPEN)
            .chain(&OTHERS)
            .map(Shortcut::path)
            .collect();
        let others = paths.iter().map(|path| path.to_string());
        set_or_reset(
            &settings,
            LIST,
            others.filter(|path| !own.contains(path)).collect(),
        );
        for path in own {
            let one = gio::Settings::with_path(CUSTOM, &path);
            for key in ["name", "command", "binding"] {
                one.reset(key);
            }
        }
    }
    if is_installed(SHELL_KEYS) {
        let settings = gio::Settings::new(SHELL_KEYS);
        let free = taken.iter().filter(|keys| owner(keys, &OPEN).is_none());
        let mut keys: Vec<String> = free.cloned().collect();
        keys.extend(
            settings
                .strv(NOTIFICATIONS)
                .iter()
                .map(|one| one.to_string()),
        );
        set_or_reset(&settings, NOTIFICATIONS, keys);
    }
    gio::Settings::sync();
}

fn set_or_reset(settings: &gio::Settings, key: &str, values: Vec<String>) {
    if settings.default_value(key).and_then(|value| value.get()) == Some(values.clone()) {
        settings.reset(key);
    } else {
        let _ = settings.set_strv(key, values);
    }
}

/// Who else has these keys than `shortcut`.
pub fn owner(keys: &str, shortcut: &Shortcut) -> Option<Owner> {
    let own = std::iter::once(&OPEN).chain(&OTHERS);
    let mut others = own.filter(|other| other.command != shortcut.command);
    if let Some(other) = others.find(|other| same(&other.keys(), keys)) {
        return Some(Owner::Other(other.name.into()));
    }
    for schema in GNOME_KEYS.into_iter().filter(|schema| is_installed(schema)) {
        let settings = gio::Settings::new(schema);
        let known = settings.settings_schema()?;
        for key in known.list_keys() {
            let value = settings.value(&key);
            let taken = value
                .get::<Vec<String>>()
                .is_some_and(|all| all.iter().any(|one| same(one, keys)));
            if !taken || key == LIST {
                continue;
            }
            if schema == SHELL_KEYS && key == NOTIFICATIONS {
                return Some(Owner::Notifications);
            }
            let name = known.key(&key).summary();
            return Some(Owner::Other(name.unwrap_or(key).into()));
        }
    }
    if !is_installed(CUSTOM) {
        return None;
    }
    let paths = gio::Settings::new(MEDIA_KEYS).strv(LIST);
    paths
        .iter()
        .filter(|path| !path.starts_with(&format!("{FOLDER}qlyro-")))
        .map(|path| gio::Settings::with_path(CUSTOM, path))
        .find(|one| same(&one.string("binding"), keys))
        .map(|one| Owner::Other(one.string("name").into()))
}

pub fn take_from_notifications(keys: &str) {
    let settings = gio::Settings::new(SHELL_KEYS);
    let _ = settings.set_strv(NOTIFICATIONS, notification_keys_without(keys));
    gio::Settings::sync();
}

pub fn notification_keys_without(keys: &str) -> Vec<String> {
    let all = gio::Settings::new(SHELL_KEYS).strv(NOTIFICATIONS);
    let left = all.iter().filter(|one| !same(one, keys));
    left.map(|one| one.to_string()).collect()
}

/// What to tell the person while the extension with the same usual shortcuts is on.
pub const BOTH_REACT: &str = "Clipboard Indicator is on and uses some of the same keys.\n\
     Turn it off in the Extensions app, or both will react.";

pub fn clipboard_indicator_is_on() -> bool {
    const SHELL: &str = "org.gnome.shell";
    is_installed(SHELL) && {
        let shell = gio::Settings::new(SHELL);
        let extensions = shell.strv("enabled-extensions");
        let mut names = extensions.iter();
        !shell.boolean("disable-user-extensions")
            && names.any(|name| name.starts_with("clipboard-indicator@"))
    }
}

/// Asking for settings that are not installed would end the app.
pub fn is_installed(schema: &str) -> bool {
    gio::SettingsSchemaSource::default().is_some_and(|all| all.lookup(schema, true).is_some())
}

fn same(one: &str, other: &str) -> bool {
    parts(one) == parts(other)
}

/// Splits `<Control><Shift>F1` into its modifiers and its key.
fn parts(keys: &str) -> (BTreeSet<String>, String) {
    let mut held = BTreeSet::new();
    let mut rest = keys.trim();
    while let Some((name, after)) = rest.strip_prefix('<').and_then(|rest| rest.split_once('>')) {
        let name = name.to_lowercase();
        held.insert(match name.as_str() {
            "primary" | "ctrl" | "ctl" => "control".into(),
            _ => name,
        });
        rest = after;
    }
    (held, rest.to_lowercase())
}

/// The names of the keys, as they are printed on a keyboard.
pub fn key_names(keys: &str) -> Vec<String> {
    let (held, key) = parts(keys);
    let order = ["super", "control", "alt", "shift"];
    let mut names: Vec<String> = order
        .into_iter()
        .filter(|name| held.contains(*name))
        .map(|name| match name {
            "control" => "Ctrl".into(),
            name => capital(name),
        })
        .collect();
    names.push(capital(&key));
    names
}

fn capital(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().map(|letter| letter.to_uppercase());
    first.into_iter().flatten().chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_shortcuts_however_they_are_written() {
        for (one, other) in [
            ("<Super>v", "<Super>V"),
            ("<Primary>F11", "<Control>f11"),
            ("<Shift><Ctrl>a", "<Control><Shift>a"),
        ] {
            assert!(same(one, other), "{one} {other}");
        }
        for (one, other) in [("<Super>v", "<Super>m"), ("v", "<Super>v"), ("", "a")] {
            assert!(!same(one, other), "{one} {other}");
        }
    }

    #[test]
    fn names_the_keys() {
        assert_eq!(key_names("<Super>v"), ["Super", "V"]);
        assert_eq!(key_names("<Shift><Primary>F11"), ["Ctrl", "Shift", "F11"]);
    }
}

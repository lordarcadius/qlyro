//! The icon in the top bar and its menu.

use anyhow::Result;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem};
use ksni::{MenuItem, OfflineReason, Tray};
use qlyro_core::Item;

use crate::rows::{Look, line};

pub const RECENT: usize = 8;
const LABEL_CHARS: usize = 48;

/// What the person chose in the menu.
#[derive(Clone, Copy, Debug)]
pub enum Choice {
    Open,
    Copy(i64),
    Private,
    Clear,
    Settings,
}

#[derive(Default)]
pub struct Shown {
    pub pinned: Vec<Entry>,
    pub recent: Vec<Entry>,
    pub current: Option<i64>,
    pub private: bool,
}

pub struct Entry {
    id: i64,
    label: String,
    pub picture: bool,
    /// The thumbnail, as a PNG file.
    pub icon: Vec<u8>,
}

impl Entry {
    pub fn new(item: &Item) -> Self {
        let picture = Look::of(item) == Look::Picture;
        let mut label = line(item);
        if picture && !item.text.is_empty() {
            label = format!("Picture, {label}");
        }
        if let Some((end, _)) = label.char_indices().nth(LABEL_CHARS) {
            label.truncate(end);
            label = format!("{}…", label.trim_end());
        }
        Self {
            id: item.id,
            label: with_plain_underscores(&label),
            picture,
            icon: Vec::new(),
        }
    }

    pub fn id(&self) -> i64 {
        self.id
    }
}

/// The menu takes one underscore away, the first one with another character after it.
fn with_plain_underscores(label: &str) -> String {
    let mut letters = label.char_indices().peekable();
    while let Some((at, letter)) = letters.next() {
        if letter == '_' && letters.peek().is_some_and(|&(_, next)| next != '_') {
            return format!("{}_{}", &label[..at], &label[at..]);
        }
    }
    label.into()
}

pub struct Bar(Handle<Icon>);

struct Icon {
    shown: Shown,
    choices: async_channel::Sender<Choice>,
}

impl Bar {
    pub fn start(choices: async_channel::Sender<Choice>) -> Result<Self> {
        let icon = Icon {
            shown: Shown::default(),
            choices,
        };
        // At login the app can start before the bar does.
        Ok(Self(icon.assume_sni_available(true).spawn()?))
    }

    pub fn show(&self, shown: Shown) {
        self.0.update(|icon| icon.shown = shown);
    }
}

impl Icon {
    fn choose(&self, choice: Choice) {
        let _ = self.choices.try_send(choice);
    }

    fn group(&self, entries: &[Entry], pinned: bool) -> MenuItem<Self> {
        let ids: Vec<i64> = entries.iter().map(Entry::id).collect();
        let current = ids.iter().position(|&id| Some(id) == self.shown.current);
        let options = entries.iter().map(|entry| RadioItem {
            label: entry.label.clone(),
            icon_name: if pinned {
                "qlyro-pinned-symbolic".into()
            } else {
                String::new()
            },
            icon_data: entry.icon.clone(),
            ..RadioItem::default()
        });
        RadioGroup {
            selected: current.unwrap_or(usize::MAX),
            select: Box::new(move |icon: &mut Self, at| icon.choose(Choice::Copy(ids[at]))),
            options: options.collect(),
        }
        .into()
    }
}

fn item(label: &str, choice: Choice) -> MenuItem<Icon> {
    StandardItem {
        label: label.into(),
        activate: Box::new(move |icon: &mut Icon| icon.choose(choice)),
        ..StandardItem::default()
    }
    .into()
}

impl Tray for Icon {
    fn id(&self) -> String {
        "qlyro".into()
    }

    fn title(&self) -> String {
        "Qlyro".into()
    }

    fn icon_name(&self) -> String {
        if self.shown.private {
            "qlyro-private-symbolic".into()
        } else {
            "qlyro-symbolic".into()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut menu = vec![item("Open Qlyro", Choice::Open)];
        for (entries, pinned) in [(&self.shown.pinned, true), (&self.shown.recent, false)] {
            if !entries.is_empty() {
                menu.push(MenuItem::Separator);
                menu.push(self.group(entries, pinned));
            }
        }
        menu.push(MenuItem::Separator);
        menu.push(
            CheckmarkItem {
                label: "Private mode".into(),
                checked: self.shown.private,
                activate: Box::new(|icon: &mut Self| icon.choose(Choice::Private)),
                ..CheckmarkItem::default()
            }
            .into(),
        );
        menu.push(item("Clear history", Choice::Clear));
        menu.push(item("Settings", Choice::Settings));
        menu
    }

    fn watcher_offline(&self, _: OfflineReason) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use qlyro_core::Kind;

    use super::*;

    /// What GNOME's bar does with a label.
    fn shown_by_gnome(label: &str) -> String {
        let letters: Vec<char> = label.chars().collect();
        let taken = (1..letters.len()).find(|&at| letters[at - 1] == '_' && letters[at] != '_');
        let keep = |at: &usize| taken.is_none_or(|taken| *at != taken - 1);
        (0..letters.len())
            .filter(keep)
            .map(|at| letters[at])
            .collect()
    }

    #[test]
    fn labels_keep_their_underscores() {
        for label in [
            "", "_", "a", "_a", "a_b_c", "a__b", "__a_b", "a_", "a__", "é_é",
        ] {
            assert_eq!(shown_by_gnome(&with_plain_underscores(label)), label);
        }
    }

    #[test]
    fn labels_are_short_and_name_pictures() {
        let label = |kind, text: &str| {
            let item = Item {
                id: 1,
                kind,
                copied: 1,
                size: 1,
                text: text.into(),
                pinned: false,
                formatted: false,
            };
            Entry::new(&item).label
        };
        assert_eq!(label(Kind::Image, "640 × 480"), "Picture, 640 × 480");
        assert_eq!(label(Kind::Image, ""), "Picture");
        assert_eq!(label(Kind::Text, "a\nb"), "a b");
        let long = label(Kind::Text, &"é".repeat(60));
        assert_eq!(long, format!("{}…", "é".repeat(LABEL_CHARS)));
    }
}

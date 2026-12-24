//! Turns history items into the rows of the list.

use gtk::glib;
use qlyro_core::{Hit, Item, Kind};

use crate::reader::{Content, Listing};

/// More would never fit in one line.
const LINE_CHARS: usize = 300;
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Text,
    Rich,
    Link,
    Files,
    Picture,
}

impl Look {
    pub fn of(item: &Item) -> Self {
        match item.kind {
            Kind::Image => Look::Picture,
            Kind::Files => Look::Files,
            Kind::Text if is_link(&item.text) => Look::Link,
            Kind::Text if item.formatted => Look::Rich,
            Kind::Text => Look::Text,
        }
    }

    pub fn style(self) -> &'static str {
        match self {
            Look::Text => "text",
            Look::Rich => "rich",
            Look::Link => "link",
            Look::Files => "files",
            Look::Picture => "picture",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Look::Text => "Text",
            Look::Rich => "Formatted text",
            Look::Link => "Link",
            Look::Files => "Files",
            Look::Picture => "Picture",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub copied: i64,
    pub look: Look,
    pub text: String,
    pub time: String,
    /// It is on the clipboard.
    pub now: bool,
    pub pinned: bool,
    pub first: bool,
    pub last: bool,
    /// It belongs to the block of pinned items.
    pub in_block: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Heading {
        text: String,
        pinned: bool,
    },
    Item(Box<Entry>),
    /// An item of a long history that is read when it comes into view, with the moment of its copy.
    Unread(i64),
}

impl Row {
    pub fn id(&self) -> Option<i64> {
        match self {
            Row::Heading { .. } | Row::Unread(_) => None,
            Row::Item(entry) => Some(entry.id),
        }
    }

    /// When the item of this row was copied, which no other item shares.
    pub fn copied(&self) -> Option<i64> {
        match self {
            Row::Heading { .. } => None,
            Row::Item(entry) => Some(entry.copied),
            Row::Unread(copied) => Some(*copied),
        }
    }

    /// Whether both show the same item or heading, even if its details changed.
    pub fn is_same(&self, other: &Row) -> bool {
        match (self.copied(), other.copied()) {
            (None, None) => self == other,
            (one, other) => one == other,
        }
    }
}

fn entry(item: &Item, current: Option<i64>, time: String) -> Entry {
    let is_now = current == Some(item.id);
    Entry {
        id: item.id,
        copied: item.copied,
        look: Look::of(item),
        text: line(item),
        time: if is_now { "now".into() } else { time },
        now: is_now,
        pinned: item.pinned,
        first: false,
        last: false,
        in_block: false,
    }
}

/// The rows of a history that is too long to read at once.
pub fn long(moments: &[i64], read: &[Item], current: Option<i64>, now: i64) -> Vec<Row> {
    let mut read: Vec<&Item> = read.iter().collect();
    read.sort_unstable_by_key(|item| std::cmp::Reverse(item.copied));
    read.dedup_by_key(|item| item.copied);
    let mut read = read.into_iter().peekable();
    let rows = moments.iter().map(|&copied| {
        while read.next_if(|item| item.copied > copied).is_some() {}
        match read.next_if(|item| item.copied == copied) {
            Some(item) => Row::Item(Box::new(entry(item, current, when(copied, now)))),
            None => Row::Unread(copied),
        }
    });
    rows.collect()
}

pub fn build(listing: &Listing, now: i64) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut add = |heading: String, block: bool, items: Vec<&Item>| {
        if items.is_empty() {
            return;
        }
        rows.push(Row::Heading {
            text: heading,
            pinned: block,
        });
        let last = items.len() - 1;
        rows.extend(items.iter().enumerate().map(|(place, item)| {
            let time = if block {
                String::new()
            } else {
                when(item.copied, now)
            };
            Row::Item(Box::new(Entry {
                first: place == 0,
                last: place == last,
                in_block: block,
                ..entry(item, listing.current, time)
            }))
        }));
    };
    match &listing.content {
        Content::History { pinned, recent } => {
            add("Pinned".into(), true, pinned.iter().collect());
            add("Recent".into(), false, recent.iter().collect());
        }
        Content::Results { query, hits, full } => {
            let part = |near: bool| -> Vec<&Item> {
                let fits = |hit: &&Hit| hit.near == near;
                hits.iter().filter(fits).map(|hit| &hit.item).collect()
            };
            let (exact, near) = (part(false), part(true));
            let close = if exact.is_empty() {
                format!("No exact match. Close to “{}”:", query.trim())
            } else {
                format!("Close to “{}”", query.trim())
            };
            let count = match exact.len() {
                1 => "1 result".into(),
                count if *full => format!("First {count} results"),
                count => format!("{count} results"),
            };
            add(count, false, exact);
            add(close, false, near);
        }
        Content::Long { moments, read } => return long(moments, read, listing.current, now),
        Content::BadPattern => {}
    }
    rows
}

/// The text of an item in one line.
pub fn line(item: &Item) -> String {
    if item.kind == Kind::Files {
        let mut paths = item.text.lines().filter(|path| !path.is_empty());
        let first = paths.next().unwrap_or_default();
        let name = first.trim_end_matches('/').rsplit('/').next();
        let name = name.filter(|name| !name.is_empty()).unwrap_or(first);
        return match paths.count() {
            0 => name.into(),
            more => format!("{name} and {more} more"),
        };
    }
    let mut line = String::new();
    for word in item.text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    match line.char_indices().nth(LINE_CHARS) {
        Some((end, _)) => line.truncate(end),
        None if line.is_empty() && item.kind == Kind::Image => line = "Picture".into(),
        None if line.is_empty() => line = "Only spaces".into(),
        None => {}
    }
    line
}

fn is_link(text: &str) -> bool {
    let text = text.trim();
    let starts = |with: &str| {
        let start = text.get(..with.len());
        text.len() > with.len() && start.is_some_and(|start| start.eq_ignore_ascii_case(with))
    };
    (starts("https://") || starts("http://") || starts("www."))
        && !text.contains(char::is_whitespace)
}

pub fn copied_when(copied: i64, now: i64) -> String {
    let recent = now - copied < DAY * 1_000_000;
    let (before, after) = if recent { ("", " ago") } else { ("on ", "") };
    format!("Copied {before}{}{after}", when(copied, now))
}

/// Both times are in microseconds since 1970.
fn when(copied: i64, now: i64) -> String {
    let (copied, now) = (copied / 1_000_000, now / 1_000_000);
    let ago = now - copied;
    if ago < HOUR {
        return format!("{} min", (ago / MINUTE).max(1));
    }
    if ago < DAY {
        return format!("{} h", ago / HOUR);
    }
    let local = glib::DateTime::from_unix_local;
    let (Ok(copied), Ok(now)) = (local(copied), local(now)) else {
        return String::new();
    };
    let pattern = if ago < 7 * DAY {
        "%a"
    } else if copied.year() == now.year() {
        "%-d %b"
    } else {
        "%-d %b %Y"
    };
    copied.format(pattern).map(Into::into).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, kind: Kind, text: &str) -> Item {
        Item {
            id,
            kind,
            copied: id,
            size: 1,
            text: text.into(),
            pinned: false,
            formatted: false,
        }
    }

    fn headings(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .filter_map(|row| match row {
                Row::Heading { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn found(hits: &[(i64, bool)]) -> Listing {
        let hits = hits.iter().map(|&(id, near)| Hit {
            item: item(id, Kind::Text, "a"),
            near,
        });
        Listing {
            content: Content::Results {
                query: "clip ".into(),
                hits: hits.collect(),
                full: false,
            },
            ..Listing::default()
        }
    }

    #[test]
    fn puts_pinned_items_in_a_block_above_the_recent_ones() {
        let listing = Listing {
            content: Content::History {
                pinned: vec![item(1, Kind::Text, "a"), item(2, Kind::Text, "b")],
                recent: vec![item(3, Kind::Text, "c")],
            },
            current: Some(3),
            ..Listing::default()
        };
        let rows = build(&listing, 4);
        assert_eq!(headings(&rows), ["Pinned", "Recent"]);
        let entries: Vec<&Entry> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Item(entry) => Some(&**entry),
                _ => None,
            })
            .collect();
        let places = entries.iter().map(|e| (e.in_block, e.first, e.last));
        let expected = [
            (true, true, false),
            (true, false, true),
            (false, true, true),
        ];
        assert_eq!(places.collect::<Vec<_>>(), expected);
        let times: Vec<&str> = entries.iter().map(|e| e.time.as_str()).collect();
        assert_eq!(times, ["", "", "now"]);
    }

    #[test]
    fn a_long_history_shows_the_items_that_were_read() {
        let items = [2, 4, 9].map(|id| item(id, Kind::Text, "a"));
        let rows = long(&[5, 4, 3, 2, 1], &items, Some(4), 9);
        let ids: Vec<_> = rows.iter().map(Row::id).collect();
        assert_eq!(ids, [None, Some(4), None, Some(2), None]);
        let copied: Vec<_> = rows.iter().filter_map(Row::copied).collect();
        assert_eq!(copied, [5, 4, 3, 2, 1]);
        assert!(rows[1].is_same(&Row::Unread(4)));
        assert!(!rows[1].is_same(&rows[3]));
    }

    #[test]
    fn says_when_results_are_only_close() {
        assert_eq!(headings(&build(&found(&[(1, false)]), 0)), ["1 result"]);
        assert_eq!(
            headings(&build(&found(&[(1, true)]), 0)),
            ["No exact match. Close to “clip”:"]
        );
        assert_eq!(
            headings(&build(&found(&[(1, false), (2, false), (3, true)]), 0)),
            ["2 results", "Close to “clip”"]
        );
        assert!(build(&found(&[]), 0).is_empty());
    }

    #[test]
    fn shows_an_item_in_one_line() {
        let show = |kind, text: &str| line(&item(1, kind, text));
        assert_eq!(show(Kind::Text, "  a\n\tb  c\n"), "a b c");
        assert_eq!(show(Kind::Text, " \n"), "Only spaces");
        assert_eq!(show(Kind::Text, &"é".repeat(400)), "é".repeat(300));
        assert_eq!(show(Kind::Files, "/home/a/b c.pdf"), "b c.pdf");
        assert_eq!(show(Kind::Files, "/x/one\n/two\n/three"), "one and 2 more");
        assert_eq!(show(Kind::Files, "/x/folder/"), "folder");
        assert_eq!(show(Kind::Files, "/"), "/");
        assert_eq!(show(Kind::Image, ""), "Picture");
    }

    #[test]
    fn knows_a_link_from_text() {
        let look = |text| Look::of(&item(1, Kind::Text, text));
        for link in ["https://a.b/c", " HTTP://a \n", "www.example.com"] {
            assert_eq!(look(link), Look::Link, "{link}");
        }
        for text in ["https://", "see https://a.b", "https://a b", "wwwé", "éé"] {
            assert_eq!(look(text), Look::Text, "{text}");
        }
    }

    #[test]
    fn tells_the_time_since_the_copy() {
        let now = 1_766_500_000;
        let ago = |seconds: i64| when((now - seconds) * 1_000_000, now * 1_000_000);
        assert_eq!(ago(-5), "1 min");
        assert_eq!(ago(59), "1 min");
        assert_eq!(ago(9 * MINUTE + 59), "9 min");
        assert_eq!(ago(HOUR), "1 h");
        assert_eq!(ago(DAY - 1), "23 h");
        assert_eq!(
            ago(2 * DAY).chars().filter(|c| c.is_ascii_digit()).count(),
            0
        );
        assert!(ago(400 * DAY).ends_with("2024"));
        assert_eq!(copied_when(0, 61_000_000), "Copied 1 min ago");
        assert!(copied_when(0, now * 1_000_000).starts_with("Copied on "));
    }
}

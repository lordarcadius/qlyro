use std::cell::OnceCell;
use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use regex::bytes::RegexBuilder;
use rusqlite::{Connection, OptionalExtension};

use crate::store::{Item, NOT_REMOVED, Scope, connect};
use crate::words::{self, Words};

/// The index holds groups of three characters, so it cannot find anything shorter.
const MIN_INDEXED_CHARS: usize = 3;
/// Reading through a memory map avoids copying every page during a scan.
const MAPPED_BYTES: i64 = 1 << 30;

#[derive(Clone, Copy, Debug, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub regex: bool,
    pub scope: Scope,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub item: Item,
    /// The item holds words near the search, not the search itself.
    pub near: bool,
}

#[derive(Debug)]
pub enum SearchError {
    BadRegex(String),
    Database(rusqlite::Error),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SearchError::BadRegex(reason) => write!(f, "invalid regex: {reason}"),
            SearchError::Database(error) => write!(f, "history database: {error}"),
        }
    }
}

impl std::error::Error for SearchError {}

impl From<rusqlite::Error> for SearchError {
    fn from(error: rusqlite::Error) -> Self {
        SearchError::Database(error)
    }
}

impl From<regex::Error> for SearchError {
    fn from(error: regex::Error) -> Self {
        SearchError::BadRegex(error.to_string())
    }
}

type Result<T> = std::result::Result<T, SearchError>;

/// Searches a history that `Store::open` has created.
pub struct Search {
    db: Connection,
    words: Words,
}

impl Search {
    pub fn open(path: &Path) -> Result<Self> {
        let db = connect(path)?;
        db.execute_batch(&format!("PRAGMA mmap_size = {MAPPED_BYTES}"))?;
        let mut search = Self {
            db,
            words: Words::default(),
        };
        search.load_new_words()?;
        Ok(search)
    }

    /// Finds items in this order, newest first in each group:
    /// - the whole search text
    /// - all its words, in any order, unless regex search is on
    /// - words near the mistyped ones, unless case or regex search is on
    ///
    /// Spaces around the search text count only in case-sensitive and regex search.
    pub fn find(&mut self, query: &str, options: SearchOptions, limit: usize) -> Result<Vec<Hit>> {
        let query = if options.regex || options.case_sensitive {
            query
        } else {
            query.trim()
        };
        let parts: Vec<&str> = query.split_whitespace().collect();
        let mut hits = Hits::new(limit);
        if options.scope != Scope::All {
            hits.scope = Some(self.moments_in(options.scope)?);
        }
        if options.regex || query.chars().count() < MIN_INDEXED_CHARS {
            let pattern = if options.regex {
                query.into()
            } else {
                regex::escape(query)
            };
            let pattern = RegexBuilder::new(&pattern)
                .case_insensitive(!options.case_sensitive)
                .multi_line(true)
                .build()?;
            self.scan(
                |_, text| {
                    Ok(if pattern.is_match(text) {
                        Match::Whole
                    } else {
                        Match::None
                    })
                },
                &mut hits,
            )?;
        } else if options.case_sensitive {
            self.scan(
                |_, text| {
                    let text = std::str::from_utf8(text).unwrap_or_default();
                    Ok(if text.contains(query) {
                        Match::Whole
                    } else if parts.iter().all(|part| text.contains(part)) {
                        Match::Words
                    } else {
                        Match::None
                    })
                },
                &mut hits,
            )?;
        } else {
            self.lookup(&quote(query), false, &mut hits)?;
            if parts.len() > 1 && !hits.full() {
                self.find_all_words(&parts, &mut hits)?;
            }
            if !hits.full() {
                self.refresh_words()?;
                self.find_near_words(query, &mut hits)?;
            }
        }
        Ok(hits.list)
    }

    /// When the items of `scope` were copied, from new to old. Reading each item of a common word
    /// to find out would take too long.
    fn moments_in(&self, scope: Scope) -> Result<Vec<i64>> {
        let sql = format!(
            "SELECT copied FROM items WHERE {} ORDER BY copied DESC",
            scope.rule()
        );
        let mut query = self.db.prepare(&sql)?;
        let moments = query.query_map([], |row| row.get(0))?;
        Ok(moments.collect::<rusqlite::Result<_>>()?)
    }

    /// Reads every item in the scope, newest first, until enough of them hold the whole search text.
    fn scan(&self, matches: impl Fn(i64, &[u8]) -> Result<Match>, hits: &mut Hits) -> Result<()> {
        let mut query = self
            .db
            .prepare_cached("SELECT copied, text FROM items ORDER BY copied DESC")?;
        let mut rows = query.query([])?;
        let mut with_all_words = Vec::new();
        while !hits.full() {
            let Some(row) = rows.next()? else { break };
            if !hits.is_in_scope(row.get(0)?) {
                continue;
            }
            match matches(row.get(0)?, row.get_ref(1)?.as_bytes().unwrap_or_default())? {
                Match::Whole => hits.add(self.item(row.get(0)?)?, false),
                Match::Words if with_all_words.len() < hits.limit => {
                    // Read now, because the item can be gone once the scan ends.
                    with_all_words.extend(self.item(row.get(0)?)?);
                }
                _ => {}
            }
        }
        for item in with_all_words {
            if !hits.full() {
                hits.add(Some(item), false);
            }
        }
        Ok(())
    }

    fn lookup(&self, expression: &str, near: bool, hits: &mut Hits) -> Result<()> {
        let mut query = self.db.prepare_cached(
            "SELECT rowid FROM item_text WHERE item_text MATCH ?1 ORDER BY rowid DESC",
        )?;
        let mut rows = query.query([expression])?;
        while !hits.full() {
            let Some(row) = rows.next()? else { break };
            let copied = row.get(0)?;
            if hits.is_in_scope(copied) {
                hits.add(self.item(copied)?, near);
            }
        }
        Ok(())
    }

    /// Returns `None` for an item whose removal can still be undone.
    fn item(&self, copied: i64) -> Result<Option<Item>> {
        let columns = Item::columns();
        let sql = format!("SELECT {columns} FROM items WHERE copied = ?1 AND {NOT_REMOVED}");
        let mut query = self.db.prepare_cached(&sql)?;
        Ok(query.query_row([copied], Item::from_row).optional()?)
    }

    fn find_all_words(&self, parts: &[&str], hits: &mut Hits) -> Result<()> {
        let (long, short): (Vec<&str>, Vec<&str>) = parts
            .iter()
            .partition(|part| part.chars().count() >= MIN_INDEXED_CHARS);
        if long.is_empty() {
            return Ok(());
        }
        let expression = long
            .iter()
            .map(|p| quote(p))
            .collect::<Vec<_>>()
            .join(" AND ");
        if short.is_empty() {
            return self.lookup(&expression, false, hits);
        }
        let short = short
            .iter()
            .map(|part| ignoring_case(&regex::escape(part)).build())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // Listing the items with a common long word is slow, so it waits for the first short match.
        let with_long = OnceCell::new();
        self.scan(
            |copied, text| {
                if !short.iter().all(|part| part.is_match(text)) {
                    return Ok(Match::None);
                }
                if with_long.get().is_none() {
                    with_long.set(self.rows_with(&expression)?).ok();
                }
                let found = with_long
                    .get()
                    .is_some_and(|rows| rows.binary_search(&copied).is_ok());
                Ok(if found { Match::Whole } else { Match::None })
            },
            hits,
        )
    }

    /// The rows that match, from old to new.
    fn rows_with(&self, expression: &str) -> Result<Vec<i64>> {
        let rows = self
            .db
            .prepare_cached("SELECT rowid FROM item_text WHERE item_text MATCH ?1 ORDER BY rowid")?
            .query_map([expression], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    fn find_near_words(&self, query: &str, hits: &mut Hits) -> Result<()> {
        let wanted: Vec<String> = words::split(query)
            .filter(|word| word.chars().count() >= MIN_INDEXED_CHARS)
            .collect();
        let still_typing = query.ends_with(|c: char| c.is_alphanumeric());
        let mut any_mistyped = false;
        let groups: Vec<String> = wanted
            .iter()
            .enumerate()
            .map(|(i, word)| {
                let unfinished = still_typing && i + 1 == wanted.len();
                let mut choices = self.words.near(word, unfinished);
                choices.retain(|choice| !choice.contains(word));
                any_mistyped |= !choices.is_empty();
                choices.push(word);
                let choices: Vec<_> = choices.iter().map(|choice| quote(choice)).collect();
                format!("({})", choices.join(" OR "))
            })
            .collect();
        if !any_mistyped {
            return Ok(());
        }
        self.lookup(&groups.join(" AND "), true, hits)
    }

    fn refresh_words(&mut self) -> Result<()> {
        self.load_new_words()?;
        let count: i64 = self
            .db
            .prepare_cached("SELECT count(*) FROM words")?
            .query_row([], |r| r.get(0))?;
        // Ids are never used again, so a different count means that words were removed.
        if count as usize != self.words.count() {
            self.words = Words::default();
            self.load_new_words()?;
        }
        Ok(())
    }

    fn load_new_words(&mut self) -> Result<()> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, word FROM words WHERE id > ?1 ORDER BY id")?;
        let mut rows = query.query([self.words.last_id])?;
        while let Some(row) = rows.next()? {
            self.words.add(row.get(0)?, row.get(1)?);
        }
        Ok(())
    }
}

/// How an item fits the search during a scan.
enum Match {
    Whole,
    Words,
    None,
}

struct Hits {
    limit: usize,
    /// When the items that may be found were copied, from new to old. `None` allows all.
    scope: Option<Vec<i64>>,
    seen: HashSet<i64>,
    list: Vec<Hit>,
}

impl Hits {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            scope: None,
            seen: HashSet::new(),
            list: Vec::new(),
        }
    }

    fn full(&self) -> bool {
        self.list.len() >= self.limit
    }

    fn is_in_scope(&self, copied: i64) -> bool {
        let newest_first = |moments: &Vec<i64>| {
            let place = moments.binary_search_by(|moment| copied.cmp(moment));
            place.is_ok()
        };
        self.scope.as_ref().is_none_or(newest_first)
    }

    fn add(&mut self, item: Option<Item>, near: bool) {
        if let Some(item) = item.filter(|item| self.seen.insert(item.id)) {
            self.list.push(Hit { item, near });
        }
    }
}

fn ignoring_case(pattern: &str) -> RegexBuilder {
    let mut builder = RegexBuilder::new(pattern);
    builder.case_insensitive(true);
    builder
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, Format, Settings, Store, TEXT};

    struct History {
        dir: tempfile::TempDir,
        store: Store,
        copied: i64,
    }

    impl History {
        fn new(texts: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open(&dir.path().join("history.db")).unwrap();
            let mut history = Self {
                dir,
                store,
                copied: 0,
            };
            texts.iter().for_each(|text| history.copy(text));
            history
        }

        fn copy(&mut self, text: &str) {
            self.copied += 1;
            let format = Format {
                name: TEXT.into(),
                data: text.into(),
            };
            let clip = Clip::new(vec![format]).unwrap();
            self.store.save(clip, self.copied).unwrap();
        }

        fn search(&self) -> Search {
            Search::open(&self.dir.path().join("history.db")).unwrap()
        }

        fn find(&self, query: &str) -> Vec<(String, bool)> {
            self.find_with(query, SearchOptions::default())
        }

        fn find_with(&self, query: &str, options: SearchOptions) -> Vec<(String, bool)> {
            let hits = self.search().find(query, options, 50).unwrap();
            hits.into_iter().map(|h| (h.item.text, h.near)).collect()
        }
    }

    fn exact(texts: &[&str]) -> Vec<(String, bool)> {
        texts.iter().map(|t| (t.to_string(), false)).collect()
    }

    fn near(texts: &[&str]) -> Vec<(String, bool)> {
        texts.iter().map(|t| (t.to_string(), true)).collect()
    }

    #[test]
    fn finds_text_anywhere_newest_first() {
        let history = History::new(&["My Clipboard", "other", "clipboards.txt"]);
        assert_eq!(
            history.find("CLIPBOARD"),
            exact(&["clipboards.txt", "My Clipboard"])
        );
        assert_eq!(history.find("pboa").len(), 2);
        assert!(history.find("zzzzzz").is_empty());
    }

    #[test]
    fn short_and_empty_searches_work() {
        let history = History::new(&["ab", "xaBx", "zz"]);
        assert_eq!(history.find("ab"), exact(&["xaBx", "ab"]));
        assert_eq!(history.find(""), exact(&["zz", "xaBx", "ab"]));
    }

    #[test]
    fn finds_symbols_as_plain_text() {
        let history = History::new(&["say \"hi\" (now)*", "a.b", "axb", "50% OR 60%"]);
        assert_eq!(history.find("\"hi\" ("), exact(&["say \"hi\" (now)*"]));
        assert_eq!(history.find("a."), exact(&["a.b"]));
        assert_eq!(history.find("% OR 6"), exact(&["50% OR 60%"]));
    }

    #[test]
    fn finds_all_words_in_any_order_after_the_whole_text() {
        let history = History::new(&["red big car", "car of big size", "a big car"]);
        let found = history.find("big car");
        assert_eq!(
            found,
            exact(&["a big car", "red big car", "car of big size"])
        );
        assert_eq!(history.find("size of"), exact(&["car of big size"]));
    }

    #[test]
    fn finds_near_words_for_each_kind_of_mistake() {
        let history = History::new(&["clipboard manager", "unrelated note"]);
        for query in [
            "clipbaord",
            "clipbord",
            "clippboard",
            "clipboerd",
            "manger",
            "clipbaord manger",
            "manager clipbaord",
            "clipbao",
        ] {
            assert_eq!(history.find(query), near(&["clipboard manager"]), "{query}");
        }
    }

    #[test]
    fn exact_results_come_before_near_ones() {
        let history = History::new(&["receive", "recieve", "deceive"]);
        let mut found = history.find("receive");
        assert_eq!(found.remove(0), ("receive".into(), false));
        assert!(found.iter().all(|(_, near)| *near));
    }

    #[test]
    fn finds_hindi_text() {
        let history = History::new(&["मेरा भारत महान", "नमस्ते दुनिया"]);
        assert_eq!(history.find("भारत"), exact(&["मेरा भारत महान"]));
        assert_eq!(history.find("नमसते"), near(&["नमस्ते दुनिया"]));
    }

    #[test]
    fn case_sensitive_search_is_exact_only() {
        let history = History::new(&["Token", "token", "tokem", "TO"]);
        let options = SearchOptions {
            case_sensitive: true,
            ..Default::default()
        };
        assert_eq!(history.find_with("Token", options), exact(&["Token"]));
        assert_eq!(history.find_with("TO", options), exact(&["TO"]));

        let history = History::new(&["Red Car", "Car Red", "car Red", "the Red Car"]);
        assert_eq!(
            history.find_with("Red Car", options),
            exact(&["the Red Car", "Red Car", "Car Red"])
        );
    }

    #[test]
    fn regex_search_reports_a_bad_pattern() {
        let history = History::new(&["order 123", "order abc", "line\norder 9"]);
        let options = SearchOptions {
            regex: true,
            ..Default::default()
        };
        assert_eq!(
            history.find_with(r"^ORDER \d+$", options),
            exact(&["line\norder 9", "order 123"])
        );
        let error = history.search().find("(", options, 50).unwrap_err();
        assert!(matches!(error, SearchError::BadRegex(_)));
    }

    #[test]
    fn an_open_search_sees_new_and_removed_items() {
        let mut history = History::new(&["first"]);
        let mut search = history.search();
        history.copy("keyboard");
        let mut find = |query: &str| search.find(query, SearchOptions::default(), 50).unwrap();
        assert_eq!(find("keybaord").len(), 1);
        history.store.clear().unwrap();
        assert!(find("keybaord").is_empty());
        history.copy("notebook");
        assert_eq!(find("notebok").len(), 1);
    }

    #[test]
    fn finds_pinned_items_after_a_clear_but_no_removed_ones() {
        let mut history = History::new(&["pinned address", "removed address", "address"]);
        history.store.set_pinned(1, true).unwrap();
        history.store.remove(2).unwrap();
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let both = exact(&["address", "pinned address"]);
        assert_eq!(history.find("address"), both);
        assert_eq!(history.find("ad"), both);
        assert_eq!(history.find_with("address", options), both);
        history.store.clear().unwrap();
        assert_eq!(history.find("address"), exact(&["pinned address"]));
        assert_eq!(history.find("adress"), near(&["pinned address"]));
    }

    #[test]
    fn searches_only_inside_a_tag_or_the_pinned_items() {
        let texts = [
            "red car",
            "blue car",
            "green car",
            "red cat",
            "a b",
            "car red",
        ];
        let mut history = History::new(&texts);
        let tag = history.store.add_tag("Work").unwrap();
        for id in [1, 2, 4, 5, 6] {
            history.store.set_tag(id, tag, true).unwrap();
        }
        history.store.remove(6).unwrap();
        history.store.set_pinned(3, true).unwrap();
        let find = |query: &str, scope, case_sensitive, regex| {
            let options = SearchOptions {
                case_sensitive,
                regex,
                scope,
            };
            let hits = history.find_with(query, options);
            hits.into_iter().map(|(text, _)| text).collect::<Vec<_>>()
        };
        let work = Scope::Tag(tag);
        assert_eq!(find("car", work, false, false), ["blue car", "red car"]);
        assert_eq!(find("car red", work, false, false), ["red car"]);
        assert_eq!(find("blu car", work, false, false), ["blue car"]);
        assert_eq!(find("bleu", work, false, false), ["blue car"]);
        assert_eq!(find("green", work, false, false), [""; 0]);
        assert_eq!(find("b", work, false, false), ["a b", "blue car"]);
        assert_eq!(find("car", work, true, false), ["blue car", "red car"]);
        assert_eq!(find("^red", work, false, true), ["red cat", "red car"]);
        assert_eq!(find("car", Scope::Pinned, false, false), ["green car"]);
        assert_eq!(find("", Scope::Pinned, false, false), ["green car"]);
        assert_eq!(find("car", Scope::Tag(99), false, false), [""; 0]);
    }

    #[test]
    fn stops_at_the_limit() {
        let history = History::new(&["item 1", "item 2", "item 3"]);
        let hits = history.search().find("item", SearchOptions::default(), 2);
        assert_eq!(hits.unwrap().len(), 2);
    }

    #[test]
    fn an_open_search_forgets_words_of_removed_items() {
        let mut history = History::new(&["reciept", "receipts"]);
        let mut search = history.search();
        let mut find = |query| {
            let hits = search.find(query, SearchOptions::default(), 50).unwrap();
            hits.into_iter().map(|h| h.item.text).collect::<Vec<_>>()
        };
        assert_eq!(find("reciept"), ["reciept"]);
        let settings = Settings {
            max_items: 1,
            ..Settings::default()
        };
        history.store.save_settings(&settings).unwrap();
        history.copy("receipts");
        assert_eq!(find("reciept"), ["receipts"]);
    }

    #[test]
    fn spaces_count_in_regex_and_case_sensitive_search() {
        let history = History::new(&["a cat", "cats"]);
        let regex = SearchOptions {
            regex: true,
            ..SearchOptions::default()
        };
        assert_eq!(history.find_with(" cat", regex), exact(&["a cat"]));
        assert_eq!(history.find_with(r"a\ ", regex), exact(&["a cat"]));
        let case_sensitive = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        assert_eq!(
            history.find_with(" cat", case_sensitive),
            exact(&["a cat", "cats"])
        );
        assert_eq!(history.find(" cat "), exact(&["cats", "a cat"]));
    }

    #[test]
    fn an_item_copied_again_during_a_scan_is_still_found() {
        let history = std::cell::RefCell::new(History::new(&["Car Red"]));
        let search = history.borrow().search();
        let mut hits = Hits::new(50);
        let copy_again = |_: i64, _: &[u8]| {
            history.borrow_mut().copy("Car Red");
            Ok(Match::Words)
        };
        search.scan(copy_again, &mut hits).unwrap();
        assert_eq!(hits.list[0].item.text, "Car Red");
    }
}

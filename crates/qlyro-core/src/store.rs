use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{
    Connection, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
};

use crate::clip::{Clip, Format, Kind};
use crate::words;

const MINUTE_MICROS: i64 = 60_000_000;
const PREVIEW_CHARS: u32 = 500;
/// Free space inside the file is given back to the disk once it passes this size.
const MAX_FREE_BYTES: i64 = 32 * 1024 * 1024;

const SCHEMA: &str = r#"
CREATE TABLE items(
    copied INTEGER PRIMARY KEY,
    id INTEGER NOT NULL UNIQUE,
    kind INTEGER NOT NULL,
    size INTEGER NOT NULL,
    hash BLOB NOT NULL UNIQUE,
    text TEXT NOT NULL
);
CREATE TABLE totals(items INTEGER NOT NULL, bytes INTEGER NOT NULL, last_id INTEGER NOT NULL);
INSERT INTO totals VALUES(0, 0, 0);
CREATE TRIGGER item_added AFTER INSERT ON items BEGIN
    UPDATE totals SET items = items + 1, bytes = bytes + new.size;
END;
CREATE TRIGGER item_resized AFTER UPDATE OF size ON items BEGIN
    UPDATE totals SET bytes = bytes - old.size + new.size;
END;
CREATE TRIGGER item_removed AFTER DELETE ON items BEGIN
    UPDATE totals SET items = items - 1, bytes = bytes - old.size;
END;
CREATE TABLE formats(
    item INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY(item, position)
);
CREATE VIRTUAL TABLE item_text USING fts5(
    text, content='items', content_rowid='copied', columnsize=0,
    tokenize='trigram remove_diacritics 1'
);
CREATE TABLE words(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    word TEXT NOT NULL UNIQUE,
    items INTEGER NOT NULL
);
CREATE TABLE settings(name TEXT PRIMARY KEY, value) WITHOUT ROWID;
PRAGMA user_version = 1;
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub max_items: u32,
    pub max_total_mb: u32,
    pub max_copy_mb: u32,
    /// Zero turns the timed clear off.
    pub clear_every_minutes: u32,
    pub clear_after_reboot: bool,
    pub trim: bool,
    pub private: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_items: 10_000,
            max_total_mb: 2_000,
            max_copy_mb: 200,
            clear_every_minutes: 0,
            clear_after_reboot: false,
            trim: false,
            private: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: i64,
    pub kind: Kind,
    /// When it was last copied, in microseconds since 1970. No two items share a value.
    pub copied: i64,
    pub size: i64,
    /// The start of the text, or empty for an image.
    pub text: String,
}

impl Item {
    pub(crate) fn columns() -> String {
        format!(
            "items.id, items.kind, items.copied, items.size, substr(items.text, 1, {PREVIEW_CHARS})"
        )
    }

    pub(crate) fn from_row(row: &Row) -> Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            kind: Kind::from_i64(row.get(1)?),
            copied: row.get(2)?,
            size: row.get(3)?,
            text: row.get(4)?,
        })
    }
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut db = connect(path)?;
        // A transaction that reads before it writes fails at once if another process wrote between.
        db.set_transaction_behavior(TransactionBehavior::Immediate);
        let is_new = |db: &Connection| {
            let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
            version.map(|version| version == 0)
        };
        if is_new(&db)? {
            let tx = db.transaction()?;
            if is_new(&tx)? {
                tx.execute_batch(SCHEMA)?;
            }
            tx.commit()?;
        }
        Ok(Self { db })
    }

    /// Returns `None` when the copy is empty after trimming or too large to keep.
    pub fn save(&mut self, clip: Clip, copied: i64) -> Result<Option<i64>> {
        let settings = self.settings()?;
        let clip = if settings.trim {
            clip.trimmed()
        } else {
            Some(clip)
        };
        let Some(clip) = clip.filter(|c| c.size() as u64 <= megabytes(settings.max_copy_mb)) else {
            return Ok(None);
        };
        let tx = self.db.transaction()?;
        let (id, keeps_formats) = put_item(&tx, &clip, copied)?;
        if !keeps_formats {
            let mut insert = tx.prepare_cached(
                "INSERT INTO formats(item, position, name, data) VALUES(?1, ?2, ?3, ?4)",
            )?;
            for (position, format) in clip.formats().iter().enumerate() {
                insert.execute(params![id, position as i64, format.name, format.data])?;
            }
        }
        enforce_limits(&tx, &settings)?;
        tx.commit()?;
        self.release_space()?;
        Ok(Some(id))
    }

    pub fn recent(&self, limit: usize) -> Result<Vec<Item>> {
        self.db
            .prepare_cached(&format!(
                "SELECT {} FROM items ORDER BY copied DESC LIMIT ?1",
                Item::columns()
            ))?
            .query_map([limit as i64], Item::from_row)?
            .collect()
    }

    /// The formats of the item last copied at `copied`, or `None` when it is gone.
    pub fn formats(&self, copied: i64) -> Result<Option<Vec<Format>>> {
        let formats: Vec<Format> = self
            .db
            .prepare_cached(
                "SELECT name, data FROM formats JOIN items ON items.id = item
                 WHERE copied = ?1 ORDER BY position",
            )?
            .query_map([copied], |row| {
                Ok(Format {
                    name: row.get(0)?,
                    data: row.get(1)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok((!formats.is_empty()).then_some(formats))
    }

    /// Whether private mode is on, or was on at `moment`.
    pub fn is_private(&self, moment: i64) -> Result<bool> {
        let since = self.value("private_since")?.unwrap_or(i64::MAX);
        let until = self.value("private_until")?.unwrap_or(0);
        Ok(self.settings()?.private || (since..=until).contains(&moment))
    }

    /// Whether the latest copy was one that must not be saved. Nothing about it is stored.
    pub fn last_was_secret(&self) -> Result<bool> {
        Ok(self.value("last_was_secret")?.unwrap_or(false))
    }

    pub fn set_last_was_secret(&self, secret: bool) -> Result<()> {
        if self.last_was_secret()? != secret {
            self.set_value("last_was_secret", secret)?;
        }
        Ok(())
    }

    pub fn clear(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch(
            "DELETE FROM items;
             DELETE FROM words;
             INSERT INTO item_text(item_text) VALUES('delete-all');",
        )?;
        tx.commit()?;
        self.release_space()
    }

    /// Clears the history if the computer restarted since the last call and the setting is on.
    pub fn clear_after_reboot(&mut self, boot_id: &str) -> Result<()> {
        let known: Option<String> = self.value("boot_id")?;
        if known.is_some_and(|known| known != boot_id) && self.settings()?.clear_after_reboot {
            self.clear()?;
        }
        self.set_value("boot_id", boot_id)
    }

    /// Clears the history when the timed clear is due. Returns the time left until the next one.
    pub fn clear_when_due(&mut self, now: i64) -> Result<Option<Duration>> {
        let minutes = self.settings()?.clear_every_minutes;
        let planned: Option<i64> = self.value("next_clear")?;
        if minutes == 0 {
            if planned.is_some() {
                self.db
                    .execute("DELETE FROM settings WHERE name = 'next_clear'", [])?;
            }
            return Ok(None);
        }
        let after_full_wait = now + i64::from(minutes) * MINUTE_MICROS;
        let next = match planned {
            Some(planned) if planned <= now => {
                self.clear()?;
                after_full_wait
            }
            Some(planned) => planned.min(after_full_wait),
            None => after_full_wait,
        };
        if planned != Some(next) {
            self.set_value("next_clear", next)?;
        }
        Ok(Some(Duration::from_micros((next - now) as u64)))
    }

    pub fn settings(&self) -> Result<Settings> {
        let mut settings = Settings::default();
        let mut query = self
            .db
            .prepare_cached("SELECT name, value FROM settings WHERE typeof(value) = 'integer'")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let value: i64 = row.get(1)?;
            let number = u32::try_from(value).unwrap_or(0);
            match row.get_ref(0)?.as_str()? {
                "max_items" => settings.max_items = number,
                "max_total_mb" => settings.max_total_mb = number,
                "max_copy_mb" => settings.max_copy_mb = number,
                "clear_every_minutes" => settings.clear_every_minutes = number,
                "clear_after_reboot" => settings.clear_after_reboot = value != 0,
                "trim" => settings.trim = value != 0,
                "private" => settings.private = value != 0,
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_settings(&mut self, settings: &Settings) -> Result<()> {
        let values = [
            ("max_items", settings.max_items),
            ("max_total_mb", settings.max_total_mb),
            ("max_copy_mb", settings.max_copy_mb),
            ("clear_every_minutes", settings.clear_every_minutes),
            ("clear_after_reboot", settings.clear_after_reboot.into()),
            ("trim", settings.trim.into()),
            ("private", settings.private.into()),
        ];
        let tx = self.db.transaction()?;
        let was_private = value::<bool>(&tx, "private")?.unwrap_or(false);
        if settings.private != was_private {
            let change = if settings.private {
                "private_since"
            } else {
                "private_until"
            };
            set_value(&tx, change, now_micros())?;
        }
        for (name, value) in values {
            set_value(&tx, name, value)?;
        }
        tx.commit()
    }

    fn value<T: rusqlite::types::FromSql>(&self, name: &str) -> Result<Option<T>> {
        value(&self.db, name)
    }

    fn set_value(&self, name: &str, value: impl rusqlite::ToSql) -> Result<()> {
        set_value(&self.db, name, value)
    }

    fn release_space(&self) -> Result<()> {
        let pragma = |name: &str| {
            self.db
                .query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0))
        };
        if pragma("freelist_count")? * pragma("page_size")? > MAX_FREE_BYTES {
            // Each step frees one page, so the statement has to run to its end.
            let mut vacuum = self.db.prepare("PRAGMA incremental_vacuum")?;
            let mut rows = vacuum.query([])?;
            while rows.next()?.is_some() {}
        }
        Ok(())
    }
}

pub(crate) fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(10))?;
    db.execute_batch(
        "PRAGMA auto_vacuum = INCREMENTAL;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA journal_size_limit = 16777216;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(db)
}

pub fn now_micros() -> i64 {
    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH);
    since_1970.map_or(0, |time| time.as_micros() as i64)
}

fn megabytes(count: u32) -> u64 {
    u64::from(count) * 1_000_000
}

fn value<T: rusqlite::types::FromSql>(db: &Connection, name: &str) -> Result<Option<T>> {
    db.query_row("SELECT value FROM settings WHERE name = ?1", [name], |r| {
        r.get(0)
    })
    .optional()
}

fn set_value(db: &Connection, name: &str, value: impl rusqlite::ToSql) -> Result<()> {
    db.execute(
        "INSERT INTO settings(name, value) VALUES(?1, ?2)
         ON CONFLICT(name) DO UPDATE SET value = excluded.value",
        params![name, value],
    )?;
    Ok(())
}

/// Adds or moves the item. Returns its id, and whether it keeps the formats it already has.
fn put_item(tx: &Transaction, clip: &Clip, copied: i64) -> Result<(i64, bool)> {
    let hash = clip.hash();
    let known: Option<(i64, i64, String)> = tx
        .prepare_cached("SELECT id, copied, text FROM items WHERE hash = ?1")?
        .query_row([&hash[..]], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let size = clip.size() as i64;
    let Some((id, before, text)) = known else {
        let text = clip.searchable_text();
        let id = tx
            .prepare_cached("UPDATE totals SET last_id = last_id + 1 RETURNING last_id")?
            .query_row([], |r| r.get(0))?;
        tx.prepare_cached(
            "INSERT INTO items(copied, id, kind, size, hash, text) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            copied,
            id,
            clip.kind() as i64,
            size,
            &hash[..],
            text
        ])?;
        index_text(tx, copied, &text)?;
        let mut count = tx.prepare_cached(
            "INSERT INTO words(word, items) VALUES(?1, 1)
             ON CONFLICT(word) DO UPDATE SET items = items + 1",
        )?;
        for word in words::distinct(&text) {
            count.execute([word])?;
        }
        return Ok((id, false));
    };
    let keeps_formats = clip.cut_short || copied < before;
    let copied = copied.max(before);
    if copied != before {
        unindex_text(tx, before, &text)?;
        index_text(tx, copied, &text)?;
    }
    tx.prepare_cached("UPDATE items SET copied = ?2 WHERE id = ?1")?
        .execute([id, copied])?;
    if !keeps_formats {
        tx.prepare_cached("UPDATE items SET size = ?2 WHERE id = ?1")?
            .execute([id, size])?;
        tx.prepare_cached("DELETE FROM formats WHERE item = ?1")?
            .execute([id])?;
    }
    Ok((id, keeps_formats))
}

fn enforce_limits(tx: &Transaction, settings: &Settings) -> Result<()> {
    let (mut count, mut total): (i64, i64) = tx
        .prepare_cached("SELECT items, bytes FROM totals")?
        .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let max_total = megabytes(settings.max_total_mb) as i64;
    while count > 1 && (count > i64::from(settings.max_items) || total > max_total) {
        let (id, copied, size, text): (i64, i64, i64, String) = tx
            .prepare_cached("SELECT id, copied, size, text FROM items ORDER BY copied LIMIT 1")?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        remove_item(tx, id, copied, &text)?;
        count -= 1;
        total -= size;
    }
    Ok(())
}

fn remove_item(tx: &Transaction, id: i64, copied: i64, text: &str) -> Result<()> {
    unindex_text(tx, copied, text)?;
    let mut uncount =
        tx.prepare_cached("UPDATE words SET items = items - 1 WHERE word = ?1 RETURNING items")?;
    let mut forget = tx.prepare_cached("DELETE FROM words WHERE word = ?1")?;
    for word in words::distinct(text) {
        if uncount
            .query_row([&word], |r| r.get::<_, i64>(0))
            .optional()?
            == Some(0)
        {
            forget.execute([&word])?;
        }
    }
    tx.prepare_cached("DELETE FROM items WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}

fn index_text(tx: &Transaction, copied: i64, text: &str) -> Result<()> {
    tx.prepare_cached("INSERT INTO item_text(rowid, text) VALUES(?1, ?2)")?
        .execute(params![copied, text])?;
    Ok(())
}

fn unindex_text(tx: &Transaction, copied: i64, text: &str) -> Result<()> {
    tx.prepare_cached("INSERT INTO item_text(item_text, rowid, text) VALUES('delete', ?1, ?2)")?
        .execute(params![copied, text])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TEXT, URI_LIST};

    fn format(name: &str, data: impl AsRef<[u8]>) -> Format {
        Format {
            name: name.into(),
            data: data.as_ref().to_vec(),
        }
    }

    fn text(value: &str) -> Clip {
        Clip::new(vec![format(TEXT, value)]).unwrap()
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("history.db")).unwrap();
        (dir, store)
    }

    fn texts(store: &Store) -> Vec<String> {
        let items = store.recent(100).unwrap();
        items.into_iter().map(|item| item.text).collect()
    }

    fn check_totals(store: &Store) {
        let sql = "SELECT items, bytes, (SELECT count(*) FROM items),
                   (SELECT coalesce(sum(size), 0) FROM items) FROM totals";
        let read = |r: &Row| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)?]);
        let [items, bytes, real_items, real_bytes] = store.db.query_row(sql, [], read).unwrap();
        assert_eq!((items, bytes), (real_items, real_bytes));
    }

    fn count(store: &Store, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        store.db.query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    fn check_index(store: &Store) {
        check_totals(store);
        let check = "INSERT INTO item_text(item_text, rank) VALUES('integrity-check', 1)";
        store.db.execute(check, []).unwrap();
    }

    #[test]
    fn keeps_every_format_unchanged() {
        let (_dir, mut store) = store();
        let formats = vec![
            format(TEXT, "bold"),
            format("text/html", "<b>bold</b>"),
            format("application/x-app", [0, 159, 255, 0]),
        ];
        store.save(Clip::new(formats.clone()).unwrap(), 1).unwrap();
        assert_eq!(store.formats(1).unwrap(), Some(formats));
        assert_eq!(store.formats(2).unwrap(), None);
    }

    #[test]
    fn a_late_older_copy_does_not_replace_newer_formats() {
        let (_dir, mut store) = store();
        let rich = [format(TEXT, "cell"), format("text/html", "<b>cell</b>")];
        store.save(Clip::new(rich.to_vec()).unwrap(), 5).unwrap();
        let plain = Clip::new(rich[..1].to_vec()).unwrap();
        store.save(plain, 3).unwrap();
        assert_eq!(store.formats(5).unwrap().unwrap(), rich);
    }

    #[test]
    fn a_repeated_copy_moves_to_the_top_with_its_newest_formats() {
        let (_dir, mut store) = store();
        let first = store.save(text("one"), 1).unwrap();
        store.save(text("two"), 2).unwrap();
        let newest = vec![format(TEXT, "one"), format("text/html", "<i>one</i>")];
        let again = store.save(Clip::new(newest.clone()).unwrap(), 3).unwrap();
        assert_eq!(first, again);
        assert_eq!(texts(&store), ["one", "two"]);
        assert_eq!(store.formats(3).unwrap(), Some(newest));
        check_index(&store);
    }

    #[test]
    fn a_slow_older_copy_stays_below_newer_ones() {
        let (_dir, mut store) = store();
        store.save(text("newer"), 5).unwrap();
        store.save(text("slow"), 2).unwrap();
        store.save(text("newer"), 1).unwrap();
        assert_eq!(texts(&store), ["newer", "slow"]);
    }

    #[test]
    fn a_file_and_its_path_as_text_are_different_items() {
        let (_dir, mut store) = store();
        store.save(text("file:///a"), 1).unwrap();
        let file = Clip::new(vec![format(URI_LIST, "file:///a")]).unwrap();
        store.save(file, 2).unwrap();
        assert_eq!(store.recent(10).unwrap().len(), 2);
    }

    #[test]
    fn removes_the_oldest_past_the_item_limit() {
        let (_dir, mut store) = store();
        let settings = Settings {
            max_items: 2,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        for (copied, value) in [(1, "first text"), (2, "second text"), (3, "third text")] {
            store.save(text(value), copied).unwrap();
        }
        assert_eq!(texts(&store), ["third text", "second text"]);
        assert_eq!(count(&store, "formats"), 2);
        assert_eq!(count(&store, "words"), 3);
        check_index(&store);
    }

    #[test]
    fn removes_the_oldest_past_the_total_size() {
        let (_dir, mut store) = store();
        let settings = Settings {
            max_total_mb: 1,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        let big = |letter: &str| text(&letter.repeat(400_000));
        for (copied, letter) in [(1, "a"), (2, "b"), (3, "c")] {
            store.save(big(letter), copied).unwrap();
        }
        let starts: Vec<_> = texts(&store).iter().map(|t| t[..1].to_string()).collect();
        assert_eq!(starts, ["c", "b"]);
    }

    #[test]
    fn a_copy_over_the_single_copy_limit_is_not_saved() {
        let (_dir, mut store) = store();
        let settings = Settings {
            max_copy_mb: 1,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        store.save(text("kept"), 1).unwrap();
        assert_eq!(store.save(text(&"x".repeat(1_000_001)), 2).unwrap(), None);
        assert_eq!(texts(&store), ["kept"]);
    }

    #[test]
    fn trims_only_when_asked() {
        let (_dir, mut store) = store();
        store.save(text("  as is\n"), 1).unwrap();
        let settings = Settings {
            trim: true,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        store.save(text("\t trimmed \n"), 2).unwrap();
        assert_eq!(store.save(text(" \n "), 3).unwrap(), None);
        assert_eq!(texts(&store), ["trimmed", "  as is\n"]);
        assert_eq!(
            store.formats(2).unwrap(),
            Some(vec![format(TEXT, "trimmed")])
        );
    }

    #[test]
    fn trimming_keeps_a_picture_whose_text_is_only_spaces() {
        let (_dir, mut store) = store();
        let settings = Settings {
            trim: true,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        let picture = format("image/png", "picture");
        let clip = Clip::new(vec![format(TEXT, " \n"), picture.clone()]).unwrap();
        store.save(clip, 1).unwrap();
        assert_eq!(store.recent(1).unwrap()[0].kind, Kind::Image);
        assert_eq!(store.formats(1).unwrap(), Some(vec![picture]));
        let html = Clip::new(vec![format(TEXT, " "), format("text/html", "<b> </b>")]).unwrap();
        assert_eq!(store.save(html, 2).unwrap(), None);
    }

    #[test]
    fn clears_on_the_timer() {
        let (_dir, mut store) = store();
        store.save(text("old"), 1).unwrap();
        assert_eq!(store.clear_when_due(1).unwrap(), None);
        let mut settings = Settings {
            clear_every_minutes: 10,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        let minutes = |n: i64| n * MINUTE_MICROS;
        let left = |n: u64| Some(Duration::from_secs(n * 60));
        assert_eq!(store.clear_when_due(0).unwrap(), left(10));
        assert_eq!(store.clear_when_due(minutes(9)).unwrap(), left(1));
        assert_eq!(texts(&store), ["old"]);
        assert_eq!(store.clear_when_due(minutes(10)).unwrap(), left(10));
        assert!(texts(&store).is_empty());
        assert_eq!(count(&store, "formats") + count(&store, "words"), 0);
        check_totals(&store);

        settings.clear_every_minutes = 2;
        store.save_settings(&settings).unwrap();
        assert_eq!(store.clear_when_due(minutes(10)).unwrap(), left(2));
    }

    #[test]
    fn clears_after_a_reboot_but_not_after_a_crash() {
        let (_dir, mut store) = store();
        store.save(text("old"), 1).unwrap();
        store.clear_after_reboot("boot 1").unwrap();
        store.clear_after_reboot("boot 2").unwrap();
        assert_eq!(texts(&store), ["old"]);
        let settings = Settings {
            clear_after_reboot: true,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        store.clear_after_reboot("boot 2").unwrap();
        assert_eq!(texts(&store), ["old"]);
        store.clear_after_reboot("boot 3").unwrap();
        assert!(texts(&store).is_empty());
    }

    #[test]
    fn settings_survive_a_restart() {
        let (dir, mut store) = store();
        assert_eq!(store.settings().unwrap(), Settings::default());
        let changed = Settings {
            max_items: 7,
            max_total_mb: 8,
            max_copy_mb: 9,
            clear_every_minutes: 10,
            clear_after_reboot: true,
            trim: true,
            private: true,
        };
        store.save_settings(&changed).unwrap();
        drop(store);
        let store = Store::open(&dir.path().join("history.db")).unwrap();
        assert_eq!(store.settings().unwrap(), changed);
    }

    #[test]
    fn two_programs_can_write_at_the_same_time() {
        let (dir, store) = store();
        let path = dir.path().join("history.db");
        std::thread::scope(|scope| {
            for writer in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    let mut store = Store::open(path).unwrap();
                    for i in 0..50 {
                        let copied = writer * 1000 + i;
                        store.save(text(&format!("copy {copied}")), copied).unwrap();
                    }
                });
            }
        });
        assert_eq!(count(&store, "items"), 200);
        check_index(&store);
    }

    #[test]
    fn gives_space_back_after_a_clear() {
        let (dir, mut store) = store();
        store.save(text(&"x".repeat(60_000_000)), 1).unwrap();
        store.clear().unwrap();
        store
            .db
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let size = std::fs::metadata(dir.path().join("history.db"))
            .unwrap()
            .len();
        assert!(size < 1_000_000, "the file still has {size} bytes");
    }
}

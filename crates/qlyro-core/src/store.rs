use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
};

use crate::clip::{Clip, Format, Kind, TEXT};
use crate::words;

const MINUTE_MICROS: i64 = 60_000_000;
const PREVIEW_CHARS: u32 = 500;
/// How long to wait while another program writes.
const PATIENCE: Duration = Duration::from_secs(10);
/// Free space inside the file is given back to the disk once it passes this size.
const MAX_FREE_BYTES: i64 = 32 * 1024 * 1024;

/// Leaves out items whose removal can still be undone.
pub(crate) const NOT_REMOVED: &str = "NOT EXISTS (SELECT 1 FROM removed WHERE id = items.id)";

/// - `kept` items are pinned or have a tag. No limit and no clear removes them, so `totals` leaves them out.
/// - `items.text` comes last, because SQLite reads past it to reach a later column.
const SCHEMA: &str = r#"
CREATE TABLE items(
    copied INTEGER PRIMARY KEY,
    id INTEGER NOT NULL UNIQUE,
    kind INTEGER NOT NULL,
    size INTEGER NOT NULL,
    hash BLOB NOT NULL UNIQUE,
    pinned INTEGER,
    tags INTEGER NOT NULL DEFAULT 0,
    kept INTEGER NOT NULL GENERATED ALWAYS AS (pinned IS NOT NULL OR tags > 0) VIRTUAL,
    text TEXT NOT NULL
);
CREATE INDEX pinned_items ON items(pinned) WHERE pinned IS NOT NULL;
CREATE INDEX kept_items ON items(id) WHERE kept;
CREATE TABLE removed(id INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE);
CREATE TABLE totals(items INTEGER NOT NULL, bytes INTEGER NOT NULL, last_id INTEGER NOT NULL);
INSERT INTO totals VALUES(0, 0, 0);
CREATE TRIGGER item_added AFTER INSERT ON items BEGIN
    UPDATE totals SET items = items + 1, bytes = bytes + new.size;
END;
CREATE TRIGGER item_changed AFTER UPDATE OF size, pinned, tags ON items BEGIN
    UPDATE totals SET
        items = items + old.kept - new.kept,
        bytes = bytes - (NOT old.kept) * old.size + (NOT new.kept) * new.size;
END;
CREATE TRIGGER item_removed AFTER DELETE ON items BEGIN
    UPDATE totals SET
        items = items - (NOT old.kept),
        bytes = bytes - (NOT old.kept) * old.size;
END;
CREATE TABLE tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE);
CREATE TABLE item_tags(
    item INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    tag INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY(item, tag)
) WITHOUT ROWID;
CREATE INDEX tagged_items ON item_tags(tag, item);
CREATE TRIGGER tag_added AFTER INSERT ON item_tags BEGIN
    UPDATE items SET tags = tags + 1 WHERE id = new.item;
END;
CREATE TRIGGER tag_removed AFTER DELETE ON item_tags BEGIN
    UPDATE items SET tags = tags - 1 WHERE id = old.item;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System = 0,
    Light = 1,
    Dark = 2,
}

/// Which items to list or search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Pinned,
    Tag(i64),
}

impl Scope {
    /// A condition on the table `items`.
    pub(crate) fn rule(self) -> String {
        match self {
            Scope::All => "1".into(),
            Scope::Pinned => "pinned IS NOT NULL".into(),
            Scope::Tag(id) => format!("id IN (SELECT item FROM item_tags WHERE tag = {id})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    /// How many items have it.
    pub items: i64,
}

/// Copies from this app are not saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoredApp {
    /// As `qlyro-windows` names it.
    pub program: String,
    /// For people.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub max_items: u32,
    pub max_total_mb: u32,
    pub max_copy_mb: u32,
    /// Zero turns the timed clear off.
    pub clear_every_minutes: u32,
    pub clear_after_reboot: bool,
    pub trim: bool,
    /// Move an item to the top when the person copies it from Qlyro.
    pub to_top: bool,
    pub private: bool,
    pub theme: Theme,
    /// Show a notification for each copy.
    pub notify: bool,
    /// Paste an item right after the person chose it.
    pub paste: bool,
    pub setup_done: bool,
    pub ignored: Vec<IgnoredApp>,
    /// Keys that GNOME's notifications gave away, which get them back when Qlyro is removed.
    pub taken_keys: Vec<String>,
    /// The newest version of Qlyro that the person was told about.
    pub told_update: String,
    /// The version that the person installs from the app, until it runs.
    pub chosen_update: String,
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
            to_top: true,
            private: false,
            theme: Theme::System,
            notify: false,
            paste: false,
            setup_done: false,
            ignored: Vec::new(),
            taken_keys: Vec::new(),
            told_update: String::new(),
            chosen_update: String::new(),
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
    /// The start of the text, the paths of files, or the width and height of a picture.
    pub text: String,
    pub pinned: bool,
    /// It has a format that keeps fonts and colours.
    pub formatted: bool,
}

impl Item {
    pub(crate) fn columns() -> String {
        format!(
            "items.id, items.kind, items.copied, items.size,
             CASE items.kind WHEN {files} THEN items.text
                 ELSE substr(items.text, 1, {PREVIEW_CHARS}) END,
             items.pinned IS NOT NULL,
             EXISTS (SELECT 1 FROM formats WHERE item = items.id
                     AND name IN ('text/html', 'text/rtf', 'application/rtf'))",
            files = Kind::Files as i64
        )
    }

    pub(crate) fn from_row(row: &Row) -> Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            kind: Kind::from_i64(row.get(1)?),
            copied: row.get(2)?,
            size: row.get(3)?,
            text: row.get(4)?,
            pinned: row.get(5)?,
            formatted: row.get(6)?,
        })
    }
}

pub struct Store {
    pub(crate) db: Connection,
}

/// An item of an exported history.
pub(crate) struct Imported {
    pub clip: Clip,
    pub copied: i64,
    pub pinned: Option<i64>,
    pub tags: Vec<String>,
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
        let id = put_item(&tx, &clip, copied)?;
        enforce_limits(&tx, &settings)?;
        tx.commit()?;
        self.release_space()?;
        Ok(Some(id))
    }

    /// The newest items, pinned or not.
    pub fn recent(&self, limit: usize) -> Result<Vec<Item>> {
        self.items("1 ORDER BY copied DESC LIMIT ?1", [limit as i64])
    }

    /// The pinned items, in the order in which they were pinned.
    pub fn pinned(&self) -> Result<Vec<Item>> {
        self.items("pinned IS NOT NULL ORDER BY pinned", [])
    }

    /// The newest unpinned items that were last copied before `before`.
    pub fn unpinned(&self, before: i64, limit: usize) -> Result<Vec<Item>> {
        self.items(
            "pinned IS NULL AND copied < ?1 ORDER BY copied DESC LIMIT ?2",
            [before, limit as i64],
        )
    }

    /// The newest items in `scope` that were last copied before `before`.
    pub fn list(&self, scope: Scope, before: i64, limit: usize) -> Result<Vec<Item>> {
        let rule = format!(
            "{} AND copied < ?1 ORDER BY copied DESC LIMIT ?2",
            scope.rule()
        );
        self.items(&rule, [before, limit as i64])
    }

    /// When the items in `scope` were copied, from new to old.
    pub fn moments(&self, scope: Scope) -> Result<Vec<i64>> {
        moments(&self.db, scope)
    }

    pub fn item(&self, id: i64) -> Result<Option<Item>> {
        Ok(self.items("id = ?1", [id])?.pop())
    }

    /// The next older or newer item than `id`, or the newest one when `id` is gone.
    pub fn neighbour(&self, id: Option<i64>, older: bool) -> Result<Option<Item>> {
        let Some(from) = id.map(|id| self.item(id)).transpose()?.flatten() else {
            return Ok(self.recent(1)?.pop());
        };
        let next = if older {
            "copied < ?1 ORDER BY copied DESC LIMIT 1"
        } else {
            "copied > ?1 ORDER BY copied LIMIT 1"
        };
        Ok(self.items(next, [from.copied])?.pop())
    }

    /// The place of the item last copied at `copied`, counted from the newest, and the item count.
    pub fn position(&self, copied: i64) -> Result<(i64, i64)> {
        self.db.query_row(
            &format!(
                "SELECT count(*) FILTER (WHERE copied >= ?1), count(*) FROM items WHERE {NOT_REMOVED}"
            ),
            [copied],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    fn items(&self, rule: &str, values: impl rusqlite::Params) -> Result<Vec<Item>> {
        let columns = Item::columns();
        self.db
            .prepare_cached(&format!(
                "SELECT {columns} FROM items WHERE {NOT_REMOVED} AND {rule}"
            ))?
            .query_map(values, Item::from_row)?
            .collect()
    }

    /// All text of an item that can be searched.
    pub fn text(&self, id: i64) -> Result<Option<String>> {
        self.db
            .prepare_cached("SELECT text FROM items WHERE id = ?1")?
            .query_row([id], |row| row.get(0))
            .optional()
    }

    /// The formats of an item, or `None` when it is gone.
    pub fn formats(&self, id: i64) -> Result<Option<Vec<Format>>> {
        let formats: Vec<Format> = self
            .db
            .prepare_cached(&format!(
                "SELECT name, data FROM formats JOIN items ON items.id = item
                 WHERE item = ?1 AND {NOT_REMOVED} ORDER BY position"
            ))?
            .query_map([id], |row| {
                Ok(Format {
                    name: row.get(0)?,
                    data: row.get(1)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok((!formats.is_empty()).then_some(formats))
    }

    pub fn set_pinned(&mut self, id: i64, pinned: bool) -> Result<()> {
        let since = pinned.then(now_micros);
        let settings = self.settings()?;
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE items SET pinned = ?2 WHERE id = ?1",
            params![id, since],
        )?;
        keep_from_limits(&tx, id, &settings)?;
        tx.commit()
    }

    /// How many items stay when the history is cleared.
    pub fn kept(&self) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM items WHERE kept AND {NOT_REMOVED}");
        self.db.query_row(&sql, [], |row| row.get(0))
    }

    /// How many items new limits would remove.
    pub fn over_limits(&self, settings: &Settings) -> Result<i64> {
        over_limits(&self.db, settings)
    }

    /// How many items the limits would remove once the tag is gone.
    pub fn over_limits_without_tag(&mut self, tag: i64) -> Result<i64> {
        let settings = self.settings()?;
        let undone = self.db.transaction()?;
        undone.execute("DELETE FROM tags WHERE id = ?1", [tag])?;
        over_limits(&undone, &settings)
    }

    pub fn tags(&self) -> Result<Vec<Tag>> {
        self.db
            .prepare_cached(
                "SELECT id, name, (SELECT count(*) FROM item_tags WHERE tag = tags.id
                     AND item NOT IN removed) FROM tags ORDER BY name",
            )?
            .query_map([], |row| {
                Ok(Tag {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    items: row.get(2)?,
                })
            })?
            .collect()
    }

    /// The ids of the tags of an item.
    pub fn tags_of(&self, id: i64) -> Result<Vec<i64>> {
        self.db
            .prepare_cached("SELECT tag FROM item_tags WHERE item = ?1")?
            .query_map([id], |row| row.get(0))?
            .collect()
    }

    /// Returns the id of the tag with this name, which may exist already.
    pub fn add_tag(&mut self, name: &str) -> Result<i64> {
        put_tag(&self.db, name)
    }

    /// Returns false when another tag has the name.
    pub fn rename_tag(&mut self, id: i64, name: &str) -> Result<bool> {
        let sql = "UPDATE OR IGNORE tags SET name = ?2 WHERE id = ?1";
        Ok(self.db.execute(sql, params![id, name])? > 0)
    }

    /// Its items stay in the history, as far as the limits leave room for them.
    pub fn delete_tag(&mut self, id: i64) -> Result<()> {
        let settings = self.settings()?;
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM tags WHERE id = ?1", [id])?;
        enforce_limits(&tx, &settings)?;
        tx.commit()?;
        self.release_space()
    }

    pub fn set_tag(&mut self, id: i64, tag: i64, on: bool) -> Result<()> {
        let sql = if on {
            "INSERT OR IGNORE INTO item_tags(item, tag) VALUES(?1, ?2)"
        } else {
            "DELETE FROM item_tags WHERE item = ?1 AND tag = ?2"
        };
        let settings = self.settings()?;
        let tx = self.db.transaction()?;
        tx.execute(sql, [id, tag])?;
        keep_from_limits(&tx, id, &settings)?;
        tx.commit()
    }

    /// Moves an item to the top as if it was copied at `copied`, unless the settings say no.
    ///
    /// - Newer copies stay above it.
    /// - Its pin, tags and formats stay.
    pub fn move_to_top(&mut self, id: i64, copied: i64) -> Result<()> {
        if !self.settings()?.to_top {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        let item: Option<(i64, String)> = tx
            .prepare_cached(&format!(
                "SELECT copied, text FROM items WHERE id = ?1 AND copied < ?2 AND {NOT_REMOVED}"
            ))?
            .query_row([id, copied], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((before, text)) = item {
            move_item(&tx, id, before, free_moment(&tx, copied)?, &text)?;
        }
        tx.commit()
    }

    /// Replaces the text of an item, which keeps its place, pin and tags. Returns false when it is gone.
    ///
    /// - Its other formats go, because they hold the old text.
    /// - If another item has this text already, the two become one, with the pin and tags of both.
    pub fn edit(&mut self, id: i64, text: &str) -> Result<bool> {
        let format = Format {
            name: TEXT.into(),
            data: text.into(),
        };
        let Some(clip) = Clip::new(vec![format]) else {
            return Ok(false);
        };
        let tx = self.db.transaction()?;
        let old: Option<(i64, String, Vec<u8>)> = tx
            .prepare_cached(&format!(
                "SELECT copied, text, hash FROM items WHERE id = ?1 AND {NOT_REMOVED}"
            ))?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((copied, old_text, old_hash)) = old else {
            return Ok(false);
        };
        let hash = clip.hash();
        if old_hash == hash {
            return Ok(true);
        }
        let same: Option<(i64, i64, String)> = tx
            .prepare_cached("SELECT id, copied, text FROM items WHERE hash = ?1")?
            .query_row([&hash[..]], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        if let Some((same, same_copied, same_text)) = same {
            tx.execute(
                "UPDATE items SET pinned = coalesce(pinned, (SELECT pinned FROM items WHERE id = ?2))
                 WHERE id = ?1",
                [id, same],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO item_tags SELECT ?1, tag FROM item_tags WHERE item = ?2",
                [id, same],
            )?;
            remove_item(&tx, same, same_copied, &same_text)?;
            if value(&tx, "current")? == Some(same) {
                set_value(&tx, "current", id)?;
            }
        }
        unindex_text(&tx, copied, &old_text)?;
        uncount_words(&tx, &old_text)?;
        let text = clip.searchable_text();
        tx.execute(
            "UPDATE items SET kind = ?2, size = ?3, hash = ?4, text = ?5 WHERE id = ?1",
            params![id, clip.kind() as i64, clip.size() as i64, &hash[..], text],
        )?;
        index_text(&tx, copied, &text)?;
        count_words(&tx, &text)?;
        tx.execute("DELETE FROM formats WHERE item = ?1", [id])?;
        put_formats(&tx, id, &clip)?;
        tx.commit()?;
        Ok(true)
    }

    /// The number and size of the items that count for the limits.
    pub(crate) fn counted(&self) -> Result<(i64, i64)> {
        let sql = "SELECT items, bytes FROM totals";
        self.db
            .query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))
    }

    pub(crate) fn has(&self, clip: &Clip) -> Result<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM items WHERE hash = ?1")?
            .exists([&clip.hash()[..]])
    }

    pub(crate) fn add_tags(&mut self, names: &[String]) -> Result<()> {
        let tx = self.db.transaction()?;
        for name in names {
            put_tag(&tx, name)?;
        }
        tx.commit()
    }

    /// Adds items as they are, without trimming and without the limits. Returns how many were new.
    pub(crate) fn import(&mut self, items: Vec<Imported>) -> Result<usize> {
        let tx = self.db.transaction()?;
        let mut new = 0;
        for item in items {
            let known: Option<i64> = tx
                .prepare_cached("SELECT id FROM items WHERE hash = ?1")?
                .query_row([&item.clip.hash()[..]], |row| row.get(0))
                .optional()?;
            let id = match known {
                Some(id) => id,
                None => {
                    new += 1;
                    let copied = free_moment(&tx, item.copied.clamp(1, now_micros()))?;
                    put_item(&tx, &item.clip, copied)?
                }
            };
            tx.prepare_cached("DELETE FROM removed WHERE id = ?1")?
                .execute([id])?;
            if let Some(pinned) = item.pinned {
                tx.prepare_cached("UPDATE items SET pinned = ?2 WHERE id = ?1 AND pinned IS NULL")?
                    .execute([id, pinned])?;
            }
            for name in &item.tags {
                let tag = put_tag(&tx, name)?;
                tx.prepare_cached("INSERT OR IGNORE INTO item_tags(item, tag) VALUES(?1, ?2)")?
                    .execute([id, tag])?;
            }
        }
        tx.commit()?;
        Ok(new)
    }

    /// Hides an item until `undo_remove` brings it back or `purge_removed` deletes it.
    pub fn remove(&mut self, id: i64) -> Result<()> {
        self.db
            .execute("INSERT OR IGNORE INTO removed VALUES(?1)", [id])?;
        Ok(())
    }

    /// Hides all items that are not kept, in the same way.
    pub fn remove_unkept(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        mark_unkept(&tx)?;
        tx.commit()
    }

    pub fn undo_remove(&mut self) -> Result<()> {
        self.db.execute("DELETE FROM removed", [])?;
        Ok(())
    }

    pub fn purge_removed(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        purge(&tx)?;
        tx.commit()?;
        self.release_space()
    }

    /// The item that is on the clipboard now.
    pub fn current(&self) -> Result<Option<i64>> {
        Ok(self.value("current")?.flatten())
    }

    pub fn set_current(&self, id: Option<i64>) -> Result<()> {
        if self.current()? != id {
            self.set_value("current", id)?;
        }
        Ok(())
    }

    /// Saves the whole history in a new file.
    pub fn save_copy(&self, path: &Path) -> Result<()> {
        let path = path.to_string_lossy();
        self.db.execute("VACUUM INTO ?1", [path])?;
        Ok(())
    }

    /// Changes whenever another program or connection has written to the history.
    pub fn version(&self) -> Result<i64> {
        self.db.query_row("PRAGMA data_version", [], |r| r.get(0))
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

    /// Deletes all items that are not kept.
    pub fn clear(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        mark_unkept(&tx)?;
        purge(&tx)?;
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
                "to_top" => settings.to_top = value != 0,
                "private" => settings.private = value != 0,
                "theme" => {
                    settings.theme = match value {
                        1 => Theme::Light,
                        2 => Theme::Dark,
                        _ => Theme::System,
                    }
                }
                "notify" => settings.notify = value != 0,
                "paste" => settings.paste = value != 0,
                "setup_done" => settings.setup_done = value != 0,
                _ => {}
            }
        }
        let ignored: Option<String> = self.value("ignored")?;
        let ignored = ignored.unwrap_or_default();
        let ignored = ignored.lines().filter_map(|line| line.split_once('\t'));
        settings.ignored = ignored
            .map(|(program, name)| IgnoredApp {
                program: program.into(),
                name: name.into(),
            })
            .collect();
        let taken: Option<String> = self.value("taken_keys")?;
        settings.taken_keys = taken
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();
        settings.told_update = self.value("told_update")?.unwrap_or_default();
        settings.chosen_update = self.value("chosen_update")?.unwrap_or_default();
        Ok(settings)
    }

    /// Also removes the items that lower limits leave no room for.
    pub fn save_settings(&mut self, settings: &Settings) -> Result<()> {
        let values = [
            ("max_items", settings.max_items),
            ("max_total_mb", settings.max_total_mb),
            ("max_copy_mb", settings.max_copy_mb),
            ("clear_every_minutes", settings.clear_every_minutes),
            ("clear_after_reboot", settings.clear_after_reboot.into()),
            ("trim", settings.trim.into()),
            ("to_top", settings.to_top.into()),
            ("private", settings.private.into()),
            ("theme", settings.theme as u32),
            ("notify", settings.notify.into()),
            ("paste", settings.paste.into()),
            ("setup_done", settings.setup_done.into()),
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
        let ignored = settings.ignored.iter();
        let ignored: Vec<_> = ignored
            .map(|app| {
                format!(
                    "{}\t{}",
                    app.program,
                    app.name.replace(char::is_control, " ")
                )
            })
            .collect();
        set_value(&tx, "ignored", ignored.join("\n"))?;
        set_value(&tx, "taken_keys", settings.taken_keys.join("\n"))?;
        set_value(&tx, "told_update", &settings.told_update)?;
        set_value(&tx, "chosen_update", &settings.chosen_update)?;
        enforce_limits(&tx, settings)?;
        tx.commit()?;
        self.release_space()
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
    db.busy_timeout(PATIENCE)?;
    let pages: i64 = db.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    // Only a new file takes this. On any other it would wait for programs that write.
    if pages == 0 {
        db.execute_batch("PRAGMA auto_vacuum = INCREMENTAL")?;
    }
    use_write_ahead_log(&db)?;
    db.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA journal_size_limit = 16777216;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(db)
}

/// SQLite gives up at once, without the busy timeout, when several programs do this to a new file.
fn use_write_ahead_log(db: &Connection) -> Result<()> {
    let start = Instant::now();
    loop {
        match db.execute_batch("PRAGMA journal_mode = WAL") {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && start.elapsed() < PATIENCE =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result,
        }
    }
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

pub(crate) fn moments(db: &Connection, scope: Scope) -> Result<Vec<i64>> {
    let rule = scope.rule();
    let sql =
        format!("SELECT copied FROM items WHERE {NOT_REMOVED} AND {rule} ORDER BY copied DESC");
    db.prepare(&sql)?.query_map([], |row| row.get(0))?.collect()
}

fn put_tag(db: &Connection, name: &str) -> Result<i64> {
    db.prepare_cached("INSERT OR IGNORE INTO tags(name) VALUES(?1)")?
        .execute([name])?;
    db.prepare_cached("SELECT id FROM tags WHERE name = ?1")?
        .query_row([name], |row| row.get(0))
}

/// The first moment from `copied` on that no item has.
fn free_moment(tx: &Transaction, mut copied: i64) -> Result<i64> {
    let mut taken = tx.prepare_cached("SELECT 1 FROM items WHERE copied = ?1")?;
    while taken.exists([copied])? {
        copied += 1;
    }
    Ok(copied)
}

/// Adds the item, or moves the one with the same content. Returns its id.
fn put_item(tx: &Transaction, clip: &Clip, copied: i64) -> Result<i64> {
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
        count_words(tx, &text)?;
        put_formats(tx, id, clip)?;
        return Ok(id);
    };
    let keeps_formats = clip.cut_short || copied < before;
    let copied = copied.max(before);
    if copied != before {
        move_item(tx, id, before, copied, &text)?;
    }
    tx.prepare_cached("DELETE FROM removed WHERE id = ?1")?
        .execute([id])?;
    if !keeps_formats {
        tx.prepare_cached("UPDATE items SET size = ?2 WHERE id = ?1")?
            .execute([id, size])?;
        tx.prepare_cached("DELETE FROM formats WHERE item = ?1")?
            .execute([id])?;
        put_formats(tx, id, clip)?;
    }
    Ok(id)
}

fn move_item(tx: &Transaction, id: i64, from: i64, to: i64, text: &str) -> Result<()> {
    unindex_text(tx, from, text)?;
    index_text(tx, to, text)?;
    tx.prepare_cached("UPDATE items SET copied = ?2 WHERE id = ?1")?
        .execute([id, to])?;
    Ok(())
}

fn put_formats(tx: &Transaction, id: i64, clip: &Clip) -> Result<()> {
    let mut insert = tx
        .prepare_cached("INSERT INTO formats(item, position, name, data) VALUES(?1, ?2, ?3, ?4)")?;
    for (position, format) in clip.formats().iter().enumerate() {
        insert.execute(params![id, position as i64, format.name, format.data])?;
    }
    Ok(())
}

fn count_words(tx: &Transaction, text: &str) -> Result<()> {
    let mut count = tx.prepare_cached(
        "INSERT INTO words(word, items) VALUES(?1, 1)
         ON CONFLICT(word) DO UPDATE SET items = items + 1",
    )?;
    for word in words::distinct(text) {
        count.execute([word])?;
    }
    Ok(())
}

fn mark_unkept(tx: &Transaction) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO removed SELECT id FROM items WHERE NOT kept",
        [],
    )?;
    Ok(())
}

/// Deletes the items marked as removed. When only a few others stay, it is much faster to
/// empty the search index and add those again.
fn purge(tx: &Transaction) -> Result<()> {
    let count = |sql: &str| tx.query_row(sql, [], |r| r.get::<_, i64>(0));
    let removed = count("SELECT count(*) FROM removed")?;
    let staying = count("SELECT count(*) FROM items")? - removed;
    let read = |rule: &str| -> Result<Vec<(i64, i64)>> {
        tx.prepare(&format!("SELECT id, copied FROM items WHERE id {rule}"))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    };
    let text = |id: i64| -> Result<String> {
        tx.prepare_cached("SELECT text FROM items WHERE id = ?1")?
            .query_row([id], |r| r.get(0))
    };
    if removed <= staying {
        for (id, copied) in read("IN removed")? {
            remove_item(tx, id, copied, &text(id)?)?;
        }
        return Ok(());
    }
    tx.execute_batch(
        "DELETE FROM items WHERE id IN removed;
         DELETE FROM words;
         INSERT INTO item_text(item_text) VALUES('delete-all');",
    )?;
    for (id, copied) in read("NOT NULL")? {
        let text = text(id)?;
        index_text(tx, copied, &text)?;
        count_words(tx, &text)?;
    }
    Ok(())
}

fn over_limits(db: &Connection, settings: &Settings) -> Result<i64> {
    db.query_row(
        "SELECT count(*) FROM (
            SELECT row_number() OVER newest AS place, sum(size) OVER newest AS bytes
            FROM items WHERE NOT kept WINDOW newest AS (ORDER BY copied DESC)
         ) WHERE place > 1 AND (place > ?1 OR bytes > ?2)",
        params![settings.max_items, megabytes(settings.max_total_mb) as i64],
        |row| row.get(0),
    )
}

/// Moves an item that just lost its pin or last tag to the top, if the limits would remove it.
fn keep_from_limits(tx: &Transaction, id: i64, settings: &Settings) -> Result<()> {
    let item: Option<(i64, String)> = tx
        .prepare_cached("SELECT copied, text FROM items WHERE id = ?1 AND NOT kept")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((copied, text)) = item else {
        return Ok(());
    };
    let (place, bytes): (i64, i64) = tx
        .prepare_cached("SELECT count(*), sum(size) FROM items WHERE NOT kept AND copied >= ?1")?
        .query_row([copied], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let has_room =
        place <= i64::from(settings.max_items) && bytes <= megabytes(settings.max_total_mb) as i64;
    if place > 1 && !has_room {
        move_item(tx, id, copied, free_moment(tx, now_micros())?, &text)?;
    }
    Ok(())
}

fn enforce_limits(tx: &Transaction, settings: &Settings) -> Result<()> {
    let (mut count, mut total): (i64, i64) = tx
        .prepare_cached("SELECT items, bytes FROM totals")?
        .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let max_total = megabytes(settings.max_total_mb) as i64;
    while count > 1 && (count > i64::from(settings.max_items) || total > max_total) {
        let (id, copied, size, text): (i64, i64, i64, String) = tx
            .prepare_cached(
                "SELECT id, copied, size, text FROM items
                 WHERE NOT kept ORDER BY copied LIMIT 1",
            )?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        remove_item(tx, id, copied, &text)?;
        count -= 1;
        total -= size;
    }
    Ok(())
}

fn remove_item(tx: &Transaction, id: i64, copied: i64, text: &str) -> Result<()> {
    unindex_text(tx, copied, text)?;
    uncount_words(tx, text)?;
    tx.prepare_cached("DELETE FROM items WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}

fn uncount_words(tx: &Transaction, text: &str) -> Result<()> {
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
fn check_totals(store: &Store) {
    let sql = "SELECT items, bytes, (SELECT count(*) FROM items WHERE NOT kept),
               (SELECT coalesce(sum(size), 0) FROM items WHERE NOT kept) FROM totals";
    let read = |r: &Row| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)?]);
    let [items, bytes, real_items, real_bytes] = store.db.query_row(sql, [], read).unwrap();
    assert_eq!((items, bytes), (real_items, real_bytes));
}

/// Checks the search index and the totals against the items.
#[cfg(test)]
pub(crate) fn check_index(store: &Store) {
    check_totals(store);
    let check = "INSERT INTO item_text(item_text, rank) VALUES('integrity-check', 1)";
    store.db.execute(check, []).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::URI_LIST;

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

    #[test]
    fn many_can_open_a_new_history_at_once() {
        for _ in 0..100 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("history.db");
            let start = std::sync::Barrier::new(5);
            std::thread::scope(|scope| {
                for _ in 0..5 {
                    scope.spawn(|| {
                        start.wait();
                        Store::open(&path).unwrap().settings().unwrap();
                    });
                }
            });
        }
    }

    fn texts(store: &Store) -> Vec<String> {
        let items = store.recent(100).unwrap();
        items.into_iter().map(|item| item.text).collect()
    }

    fn count(store: &Store, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        store.db.query_row(&sql, [], |r| r.get(0)).unwrap()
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
        assert_eq!(store.formats(1).unwrap().unwrap(), rich);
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
        assert_eq!(store.formats(1).unwrap(), Some(newest));
        check_index(&store);
    }

    #[test]
    fn an_item_copied_from_the_list_moves_to_the_top_with_all_it_has() {
        let (_dir, mut store) = store();
        let formats = vec![format(TEXT, "one"), format("text/html", "<i>one</i>")];
        store.save(Clip::new(formats.clone()).unwrap(), 1).unwrap();
        store.save(text("two"), 2).unwrap();
        store.save(text("three"), 3).unwrap();
        store.set_pinned(2, true).unwrap();
        store.set_pinned(1, true).unwrap();
        let tag = store.add_tag("tag").unwrap();
        store.set_tag(1, tag, true).unwrap();

        store.move_to_top(1, 9).unwrap();
        assert_eq!(texts(&store), ["one", "three", "two"]);
        assert_eq!(store.item(1).unwrap().unwrap().copied, 9);
        assert_eq!(store.formats(1).unwrap(), Some(formats));
        assert_eq!(store.tags_of(1).unwrap(), [tag]);
        let pinned: Vec<i64> = store.pinned().unwrap().iter().map(|i| i.id).collect();
        assert_eq!(pinned, [2, 1]);
        check_index(&store);
        check_totals(&store);
    }

    #[test]
    fn an_item_copied_from_the_list_stays_below_newer_copies() {
        let (_dir, mut store) = store();
        for (copied, value) in [(1, "one"), (2, "two"), (5, "same moment"), (8, "newer")] {
            store.save(text(value), copied).unwrap();
        }
        store.move_to_top(1, 5).unwrap();
        assert_eq!(texts(&store), ["newer", "one", "same moment", "two"]);
        store.move_to_top(4, 7).unwrap();
        assert_eq!(store.item(4).unwrap().unwrap().copied, 8);
        check_index(&store);
    }

    #[test]
    fn nothing_moves_to_the_top_when_it_is_gone_or_the_setting_is_off() {
        let (_dir, mut store) = store();
        for (copied, value) in [(1, "one"), (2, "two"), (3, "three")] {
            store.save(text(value), copied).unwrap();
        }
        store.remove(1).unwrap();
        store.move_to_top(1, 8).unwrap();
        store.move_to_top(99, 8).unwrap();
        store.undo_remove().unwrap();
        assert_eq!(texts(&store), ["three", "two", "one"]);

        let off = Settings {
            to_top: false,
            ..Settings::default()
        };
        store.save_settings(&off).unwrap();
        store.move_to_top(1, 9).unwrap();
        assert_eq!(texts(&store), ["three", "two", "one"]);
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
    fn pinned_items_outlive_limits_and_every_clear() {
        let (_dir, mut store) = store();
        let mut settings = Settings {
            max_items: 2,
            clear_after_reboot: true,
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        for (copied, value) in [(1, "address"), (2, "server"), (3, "note")] {
            store.save(text(value), copied).unwrap();
            store.set_pinned(copied, value != "note").unwrap();
        }
        store.save(text("newer"), 4).unwrap();
        store.save(text("newest"), 5).unwrap();
        let all = ["newest", "newer", "server", "address"];
        assert_eq!(texts(&store), all);
        check_index(&store);

        store.clear_after_reboot("boot 1").unwrap();
        store.clear_after_reboot("boot 2").unwrap();
        assert_eq!(texts(&store), ["server", "address"]);
        store.save(text("one more"), 6).unwrap();
        settings.clear_every_minutes = 1;
        store.save_settings(&settings).unwrap();
        store.clear_when_due(0).unwrap();
        store.clear_when_due(MINUTE_MICROS).unwrap();
        assert_eq!(texts(&store), ["server", "address"]);
        assert_eq!(count(&store, "words"), 2);
        check_index(&store);
    }

    #[test]
    fn tagged_items_outlive_limits_and_clears_until_the_tag_goes() {
        let (_dir, mut store) = store();
        let two = Settings {
            max_items: 2,
            ..Settings::default()
        };
        store.save_settings(&two).unwrap();
        store.save(text("address"), 1).unwrap();
        let work = store.add_tag("Work").unwrap();
        let home = store.add_tag("Home").unwrap();
        assert_eq!(store.add_tag("work").unwrap(), work);
        store.set_tag(1, work, true).unwrap();
        store.set_tag(1, work, true).unwrap();
        store.set_tag(1, home, true).unwrap();
        for copied in 2..=5 {
            store.save(text(&format!("item {copied}")), copied).unwrap();
        }
        assert_eq!(texts(&store), ["item 5", "item 4", "address"]);
        assert_eq!(store.kept().unwrap(), 1);
        store.clear().unwrap();
        assert_eq!(texts(&store), ["address"]);
        store.set_tag(1, home, false).unwrap();
        assert_eq!(store.kept().unwrap(), 1);
        store.delete_tag(work).unwrap();
        assert_eq!(texts(&store), ["address"]);
        assert_eq!(store.kept().unwrap(), 0);
        check_index(&store);
        store.clear().unwrap();
        assert!(texts(&store).is_empty());
        check_index(&store);
    }

    #[test]
    fn lists_and_renames_tags() {
        let (_dir, mut store) = store();
        for copied in 1..=4 {
            store.save(text(&format!("item {copied}")), copied).unwrap();
        }
        let work = store.add_tag("Work").unwrap();
        let home = store.add_tag("Home").unwrap();
        for id in [1, 2, 4] {
            store.set_tag(id, work, true).unwrap();
        }
        store.set_pinned(3, true).unwrap();
        store.remove(4).unwrap();
        let tag = |id, name: &str, items| Tag {
            id,
            name: name.into(),
            items,
        };
        assert_eq!(
            store.tags().unwrap(),
            [tag(home, "Home", 0), tag(work, "Work", 2)]
        );
        assert!(!store.rename_tag(home, "WORK").unwrap());
        assert!(store.rename_tag(work, "work").unwrap());
        assert!(store.rename_tag(work, "Acme").unwrap());
        assert_eq!(store.tags().unwrap()[0], tag(work, "Acme", 2));
        assert_eq!(store.tags_of(1).unwrap(), [work]);
        let list = |scope, before| {
            let items = store.list(scope, before, 1).unwrap();
            items.iter().map(|item| item.id).collect::<Vec<_>>()
        };
        assert_eq!(list(Scope::Tag(work), i64::MAX), [2]);
        assert_eq!(list(Scope::Tag(work), 2), [1]);
        assert_eq!(list(Scope::Tag(home), i64::MAX), [0; 0]);
        assert_eq!(list(Scope::Pinned, i64::MAX), [3]);
        assert_eq!(list(Scope::All, i64::MAX), [3]);
        assert_eq!(store.moments(Scope::Tag(work)).unwrap(), [2, 1]);
        assert_eq!(store.moments(Scope::All).unwrap(), [3, 2, 1]);
    }

    #[test]
    fn an_edit_keeps_everything_but_the_text() {
        let (_dir, mut store) = store();
        let rich = vec![
            format(TEXT, "old wording"),
            format("text/html", "<b>old</b>"),
        ];
        store.save(Clip::new(rich).unwrap(), 1).unwrap();
        store.save(text("newer"), 2).unwrap();
        let tag = store.add_tag("Work").unwrap();
        store.set_tag(1, tag, true).unwrap();
        store.set_pinned(1, true).unwrap();
        let before = store.item(1).unwrap().unwrap();
        assert!(store.edit(1, "changed\r\nwording ").unwrap());
        let after = store.item(1).unwrap().unwrap();
        assert_eq!((after.copied, after.pinned), (before.copied, before.pinned));
        assert_eq!(after.text, "changed\r\nwording ");
        assert_eq!(store.tags_of(1).unwrap(), [tag]);
        let formats = store.formats(1).unwrap().unwrap();
        assert_eq!(formats, [format(TEXT, "changed\r\nwording ")]);
        let has_old = "SELECT count(*) FROM words WHERE word = 'old'";
        let old: i64 = store.db.query_row(has_old, [], |r| r.get(0)).unwrap();
        assert_eq!(old, 0);
        check_index(&store);

        assert!(!store.edit(1, "").unwrap());
        assert!(!store.edit(9, "text").unwrap());
        store.remove(2).unwrap();
        assert!(!store.edit(2, "text").unwrap());
        assert_eq!(texts(&store), ["changed\r\nwording "]);
    }

    #[test]
    fn an_edit_joins_an_item_with_the_same_text() {
        for hidden in [false, true] {
            let (_dir, mut store) = store();
            store.save(text("draft"), 1).unwrap();
            store.save(text("final"), 2).unwrap();
            let [one, two] = ["One", "Two"].map(|name| store.add_tag(name).unwrap());
            store.set_tag(1, one, true).unwrap();
            store.set_tag(2, two, true).unwrap();
            store.set_pinned(2, true).unwrap();
            store.set_current(Some(2)).unwrap();
            if hidden {
                store.remove(2).unwrap();
            }
            assert!(store.edit(1, "final").unwrap());
            store.undo_remove().unwrap();
            assert_eq!(texts(&store), ["final"]);
            let item = store.item(1).unwrap().unwrap();
            assert!(item.pinned);
            assert_eq!(store.tags_of(1).unwrap(), [one, two]);
            assert_eq!(store.current().unwrap(), Some(1));
            check_index(&store);
            // The same text again changes nothing.
            assert!(store.edit(1, "final").unwrap());
            check_index(&store);
        }
    }

    #[test]
    fn a_full_history_loses_nothing_unasked_when_a_pin_or_tag_goes() {
        let (_dir, mut store) = store();
        let limits = Settings {
            max_items: 3,
            ..Settings::default()
        };
        store.save_settings(&limits).unwrap();
        for copied in 1..=3 {
            store.save(text(&format!("old {copied}")), copied).unwrap();
        }
        let tag = store.add_tag("work").unwrap();
        store.set_tag(1, tag, true).unwrap();
        store.set_tag(2, tag, true).unwrap();
        store.set_pinned(3, true).unwrap();
        for copied in 4..=6 {
            store.save(text(&format!("new {copied}")), copied).unwrap();
        }
        assert_eq!(store.over_limits(&limits).unwrap(), 0);

        // One item goes to the top, where the next copy does not reach it.
        store.set_pinned(3, false).unwrap();
        assert_eq!(texts(&store)[0], "old 3");
        store.save(text("new 7"), now_micros()).unwrap();
        assert!(texts(&store).contains(&"old 3".into()));
        store.set_tag(2, tag, false).unwrap();
        assert_eq!(texts(&store)[0], "old 2");
        check_index(&store);

        // A tag can have many items, so the person learns how many go.
        store.save(text("new 8"), now_micros()).unwrap();
        assert_eq!(store.over_limits_without_tag(tag).unwrap(), 1);
        assert_eq!(store.tags().unwrap()[0].items, 1);
        assert!(texts(&store).contains(&"old 1".into()));
        store.delete_tag(tag).unwrap();
        assert!(!texts(&store).contains(&"old 1".into()));
        assert_eq!(store.over_limits(&limits).unwrap(), 0);
        check_totals(&store);
    }

    #[test]
    fn a_pin_or_tag_that_goes_leaves_an_item_with_room_at_its_place() {
        let (_dir, mut store) = store();
        for copied in 1..=3 {
            store.save(text(&copied.to_string()), copied).unwrap();
        }
        let tag = store.add_tag("work").unwrap();
        store.set_tag(1, tag, true).unwrap();
        store.set_tag(1, tag, false).unwrap();
        store.set_pinned(2, true).unwrap();
        store.set_pinned(2, false).unwrap();
        assert_eq!(texts(&store), ["3", "2", "1"]);
        assert_eq!(store.over_limits_without_tag(tag).unwrap(), 0);
    }

    #[test]
    fn counts_what_new_limits_would_remove() {
        let (_dir, mut store) = store();
        for copied in 1..=5 {
            let long = format!("{copied}{}", "x".repeat(599_999));
            store.save(text(&long), copied).unwrap();
        }
        store.set_pinned(5, true).unwrap();
        for (max_items, max_total_mb, removed) in [
            (4, 3, 0),
            (3, 3, 1),
            (4, 2, 1),
            (4, 1, 3),
            (0, 9, 3),
            (9, 0, 3),
        ] {
            let limits = Settings {
                max_items,
                max_total_mb,
                ..Settings::default()
            };
            assert_eq!(store.over_limits(&limits).unwrap(), removed);
            // The same rule as the limits themselves.
            let tx = store.db.transaction().unwrap();
            enforce_limits(&tx, &limits).unwrap();
            let left: i64 = tx
                .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
                .unwrap();
            assert_eq!(left, 5 - removed, "{max_items} {max_total_mb}");
        }
    }

    #[test]
    fn lists_pinned_items_apart_in_the_order_of_pinning() {
        let (_dir, mut store) = store();
        for copied in 1..=5 {
            store.save(text(&format!("item {copied}")), copied).unwrap();
        }
        for id in [4, 1] {
            store.set_pinned(id, true).unwrap();
            std::thread::sleep(Duration::from_micros(10));
        }
        let names = |items: Vec<Item>| items.iter().map(|item| item.id).collect::<Vec<_>>();
        assert_eq!(names(store.pinned().unwrap()), [4, 1]);
        assert_eq!(names(store.unpinned(i64::MAX, 2).unwrap()), [5, 3]);
        assert_eq!(names(store.unpinned(3, 2).unwrap()), [2]);
        store.set_pinned(4, false).unwrap();
        assert_eq!(names(store.unpinned(i64::MAX, 9).unwrap()), [5, 4, 3, 2]);
        check_totals(&store);
    }

    #[test]
    fn removed_items_are_hidden_until_undo_or_purge() {
        let (_dir, mut store) = store();
        for copied in 1..=4 {
            store.save(text(&format!("item {copied}")), copied).unwrap();
        }
        store.set_pinned(1, true).unwrap();
        store.remove(3).unwrap();
        store.remove(1).unwrap();
        assert_eq!(texts(&store), ["item 4", "item 2"]);
        assert!(store.pinned().unwrap().is_empty());
        assert_eq!(store.formats(3).unwrap(), None);
        store.undo_remove().unwrap();
        assert_eq!(texts(&store), ["item 4", "item 3", "item 2", "item 1"]);

        store.remove(3).unwrap();
        store.purge_removed().unwrap();
        store.undo_remove().unwrap();
        assert_eq!(texts(&store), ["item 4", "item 2", "item 1"]);
        check_index(&store);
    }

    #[test]
    fn a_clear_can_be_undone_and_spares_later_copies() {
        let (_dir, mut store) = store();
        for (copied, value) in [(1, "pinned"), (2, "old"), (3, "again")] {
            store.save(text(value), copied).unwrap();
        }
        store.set_pinned(1, true).unwrap();
        store.remove_unkept().unwrap();
        assert_eq!(texts(&store), ["pinned"]);
        store.undo_remove().unwrap();
        assert_eq!(texts(&store), ["again", "old", "pinned"]);

        store.remove_unkept().unwrap();
        store.save(text("again"), 4).unwrap();
        store.save(text("new"), 5).unwrap();
        store.purge_removed().unwrap();
        assert_eq!(texts(&store), ["new", "again", "pinned"]);
        assert_eq!(count(&store, "words"), 3);
        check_index(&store);
    }

    #[test]
    fn steps_to_the_next_older_or_newer_item() {
        let (_dir, mut store) = store();
        for copied in 1..=4 {
            store.save(text(&format!("item {copied}")), copied).unwrap();
        }
        store.remove(3).unwrap();
        let next = |id, older| store.neighbour(id, older).unwrap().map(|item| item.id);
        assert_eq!(next(Some(4), true), Some(2));
        assert_eq!(next(Some(2), false), Some(4));
        assert_eq!(next(Some(1), true), None);
        assert_eq!(next(None, true), Some(4));
        assert_eq!(next(Some(3), true), Some(4));
        assert_eq!(store.position(2).unwrap(), (2, 3));
        store.set_current(Some(2)).unwrap();
        assert_eq!(store.current().unwrap(), Some(2));
        store.set_current(None).unwrap();
        assert_eq!(store.current().unwrap(), None);
    }

    #[test]
    fn tells_formatted_text_and_the_size_of_a_picture() {
        let (_dir, mut store) = store();
        store.save(text("plain"), 1).unwrap();
        let rich = vec![format(TEXT, "rich"), format("text/html", "<b>rich</b>")];
        store.save(Clip::new(rich).unwrap(), 2).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 7, 128, 0, 0, 4, 176, 8, 2, 0, 0, 0]);
        let picture = Clip::new(vec![format("image/png", png)]).unwrap();
        store.save(picture, 3).unwrap();
        let items = store.recent(3).unwrap();
        assert_eq!(items[0].text, "1920 × 1200");
        assert_eq!(items[0].kind, Kind::Image);
        assert!(items[1].formatted && !items[2].formatted);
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
        let app = |program: &str, name: &str| IgnoredApp {
            program: program.into(),
            name: name.into(),
        };
        let changed = Settings {
            max_items: 7,
            max_total_mb: 8,
            max_copy_mb: 9,
            clear_every_minutes: 10,
            clear_after_reboot: true,
            trim: true,
            to_top: false,
            private: true,
            theme: Theme::Dark,
            notify: true,
            paste: true,
            setup_done: true,
            ignored: vec![app("/usr/bin/one", "One"), app("/two words", "Two Words")],
            taken_keys: vec!["<Super>v".into(), "<Super>m".into()],
            told_update: "0.1.4".into(),
            chosen_update: "0.1.5".into(),
        };
        store.save_settings(&changed).unwrap();
        drop(store);
        let store = Store::open(&dir.path().join("history.db")).unwrap();
        assert_eq!(store.settings().unwrap(), changed);
    }

    #[test]
    fn opens_and_reads_while_another_program_writes() {
        let (dir, mut store) = store();
        store.save(text("a copy"), 1).unwrap();
        let _writing = store.db.transaction().unwrap();
        let start = Instant::now();
        let other = Store::open(&dir.path().join("history.db")).unwrap();
        assert_eq!(other.recent(1).unwrap().len(), 1);
        assert!(start.elapsed() < PATIENCE / 2);
        let vacuum = other.db.query_row("PRAGMA auto_vacuum", [], |r| r.get(0));
        assert_eq!(vacuum, Ok(2), "incremental");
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

//! Export of the history to one file, and import from it.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior};

use crate::clip::{Clip, Format};
use crate::store::{Imported, NOT_REMOVED, Settings, Store};

/// "QLYR", which tells an export apart from other SQLite files.
const APPLICATION_ID: i64 = 0x514C_5952;
const VERSION: i64 = 1;
/// How much is saved at once, so that the recorder never waits long for its turn.
const BATCH_ITEMS: usize = 200;
const BATCH_BYTES: usize = 16_000_000;
const MEGABYTE: i64 = 1_000_000;

const SCHEMA: &str = "
CREATE TABLE out.items(id INTEGER PRIMARY KEY, copied INTEGER NOT NULL, pinned INTEGER);
CREATE TABLE out.formats(
    item INTEGER NOT NULL, position INTEGER NOT NULL, name TEXT NOT NULL, data BLOB NOT NULL,
    PRIMARY KEY(item, position)
);
CREATE TABLE out.tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE out.item_tags(item INTEGER NOT NULL, tag INTEGER NOT NULL, PRIMARY KEY(item, tag));
CREATE TABLE out.fingerprint(hash BLOB NOT NULL);
";
/// Everything that the fingerprint covers, in a fixed order.
const CONTENTS: [&str; 4] = [
    "SELECT id, copied, pinned FROM {}.items ORDER BY id",
    "SELECT item, position, name, data FROM {}.formats ORDER BY item, position",
    "SELECT id, name FROM {}.tags ORDER BY id",
    "SELECT item, tag FROM {}.item_tags ORDER BY item, tag",
];

#[derive(Debug)]
pub enum TransferError {
    /// The file was not made by Qlyro.
    NotAnExport,
    /// A newer version of Qlyro made the file.
    TooNew,
    Damaged,
    Disk(std::io::Error),
    Database(rusqlite::Error),
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            TransferError::NotAnExport => write!(f, "This file is not a Qlyro export."),
            TransferError::TooNew => write!(f, "A newer version of Qlyro made this file."),
            TransferError::Damaged => write!(f, "This file is damaged."),
            TransferError::Disk(error) => write!(f, "{error}"),
            TransferError::Database(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for TransferError {}

impl From<std::io::Error> for TransferError {
    fn from(error: std::io::Error) -> Self {
        TransferError::Disk(error)
    }
}

impl From<rusqlite::Error> for TransferError {
    fn from(error: rusqlite::Error) -> Self {
        TransferError::Database(error)
    }
}

type Result<T> = std::result::Result<T, TransferError>;

/// Every problem with reading the file means that it is damaged.
fn damaged(_: rusqlite::Error) -> TransferError {
    TransferError::Damaged
}

impl Store {
    /// Writes all items with their tags to a new file that only this person can read.
    /// Settings and items whose removal can still be undone stay out.
    pub fn export(&self, path: &Path) -> Result<()> {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".part");
        let unfinished = path.with_file_name(name);
        let result = self.write_export(&unfinished).and_then(|()| {
            File::open(&unfinished)?.sync_all()?;
            Ok(fs::rename(&unfinished, path)?)
        });
        if result.is_err() {
            let _ = fs::remove_file(&unfinished);
        }
        result
    }

    fn write_export(&self, path: &Path) -> Result<()> {
        if path.exists() {
            fs::remove_file(path)?;
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        let name = path
            .to_str()
            .ok_or_else(|| std::io::Error::other("The file name is not valid text."))?;
        self.db.execute("ATTACH ?1 AS out", [name])?;
        let result = self.fill_export();
        self.db.execute("DETACH out", [])?;
        result
    }

    fn fill_export(&self) -> Result<()> {
        self.db.execute_batch(&format!(
            "PRAGMA out.journal_mode = OFF;
             PRAGMA out.synchronous = OFF;
             PRAGMA out.application_id = {APPLICATION_ID};
             PRAGMA out.user_version = {VERSION};"
        ))?;
        // It only reads the history, so it takes no write lock there.
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Deferred)?;
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(&format!(
            "INSERT INTO out.items
                 SELECT id, copied, pinned FROM main.items WHERE {NOT_REMOVED} ORDER BY id;
             INSERT INTO out.formats SELECT item, position, name, data FROM main.formats
                 WHERE item IN (SELECT id FROM out.items) ORDER BY item, position;
             INSERT INTO out.tags SELECT id, name FROM main.tags;
             INSERT INTO out.item_tags SELECT item, tag FROM main.item_tags
                 WHERE item IN (SELECT id FROM out.items);"
        ))?;
        let hash = fingerprint(&tx, "out")?;
        tx.execute("INSERT INTO out.fingerprint VALUES(?1)", [&hash[..]])?;
        Ok(tx.commit()?)
    }
}

/// SQLite notices a damaged structure, but not a changed text. This covers both.
fn fingerprint(db: &Connection, schema: &str) -> rusqlite::Result<[u8; 32]> {
    let mut hasher = blake3::Hasher::new();
    for sql in CONTENTS {
        let mut query = db.prepare(&sql.replace("{}", schema))?;
        let columns = query.column_count();
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            for column in 0..columns {
                let (kind, data) = match row.get_ref(column)? {
                    ValueRef::Null => (0, Vec::new().into()),
                    ValueRef::Integer(number) => (1, number.to_le_bytes().to_vec().into()),
                    ValueRef::Real(number) => (2, number.to_le_bytes().to_vec().into()),
                    ValueRef::Text(text) => (3, Cow::Borrowed(text)),
                    ValueRef::Blob(blob) => (4, Cow::Borrowed(blob)),
                };
                hasher.update(&[kind]);
                hasher.update(&(data.len() as u64).to_le_bytes());
                hasher.update(&data);
            }
        }
    }
    Ok(hasher.finalize().into())
}

/// An export that was read once from start to end, so it is known to be whole.
pub struct Export {
    db: Connection,
    pub items: usize,
    path: PathBuf,
}

impl Export {
    pub fn open(path: &Path) -> Result<Self> {
        File::open(path)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(path, flags)?;
        // The file can come from anywhere, so nothing inside it may run.
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
        let number = |name: &str| {
            db.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i64>(0))
                .map_err(|error| match error.sqlite_error_code() {
                    Some(ErrorCode::NotADatabase) => TransferError::NotAnExport,
                    _ => TransferError::Damaged,
                })
        };
        if number("application_id")? != APPLICATION_ID {
            return Err(TransferError::NotAnExport);
        }
        if number("user_version")? > VERSION {
            return Err(TransferError::TooNew);
        }
        let state: String = db
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(damaged)?;
        let known: Vec<u8> = db
            .query_row("SELECT hash FROM fingerprint", [], |row| row.get(0))
            .map_err(damaged)?;
        if state != "ok" || known != fingerprint(&db, "main").map_err(damaged)? {
            return Err(TransferError::Damaged);
        }
        let mut export = Self {
            db,
            items: 0,
            path: path.into(),
        };
        export.each(|_| Ok(()))?;
        export.items = export.ids()?.len();
        Ok(export)
    }

    /// The settings with higher limits, if the current ones have no room for the new items. They
    /// leave some more room, so that the next copy does not remove the oldest item.
    pub fn higher_limits(&self, store: &Store) -> Result<Option<Settings>> {
        let (mut count, mut bytes) = store.counted()?;
        self.each(|item| {
            if item.pinned.is_none() && item.tags.is_empty() && !store.has(&item.clip)? {
                count += 1;
                bytes += item.clip.size() as i64;
            }
            Ok(())
        })?;
        let settings = store.settings()?;
        let max_items = u32::try_from(count).unwrap_or(u32::MAX);
        let max_total_mb = u32::try_from((bytes + MEGABYTE - 1) / MEGABYTE).unwrap_or(u32::MAX);
        let fits = max_items <= settings.max_items && max_total_mb <= settings.max_total_mb;
        let with_room = |needed: u32, least: u32| needed.saturating_add((needed / 4).max(least));
        Ok((!fits).then(|| Settings {
            max_items: settings.max_items.max(with_room(max_items, 1_000)),
            max_total_mb: settings.max_total_mb.max(with_room(max_total_mb, 100)),
            ..settings
        }))
    }

    /// Adds the items to the history, however many there are. Returns how many were new.
    pub fn import(&self, store: &mut Store, mut progress: impl FnMut(usize)) -> Result<usize> {
        let mut batch = Vec::new();
        let (mut bytes, mut done, mut new) = (0, 0, 0);
        let names = self.tag_names()?;
        store.add_tags(&names)?;
        self.each(|item| {
            bytes += item.clip.size();
            batch.push(item);
            if batch.len() == BATCH_ITEMS || bytes > BATCH_BYTES {
                done += batch.len();
                new += store.import(std::mem::take(&mut batch))?;
                bytes = 0;
                progress(done);
            }
            Ok(())
        })?;
        new += store.import(batch)?;
        Ok(new)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn ids(&self) -> Result<Vec<(i64, i64, Option<i64>)>> {
        let mut query = self
            .db
            .prepare("SELECT id, copied, pinned FROM items ORDER BY copied, id")
            .map_err(damaged)?;
        query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .and_then(Iterator::collect)
            .map_err(damaged)
    }

    fn tag_names(&self) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare("SELECT name FROM tags ORDER BY id")
            .map_err(damaged)?;
        query
            .query_map([], |row| row.get(0))
            .and_then(Iterator::collect)
            .map_err(damaged)
    }

    /// Reads the items from old to new.
    fn each(&self, mut act: impl FnMut(Imported) -> Result<()>) -> Result<()> {
        for (id, copied, pinned) in self.ids()? {
            let formats: rusqlite::Result<Vec<Format>> = self
                .db
                .prepare_cached("SELECT name, data FROM formats WHERE item = ?1 ORDER BY position")
                .and_then(|mut query| {
                    let read = |row: &rusqlite::Row| {
                        Ok(Format {
                            name: row.get(0)?,
                            data: row.get(1)?,
                        })
                    };
                    query.query_map([id], read)?.collect()
                });
            let tags: rusqlite::Result<Vec<String>> = self
                .db
                .prepare_cached(
                    "SELECT name FROM tags JOIN item_tags ON tag = tags.id WHERE item = ?1",
                )
                .and_then(|mut query| query.query_map([id], |row| row.get(0))?.collect());
            let clip = Clip::new(formats.map_err(damaged)?).ok_or(TransferError::Damaged)?;
            act(Imported {
                clip,
                copied,
                pinned,
                tags: tags.map_err(damaged)?,
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IgnoredApp, Item, Scope, TEXT, URI_LIST};
    use std::os::unix::fs::PermissionsExt;

    struct History {
        dir: tempfile::TempDir,
        store: Store,
    }

    fn history() -> History {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("history.db")).unwrap();
        History { dir, store }
    }

    fn clip(formats: &[(&str, &[u8])]) -> Clip {
        let formats = formats.iter().map(|(name, data)| Format {
            name: name.to_string(),
            data: data.to_vec(),
        });
        Clip::new(formats.collect()).unwrap()
    }

    fn text(value: &str) -> Clip {
        clip(&[(TEXT, value.as_bytes())])
    }

    /// Items of each kind, with a pin, tags, and one removed item.
    fn filled() -> History {
        let mut history = history();
        let store = &mut history.store;
        let rich = clip(&[
            (TEXT, "bold नमस्ते\r\n".as_bytes()),
            ("text/html", b"<b>bold</b>"),
            ("application/x-app", &[0, 159, 255, 0]),
        ]);
        let files = clip(&[(URI_LIST, b"file:///tmp/a%20b\r\n"), (TEXT, b"/tmp/a b")]);
        for (copied, clip) in [
            (10, rich),
            (20, clip(&[("image/png", &[137, 80, 78, 71])])),
            (30, files),
            (40, text("  spaces around  ")),
            (50, text("removed-secret-word")),
            (60, text("plain")),
        ] {
            store.save(clip, copied).unwrap();
        }
        store.set_pinned(3, true).unwrap();
        store.set_pinned(1, true).unwrap();
        let work = store.add_tag("Work").unwrap();
        let home = store.add_tag("घर").unwrap();
        store.add_tag("Empty").unwrap();
        store.set_tag(4, work, true).unwrap();
        store.set_tag(1, work, true).unwrap();
        store.set_tag(1, home, true).unwrap();
        store.remove(5).unwrap();
        history
    }

    /// Everything that an import must bring back, from old to new.
    fn contents(store: &Store) -> impl PartialEq + std::fmt::Debug + use<> {
        let names: Vec<(i64, String)> = store
            .tags()
            .unwrap()
            .into_iter()
            .map(|tag| (tag.id, tag.name))
            .collect();
        let pinned: Vec<i64> = store.pinned().unwrap().iter().map(|i| i.copied).collect();
        let mut items = store.recent(1000).unwrap();
        items.reverse();
        let items: Vec<_> = items
            .into_iter()
            .map(|item| {
                let mut tags: Vec<String> = store
                    .tags_of(item.id)
                    .unwrap()
                    .iter()
                    .map(|id| names.iter().find(|(tag, _)| tag == id).unwrap().1.clone())
                    .collect();
                tags.sort();
                let formats = store.formats(item.id).unwrap().unwrap();
                (Item { id: 0, ..item }, formats, tags)
            })
            .collect();
        let names: Vec<String> = names.into_iter().map(|(_, name)| name).collect();
        (names, pinned, items)
    }

    #[test]
    fn an_export_imports_back_exactly_and_only_once() {
        let from = filled();
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        assert!(!from.dir.path().join("export.qlyro.part").exists());

        let mut to = history();
        let trim = Settings {
            trim: true,
            max_copy_mb: 0,
            max_items: 1,
            ..Settings::default()
        };
        to.store.save_settings(&trim).unwrap();
        let export = Export::open(&file).unwrap();
        assert_eq!(export.items, 5);
        assert_eq!(export.import(&mut to.store, |_| ()).unwrap(), 5);
        assert_eq!(contents(&to.store), contents(&from.store));
        crate::store::check_index(&to.store);

        assert_eq!(export.import(&mut to.store, |_| ()).unwrap(), 0);
        assert_eq!(contents(&to.store), contents(&from.store));
        assert_eq!(to.store.settings().unwrap(), trim);
    }

    #[test]
    fn an_import_keeps_what_is_there() {
        let from = filled();
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        let mut to = history();
        // The same moment as another item of the file, and the same content at another moment.
        to.store.save(text("mine"), 10).unwrap();
        to.store.save(text("  spaces around  "), 70).unwrap();
        Export::open(&file)
            .unwrap()
            .import(&mut to.store, |_| ())
            .unwrap();
        let all = to.store.recent(100).unwrap();
        let times: Vec<i64> = all.iter().map(|item| item.copied).collect();
        assert_eq!(times, [70, 60, 30, 20, 11, 10]);
        let work = to.store.tags().unwrap()[1].id;
        let tagged = to.store.list(Scope::Tag(work), i64::MAX, 9).unwrap();
        assert_eq!(tagged.len(), 2);
        assert_eq!(tagged[0].text, "  spaces around  ");
        crate::store::check_index(&to.store);
    }

    #[test]
    fn an_edited_item_and_its_old_text_can_both_be_there() {
        let mut from = history();
        from.store.save(text("old text"), 10).unwrap();
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        assert!(from.store.edit(1, "new text").unwrap());
        let export = Export::open(&file).unwrap();
        assert_eq!(export.import(&mut from.store, |_| ()).unwrap(), 1);
        let all = from.store.recent(9).unwrap();
        let all: Vec<_> = all.iter().map(|i| (i.copied, i.text.as_str())).collect();
        assert_eq!(all, [(11, "old text"), (10, "new text")]);
    }

    #[test]
    fn an_export_tells_nothing_else_and_only_to_its_owner() {
        let mut from = filled();
        let settings = Settings {
            ignored: vec![IgnoredApp {
                program: "/usr/bin/ignored-program".into(),
                name: "Ignored".into(),
            }],
            ..Settings::default()
        };
        from.store.save_settings(&settings).unwrap();
        let file = from.dir.path().join("export.qlyro");
        std::fs::write(&file, "an older export").unwrap();
        from.store.export(&file).unwrap();
        let raw = std::fs::read(&file).unwrap();
        let has = |word: &str| raw.windows(word.len()).any(|part| part == word.as_bytes());
        assert!(has("plain"));
        assert!(!has("removed-secret-word"));
        assert!(!has("ignored-program"));
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_failed_export_leaves_nothing_behind() {
        let from = filled();
        let folder = from.dir.path().join("missing/export.qlyro");
        assert!(from.store.export(&folder).is_err());
        let taken = from.dir.path().join("folder.qlyro");
        std::fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(from.store.export(&taken).is_err());
        assert!(!from.dir.path().join("folder.qlyro.part").exists());
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        assert_eq!(Export::open(&file).unwrap().items, 5);
    }

    #[test]
    fn refuses_foreign_and_newer_files() {
        let from = filled();
        let path = |name: &str| from.dir.path().join(name);
        let open = |name: &str| Export::open(&path(name)).err().unwrap();
        std::fs::write(path("text"), "just some text, longer than nothing").unwrap();
        assert!(matches!(open("text"), TransferError::NotAnExport));
        std::fs::write(path("empty"), "").unwrap();
        assert!(matches!(open("empty"), TransferError::NotAnExport));
        // The history itself is an SQLite file too.
        assert!(matches!(open("history.db"), TransferError::NotAnExport));
        assert!(matches!(open("nothing here"), TransferError::Disk(_)));
        from.store.export(&path("newer")).unwrap();
        let newer = Connection::open(path("newer")).unwrap();
        newer.execute_batch("PRAGMA user_version = 2").unwrap();
        assert!(matches!(open("newer"), TransferError::TooNew));
    }

    #[test]
    fn a_damaged_file_never_imports_a_part() {
        let mut from = history();
        for copied in 1..=300 {
            let long = format!("item {copied} {}", "word ".repeat(200));
            from.store.save(text(&long), copied).unwrap();
        }
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        let whole = std::fs::read(&file).unwrap();
        let broken = from.dir.path().join("broken.qlyro");
        for part in 1..20 {
            std::fs::write(&broken, &whole[..whole.len() * part / 20]).unwrap();
            assert!(Export::open(&broken).is_err(), "cut at {part}/20");
        }
        // A change in a part that holds nothing does no harm. Any other one is noticed.
        let mut refused = 0;
        for place in (0..whole.len()).step_by(whole.len() / 97) {
            let mut changed = whole.clone();
            let end = (place + 8).min(whole.len());
            changed[place..end].fill(b'x');
            std::fs::write(&broken, &changed).unwrap();
            match Export::open(&broken) {
                Err(_) => refused += 1,
                Ok(export) => {
                    let mut to = history();
                    export.import(&mut to.store, |_| ()).unwrap();
                    assert_eq!(contents(&to.store), contents(&from.store), "at {place}");
                }
            }
        }
        assert!(refused > 50, "{refused}");
    }

    #[test]
    fn nothing_inside_a_file_can_run() {
        let from = filled();
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        let hostile = Connection::open(&file).unwrap();
        hostile
            .execute_batch(
                "ALTER TABLE items RENAME TO real_items;
                 CREATE VIEW items AS SELECT id, copied, pinned FROM real_items;",
            )
            .unwrap();
        assert!(matches!(Export::open(&file), Err(TransferError::Damaged)));
    }

    #[test]
    fn tells_which_limits_an_import_needs() {
        let mut from = history();
        for copied in 1..=5 {
            let item = format!("{copied} {}", "x".repeat(600_000));
            from.store.save(text(&item), copied).unwrap();
        }
        from.store.set_pinned(1, true).unwrap();
        let file = from.dir.path().join("export.qlyro");
        from.store.export(&file).unwrap();
        let export = Export::open(&file).unwrap();
        // All items are there already.
        assert_eq!(export.higher_limits(&from.store).unwrap(), None);

        let mut to = history();
        assert_eq!(export.higher_limits(&to.store).unwrap(), None);
        let small = Settings {
            max_items: 3,
            max_total_mb: 1,
            trim: true,
            ..Settings::default()
        };
        to.store.save_settings(&small).unwrap();
        let higher = export.higher_limits(&to.store).unwrap().unwrap();
        let wanted = Settings {
            max_items: 1_004,
            max_total_mb: 103,
            ..small
        };
        assert_eq!(higher, wanted);
        to.store.save_settings(&higher).unwrap();
        export.import(&mut to.store, |_| ()).unwrap();
        assert_eq!(to.store.over_limits(&higher).unwrap(), 0);
        to.store.save(text("one more"), 9).unwrap();
        assert_eq!(to.store.recent(9).unwrap().len(), 6);
    }
}

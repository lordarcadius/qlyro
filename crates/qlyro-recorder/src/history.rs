use std::collections::HashSet;

use anyhow::Result;
use qlyro_core::{Clip, Format, Store, TEXT};
use x11rb::protocol::xproto::Timestamp;

/// One copy as the recorder read it from the clipboard.
pub struct Copied {
    /// The order of this copy in the history.
    pub copied: i64,
    /// When the source app took the clipboard, in X server time.
    pub time: Timestamp,
    pub at_start: bool,
    pub password: bool,
    pub bare: bool,
    pub cut_short: bool,
    pub formats: Vec<Format>,
}

/// A saved copy that belongs back on the clipboard, unless something newer than `newest` is there.
pub struct PutBack {
    pub newest: i64,
    pub time: Timestamp,
    pub formats: Vec<Format>,
}

/// The latest copy, remembered to recognise what GNOME offers after its app closes.
struct Last {
    copied: i64,
    /// A password, or a copy made in private mode. It is never saved.
    secret: bool,
    prints: Prints,
}

/// Fingerprints of a copy's text and picture. They stay in memory.
#[derive(Default, PartialEq)]
struct Prints {
    text: Option<blake3::Hash>,
    picture: Option<blake3::Hash>,
}

impl Prints {
    fn new(formats: &[Format]) -> Self {
        let text = formats.iter().find(|f| f.name == TEXT);
        let picture = formats.iter().find(|f| f.name.starts_with("image/"));
        Self {
            text: text.map(|f| print_text(&f.data)),
            picture: picture.map(|f| blake3::hash(&f.data)),
        }
    }

    fn shares_content(&self, other: &Self) -> bool {
        (self.text.is_some() && self.text == other.text)
            || (self.picture.is_some() && self.picture == other.picture)
    }
}

/// Ignores the kind of line endings, because GTK 3 apps give GNOME other ones than the recorder.
fn print_text(data: &[u8]) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    for part in String::from_utf8_lossy(data).split("\r\n") {
        hasher.update(part.as_bytes()).update(b"\n");
    }
    hasher.finalize()
}

/// Decides what happens to each copy: save it, skip it, or put an earlier one back.
pub struct History {
    pub store: Store,
    last: Option<Last>,
    /// Copies made in private mode that are still being read.
    private: HashSet<i64>,
    /// The copy that shows what the clipboard holds now. It can be the leftover of `last`.
    settled: i64,
}

impl History {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            last: None,
            private: HashSet::new(),
            settled: 0,
        }
    }

    /// Private mode counts from the moment of the copy, even if it is off when the copy is read.
    pub fn started(&mut self, copied: i64) -> Result<()> {
        if self.store.settings()?.private {
            self.private.insert(copied);
            self.store.set_last_was_secret(true)?;
        }
        Ok(())
    }

    pub fn password_copied(&mut self, copied: i64) -> Result<()> {
        self.store.set_last_was_secret(true)?;
        self.remember(copied, true, Prints::default());
        Ok(())
    }

    pub fn copied(&mut self, copy: Copied) -> Result<Option<PutBack>> {
        let prints = Prints::new(&copy.formats);
        let private = self.private.remove(&copy.copied) || self.store.settings()?.private;
        if copy.bare && self.is_leftover(&copy, &prints)? {
            self.settled = copy.copied;
            let full = self.put_back(copy.copied, copy.time)?;
            return Ok(full.filter(|full| full.formats.len() > copy.formats.len()));
        }
        let secret_at_start = copy.at_start && self.store.last_was_secret()?;
        if copy.password || private || secret_at_start {
            self.store.set_last_was_secret(true)?;
            self.remember(copy.copied, true, prints);
            return Ok(None);
        }
        let Some(clip) = Clip::new(copy.formats) else {
            if self.is_newest(copy.copied) {
                self.last = None;
            }
            return Ok(None);
        };
        self.store.set_last_was_secret(false)?;
        self.remember(copy.copied, false, prints);
        // With trim on, what GNOME kept of a saved copy cannot be recognised after a restart.
        let may_be_leftover = copy.at_start && copy.bare;
        let clip = if copy.cut_short || may_be_leftover {
            clip.cut_short()
        } else {
            clip
        };
        self.store.save(clip, copy.copied)?;
        Ok(None)
    }

    /// The clipboard became empty after the copy `newest`.
    pub fn emptied(&mut self, newest: i64, time: Timestamp) -> Result<Option<PutBack>> {
        if self.settled == newest {
            self.put_back(newest, time)
        } else {
            Ok(None)
        }
    }

    fn is_newest(&self, copied: i64) -> bool {
        self.last.as_ref().is_none_or(|last| last.copied <= copied)
    }

    fn remember(&mut self, copied: i64, secret: bool, prints: Prints) {
        if self.is_newest(copied) {
            self.settled = copied;
            self.last = Some(Last {
                copied,
                secret,
                prints,
            });
        }
    }

    /// GNOME offers a closed app's text or picture again like a new copy, without a password mark.
    fn is_leftover(&mut self, copy: &Copied, prints: &Prints) -> Result<bool> {
        if copy.at_start {
            return self.is_leftover_at_start(prints);
        }
        Ok(match &self.last {
            Some(last) if last.secret && last.prints == Prints::default() => {
                self.last = None;
                true
            }
            Some(last) => last.prints.shares_content(prints),
            None => false,
        })
    }

    fn is_leftover_at_start(&mut self, prints: &Prints) -> Result<bool> {
        if self.store.last_was_secret()? {
            return Ok(false);
        }
        let Some(newest) = self.store.recent(1)?.pop() else {
            return Ok(false);
        };
        let saved = self.store.formats(newest.copied)?.unwrap_or_default();
        let saved = Prints::new(&saved);
        let is_leftover = saved.shares_content(prints);
        if is_leftover {
            self.last = Some(Last {
                copied: newest.copied,
                secret: false,
                prints: saved,
            });
        }
        Ok(is_leftover)
    }

    fn put_back(&self, newest: i64, time: Timestamp) -> Result<Option<PutBack>> {
        let Some(last) = self.last.as_ref().filter(|last| !last.secret) else {
            return Ok(None);
        };
        let formats = self.store.formats(last.copied)?;
        Ok(formats.map(|formats| PutBack {
            newest,
            time,
            formats,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history() -> (tempfile::TempDir, History) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("history.db")).unwrap();
        (dir, History::new(store))
    }

    fn copy(copied: i64, formats: &[(&str, &str)]) -> Copied {
        Copied {
            copied,
            time: 0,
            at_start: false,
            password: false,
            bare: formats.len() == 1,
            cut_short: false,
            formats: formats
                .iter()
                .map(|(name, data)| Format {
                    name: name.to_string(),
                    data: data.as_bytes().to_vec(),
                })
                .collect(),
        }
    }

    fn texts(history: &History) -> Vec<String> {
        let items = history.store.recent(10).unwrap();
        items.into_iter().map(|item| item.text).collect()
    }

    const RICH: [(&str, &str); 2] = [(TEXT, "cell"), ("text/html", "<b>cell</b>")];

    #[test]
    fn a_leftover_brings_the_full_copy_back() {
        let (_dir, mut history) = history();
        assert!(history.copied(copy(1, &RICH)).unwrap().is_none());
        let back = history.copied(copy(2, &RICH[..1])).unwrap().unwrap();
        assert_eq!((back.newest, back.formats.len()), (2, 2));
        assert_eq!(texts(&history), ["cell"]);
        assert!(history.emptied(2, 0).unwrap().is_some());
        assert!(history.copied(copy(3, &[(TEXT, "new")])).unwrap().is_none());
        assert_eq!(texts(&history), ["new", "cell"]);
    }

    #[test]
    fn an_empty_clipboard_brings_back_only_the_copy_it_held() {
        let (_dir, mut history) = history();
        history.copied(copy(1, &RICH)).unwrap();
        assert!(history.emptied(2, 0).unwrap().is_none());
        assert!(history.emptied(1, 0).unwrap().is_some());
        history.copied(copy(3, &[])).unwrap();
        assert!(history.emptied(3, 0).unwrap().is_none());
    }

    #[test]
    fn a_password_is_recognised_before_its_text_is_known() {
        let (_dir, mut history) = history();
        history.password_copied(1).unwrap();
        history.copied(copy(2, &[(TEXT, "hunter2")])).unwrap();
        assert!(texts(&history).is_empty());
        history.copied(copy(3, &[(TEXT, "public")])).unwrap();
        assert_eq!(texts(&history), ["public"]);
    }

    #[test]
    fn a_restart_knows_whether_the_clipboard_may_hold_a_password() {
        let (dir, mut history) = history();
        let reopen = || History::new(Store::open(&dir.path().join("history.db")).unwrap());
        let at_start = |copied, formats: &[(&str, &str)]| Copied {
            at_start: true,
            ..copy(copied, formats)
        };
        history.copied(copy(1, &RICH)).unwrap();
        let back = reopen().copied(at_start(2, &RICH[..1])).unwrap();
        assert_eq!(back.unwrap().formats.len(), 2);

        history.password_copied(3).unwrap();
        let mut history = reopen();
        history.copied(at_start(4, &[(TEXT, "hunter2")])).unwrap();
        assert_eq!(texts(&history), ["cell"]);

        history.copied(copy(5, &[(TEXT, "public")])).unwrap();
        let mut history = reopen();
        history.copied(at_start(6, &[(TEXT, "missed")])).unwrap();
        assert_eq!(texts(&history), ["missed", "public", "cell"]);
    }

    #[test]
    fn a_leftover_in_private_mode_still_brings_the_full_copy_back() {
        let (_dir, mut history) = history();
        history.copied(copy(1, &RICH)).unwrap();
        let mut settings = history.store.settings().unwrap();
        settings.private = true;
        history.store.save_settings(&settings).unwrap();
        history.started(2).unwrap();
        assert!(history.copied(copy(2, &RICH[..1])).unwrap().is_some());
        assert_eq!(texts(&history), ["cell"]);
    }

    #[test]
    fn a_restart_keeps_the_formats_of_a_trimmed_copy() {
        let (dir, mut history) = history();
        let mut settings = history.store.settings().unwrap();
        settings.trim = true;
        history.store.save_settings(&settings).unwrap();
        let spaced = [(TEXT, " cell "), ("text/html", "<b>cell</b>")];
        history.copied(copy(1, &spaced)).unwrap();
        let mut history = History::new(Store::open(&dir.path().join("history.db")).unwrap());
        history
            .copied(Copied {
                at_start: true,
                ..copy(2, &spaced[..1])
            })
            .unwrap();
        assert_eq!(history.store.formats(2).unwrap().unwrap().len(), 2);
    }

    #[test]
    fn a_restart_keeps_a_secret_copy_secret_until_its_app_closes() {
        let (dir, mut history) = history();
        history.password_copied(1).unwrap();
        let mut history = History::new(Store::open(&dir.path().join("history.db")).unwrap());
        history
            .copied(Copied {
                at_start: true,
                ..copy(2, &RICH)
            })
            .unwrap();
        history.copied(copy(3, &RICH[..1])).unwrap();
        assert!(texts(&history).is_empty());
    }

    #[test]
    fn a_slow_older_copy_does_not_replace_the_latest() {
        let (_dir, mut history) = history();
        history.copied(copy(5, &RICH)).unwrap();
        history
            .copied(copy(2, &[(TEXT, "slow"), ("text/html", "s")]))
            .unwrap();
        assert_eq!(texts(&history), ["cell", "slow"]);
        assert!(history.copied(copy(6, &RICH[..1])).unwrap().is_some());
    }
}

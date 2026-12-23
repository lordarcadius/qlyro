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
    formats: usize,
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
        let print = |wanted: &dyn Fn(&str) -> bool| {
            let format = formats.iter().find(|f| wanted(&f.name));
            format.map(|f| blake3::hash(&f.data))
        };
        Self {
            text: print(&|name| name == TEXT),
            picture: print(&|name| name.starts_with("image/")),
        }
    }

    fn shares_content(&self, other: &Self) -> bool {
        (self.text.is_some() && self.text == other.text)
            || (self.picture.is_some() && self.picture == other.picture)
    }
}

/// Decides what happens to each copy: save it, skip it, or put an earlier one back.
pub struct History {
    pub store: Store,
    last: Option<Last>,
    /// The copy that shows what the clipboard holds now. It can be the leftover of `last`.
    settled: i64,
}

impl History {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            last: None,
            settled: 0,
        }
    }

    pub fn password_copied(&mut self, copied: i64) -> Result<()> {
        self.store.set_last_was_secret(true)?;
        self.remember(copied, true, 0, Prints::default());
        Ok(())
    }

    pub fn copied(&mut self, copy: Copied) -> Result<Option<PutBack>> {
        let prints = Prints::new(&copy.formats);
        if copy.password || self.store.settings()?.private {
            self.store.set_last_was_secret(true)?;
            self.remember(copy.copied, true, 0, prints);
            return Ok(None);
        }
        if copy.bare && self.is_leftover(&copy, &prints)? {
            self.settled = copy.copied;
            return match &self.last {
                Some(last) if last.formats > copy.formats.len() => {
                    self.put_back(copy.copied, copy.time)
                }
                _ => Ok(None),
            };
        }
        let Some(clip) = Clip::new(copy.formats) else {
            if self.is_newest(copy.copied) {
                self.last = None;
            }
            return Ok(None);
        };
        self.store.set_last_was_secret(false)?;
        self.remember(copy.copied, false, clip.formats().len(), prints);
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

    fn remember(&mut self, copied: i64, secret: bool, formats: usize, prints: Prints) {
        if self.is_newest(copied) {
            self.settled = copied;
            self.last = Some(Last {
                copied,
                secret,
                formats,
                prints,
            });
        }
    }

    /// GNOME offers a closed app's text or picture again like a new copy, without a password mark.
    fn is_leftover(&mut self, copy: &Copied, prints: &Prints) -> Result<bool> {
        if copy.at_start {
            return self.is_leftover_at_start(copy);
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

    fn is_leftover_at_start(&mut self, copy: &Copied) -> Result<bool> {
        if self.store.last_was_secret()? {
            return Ok(true);
        }
        let (Some(clip), Some(newest)) =
            (Clip::new(copy.formats.clone()), self.store.recent(1)?.pop())
        else {
            return Ok(false);
        };
        if self.store.hash(newest.id)? != clip.hash() {
            return Ok(false);
        }
        let saved = self.store.formats(newest.copied)?.unwrap_or_default();
        self.last = Some(Last {
            copied: newest.copied,
            secret: false,
            formats: saved.len(),
            prints: Prints::new(&saved),
        });
        Ok(true)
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

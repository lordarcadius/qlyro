//! Reads the history for the window, on its own thread.

use std::path::Path;

use anyhow::Result;
use qlyro_core::{Hit, Item, Search, SearchError, SearchOptions, Settings, Store};

pub const PAGE: usize = 50;
const MAX_RESULTS: usize = 200;

pub struct Reader {
    pub store: Store,
    search: Search,
}

/// What the window wants to show.
#[derive(Clone, Debug)]
pub struct Ask {
    pub query: String,
    pub options: SearchOptions,
    /// How many unpinned items to list.
    pub items: usize,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub content: Content,
    /// The item on the clipboard.
    pub current: Option<i64>,
    pub settings: Settings,
    /// More items follow after the listed ones.
    pub more: bool,
}

/// What the bar menu and the notifications show.
#[derive(Debug)]
pub struct News {
    pub settings: Settings,
    pub current: Option<i64>,
    pub newest: Option<Item>,
    pub pinned: Vec<Item>,
    pub recent: Vec<Item>,
}

#[derive(Debug)]
pub enum Content {
    History {
        pinned: Vec<Item>,
        recent: Vec<Item>,
    },
    Results {
        query: String,
        hits: Vec<Hit>,
        full: bool,
    },
    BadPattern,
}

impl Default for Content {
    fn default() -> Self {
        Content::History {
            pinned: Vec::new(),
            recent: Vec::new(),
        }
    }
}

impl Listing {
    pub fn item(&self, id: i64) -> Option<&Item> {
        let fits = |item: &&Item| item.id == id;
        match &self.content {
            Content::History { pinned, recent } => pinned.iter().chain(recent).find(fits),
            Content::Results { hits, .. } => hits.iter().map(|hit| &hit.item).find(fits),
            Content::BadPattern => None,
        }
    }
}

impl Reader {
    pub fn open(history: &Path) -> Result<Self> {
        Ok(Self {
            store: Store::open(history)?,
            search: Search::open(history)?,
        })
    }

    pub fn news(&self, recent: usize) -> Result<News> {
        Ok(News {
            settings: self.store.settings()?,
            current: self.store.current()?,
            newest: self.store.recent(1)?.pop(),
            pinned: self.store.pinned()?,
            recent: self.store.unpinned(i64::MAX, recent)?,
        })
    }

    pub fn list(&mut self, ask: Ask) -> Result<Listing> {
        let mut listing = Listing {
            current: self.store.current()?,
            settings: self.store.settings()?,
            ..Listing::default()
        };
        if ask.query.trim().is_empty() {
            let recent = self.store.unpinned(i64::MAX, ask.items)?;
            listing.more = recent.len() == ask.items;
            let pinned = self.store.pinned()?;
            listing.content = Content::History { pinned, recent };
            return Ok(listing);
        }
        listing.content = match self.search.find(&ask.query, ask.options, MAX_RESULTS) {
            Ok(hits) => Content::Results {
                query: ask.query,
                full: hits.len() == MAX_RESULTS,
                hits,
            },
            Err(SearchError::BadRegex(_)) => Content::BadPattern,
            Err(error) => return Err(error.into()),
        };
        Ok(listing)
    }
}

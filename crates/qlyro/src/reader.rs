//! Reads the history for the window, on its own thread.

use std::path::Path;

use anyhow::Result;
use qlyro_core::{
    Hit, Item, Scope, Search, SearchError, SearchOptions, Settings, Store, TEXT, Tag,
};

use crate::preview::start_of;

pub const PAGE: usize = 50;
const MAX_RESULTS: usize = 200;
/// GTK prepares about 200 rows around the visible ones.
const MAX_IN_VIEW: usize = 500;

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
    /// How many items stay when the history is cleared.
    pub kept: i64,
    /// Only for the window.
    pub tags: Vec<Tag>,
}

/// The text of an item, and what the person can do with it.
#[derive(Debug)]
pub struct Detail {
    pub text: String,
    pub tags: Vec<String>,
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
    /// All items of a scope, of which only some are read.
    Long {
        moments: Vec<i64>,
        read: Vec<Item>,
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
            Content::Long { read, .. } => read.iter().find(fits),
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
            kept: self.store.kept()?,
            ..Listing::default()
        };
        if ask.query.trim().is_empty() {
            let recent = self.store.unpinned(i64::MAX, ask.items)?;
            listing.more = recent.len() == ask.items;
            let pinned = self.store.pinned()?;
            listing.content = Content::History { pinned, recent };
            return Ok(listing);
        }
        listing.content = self.find(ask.query, ask.options)?;
        Ok(listing)
    }

    /// Everything that the window shows. `view` tells which items it shows now, by their moments.
    pub fn list_all(
        &mut self,
        query: String,
        options: SearchOptions,
        view: Option<(i64, i64)>,
    ) -> Result<Listing> {
        let content = if query.trim().is_empty() {
            let mut read = self.store.list(options.scope, i64::MAX, PAGE)?;
            if let Some((first, last)) = view {
                read.extend(self.between(options.scope, first, last)?);
            }
            let moments = self.store.moments(options.scope)?;
            Content::Long { moments, read }
        } else {
            self.find(query, options)?
        };
        Ok(Listing {
            content,
            current: self.store.current()?,
            settings: self.store.settings()?,
            kept: self.store.kept()?,
            tags: self.store.tags()?,
            more: false,
        })
    }

    /// The items copied from `first` to `last`, from new to old.
    pub fn between(&self, scope: Scope, first: i64, last: i64) -> Result<Vec<Item>> {
        let mut items = self
            .store
            .list(scope, last.saturating_add(1), MAX_IN_VIEW)?;
        items.retain(|item| item.copied >= first);
        Ok(items)
    }

    fn find(&mut self, query: String, options: SearchOptions) -> Result<Content> {
        match self.search.find(&query, options, MAX_RESULTS) {
            Ok(hits) => Ok(Content::Results {
                query,
                full: hits.len() == MAX_RESULTS,
                hits,
            }),
            Err(SearchError::BadRegex(_)) => Ok(Content::BadPattern),
            Err(error) => Err(error.into()),
        }
    }

    pub fn detail(&self, id: i64) -> Result<Detail> {
        let own = self.store.tags_of(id)?;
        let tags = self.store.tags()?.into_iter();
        Ok(Detail {
            text: self.store.text(id)?.unwrap_or_default(),
            tags: tags
                .filter(|tag| own.contains(&tag.id))
                .map(|tag| tag.name)
                .collect(),
        })
    }

    /// The whole text of an item, or `None` if the window cannot show it unchanged.
    pub fn editable(&self, id: i64) -> Result<Option<String>> {
        let formats = self.store.formats(id)?.unwrap_or_default();
        let text = formats.into_iter().find(|format| format.name == TEXT);
        let text = text.and_then(|format| String::from_utf8(format.data).ok());
        Ok(text.filter(|text| start_of(text) == *text))
    }
}

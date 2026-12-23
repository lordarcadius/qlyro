//! Storage, search, limits and privacy settings for Qlyro. It has no UI and no clipboard code.

mod clip;
mod search;
mod store;
mod words;

pub use clip::{Clip, Format, Kind, TEXT, URI_LIST};
pub use search::{Hit, Search, SearchError, SearchOptions};
pub use store::{Item, Settings, Store, now_micros};

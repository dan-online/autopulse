//! Readarr - Readarr trigger
//!
//! This trigger is used to process a file from Readarr
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_readarr:
//!     type: readarr
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_readarr:
//!     type: readarr
//!     rewrite:
//!       from: "/downloads/books"
//!       to: "/books"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Readarr`] for all options

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Readarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
    /// Options every trigger accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TriggerOptions,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct BookFile {
    path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct RenamedBookFile {
    path: String,
    previous_path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct Author {
    path: String,
}

// Based on https://github.com/Readarr/Readarr/blob/develop/src/NzbDrone.Core/Notifications/Webhook/WebhookBase.cs
#[derive(Deserialize, Clone)]
#[serde(tag = "eventType", rename_all_fields = "camelCase")]
#[doc(hidden)]
pub enum ReadarrRequest {
    Download {
        book_files: Vec<BookFile>,
    },
    Rename {
        renamed_book_files: Vec<RenamedBookFile>,
    },
    AuthorDelete {
        author: Author,
    },
    BookDelete {
        author: Author,
    },
    BookFileDelete {
        book_file: BookFile,
    },
    Test,
    #[serde(other)]
    Other,
}

impl TriggerRequest for ReadarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        serde_json::from_value(json).map_err(|e| anyhow::anyhow!(e))
    }
    fn paths(&self) -> Vec<ScanPath> {
        match self {
            Self::Download { book_files } => book_files
                .iter()
                .map(|book_file| ScanPath::existing(book_file.path.clone()))
                .collect(),
            Self::Rename { renamed_book_files } => renamed_book_files
                .iter()
                .flat_map(|file| {
                    [
                        ScanPath::removed(file.previous_path.clone()),
                        ScanPath::existing(file.path.clone()),
                    ]
                })
                .collect(),
            Self::AuthorDelete { author } | Self::BookDelete { author } => {
                vec![ScanPath::removed(author.path.clone())]
            }
            Self::BookFileDelete { book_file } => {
                vec![ScanPath::removed(book_file.path.clone())]
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

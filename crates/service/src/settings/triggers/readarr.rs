use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::TriggerRequest;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Readarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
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
    fn paths(&self) -> Vec<(String, bool)> {
        match self {
            Self::Download { book_files } => book_files
                .iter()
                .map(|book_file| (book_file.path.clone(), true))
                .collect(),
            Self::Rename { renamed_book_files } => {
                let mut paths = vec![];

                for file in renamed_book_files {
                    paths.push((file.previous_path.clone(), false));
                    paths.push((file.path.clone(), true));
                }

                paths
            }
            Self::AuthorDelete { author } | Self::BookDelete { author } => {
                vec![(author.path.clone(), false)]
            }
            Self::BookFileDelete { book_file } => {
                vec![(book_file.path.clone(), false)]
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

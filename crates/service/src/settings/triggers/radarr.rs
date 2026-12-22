//! Radarr - Radarr trigger
//!
//! This trigger is used to process a file from Radarr
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_radarr:
//!     type: radarr
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_radarr:
//!     type: radarr
//!     rewrite:
//!       from: "/downloads/movies"
//!       to: "/movies"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Radarr`] for all options

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use autopulse_utils::join_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Radarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
    /// Options every trigger accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TriggerOptions,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct MovieFile {
    pub relative_path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct Movie {
    pub folder_path: String,
}

#[derive(Deserialize, Clone)]
#[serde(tag = "eventType", rename_all_fields = "camelCase")]
#[doc(hidden)]
pub enum RadarrRequest {
    Download {
        movie_file: MovieFile,
        movie: Movie,
        #[serde(default)]
        deleted_files: Vec<MovieFile>,
    },
    MovieDelete {
        movie: Movie,
    },
    MovieFileDelete {
        movie_file: MovieFile,
        movie: Movie,
    },
    Rename {
        movie: Movie,
    },
    Test,
    #[serde(other)]
    Other,
}

impl TriggerRequest for RadarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        serde_json::from_value(json).map_err(|e| anyhow::anyhow!(e))
    }
    fn paths(&self) -> Vec<ScanPath> {
        match self {
            Self::MovieFileDelete { movie, movie_file } => {
                vec![ScanPath::removed(join_path(
                    &movie.folder_path,
                    &movie_file.relative_path,
                ))]
            }
            Self::Rename { movie } => {
                vec![ScanPath::existing(movie.folder_path.clone())]
            }
            Self::MovieDelete { movie } => {
                vec![ScanPath::removed(movie.folder_path.clone())]
            }
            Self::Download {
                movie,
                movie_file,
                deleted_files,
            } => {
                let mut paths = vec![ScanPath::existing(join_path(
                    &movie.folder_path,
                    &movie_file.relative_path,
                ))];

                for file in deleted_files {
                    paths.push(ScanPath::removed(join_path(
                        &movie.folder_path,
                        &file.relative_path,
                    )));
                }

                paths
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

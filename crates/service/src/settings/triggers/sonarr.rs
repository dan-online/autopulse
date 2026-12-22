//! Sonarr - Sonarr trigger
//!
//! This trigger is used to process a file from Sonarr
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_sonarr:
//!     type: sonarr
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_sonarr:
//!     type: sonarr
//!     rewrite:
//!       from: "/downloads/shows"
//!       to: "/shows"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Sonarr`] for all options

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use autopulse_utils::join_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Sonarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
    /// Options every trigger accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TriggerOptions,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct EpisodeFile {
    pub relative_path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct Series {
    pub path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct RenamedEpisodeFile {
    pub previous_path: String,
    pub relative_path: String,
}
#[derive(Deserialize, Clone)]
#[serde(tag = "eventType", rename_all_fields = "camelCase")]
#[doc(hidden)]
pub enum SonarrRequest {
    Download {
        /// Single file import (WebhookImportPayload)
        episode_file: Option<EpisodeFile>,
        /// Batch import (WebhookImportCompletePayload) - Sonarr sends `episodeFiles` (plural)
        #[serde(default)]
        episode_files: Vec<EpisodeFile>,
        #[serde(default)]
        deleted_files: Vec<EpisodeFile>,
        series: Series,
    },
    Rename {
        series: Series,
        renamed_episode_files: Vec<RenamedEpisodeFile>,
    },
    SeriesDelete {
        series: Series,
    },
    EpisodeFileDelete {
        episode_file: EpisodeFile,
        series: Series,
    },
    Test,
    #[serde(other)]
    Other,
}

impl TriggerRequest for SonarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        serde_json::from_value(json).map_err(|e| anyhow::anyhow!(e))
    }

    fn paths(&self) -> Vec<ScanPath> {
        match self {
            Self::EpisodeFileDelete {
                episode_file,
                series,
            } => {
                vec![ScanPath::removed(join_path(
                    &series.path,
                    &episode_file.relative_path,
                ))]
            }
            Self::Rename {
                series,
                renamed_episode_files,
            } => {
                let mut paths = vec![];

                for file in renamed_episode_files {
                    paths.push(ScanPath::removed(file.previous_path.clone()));
                    paths.push(ScanPath::existing(join_path(
                        &series.path,
                        &file.relative_path,
                    )));
                }

                paths
            }
            Self::SeriesDelete { series } => vec![ScanPath::removed(series.path.clone())],
            Self::Download {
                episode_file,
                episode_files,
                series,
                deleted_files,
            } => {
                let mut paths: Vec<ScanPath> = vec![];

                if let Some(ef) = episode_file {
                    paths.push(ScanPath::existing(join_path(
                        &series.path,
                        &ef.relative_path,
                    )));
                }

                for ef in episode_files {
                    paths.push(ScanPath::existing(join_path(
                        &series.path,
                        &ef.relative_path,
                    )));
                }

                for file in deleted_files {
                    paths.push(ScanPath::removed(join_path(
                        &series.path,
                        &file.relative_path,
                    )));
                }

                paths
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

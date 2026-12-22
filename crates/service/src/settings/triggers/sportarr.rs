//! Sportarr - Sportarr trigger
//!
//! This trigger is used to process a file from Sportarr
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_sportarr:
//!     type: sportarr
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_sportarr:
//!     type: sportarr
//!     rewrite:
//!       from: "/downloads"
//!       to: "/sports"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Sportarr`] for all options

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use autopulse_utils::join_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Sportarr {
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

/// `SeriesDelete` omits `path` because it removes metadata only.
/// Unlike Sonarr, Sportarr paths must be optional.
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct Series {
    pub path: Option<String>,
}

#[derive(Deserialize, Clone)]
#[serde(tag = "eventType", rename_all_fields = "camelCase")]
#[doc(hidden)]
pub enum SportarrRequest {
    Download {
        episode_file: Option<EpisodeFile>,
        #[serde(default)]
        episode_files: Vec<EpisodeFile>,
        #[serde(default)]
        deleted_files: Vec<EpisodeFile>,
        series: Series,
    },
    /// Rename webhooks identify the batch by `series.path`; rescan that directory.
    Rename {
        series: Series,
    },
    SeriesDelete {
        series: Series,
    },
    /// Sportarr uses plural `deletedFiles`, unlike Sonarr's `episodeFile`.
    EpisodeFileDelete {
        #[serde(default)]
        deleted_files: Vec<EpisodeFile>,
        series: Series,
    },
    Test,
    #[serde(other)]
    Other,
}

impl TriggerRequest for SportarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        serde_json::from_value(json).map_err(|e| anyhow::anyhow!(e))
    }

    fn paths(&self) -> Vec<ScanPath> {
        match self {
            Self::EpisodeFileDelete {
                deleted_files,
                series,
            } => {
                let Some(series_path) = series.path.as_ref() else {
                    return vec![];
                };

                deleted_files
                    .iter()
                    .map(|f| ScanPath::removed(join_path(series_path, &f.relative_path)))
                    .collect()
            }
            Self::Rename { series } => series
                .path
                .clone()
                .map(|path| vec![ScanPath::existing(path)])
                .unwrap_or_default(),
            Self::SeriesDelete { series } => series
                .path
                .clone()
                .map(|path| vec![ScanPath::removed(path)])
                .unwrap_or_default(),
            Self::Download {
                episode_file,
                episode_files,
                series,
                deleted_files,
            } => {
                let mut paths: Vec<ScanPath> = vec![];

                let Some(series_path) = series.path.as_ref() else {
                    return paths;
                };

                if let Some(ef) = episode_file {
                    paths.push(ScanPath::existing(join_path(
                        series_path,
                        &ef.relative_path,
                    )));
                }

                for ef in episode_files {
                    paths.push(ScanPath::existing(join_path(
                        series_path,
                        &ef.relative_path,
                    )));
                }

                for file in deleted_files {
                    paths.push(ScanPath::removed(join_path(
                        series_path,
                        &file.relative_path,
                    )));
                }

                paths
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

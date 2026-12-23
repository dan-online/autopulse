//! Lidarr - Lidarr trigger
//!
//! This trigger is used to process a file from Lidarr
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_lidarr:
//!     type: lidarr
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_lidarr:
//!     type: lidarr
//!     rewrite:
//!       from: "/downloads/music"
//!       to: "/music"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Lidarr`] for all options

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Lidarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
    /// Options every trigger accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TriggerOptions,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct TrackFile {
    path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct RenamedTrackFile {
    path: String,
    previous_path: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
pub struct Artist {
    path: String,
}

// Based on https://github.com/Lidarr/Lidarr/blob/develop/src/NzbDrone.Core/Notifications/Webhook/WebhookBase.cs
#[derive(Deserialize, Clone)]
#[serde(tag = "eventType", rename_all_fields = "camelCase")]
#[doc(hidden)]
pub enum LidarrRequest {
    Download {
        track_files: Vec<TrackFile>,
    },
    Rename {
        renamed_track_files: Vec<RenamedTrackFile>,
    },
    /// Sent for every tag write, including Manual Imports that don't send `Download`
    Retag {
        track_file: TrackFile,
    },
    ArtistDelete {
        artist: Artist,
    },
    AlbumDelete {
        artist: Artist,
    },
    Test,
    #[serde(other)]
    Other,
}

impl TriggerRequest for LidarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        serde_json::from_value(json).map_err(|e| anyhow::anyhow!(e))
    }
    fn paths(&self) -> Vec<ScanPath> {
        match self {
            Self::Download { track_files, .. } => track_files
                .iter()
                .map(|track_file| ScanPath::existing(track_file.path.clone()))
                .collect(),
            Self::Rename {
                renamed_track_files,
            } => renamed_track_files
                .iter()
                .flat_map(|file| {
                    [
                        ScanPath::removed(file.previous_path.clone()),
                        ScanPath::existing(file.path.clone()),
                    ]
                })
                .collect(),
            Self::Retag { track_file } => vec![ScanPath::existing(track_file.path.clone())],
            Self::ArtistDelete { artist } | Self::AlbumDelete { artist } => {
                vec![ScanPath::removed(artist.path.clone())]
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

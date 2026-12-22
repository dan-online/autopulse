use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::TriggerRequest;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Lidarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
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
    fn paths(&self) -> Vec<(String, bool)> {
        match self {
            Self::Download { track_files, .. } => track_files
                .iter()
                .map(|track_file| (track_file.path.clone(), true))
                .collect(),
            Self::Rename {
                renamed_track_files,
            } => {
                let mut paths = vec![];

                for file in renamed_track_files {
                    paths.push((file.previous_path.clone(), false));
                    paths.push((file.path.clone(), true));
                }

                paths
            }
            Self::Retag { track_file } => vec![(track_file.path.clone(), true)],
            Self::ArtistDelete { artist } | Self::AlbumDelete { artist } => {
                vec![(artist.path.clone(), false)]
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

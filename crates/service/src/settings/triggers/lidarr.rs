use crate::settings::path_filter::PathFilter;
use crate::settings::rewrite::Rewrite;
use crate::settings::timer::EventTimers;
use crate::settings::{
    timer::Timer,
    triggers::{TriggerConfig, TriggerRequest},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Lidarr {
    /// Rewrite path
    pub rewrite: Option<Rewrite>,
    /// Timer settings
    pub timer: Option<Timer>,
    /// Targets to ignore
    #[serde(default)]
    pub excludes: Vec<String>,
    /// Path filter matched against the rewritten file path.
    #[serde(default)]
    pub filter: PathFilter,
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
}

impl TriggerConfig for Lidarr {
    fn rewrite(&self) -> Option<&Rewrite> {
        self.rewrite.as_ref()
    }

    fn timer(&self) -> Option<&Timer> {
        self.timer.as_ref()
    }

    fn excludes(&self) -> &Vec<String> {
        &self.excludes
    }

    fn filter(&self) -> &PathFilter {
        &self.filter
    }

    fn event_timers(&self) -> Option<&EventTimers> {
        self.event_timers.as_ref()
    }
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
#[serde(tag = "eventType")]
#[doc(hidden)]
pub enum LidarrRequest {
    #[serde(rename = "Download")]
    #[serde(rename_all = "camelCase")]
    Download { track_files: Vec<TrackFile> },
    #[serde(rename = "Rename")]
    #[serde(rename_all = "camelCase")]
    Rename {
        renamed_track_files: Vec<RenamedTrackFile>,
    },
    /// Sent for every tag write, including Manual Imports that don't send `Download`
    #[serde(rename = "Retag")]
    #[serde(rename_all = "camelCase")]
    Retag { track_file: TrackFile },
    #[serde(rename = "ArtistDelete")]
    #[serde(rename_all = "camelCase")]
    ArtistDelete { artist: Artist },
    #[serde(rename = "AlbumDelete")]
    #[serde(rename_all = "camelCase")]
    AlbumDelete { artist: Artist },
    #[serde(rename = "Test")]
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

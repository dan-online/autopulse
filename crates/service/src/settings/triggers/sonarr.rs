use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::TriggerRequest;
use autopulse_utils::join_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Sonarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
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

    fn paths(&self) -> Vec<(String, bool)> {
        match self {
            Self::EpisodeFileDelete {
                episode_file,
                series,
            } => {
                vec![(join_path(&series.path, &episode_file.relative_path), false)]
            }
            Self::Rename {
                series,
                renamed_episode_files,
            } => {
                let mut paths = vec![];

                for file in renamed_episode_files {
                    paths.push((file.previous_path.clone(), false));
                    paths.push((join_path(&series.path, &file.relative_path), true));
                }

                paths
            }
            Self::SeriesDelete { series } => vec![(series.path.clone(), false)],
            Self::Download {
                episode_file,
                episode_files,
                series,
                deleted_files,
            } => {
                let mut paths: Vec<(String, bool)> = vec![];

                if let Some(ef) = episode_file {
                    paths.push((join_path(&series.path, &ef.relative_path), true));
                }

                for ef in episode_files {
                    paths.push((join_path(&series.path, &ef.relative_path), true));
                }

                for file in deleted_files {
                    paths.push((join_path(&series.path, &file.relative_path), false));
                }

                paths
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::triggers::TriggerRequest;
use autopulse_utils::join_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct Radarr {
    /// Event-specific timers
    pub event_timers: Option<EventTimers>,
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
    fn paths(&self) -> Vec<(String, bool)> {
        match self {
            Self::MovieFileDelete { movie, movie_file } => {
                vec![(
                    join_path(&movie.folder_path, &movie_file.relative_path),
                    false,
                )]
            }
            Self::Rename { movie } => {
                vec![(movie.folder_path.clone(), true)]
            }
            Self::MovieDelete { movie } => {
                vec![(movie.folder_path.clone(), false)]
            }
            Self::Download {
                movie,
                movie_file,
                deleted_files,
            } => {
                let mut paths = vec![(
                    join_path(&movie.folder_path, &movie_file.relative_path),
                    true,
                )];

                for file in deleted_files {
                    paths.push((join_path(&movie.folder_path, &file.relative_path), false));
                }

                paths
            }
            Self::Test | Self::Other => vec![],
        }
    }
}

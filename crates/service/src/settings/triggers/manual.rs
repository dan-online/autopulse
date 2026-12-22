use crate::settings::options::TriggerOptions;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Manual {
    #[serde(flatten)]
    pub options: TriggerOptions,
}

/// Manual trigger query parameters
///
/// Example:
/// - /triggers/manual?path=/path/to/file
/// - /triggers/manual?path=/path/to/file&hash=3b3fa...
#[derive(Deserialize)]
pub struct ManualQueryParams {
    /// Path to the file
    pub path: String,
    /// Optional sha256sum hash of the file
    pub hash: Option<String>,
}

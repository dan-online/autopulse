use crate::settings::options::TriggerOptions;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Autoscan {
    #[serde(flatten)]
    pub options: TriggerOptions,
}

/// Autoscan trigger query parameters
///
/// Example:
/// - /triggers/autoscan?dir=/path/to/dir
#[derive(Deserialize)]
pub struct AutoscanQueryParams {
    /// Path to the directory
    pub dir: String,
}

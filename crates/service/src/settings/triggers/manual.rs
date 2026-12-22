//! Manual - Manual trigger
//!
//! This trigger is used to manually process a file. Often used when implementing a custom trigger
//!
//! Note: A default route of `/triggers/manual` is provided
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_manual:
//!     type: manual
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_manual:
//!     type: manual
//!     rewrite:
//!       from: "/downloads/stuff"
//!       to: "/stuff"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Manual`] for all options
//! and
//! [`ManualQueryParams`] for query parameters

use crate::settings::options::TriggerOptions;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Manual {
    /// Options every trigger accepts, set next to the ones above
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

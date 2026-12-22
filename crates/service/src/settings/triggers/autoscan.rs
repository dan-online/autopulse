//! Autoscan - autoscan compatibility trigger
//!
//! Provides a trigger with compatibility for applications that are built for autoscan
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_autoscan:
//!     type: autoscan
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_autoscan:
//!     type: autoscan
//!     rewrite:
//!       from: "/downloads/all"
//!       to: "/all"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Autoscan`] for all options

use crate::settings::options::TriggerOptions;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Autoscan {
    /// Options every trigger accepts, set next to the ones above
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

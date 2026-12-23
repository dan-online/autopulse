use super::{path_filter::PathFilter, rewrite::Rewrite, timer::Timer};
use serde::{de::IgnoredAny, Deserialize, Serialize};
use std::collections::BTreeMap;

/// Option names that nothing read, collected because serde's `flatten` rules out
/// `deny_unknown_fields`. Values are dropped, since a misspelled option can hold a secret.
pub type UnknownOptions = BTreeMap<String, IgnoredAny>;

/// Options every trigger accepts
///
/// Flatten this last: `unknown` collects whatever the fields before it left over.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct TriggerOptions {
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
    #[doc(hidden)]
    #[serde(flatten, skip_serializing)]
    pub unknown: UnknownOptions,
}

/// Options every target accepts
///
/// Flatten this last: `unknown` collects whatever the fields before it left over.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct TargetOptions {
    /// Rewrite path for the file
    pub rewrite: Option<Rewrite>,
    /// Seconds this target waits after the trigger's own wait (default: 0)
    pub timer: Option<Timer>,
    /// Path filter matched against the target-rewritten path.
    #[serde(default)]
    pub filter: PathFilter,
    #[doc(hidden)]
    #[serde(flatten, skip_serializing)]
    pub unknown: UnknownOptions,
}

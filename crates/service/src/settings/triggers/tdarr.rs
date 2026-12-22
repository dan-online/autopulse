//! Tdarr - Tdarr trigger
//!
//! Processes JSON notifications with `path`, `original_path`, and/or `dir`.
//! Also accepts `?path=` (with an optional `hash`) or `?dir=` query parameters.
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_tdarr:
//!     type: tdarr
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_tdarr:
//!     type: tdarr
//!     rewrite:
//!       from: "^/tdarr-media"
//!       to: "/media"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! # Flows (recommended)
//!
//! After **Replace Original File**, add a **Send Web Request** node:
//!
//! - Method: `post`
//! - URL: `http://<autopulse-host>:2875/triggers/my_tdarr`
//! - Headers: `Content-Type: application/json`, `Authorization: Basic <base64 user:pass>`
//!   using autopulse's auth credentials.
//!
//! Body:
//!
//! ```json
//! {"path": "{{{args.inputFileObj._id}}}", "original_path": "{{{args.originalLibraryFile._id}}}"}
//! ```
//!
//! Set **Output 2 Status Codes** (e.g. `400-599`) and **Output 2 On Network Error**,
//! and route that output so notification failures do not fail the transcode job.
//! Prefer the body over query templating: Tdarr does not URL-encode template values.
//! Paths containing `"` or Windows backslashes still need proper JSON escaping.
//!
//! # Classic plugin: Trigger Plex_Autoscan (TD01)
//!
//! TD01 always calls `/triggers/manual?dir=<parent dir>/`. Replace the default manual
//! trigger with:
//!
//! ```yml
//! triggers:
//!   manual:
//!     type: tdarr
//! ```
//!
//! Set the plugin's address/port to autopulse (default `2875`) and username/password
//! to autopulse's auth credentials; its defaults `Batman` / `SecretPassword` are sent
//! unless changed.
//!
//! If autopulse also has a Tdarr target, set `excludes: [<your tdarr target>]` using
//! its configured target name to prevent re-queue loops.
//!
//! See [`Tdarr`] for all options and [`TdarrRequest`] for the JSON body

use crate::settings::options::TriggerOptions;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Tdarr {
    /// Options every trigger accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TriggerOptions,
}

/// JSON body: `path` (new file), `original_path` (replaced original, queued without
/// an existence check unless equal to `path`), `dir`. Values are preserved exactly;
/// blank or whitespace-only values are ignored. At least one path is required.
#[derive(Deserialize, Clone)]
pub struct TdarrRequest {
    pub path: Option<String>,
    pub original_path: Option<String>,
    pub dir: Option<String>,
}

impl TriggerRequest for TdarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        let request: Self = serde_json::from_value(json)?;
        anyhow::ensure!(!request.paths().is_empty(), "Tdarr request has no paths");
        Ok(request)
    }

    fn paths(&self) -> Vec<ScanPath> {
        // Tdarr renders missing template variables as "", so blank values count as absent.
        let present =
            |value: &Option<String>| value.clone().filter(|value| !value.trim().is_empty());
        let path = present(&self.path);
        let original_path =
            present(&self.original_path).filter(|original| Some(original) != path.as_ref());
        [
            path.map(ScanPath::existing),
            original_path.map(ScanPath::removed),
            present(&self.dir).map(ScanPath::existing),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Autoscan - autoscan compatibility trigger
///
/// Provides a trigger with compatibility for applications that are built for autoscan
///
/// # Example
///
/// ```yml
/// triggers:
///   my_autoscan:
///     type: autoscan
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_autoscan:
///     type: autoscan
///     rewrite:
///       from: "/downloads/all"
///       to: "/all"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Autoscan`] for all options
pub mod autoscan;
/// Lidarr - Lidarr trigger
///
/// This trigger is used to process a file from Lidarr
///
/// # Example
///
/// ```yml
/// triggers:
///   my_lidarr:
///     type: lidarr
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_lidarr:
///     type: lidarr
///     rewrite:
///       from: "/downloads/music"
///       to: "/music"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Lidarr`] for all options
pub mod lidarr;
/// Manual - Manual trigger
///
/// This trigger is used to manually process a file. Often used when implementing a custom trigger
///
/// Note: A default route of `/triggers/manual` is provided
///
/// # Example
///
/// ```yml
/// triggers:
///   my_manual:
///     type: manual
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_manual:
///     type: manual
///     rewrite:
///       from: "/downloads/stuff"
///       to: "/stuff"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Manual`] for all options
/// and
/// [`ManualQueryParams`](manual::ManualQueryParams) for query parameters
pub mod manual;
/// Notify - Notify trigger
///
/// Cross-platform monitoring for a directory to process based on file events
///
/// # Example
///
/// ```yml
/// triggers:
///   my_notify:
///     type: notify
///     paths:
///       - "/path/to/monitor"
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_notify:
///     type: notify
///     paths:
///       - "/downloads"
///     recursive: false
///     rewrite:
///       from: "/downloads"
///       to: "/media"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Notify`] for all options
pub mod notify;
/// Radarr - Radarr trigger
///
/// This trigger is used to process a file from Radarr
///
/// # Example
///
/// ```yml
/// triggers:
///   my_radarr:
///     type: radarr
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_radarr:
///     type: radarr
///     rewrite:
///       from: "/downloads/movies"
///       to: "/movies"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Radarr`] for all options
pub mod radarr;
/// Readarr - Readarr trigger
///
/// This trigger is used to process a file from Readarr
///
/// # Example
///
/// ```yml
/// triggers:
///   my_readarr:
///     type: readarr
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_readarr:
///     type: readarr
///     rewrite:
///       from: "/downloads/books"
///       to: "/books"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Readarr`] for all options
pub mod readarr;
/// Sonarr - Sonarr trigger
///
/// This trigger is used to process a file from Sonarr
///
/// # Example
///
/// ```yml
/// triggers:
///   my_sonarr:
///     type: sonarr
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_sonarr:
///     type: sonarr
///     rewrite:
///       from: "/downloads/shows"
///       to: "/shows"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Sonarr`] for all options
pub mod sonarr;
/// Sportarr - Sportarr trigger
///
/// This trigger is used to process a file from Sportarr
///
/// # Example
///
/// ```yml
/// triggers:
///   my_sportarr:
///     type: sportarr
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_sportarr:
///     type: sportarr
///     rewrite:
///       from: "/downloads"
///       to: "/sports"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// See [`Sportarr`] for all options
pub mod sportarr;
/// Tdarr - Tdarr trigger
///
/// Processes JSON notifications with `path`, `original_path`, and/or `dir`.
/// Also accepts `?path=` (with an optional `hash`) or `?dir=` query parameters.
///
/// # Example
///
/// ```yml
/// triggers:
///   my_tdarr:
///     type: tdarr
/// ```
///
/// or
///
/// ```yml
/// triggers:
///   my_tdarr:
///     type: tdarr
///     rewrite:
///       from: "^/tdarr-media"
///       to: "/media"
///     timer:
///       wait: 30
///     excludes: [ "ignored_target" ]
/// ```
///
/// # Flows (recommended)
///
/// After **Replace Original File**, add a **Send Web Request** node:
///
/// - Method: `post`
/// - URL: `http://<autopulse-host>:2875/triggers/my_tdarr`
/// - Headers: `Content-Type: application/json`, `Authorization: Basic <base64 user:pass>`
///   using autopulse's auth credentials.
///
/// Body:
///
/// ```json
/// {"path": "{{{args.inputFileObj._id}}}", "original_path": "{{{args.originalLibraryFile._id}}}"}
/// ```
///
/// Set **Output 2 Status Codes** (e.g. `400-599`) and **Output 2 On Network Error**,
/// and route that output so notification failures do not fail the transcode job.
/// Prefer the body over query templating: Tdarr does not URL-encode template values.
/// Paths containing `"` or Windows backslashes still need proper JSON escaping.
///
/// # Classic plugin: Trigger Plex_Autoscan (TD01)
///
/// TD01 always calls `/triggers/manual?dir=<parent dir>/`. Replace the default manual
/// trigger with:
///
/// ```yml
/// triggers:
///   manual:
///     type: tdarr
/// ```
///
/// Set the plugin's address/port to autopulse (default `2875`) and username/password
/// to autopulse's auth credentials; its defaults `Batman` / `SecretPassword` are sent
/// unless changed.
///
/// If autopulse also has a Tdarr target, set `excludes: [<your tdarr target>]` using
/// its configured target name to prevent re-queue loops.
///
/// See [`Tdarr`] for all options and [`TdarrRequest`] for the JSON body
pub mod tdarr;

use crate::settings::options::TriggerOptions;
use crate::settings::timer::EventTimers;
use crate::settings::timer::Timer;
use crate::settings::{rewrite::Rewrite, triggers::autoscan::Autoscan};
use serde::{Deserialize, Serialize};
use {
    lidarr::{Lidarr, LidarrRequest},
    manual::Manual,
    notify::Notify,
    radarr::{Radarr, RadarrRequest},
    readarr::{Readarr, ReadarrRequest},
    sonarr::{Sonarr, SonarrRequest},
    sportarr::{Sportarr, SportarrRequest},
    tdarr::{Tdarr, TdarrRequest},
};

/// A path that a trigger's request reports as changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanPath {
    pub path: String,
    /// Whether the file has to be found on disk before targets hear about it.
    pub must_exist: bool,
}

impl ScanPath {
    /// A path that was added or changed, so it should be on disk.
    pub const fn existing(path: String) -> Self {
        Self {
            path,
            must_exist: true,
        }
    }

    /// A path that was deleted or moved away, so there is nothing to look for.
    pub const fn removed(path: String) -> Self {
        Self {
            path,
            must_exist: false,
        }
    }
}

pub trait TriggerRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self>
    where
        Self: Sized;

    fn paths(&self) -> Vec<ScanPath>;
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Trigger {
    Manual(Manual),
    Autoscan(Autoscan),
    Bazarr(Manual),
    Radarr(Radarr),
    Sonarr(Sonarr),
    Sportarr(Sportarr),
    Tdarr(Tdarr),
    Lidarr(Lidarr),
    Readarr(Readarr),
    Notify(Notify),
}

impl Trigger {
    pub fn options(&self) -> &TriggerOptions {
        match self {
            Self::Manual(trigger) | Self::Bazarr(trigger) => &trigger.options,
            Self::Autoscan(trigger) => &trigger.options,
            Self::Radarr(trigger) => &trigger.options,
            Self::Sonarr(trigger) => &trigger.options,
            Self::Sportarr(trigger) => &trigger.options,
            Self::Tdarr(trigger) => &trigger.options,
            Self::Lidarr(trigger) => &trigger.options,
            Self::Readarr(trigger) => &trigger.options,
            Self::Notify(trigger) => &trigger.options,
        }
    }

    fn event_timers(&self) -> Option<&EventTimers> {
        match self {
            Self::Radarr(trigger) => trigger.event_timers.as_ref(),
            Self::Sonarr(trigger) => trigger.event_timers.as_ref(),
            Self::Sportarr(trigger) => trigger.event_timers.as_ref(),
            Self::Lidarr(trigger) => trigger.event_timers.as_ref(),
            Self::Readarr(trigger) => trigger.event_timers.as_ref(),
            Self::Manual(_)
            | Self::Bazarr(_)
            | Self::Autoscan(_)
            | Self::Tdarr(_)
            | Self::Notify(_) => None,
        }
    }

    pub fn get_rewrite(&self) -> Option<&Rewrite> {
        self.options().rewrite.as_ref()
    }

    pub fn get_timer(&self, event_name: Option<String>) -> Timer {
        let base_timer = self.options().timer.clone().unwrap_or_default();
        let event_timer = event_name.and_then(|event| self.event_timers()?.get(&event));

        match event_timer {
            Some(event_timer) => base_timer.chain(event_timer),
            None => base_timer,
        }
    }

    pub fn paths(&self, body: serde_json::Value) -> anyhow::Result<(String, Vec<ScanPath>)> {
        let event_name = body["eventType"].as_str().unwrap_or("unknown").to_string();

        let paths = match &self {
            Self::Sonarr(_) => Ok(SonarrRequest::from_json(body)?.paths()),
            Self::Sportarr(_) => Ok(SportarrRequest::from_json(body)?.paths()),
            Self::Tdarr(_) => Ok(TdarrRequest::from_json(body)?.paths()),
            Self::Radarr(_) => Ok(RadarrRequest::from_json(body)?.paths()),
            Self::Lidarr(_) => Ok(LidarrRequest::from_json(body)?.paths()),
            Self::Readarr(_) => Ok(ReadarrRequest::from_json(body)?.paths()),
            Self::Manual(_) | Self::Notify(_) | Self::Autoscan(_) | Self::Bazarr(_) => {
                Err(anyhow::anyhow!("Manual trigger does not have paths"))
            }
        }?;

        Ok((event_name, paths))
    }

    pub fn excludes(&self) -> &Vec<String> {
        &self.options().excludes
    }

    pub fn should_process_path(&self, path: &str) -> bool {
        self.options().filter.allows(path)
    }
}

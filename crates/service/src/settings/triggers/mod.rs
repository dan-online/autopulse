pub mod autoscan;
pub mod lidarr;
pub mod manual;
pub mod notify;
pub mod radarr;
pub mod readarr;
pub mod sonarr;
pub mod sportarr;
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

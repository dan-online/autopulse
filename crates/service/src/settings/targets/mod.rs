pub mod audiobookshelf;
pub mod autopulse;
pub mod command;
#[doc(alias("jellyfin", "silo"))]
pub mod emby;
pub mod fileflows;
pub mod plex;
pub mod radarr;
pub mod sonarr;
pub mod tdarr;

use crate::settings::{options::TargetOptions, timer::Timer};
use audiobookshelf::Audiobookshelf;
use autopulse_database::models::ScanEvent;
use autopulse_utils::RuntimePath;
use reqwest::{header, RequestBuilder, Response};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::OnceLock};
use {
    autopulse::Autopulse, command::Command, emby::Emby, fileflows::FileFlows, plex::Plex,
    radarr::Radarr, sonarr::Sonarr, tdarr::Tdarr,
};

/// HTTP request configuration options for targets
///
/// # Example
///
/// ```yml
/// targets:
///   my_plex:
///     type: plex
///     url: https://192.168.1.100:32400
///     token: "<PLEX_TOKEN>"
///     request:
///       insecure: true
///       timeout: 30
///       headers:
///         X-Custom-Header: "value"
/// ```
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Request {
    /// Allow insecure HTTPS connections (skip certificate verification) (default: false)
    #[serde(default)]
    pub insecure: bool,

    /// Request timeout in seconds (default: 10)
    pub timeout: Option<u64>,

    /// Custom headers to include in requests
    #[serde(default)]
    pub headers: HashMap<String, String>,

    /// Kept so that requests to the same server share their connections.
    #[serde(skip)]
    client: OnceLock<reqwest::Client>,
}

impl Request {
    /// Default timeout in seconds
    pub const DEFAULT_TIMEOUT: u64 = 10;

    /// The target's HTTP client, built on the first call.
    ///
    /// Later calls ignore `headers`: a target sends the same ones for as long as it is configured.
    pub fn client(&self, headers: header::HeaderMap) -> anyhow::Result<reqwest::Client> {
        if let Some(client) = self.client.get() {
            return Ok(client.clone());
        }

        let client = self.client_builder(headers).build()?;
        Ok(self.client.get_or_init(|| client).clone())
    }

    /// Returns a pre-configured reqwest ClientBuilder with insecure, timeout, and header settings.
    ///
    /// Custom headers from the request config are merged into the provided headers.
    /// Existing headers (e.g., auth tokens) are not overwritten by custom headers.
    fn client_builder(&self, mut headers: header::HeaderMap) -> reqwest::ClientBuilder {
        for (key, value) in &self.headers {
            match (
                header::HeaderName::from_bytes(key.as_bytes()),
                header::HeaderValue::from_str(value),
            ) {
                (Ok(name), Ok(val)) => {
                    if headers.contains_key(&name) {
                        tracing::warn!("header '{}' already exists, ignoring custom value", key);
                    } else {
                        headers.insert(name, val);
                    }
                }
                (Err(e), _) => tracing::warn!("invalid header name '{}': {}", key, e),
                (_, Err(e)) => tracing::warn!("invalid header value for '{}': {}", key, e),
            }
        }

        reqwest::Client::builder()
            .tls_danger_accept_invalid_certs(self.insecure)
            .timeout(std::time::Duration::from_secs(
                self.timeout.unwrap_or(Self::DEFAULT_TIMEOUT),
            ))
            .default_headers(headers)
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Target {
    Plex(Plex),
    Jellyfin(Emby),
    Emby(Emby),
    Tdarr(Tdarr),
    Sonarr(Sonarr),
    Radarr(Radarr),
    Command(Command),
    FileFlows(FileFlows),
    Autopulse(Autopulse),
    Audiobookshelf(Audiobookshelf),
    Silo(Emby),
}

impl Target {
    pub fn options(&self) -> &TargetOptions {
        match self {
            Self::Plex(t) => &t.options,
            Self::Jellyfin(t) | Self::Emby(t) | Self::Silo(t) => &t.options,
            Self::Tdarr(t) => &t.options,
            Self::Sonarr(t) => &t.options,
            Self::Radarr(t) => &t.options,
            Self::Command(t) => &t.options,
            Self::FileFlows(t) => &t.options,
            Self::Autopulse(t) => &t.options,
            Self::Audiobookshelf(t) => &t.options,
        }
    }

    pub fn debounce(&self) -> Option<&Timer> {
        match self {
            Self::Plex(t) => t.debounce.as_ref(),
            Self::Jellyfin(t) | Self::Emby(t) | Self::Silo(t) => t.debounce.as_ref(),
            _ => None,
        }
    }

    /// The folder holding the event's file, as this target sees it.
    pub fn folder(&self, ev: &ScanEvent) -> String {
        let path = ev.get_path(&self.options().rewrite);
        RuntimePath::new(&path)
            .parent_or_self()
            .as_str()
            .to_string()
    }

    pub fn should_process_event(&self, ev: &ScanEvent) -> bool {
        let path = ev.get_path(&self.options().rewrite);
        self.options().filter.allows(&path)
    }
}

pub trait TargetProcess {
    fn process(
        &self,
        evs: &[&ScanEvent],
    ) -> impl std::future::Future<Output = anyhow::Result<Vec<String>>> + Send;
}

impl TargetProcess for Target {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        match self {
            Self::Plex(t) => t.process(evs).await,
            Self::Jellyfin(t) | Self::Emby(t) => t.process(evs).await,
            Self::Command(t) => t.process(evs).await,
            Self::Tdarr(t) => t.process(evs).await,
            Self::Sonarr(t) => t.process(evs).await,
            Self::Radarr(t) => t.process(evs).await,
            Self::FileFlows(t) => t.process(evs).await,
            Self::Autopulse(t) => t.process(evs).await,
            Self::Audiobookshelf(t) => t.process(evs).await,
            // Silo has no item refresh endpoint, so only scan
            Self::Silo(t) => Ok(t.scan_each(evs).await),
        }
    }
}

pub trait RequestBuilderPerform {
    fn perform(self) -> impl std::future::Future<Output = anyhow::Result<Response>> + Send;
}

impl RequestBuilderPerform for RequestBuilder {
    async fn perform(self) -> anyhow::Result<Response> {
        let copy = self
            .try_clone()
            .ok_or_else(|| anyhow::anyhow!("failed to clone request"))?;
        let built = copy
            .build()
            .map_err(|e| anyhow::anyhow!("failed to build request: {}", e))?;
        let response = self.send().await;

        match response {
            Ok(response) => {
                if !response.status().is_success() {
                    return Err(anyhow::anyhow!(
                        // failed to PUT /path/to/file: 404 - Not Found
                        "unable to {} {}: {} - {}",
                        built.method(),
                        built.url(),
                        response.status(),
                        response
                            .text()
                            .await
                            .unwrap_or_else(|_| "unknown error".to_string()),
                    ));
                }

                Ok(response)
            }

            Err(e) => {
                let status = e.status();
                if let Some(status) = status {
                    return Err(anyhow::anyhow!(
                        "failed to {} {}: {} - {}",
                        built.method(),
                        built.url(),
                        status,
                        e
                    ));
                }

                Err(anyhow::anyhow!(
                    "failed to {} {}: {}",
                    built.method(),
                    built.url(),
                    e,
                ))
            }
        }
    }
}

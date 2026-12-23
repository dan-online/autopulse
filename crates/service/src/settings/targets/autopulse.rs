//! Autopulse - Autopulse target
//!
//! This target is used to process a file in another instance of Autopulse
//!
//! # Example
//!
//! ```yml
//! targets:
//!   autopulse:
//!     type: autopulse
//!     url: http://localhost:2875
//!     auth:
//!       username: "admin"
//!       password: "password"
//! ```
//! or
//! ```yml
//! targets:
//!   autopulse:
//!     type: autopulse
//!     url: http://localhost:2875
//!     auth:
//!       username: "admin"
//!       password: "password"
//!     trigger: "other"
//! ```
//!
//! See [`Autopulse`] for all options

use super::{Request, RequestBuilderPerform};
use crate::settings::options::TargetOptions;
use crate::settings::{auth::Auth, targets::TargetProcess};
use autopulse_database::models::ScanEvent;
use autopulse_utils::get_url;
use reqwest::header;
use serde::{Deserialize, Serialize};
use tracing::{debug, error};

#[derive(Serialize, Clone, Deserialize)]
pub struct Autopulse {
    /// URL to the autopulse instance
    pub url: String,
    /// Authentication credentials
    pub auth: Auth,
    /// Trigger to hit (must be type: manual) (default: manual)
    pub trigger: Option<String>,
    /// HTTP request options
    #[serde(default)]
    pub request: Request,
    /// Options every target accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TargetOptions,
}

impl Autopulse {
    fn get_client(&self) -> anyhow::Result<reqwest::Client> {
        let mut headers = header::HeaderMap::new();

        if self.auth.enabled {
            headers.insert("Authorization", self.auth.to_auth_encoded().parse()?);
        }

        self.request.client(headers)
    }

    async fn scan(&self, ev: &ScanEvent) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let trigger = self.trigger.as_deref().unwrap_or("manual");
        let mut url = get_url(&self.url)?.join(&format!("triggers/{trigger}"))?;

        url.query_pairs_mut()
            .append_pair("path", &ev.get_path(&self.options.rewrite));

        if let Some(hash) = &ev.file_hash {
            url.query_pairs_mut().append_pair("hash", hash);
        }

        client.get(url).perform().await.map(|_| ())
    }
}

impl TargetProcess for Autopulse {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        let mut succeeded = Vec::new();

        for ev in evs {
            match self.scan(ev).await {
                Ok(()) => {
                    succeeded.push(ev.id.clone());
                    debug!("file scanned: {}", ev.get_path(&self.options.rewrite));
                }
                Err(e) => {
                    error!("error scanning file: {}", e);
                }
            }
        }

        Ok(succeeded)
    }
}

//! Tdarr - Tdarr target
//!
//! This target is used to process a file in Tdarr
//!
//! # Example
//!
//! ```yml
//! targets:
//!   tdarr:
//!     type: tdarr
//!     url: http://localhost:8265
//!     db_id: "<LIBRARY_ID>"
//! ```
//!
//! See [`Tdarr`] for all options

use crate::settings::options::TargetOptions;
use crate::settings::targets::TargetProcess;
use autopulse_database::models::ScanEvent;
use autopulse_utils::get_url;
use serde::{Deserialize, Serialize};

use super::{Request, RequestBuilderPerform};

#[derive(Serialize, Deserialize, Clone)]
pub struct Tdarr {
    /// URL to the Tdarr server
    pub url: String,
    /// Library ID for the Tdarr server
    pub db_id: String,
    /// HTTP request options
    #[serde(default)]
    pub request: Request,
    /// Options every target accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TargetOptions,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
struct ScanConfig {
    #[serde(rename = "dbID")]
    db_id: String,
    array_or_path: Vec<String>,
    mode: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
struct Data {
    scan_config: ScanConfig,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[doc(hidden)]
struct Payload {
    data: Data,
}

impl Tdarr {
    fn get_client(&self) -> anyhow::Result<reqwest::Client> {
        self.request.client(reqwest::header::HeaderMap::new())
    }

    async fn scan(&self, evs: &[&ScanEvent]) -> anyhow::Result<()> {
        let client = self.get_client()?;

        let payload = Payload {
            data: Data {
                scan_config: ScanConfig {
                    db_id: self.db_id.clone(),
                    array_or_path: evs
                        .iter()
                        .map(|ev| ev.get_path(&self.options.rewrite))
                        .collect(),
                    mode: "scanFolderWatcher".to_string(),
                },
            },
        };

        let url = get_url(&self.url)?.join("/api/v2/scan-files")?;

        client
            .post(url)
            .header("content-type", "application/json")
            .json(&payload)
            .perform()
            .await
            .map(|_| ())
    }
}

impl TargetProcess for Tdarr {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        let mut succeeded = Vec::new();

        self.scan(evs).await?;

        succeeded.extend(evs.iter().map(|ev| ev.id.clone()));

        Ok(succeeded)
    }
}

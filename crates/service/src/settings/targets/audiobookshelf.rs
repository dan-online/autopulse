//! Audiobookshelf - Audiobookshelf target
//!
//! This target is used to send a file to the Audiobookshelf watcher
//!
//! # Example
//!
//! ```yml
//! targets:
//!   audiobookshelf:
//!     type: audiobookshelf
//!     url: http://localhost:13378
//!     token: "<API_KEY>"
//! ```
//!
//! See [`Audiobookshelf`] for all options

use super::{Request, RequestBuilderPerform};
use crate::settings::options::TargetOptions;
use crate::settings::targets::TargetProcess;
use autopulse_database::models::ScanEvent;
use autopulse_utils::{get_url, RuntimePath};
use reqwest::header;
use serde::{Deserialize, Serialize};
use tracing::{debug, error};

#[derive(Clone, Deserialize, Serialize)]
pub struct Audiobookshelf {
    /// URL to the audiobookshelf instance
    pub url: String,
    /// API token for Audiobookshelf Server (see <https://www.audiobookshelf.org/guides/api-keys>)
    pub token: String,
    /// HTTP request options
    #[serde(default)]
    pub request: Request,
    /// Options every target accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TargetOptions,
}

#[derive(Debug, Deserialize)]
pub struct LibraryFolder {
    #[serde(rename = "fullPath")]
    pub full_path: String,
    #[serde(rename = "libraryId")]
    pub library_id: String,
}

#[derive(Debug, Deserialize)]
pub struct Library {
    pub folders: Vec<LibraryFolder>,
}

#[derive(Debug, Deserialize)]
pub struct LibrariesResponse {
    pub libraries: Vec<Library>,
}

fn matching_library_id<'a>(path: &str, libraries: &'a [Library]) -> Option<&'a str> {
    let path = RuntimePath::new(path);
    libraries
        .iter()
        .flat_map(|library| &library.folders)
        .find(|folder| path.starts_with(RuntimePath::new(&folder.full_path)))
        .map(|folder| folder.library_id.as_str())
}

impl Audiobookshelf {
    fn get_client(&self) -> anyhow::Result<reqwest::Client> {
        let mut headers = header::HeaderMap::new();

        headers.insert("Authorization", format!("Bearer {}", self.token).parse()?);

        self.request.client(headers)
    }

    async fn scan(&self, ev: &ScanEvent, library_id: &str) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join("api/watcher/update")?;

        client
            .post(url)
            .header("Content-Type", "application/json")
            .json(&serde_json::json!({
                "libraryId": library_id,
                "path": ev.get_path(&self.options.rewrite),
                // audiobookshelf will scan for the changes so del/rename *should* be handled
                // https://github.com/mikiher/audiobookshelf/blob/master/server/Watcher.js#L268
                "type": "add"
            }))
            .perform()
            .await
            .map(|_| ())
    }

    async fn get_libraries(&self) -> anyhow::Result<Vec<Library>> {
        let client = self.get_client()?;

        let url = get_url(&self.url)?.join("api/libraries")?;

        let res = client.get(url).perform().await?;

        let body: LibrariesResponse = res.json().await?;

        Ok(body.libraries)
    }
}

impl TargetProcess for Audiobookshelf {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        let mut succeeded = Vec::new();

        let libraries = self.get_libraries().await?;

        if libraries.is_empty() {
            error!("no libraries found");
            return Ok(succeeded);
        }

        for ev in evs {
            let ev_path = ev.get_path(&self.options.rewrite);
            let Some(library_id) = matching_library_id(&ev_path, &libraries) else {
                error!("no library found for {ev_path}");
                continue;
            };
            debug!("found library: {library_id}");

            match self.scan(ev, library_id).await {
                Ok(()) => succeeded.push(ev.id.clone()),
                Err(e) => error!("failed to scan audiobookshelf: {e}"),
            }
        }

        Ok(succeeded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_folder_match_requires_a_component_boundary() {
        let libraries = [Library {
            folders: vec![LibraryFolder {
                full_path: "/books".to_string(),
                library_id: "books".to_string(),
            }],
        }];

        assert_eq!(
            matching_library_id("/books/Novel.m4b", &libraries),
            Some("books")
        );
        assert_eq!(matching_library_id("/books2/Novel.m4b", &libraries), None);
    }
}

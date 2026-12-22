use super::{Request, RequestBuilderPerform};
use crate::settings::path_filter::PathFilter;
use crate::settings::rewrite::Rewrite;
use crate::settings::targets::TargetProcess;
use crate::settings::timer::Timer;
use anyhow::Context;
use autopulse_database::models::ScanEvent;
use autopulse_utils::{get_url, RuntimePath};
use reqwest::header;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fmt::Display, io::Cursor};
use struson::{
    json_path,
    reader::{JsonReader, JsonStreamReader},
};
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{debug, error};

#[doc(hidden)]
const fn default_true() -> bool {
    true
}

#[derive(Serialize, Clone, Deserialize)]
pub struct Emby {
    /// URL to the Jellyfin/Emby server, or Silo's Jellyfin-compatible port
    pub url: String,
    /// API token for the Jellyfin/Emby server, or a Silo admin API key (`sa_` prefix)
    pub token: String,
    /// Metadata refresh mode (default: `FullRefresh`)
    #[serde(default)]
    pub metadata_refresh_mode: EmbyMetadataRefreshMode,
    /// Whether to try to refresh metadata for the item instead of scan (default: true)
    #[serde(default = "default_true")]
    pub refresh_metadata: bool,
    /// Whether a metadata refresh replaces all existing metadata (default: true)
    ///
    /// Set to `false` to only fill in what is missing, e.g. images that were
    /// removed from the item's folder. Only applies when `metadata_refresh_mode`
    /// is `full_refresh`.
    #[serde(default = "default_true")]
    pub replace_all_metadata: bool,
    /// Whether a metadata refresh replaces all existing images (default: false)
    ///
    /// Only applies when `metadata_refresh_mode` is `full_refresh`.
    #[serde(default)]
    pub replace_all_images: bool,
    /// Rewrite path for the file
    pub rewrite: Option<Rewrite>,
    /// Seconds this target waits after the trigger's own wait (default: 0)
    pub timer: Option<Timer>,
    /// Seconds a folder must go without new files before this target processes it (default: 0)
    ///
    /// Runs alongside `timer`, so the longer of the two applies. There is no upper limit:
    /// files that keep arriving keep the folder waiting.
    pub debounce: Option<Timer>,
    /// Path filter matched against the target-rewritten path.
    #[serde(default)]
    pub filter: PathFilter,
    /// HTTP request options
    #[serde(default)]
    pub request: Request,
    /// How library locations are compared to incoming paths. Default `case_sensitive`.
    #[serde(default)]
    pub path_match: PathMatch,
}

/// How library locations are compared to incoming paths.
#[derive(Serialize, Clone, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PathMatch {
    /// Exact byte-for-byte prefix match (default; safe on Linux).
    #[default]
    CaseSensitive,
    /// Lowercase both sides before comparing. Useful on Windows / UNC paths.
    CaseInsensitive,
}

/// Metadata refresh mode for Jellyfin/Emby
#[derive(Serialize, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum EmbyMetadataRefreshMode {
    /// `none`
    None,
    /// `validation_only`
    ValidationOnly,
    /// `default`
    Default,
    /// `full_refresh`
    #[default]
    FullRefresh,
}

impl Display for EmbyMetadataRefreshMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode = match self {
            Self::None => "None",
            Self::ValidationOnly => "ValidationOnly",
            Self::Default => "Default",
            Self::FullRefresh => "FullRefresh",
        };

        write!(f, "{mode}")
    }
}

#[derive(Deserialize, Clone, Eq, PartialEq, Hash)]
#[serde(rename_all = "PascalCase")]
#[doc(hidden)]
struct Library {
    #[allow(dead_code)]
    name: String,
    locations: Vec<String>,
    item_id: String,
    collection_type: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "PascalCase")]
#[doc(hidden)]
struct UpdateRequest {
    path: String,
    update_type: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "PascalCase")]
#[doc(hidden)]
struct ScanPayload {
    updates: Vec<UpdateRequest>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
#[doc(hidden)]
struct Item {
    id: String,
    path: Option<String>,
}

impl Emby {
    fn get_client(&self) -> anyhow::Result<reqwest::Client> {
        let mut headers = header::HeaderMap::new();

        headers.insert("X-Emby-Token", self.token.parse()?);
        headers.insert(
            "Authorization",
            format!("MediaBrowser Token=\"{}\"", self.token).parse()?,
        );
        headers.insert("Accept", "application/json".parse()?);

        self.request
            .client_builder(headers)
            .build()
            .map_err(Into::into)
    }

    async fn libraries(&self) -> anyhow::Result<Vec<Library>> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join("Library/VirtualFolders")?;

        let res = client.get(url).perform().await?;

        Ok(res.json().await?)
    }

    fn get_libraries(&self, libraries: &[Library], path: &str) -> Vec<Library> {
        let mut matched: Vec<Library> = vec![];

        for library in libraries {
            for location in &library.locations {
                if self.path_prefix_matches(location, path) {
                    matched.push(library.clone());
                    break; // one location is enough to match this library
                }
            }
        }

        matched
    }

    fn path_prefix_matches(&self, location: &str, ev_path: &str) -> bool {
        let location = RuntimePath::new(location);
        let event = RuntimePath::new(ev_path);

        match self.path_match {
            PathMatch::CaseSensitive => event.starts_with_case_sensitive(location),
            PathMatch::CaseInsensitive => event.starts_with_ascii_case_insensitive(location),
        }
    }

    async fn _get_item(&self, library: &Library, path: &str) -> anyhow::Result<Option<Item>> {
        let client = self.get_client()?;
        let mut url = get_url(&self.url)?.join("Items")?;

        url.query_pairs_mut().append_pair("Recursive", "true");
        url.query_pairs_mut().append_pair("Fields", "Path");
        url.query_pairs_mut().append_pair("EnableImages", "false");
        if let Some(collection_type) = &library.collection_type {
            url.query_pairs_mut().append_pair(
                "IncludeItemTypes",
                match collection_type.as_str() {
                    "tvshows" => "Episode",
                    "books" => "Book",
                    "music" => "Audio",
                    "movie" => "VideoFile,Movie",
                    _ => "",
                },
            );
        }
        url.query_pairs_mut()
            .append_pair("ParentId", &library.item_id);
        url.query_pairs_mut()
            .append_pair("EnableTotalRecordCount", "false");

        let res = client.get(url).perform().await?;

        // Possibly unneeded unless we can use streams
        let bytes = res.bytes().await?;

        let mut json_reader = JsonStreamReader::new(Cursor::new(bytes));

        json_reader.seek_to(&json_path!["Items"])?;
        json_reader.begin_array()?;

        while json_reader.has_next()? {
            let item: Item = json_reader.deserialize_next()?;

            if item.path == Some(path.to_owned()) {
                return Ok(Some(item));
            }
        }

        Ok(None)
    }

    fn fetch_items(
        &self,
        library: &Library,
    ) -> anyhow::Result<(
        UnboundedReceiver<Item>,
        tokio::task::JoinHandle<anyhow::Result<()>>,
    )> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let limit = 1000;

        let client = self.get_client()?;
        let mut url = get_url(&self.url)?.join("Items")?;

        url.query_pairs_mut().append_pair("Recursive", "true");
        url.query_pairs_mut().append_pair("Fields", "Path");
        url.query_pairs_mut().append_pair("EnableImages", "false");
        url.query_pairs_mut()
            .append_pair("ParentId", &library.item_id);
        url.query_pairs_mut()
            .append_pair("EnableTotalRecordCount", "false");
        url.query_pairs_mut()
            .append_pair("Limit", &limit.to_string());
        if let Some(collection_type) = &library.collection_type {
            url.query_pairs_mut().append_pair(
                "IncludeItemTypes",
                match collection_type.as_str() {
                    "tvshows" => "Episode",
                    "books" => "Book",
                    "music" => "Audio",
                    "movies" => "VideoFile,Movie",
                    _ => "",
                },
            );
        }

        let handle = tokio::spawn(async move {
            let mut page = 0;

            loop {
                let mut page_url = url.clone();
                page_url
                    .query_pairs_mut()
                    .append_pair("StartIndex", &(page * limit).to_string());

                let res = client.get(page_url).perform().await?;

                let bytes = res.bytes().await?;

                let mut json_reader = JsonStreamReader::new(Cursor::new(bytes));

                json_reader.seek_to(&json_path!["Items"])?;
                json_reader.begin_array()?;

                let mut found_items_count = 0;

                while json_reader.has_next()? {
                    let item: Item = json_reader.deserialize_next()?;

                    tx.send(item)?;

                    found_items_count += 1;
                }

                if found_items_count < limit {
                    break;
                }

                page += 1;
            }

            drop(tx);

            Ok(())
        });

        Ok((rx, handle))
    }

    async fn get_items<'a>(
        &self,
        library: &Library,
        events: Vec<&'a ScanEvent>,
    ) -> anyhow::Result<(Vec<(&'a ScanEvent, Item)>, Vec<&'a ScanEvent>)> {
        let (mut rx, handle) = self.fetch_items(library)?;

        let mut found_in_library = Vec::new();
        let mut not_found_in_library = events.clone();

        while let Some(item) = rx.recv().await {
            if let Some(ev) = events
                .iter()
                .find(|ev| item.path == Some(ev.get_path(&self.rewrite)))
            {
                found_in_library.push((*ev, item.clone()));
                not_found_in_library.retain(|&e| e.id != ev.id);

                if not_found_in_library.is_empty() {
                    break;
                }
            }
        }

        handle.abort();

        Ok((found_in_library, not_found_in_library))
    }

    /// Scans events one request at a time, because Silo rejects a whole batch over one bad path
    pub(super) async fn scan_each(&self, evs: &[&ScanEvent]) -> Vec<String> {
        let mut succeeded = Vec::new();

        for ev in evs {
            match self.scan(&[ev]).await {
                Ok(()) => {
                    debug!("scanned file: {}", ev.file_path);
                    succeeded.push(ev.id.clone());
                }
                Err(e) => error!("failed to scan file '{}': {}", ev.file_path, e),
            }
        }

        succeeded
    }

    // not as effective as refreshing the item, but good enough
    async fn scan(&self, ev: &[&ScanEvent]) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join("Library/Media/Updated")?;

        let updates = ev
            .iter()
            .map(|ev| UpdateRequest {
                path: ev.get_path(&self.rewrite),
                update_type: "Modified".to_string(),
            })
            .collect();

        let body = ScanPayload { updates };

        client
            .post(url)
            .header("Content-Type", "application/json")
            .json(&body)
            .perform()
            .await
            .map(|_| ())
    }

    fn refresh_query(&self) -> Vec<(&'static str, String)> {
        let mode = self.metadata_refresh_mode.to_string();

        vec![
            ("MetadataRefreshMode", mode.clone()),
            ("ImageRefreshMode", mode),
            ("ReplaceAllMetadata", self.replace_all_metadata.to_string()),
            ("Recursive", "true".to_string()),
            ("ReplaceAllImages", self.replace_all_images.to_string()),
            ("RegenerateTrickplay", "false".to_string()),
        ]
    }

    async fn refresh_item(&self, item: &Item) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let mut url = get_url(&self.url)?.join(&format!("Items/{}/Refresh", item.id))?;

        for (key, value) in self.refresh_query() {
            url.query_pairs_mut().append_pair(key, &value);
        }

        client.post(url).perform().await.map(|_| ())
    }
}

impl TargetProcess for Emby {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        let libraries = self
            .libraries()
            .await
            .context("failed to fetch libraries")?;

        let mut succeeded: HashMap<String, bool> = HashMap::new();

        let mut to_find = HashMap::new();
        let mut to_refresh = Vec::new();
        let mut to_scan = Vec::new();

        if self.refresh_metadata {
            for ev in evs {
                let ev_path = ev.get_path(&self.rewrite);

                let matched_libraries = self.get_libraries(&libraries, &ev_path);

                if matched_libraries.is_empty() {
                    let known: Vec<&str> = libraries
                        .iter()
                        .flat_map(|l| l.locations.iter().map(String::as_str))
                        .collect();
                    error!(
                        "failed to find library for file '{ev_path}'. Known locations: {known:?}"
                    );
                    continue;
                }

                for library in matched_libraries {
                    to_find.entry(library).or_insert_with(Vec::new).push(*ev);
                }
            }

            for (library, library_events) in to_find {
                let (found_in_library, not_found_in_library) = self
                    .get_items(&library, library_events.clone())
                    .await
                    .with_context(|| {
                        format!(
                            "failed to fetch items for library: {}",
                            library.name.clone()
                        )
                    })?;

                to_refresh.extend(found_in_library);
                to_scan.extend(not_found_in_library);
            }

            for (ev, item) in to_refresh {
                match self.refresh_item(&item).await {
                    Ok(()) => {
                        debug!("refreshed item: {}", item.id);
                        *succeeded.entry(ev.id.clone()).or_insert(true) &= true;
                    }
                    Err(e) => {
                        error!("failed to refresh item: {}", e);
                        succeeded.insert(ev.id.clone(), false);
                    }
                }
            }
        } else {
            to_scan.extend(evs.iter().copied());
        }

        if !to_scan.is_empty() {
            match self.scan(&to_scan).await {
                Ok(()) => {
                    for ev in &to_scan {
                        debug!("scanned file: {}", ev.file_path);

                        *succeeded.entry(ev.id.clone()).or_insert(true) &= true;
                    }
                }
                Err(e) => {
                    error!("failed to scan items: {}", e);

                    for ev in &to_scan {
                        succeeded.insert(ev.id.clone(), false);
                    }
                }
            }
        }

        Ok(succeeded
            .iter()
            .filter_map(|(k, v)| if *v { Some(k.clone()) } else { None })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(name: &str, paths: &[&str]) -> Library {
        Library {
            name: name.to_string(),
            locations: paths.iter().map(|s| (*s).to_string()).collect(),
            item_id: format!("id-{name}"),
            collection_type: None,
        }
    }

    fn target() -> Emby {
        Emby {
            url: "http://x".to_string(),
            token: "t".to_string(),
            metadata_refresh_mode: EmbyMetadataRefreshMode::default(),
            refresh_metadata: true,
            replace_all_metadata: true,
            replace_all_images: false,
            rewrite: None,
            timer: None,
            debounce: None,
            filter: PathFilter::default(),
            request: Request::default(),
            path_match: PathMatch::default(),
        }
    }

    fn query_value(t: &Emby, key: &str) -> String {
        t.refresh_query()
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .unwrap()
    }

    #[test]
    fn refresh_query_defaults_keep_previous_behaviour() {
        let t = target();
        assert_eq!(query_value(&t, "ReplaceAllMetadata"), "true");
        assert_eq!(query_value(&t, "ReplaceAllImages"), "false");
        assert_eq!(query_value(&t, "MetadataRefreshMode"), "FullRefresh");
        assert_eq!(query_value(&t, "ImageRefreshMode"), "FullRefresh");
    }

    #[test]
    fn refresh_query_follows_replace_options() {
        let t = Emby {
            replace_all_metadata: false,
            replace_all_images: true,
            ..target()
        };
        assert_eq!(query_value(&t, "ReplaceAllMetadata"), "false");
        assert_eq!(query_value(&t, "ReplaceAllImages"), "true");
    }

    #[test]
    fn replace_options_default_when_absent_from_config() {
        let t: Emby = serde_json::from_str(r#"{"url":"http://x","token":"t"}"#).unwrap();
        assert!(t.replace_all_metadata);
        assert!(!t.replace_all_images);
    }

    #[test]
    fn matches_when_library_location_is_exact_prefix() {
        let libs = vec![lib("TV", &["/media/TV"])];
        let m = target().get_libraries(&libs, "/media/TV/Show/S01E01.mkv");
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn matches_when_library_location_has_trailing_slash() {
        let libs = vec![lib("TV", &["/media/TV/"])];
        let m = target().get_libraries(&libs, "/media/TV/Show/S01E01.mkv");
        assert_eq!(
            m.len(),
            1,
            "trailing slash on library location must not break match"
        );
    }

    #[test]
    fn no_match_when_path_outside_library() {
        let libs = vec![lib("TV", &["/data/TV"])];
        let m = target().get_libraries(&libs, "/media/TV/Show.mkv");
        assert_eq!(m.len(), 0);
    }

    #[test]
    fn case_insensitive_matching_when_opted_in() {
        let mut t = target();
        t.path_match = PathMatch::CaseInsensitive;
        let libs = vec![lib("TV", &["/Media/TV"])];
        let m = t.get_libraries(&libs, "/media/tv/Show.mkv");
        assert_eq!(
            m.len(),
            1,
            "case-insensitive must match across case differences"
        );
    }

    #[test]
    fn case_sensitive_matching_by_default() {
        let libs = vec![lib("TV", &["/Media/TV"])];
        let m = target().get_libraries(&libs, "/media/tv/Show.mkv");
        assert_eq!(m.len(), 0);
    }

    #[test]
    fn case_sensitive_mode_parses_windows_paths_but_preserves_case_policy() {
        let libs = vec![lib("TV", &[r"C:\Media\TV\"])];
        assert_eq!(
            target()
                .get_libraries(&libs, r"C:\Media\TV\Show\S01E01.mkv")
                .len(),
            1
        );
        assert_eq!(
            target()
                .get_libraries(&libs, r"c:\media\tv\Show\S01E01.mkv")
                .len(),
            0
        );
    }

    #[test]
    fn case_insensitive_mode_folds_windows_ascii_case() {
        let mut emby = target();
        emby.path_match = PathMatch::CaseInsensitive;
        let libs = vec![lib("TV", &[r"\\SERVER\MEDIA\TV"])];

        assert_eq!(
            emby.get_libraries(&libs, r"\\server\media\tv\Show\S01E01.mkv")
                .len(),
            1
        );
    }

    #[test]
    fn library_prefix_requires_a_component_boundary() {
        let libs = vec![lib("TV", &[r"\\server\media"])];
        assert!(target()
            .get_libraries(&libs, r"\\server\media-archive\Film.mkv")
            .is_empty());
    }

    #[test]
    fn library_prefix_does_not_cross_runtime_flavors() {
        let mut emby = target();
        emby.path_match = PathMatch::CaseInsensitive;
        let libs = vec![lib("TV", &["/media/TV"])];
        assert!(emby
            .get_libraries(&libs, r"C:\media\TV\Show\S01E01.mkv")
            .is_empty());
    }
}

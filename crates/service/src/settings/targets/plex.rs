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
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::time::Duration;
use tracing::{debug, error, info, trace, warn};

#[derive(Serialize, Deserialize, Clone)]
pub struct Plex {
    /// URL to the Plex server
    pub url: String,
    /// API token for the Plex server
    pub token: String,
    /// Whether to refresh metadata of the file (default: false)
    #[serde(default)]
    pub refresh: bool,
    /// Whether to analyze the file (default: false)
    #[serde(default)]
    pub analyze: bool,
    /// Empty each scanned library's trash after a batch when it holds between 1 and
    /// `empty_trash_max_items` items (default: false). Removes all unavailable items in the
    /// library, not just the scanned paths. Supports movie, show and music libraries.
    #[serde(default)]
    pub empty_trash: bool,
    /// Most items `empty_trash` may remove from one library; a fuller trash is left alone
    /// and logged (default: 100)
    #[serde(default = "default_empty_trash_max_items")]
    pub empty_trash_max_items: usize,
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
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    #[serde(rename = "Part")]
    pub part: Vec<Part>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    // pub id: i64,
    pub key: String,
    // pub duration: Option<i64>,
    pub file: String,
    // pub size: i64,
    // pub audio_profile: Option<String>,
    // pub container: Option<String>,
    // pub video_profile: Option<String>,
    // pub has_thumbnail: Option<String>,
    // pub has64bit_offsets: Option<bool>,
    // pub optimized_for_streaming: Option<bool>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub key: String,
    #[serde(rename = "Media")]
    pub media: Option<Vec<Media>>,
    #[serde(rename = "type")]
    pub t: String,
}

#[doc(hidden)]
#[derive(Deserialize, Clone, Debug)]
struct Location {
    path: String,
}

#[doc(hidden)]
#[derive(Deserialize, Clone, Debug)]
struct Library {
    title: String,
    key: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "Location")]
    location: Vec<Location>,
}

impl Library {
    /// Whether `path` is inside one of the library's folders, not one of the folders itself.
    fn holds(&self, path: RuntimePath<'_>) -> bool {
        self.location.iter().any(|location| {
            let location = RuntimePath::new(&location.path);
            path.starts_with(location) && !path.equals(location)
        })
    }
}

#[derive(Hash, PartialEq, Eq)]
struct LibraryFolder {
    library_key: String,
    directory: String,
}

struct LibraryCleanup {
    library: Library,
    event_ids: HashSet<String>,
    scan_failed: bool,
}

#[doc(hidden)]
#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
struct LibraryMediaContainer {
    directory: Option<Vec<Library>>,
    metadata: Option<Vec<Metadata>>,
}

#[doc(hidden)]
#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
struct SearchResult {
    metadata: Option<Metadata>,
}

#[doc(hidden)]
#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
struct SearchLibraryMediaContainer {
    #[serde(default)]
    search_result: Vec<SearchResult>,
}

#[doc(hidden)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrashContainer {
    size: usize,
    total_size: Option<usize>,
}

#[doc(hidden)]
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TrashResponse {
    media_container: TrashContainer,
}

#[doc(hidden)]
#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
struct LibraryResponse {
    media_container: LibraryMediaContainer,
}

#[doc(hidden)]
#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
struct SearchLibraryResponse {
    media_container: SearchLibraryMediaContainer,
}

fn path_matches(part_file: &str, path: &str) -> bool {
    let part_file = RuntimePath::new(part_file);
    let path = RuntimePath::new(path);

    if path.is_directory() {
        part_file.starts_with(path)
    } else {
        part_file.equals(path)
    }
}

fn has_matching_media(media: &[Media], path: &str) -> bool {
    media.iter().any(|media_item| {
        media_item
            .part
            .iter()
            .any(|part| path_matches(&part.file, path))
    })
}

const fn default_empty_trash_max_items() -> usize {
    100
}

/// Plex metadata type of the items a library's trash listing holds.
fn trash_item_type(library_type: &str) -> Option<u8> {
    match library_type {
        "movie" => Some(1),
        "show" => Some(4),
        "artist" => Some(10),
        _ => None,
    }
}

fn scan_directory(path: &str) -> &str {
    RuntimePath::new(path).parent_or_self().as_str()
}

async fn has_entries(directory: &Path) -> io::Result<bool> {
    match tokio::fs::read_dir(directory).await {
        Ok(mut entries) => Ok(entries.next_entry().await?.is_some()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Folder to scan so that Plex notices a deletion.
///
/// Plex takes a missing folder for unmounted storage when the folder's parent is also missing
/// or empty, and keeps its items out of the trash (seen on Plex 1.43.6). Deleting a show's last
/// season does this, so the scan moves up to the first folder whose parent still has entries,
/// staying below the library's own folder. `local_path` is where autopulse sees `plex_path`;
/// when it cannot see any of these folders, the file's own folder is scanned.
async fn visible_scan_directory<'a>(
    plex_path: &'a str,
    local_path: &str,
    library: &Library,
) -> &'a str {
    let file_directory = scan_directory(plex_path);
    let mut local = Path::new(scan_directory(local_path));

    if !matches!(tokio::fs::try_exists(local).await, Ok(false)) {
        return file_directory;
    }

    let mut directory = RuntimePath::new(file_directory);
    while library.holds(directory) {
        let (Some(parent), Some(local_parent)) = (directory.parent(), local.parent()) else {
            break;
        };
        match has_entries(local_parent).await {
            Ok(true) => return directory.as_str(),
            Ok(false) => (directory, local) = (parent, local_parent),
            Err(e) => {
                warn!("failed to read '{}': {e}", local_parent.display());
                break;
            }
        }
    }

    file_directory
}

impl Plex {
    fn get_client(&self) -> anyhow::Result<reqwest::Client> {
        let mut headers = header::HeaderMap::new();

        headers.insert("X-Plex-Token", self.token.parse()?);
        headers.insert("Accept", "application/json".parse()?);

        self.request
            .client_builder(headers)
            .build()
            .map_err(Into::into)
    }

    async fn libraries(&self) -> anyhow::Result<Vec<Library>> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join("library/sections")?;

        let res = client.get(url).perform().await?;

        let libraries: LibraryResponse = res.json().await?;

        Ok(libraries.media_container.directory.unwrap_or_default())
    }

    fn get_libraries(&self, libraries: &[Library], path: &str) -> Vec<Library> {
        let event_path = RuntimePath::new(path);
        let mut matches: Vec<(usize, &Library)> = vec![];

        for library in libraries {
            for location in &library.location {
                let location_path = RuntimePath::new(&location.path);
                if event_path.starts_with(location_path) {
                    matches.push((location_path.component_count(), library));
                }
            }
        }

        // Most-specific (highest component count) match first
        matches.sort_by(|(components_a, _), (components_b, _)| components_b.cmp(components_a));

        matches
            .into_iter()
            .map(|(_, library)| library.clone())
            .collect()
    }

    async fn get_episodes(&self, key: &str) -> anyhow::Result<LibraryResponse> {
        let client = self.get_client()?;

        // remove last part of the key
        let key = key.rsplit_once('/').map(|x| x.0).unwrap_or(key);

        let url = get_url(&self.url)?.join(&format!("{key}/allLeaves"))?;

        let res = client.get(url).perform().await?;

        let lib: LibraryResponse = res.json().await?;

        Ok(lib)
    }

    fn get_search_term(&self, path: &str) -> anyhow::Result<String> {
        let parent_or_directory = RuntimePath::new(path).parent_or_self();
        let components = parent_or_directory.normal_components().collect::<Vec<_>>();

        let chosen = components
            .iter()
            .rev()
            .copied()
            .find(|component| !component.contains("Season") && !component.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                // All components were "Season N": use normalized components,
                // not raw source, to keep drive letters/UNC/backslashes out
                components.join(" ")
            });

        Ok(chosen
            .split_whitespace()
            .filter(|part| {
                ["(", ")", "[", "]", "{", "}"]
                    .iter()
                    .all(|character| !part.contains(character))
            })
            .collect::<Vec<_>>()
            .join(" "))
    }

    async fn search_items(&self, _library: &Library, path: &str) -> anyhow::Result<Vec<Metadata>> {
        let client = self.get_client()?;
        // let mut url = get_url(&self.url)?.join(&format!("library/sections/{}/all", library.key))?;

        let mut results = vec![];

        let rel_path = path.to_string();

        trace!("searching for item with relative path: {}", rel_path);

        let mut search_term = self.get_search_term(&rel_path)?;

        while !search_term.is_empty() {
            let mut url = get_url(&self.url)?.join("library/search")?;

            url.query_pairs_mut().append_pair("includeCollections", "1");
            url.query_pairs_mut()
                .append_pair("includeExternalMedia", "1");
            url.query_pairs_mut()
                .append_pair("searchTypes", "movies,people,tv");
            url.query_pairs_mut().append_pair("limit", "100");

            trace!("searching for item with term: {}", search_term);

            url.query_pairs_mut()
                // .append_pair("title", search_term.as_str());
                .append_pair("query", search_term.as_str());

            let res = client.get(url).perform().await?;

            let lib: SearchLibraryResponse = res.json().await?;

            let mut metadata = lib
                .media_container
                .search_result
                .into_iter()
                .filter_map(|s| s.metadata)
                .collect::<Vec<_>>();

            // sort episodes then movies to the front, then the rest
            metadata.sort_by(|a, b| {
                if a.t == "episode" && b.t != "episode" {
                    std::cmp::Ordering::Less
                } else if a.t != "episode" && b.t == "episode" {
                    std::cmp::Ordering::Greater
                } else if a.t == "movie" && b.t != "movie" && b.t != "episode" {
                    std::cmp::Ordering::Less
                } else if a.t != "movie" && a.t != "episode" && b.t == "movie" {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            });

            for item in &metadata {
                if item.t == "show" {
                    let episodes = self.get_episodes(&item.key).await?;

                    if let Some(episode_metadata) = episodes.media_container.metadata {
                        for episode in episode_metadata {
                            if let Some(media) = &episode.media {
                                if has_matching_media(media, path) {
                                    results.push(episode.clone());
                                }
                            }
                        }
                    }
                } else if let Some(media) = &item.media {
                    // For movies and other content types
                    if has_matching_media(media, path) {
                        results.push(item.clone());
                    }
                }
            }

            trace!(
                "found {} out of {} items matching search",
                results.len(),
                metadata.len()
            );

            if results.is_empty() {
                let mut search_parts = search_term.split_whitespace().collect::<Vec<_>>();
                search_parts.pop();
                search_term = search_parts.join(" ");
            } else {
                break;
            }
        }

        // if show + episode then remove duplicates
        results.dedup_by_key(|item| item.key.clone());

        Ok(results)
    }

    async fn _get_items(&self, library: &Library, path: &str) -> anyhow::Result<Vec<Metadata>> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join(&format!("library/sections/{}/all", library.key))?;

        let res = client.get(url).perform().await?;

        let lib: LibraryResponse = res.json().await?;

        let mut parts = vec![];

        // TODO: Reduce the amount of data needed to be searched
        for item in lib.media_container.metadata.unwrap_or_default() {
            match item.t.as_str() {
                "show" => {
                    let episodes = self.get_episodes(&item.key).await?;

                    for episode in episodes.media_container.metadata.unwrap_or_default() {
                        if let Some(media) = &episode.media {
                            if has_matching_media(media, path) {
                                parts.push(episode.clone());
                            }
                        }
                    }
                }
                _ => {
                    if let Some(media) = &item.media {
                        if has_matching_media(media, path) {
                            parts.push(item.clone());
                        }
                    }
                }
            }
        }

        Ok(parts)
    }

    async fn refresh_item(&self, key: &str) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join(&format!("{key}/refresh"))?;

        client.put(url).perform().await.map(|_| ())
    }

    async fn analyze_item(&self, key: &str) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let url = get_url(&self.url)?.join(&format!("{key}/analyze"))?;

        client.put(url).perform().await.map(|_| ())
    }

    async fn scan(&self, directory: &str, library: &Library) -> anyhow::Result<()> {
        let client = self.get_client()?;
        let mut url =
            get_url(&self.url)?.join(&format!("library/sections/{}/refresh", library.key))?;

        url.query_pairs_mut().append_pair("path", directory);

        client.get(url).perform().await.map(|_| ())
    }

    async fn trash_size(&self, library: &Library, item_type: u8) -> anyhow::Result<usize> {
        let client = self.get_client()?;
        let mut url = get_url(&self.url)?.join(&format!("library/sections/{}/all", library.key))?;
        url.query_pairs_mut()
            .append_pair("type", &item_type.to_string())
            .append_pair("trash", "1")
            .append_pair("X-Plex-Container-Start", "0")
            .append_pair(
                "X-Plex-Container-Size",
                &(self.empty_trash_max_items + 1).to_string(),
            );

        let res: TrashResponse = client.get(url).perform().await?.json().await?;
        let container = res.media_container;
        Ok(container.total_size.unwrap_or(container.size))
    }

    /// Plex trashes a deleted file only once the partial scan has run, which can be after
    /// the refresh request returns and without the library reporting a scan, so the trash
    /// itself is polled for a few seconds.
    async fn empty_library_trash(&self, library: &Library) -> anyhow::Result<()> {
        let Some(item_type) = trash_item_type(&library.kind) else {
            warn!(
                "skipped trash for library '{}': empty_trash does not support '{}' libraries",
                library.title, library.kind
            );
            return Ok(());
        };

        let mut size = 0;
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            size = self.trash_size(library, item_type).await?;
            if size > 0 {
                break;
            }
        }

        if size == 0 {
            debug!("trash for library '{}' is empty", library.title);
            return Ok(());
        }

        if size > self.empty_trash_max_items {
            warn!(
                "skipped trash for library '{}': it holds {size} items, more than empty_trash_max_items ({})",
                library.title, self.empty_trash_max_items
            );
            return Ok(());
        }

        let client = self.get_client()?;
        let url =
            get_url(&self.url)?.join(&format!("library/sections/{}/emptyTrash", library.key))?;
        client.put(url).perform().await?;
        info!(
            "emptied {size} items from trash for library '{}'",
            library.title
        );

        Ok(())
    }
}

impl TargetProcess for Plex {
    async fn process(&self, evs: &[&ScanEvent]) -> anyhow::Result<Vec<String>> {
        let libraries = self.libraries().await.context("failed to get libraries")?;

        let mut succeeded: HashMap<String, bool> = HashMap::new();
        let mut cleanups: HashMap<String, LibraryCleanup> = HashMap::new();
        let mut scan_succeeded: HashMap<LibraryFolder, bool> = HashMap::new();

        for ev in evs {
            let succeeded_entry = succeeded.entry(ev.id.clone()).or_insert(true);

            let ev_path = ev.get_path(&self.rewrite);
            let matched_libraries = self.get_libraries(&libraries, &ev_path);

            if matched_libraries.is_empty() {
                error!("no matching library for {ev_path}");

                *succeeded_entry = false;

                continue;
            }

            let mut processed_items = HashSet::new();

            for library in matched_libraries {
                trace!("found library '{}' for {ev_path}", library.title);

                let directory = visible_scan_directory(&ev_path, &ev.file_path, &library).await;
                let folder = LibraryFolder {
                    library_key: library.key.clone(),
                    directory: directory.to_string(),
                };
                let scanned = match scan_succeeded.get(&folder) {
                    Some(scanned) => *scanned,
                    None => {
                        let result = self.scan(directory, &library).await;
                        match &result {
                            Ok(()) => debug!("scanned '{directory}'"),
                            Err(e) => error!("failed to scan '{directory}': {e}"),
                        }
                        scan_succeeded.insert(folder, result.is_ok());
                        result.is_ok()
                    }
                };

                if self.empty_trash {
                    let cleanup =
                        cleanups
                            .entry(library.key.clone())
                            .or_insert_with(|| LibraryCleanup {
                                library: library.clone(),
                                event_ids: HashSet::new(),
                                scan_failed: false,
                            });
                    cleanup.event_ids.insert(ev.id.clone());
                    cleanup.scan_failed |= !scanned;
                }

                if !scanned {
                    *succeeded_entry = false;
                    continue;
                }

                if self.analyze || self.refresh {
                    match self.search_items(&library, &ev_path).await {
                        Ok(items) => {
                            if items.is_empty() {
                                trace!(
                                    "failed to find items for file: '{}', leaving at scan",
                                    ev_path
                                );

                                // scan succeeded, no items to refresh/analyze
                            } else {
                                trace!("found items for file '{}'", ev_path);

                                let mut all_success = true;

                                for item in items {
                                    let mut item_success = true;

                                    if processed_items.contains(&item.key) {
                                        debug!(
                                            "already processed item '{}' earlier, skipping",
                                            item.key
                                        );
                                        continue;
                                    }

                                    if self.refresh {
                                        match self.refresh_item(&item.key).await {
                                            Ok(()) => {
                                                debug!("refreshed metadata '{}'", item.key);
                                            }
                                            Err(e) => {
                                                error!(
                                                    "failed to refresh metadata for '{}': {}",
                                                    item.key, e
                                                );
                                                item_success = false;
                                            }
                                        }
                                    }

                                    if self.analyze {
                                        match self.analyze_item(&item.key).await {
                                            Ok(()) => {
                                                debug!("analyzed metadata '{}'", item.key);
                                            }
                                            Err(e) => {
                                                error!(
                                                    "failed to analyze metadata for '{}': {}",
                                                    item.key, e
                                                );
                                                item_success = false;
                                            }
                                        }
                                    }

                                    if !item_success {
                                        all_success = false;
                                    }

                                    processed_items.insert(item.key);
                                }

                                if !all_success {
                                    *succeeded_entry = false;
                                }
                            }
                        }
                        Err(e) => {
                            error!("failed to get items for '{}': {:?}", ev_path, e);
                            *succeeded_entry = false;
                        }
                    };
                }
            }
        }

        for cleanup in cleanups.into_values() {
            let result = if cleanup.scan_failed {
                Err(anyhow::anyhow!("a scan failed for this library"))
            } else {
                self.empty_library_trash(&cleanup.library).await
            };

            if let Err(e) = result {
                error!(
                    "failed to empty trash for library '{}': {e:#}",
                    cleanup.library.title
                );
                for id in cleanup.event_ids {
                    succeeded.insert(id, false);
                }
            }
        }

        Ok(succeeded
            .into_iter()
            .filter_map(|(k, v)| if v { Some(k) } else { None })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_plex() -> Plex {
        Plex {
            url: String::new(),
            token: String::new(),
            refresh: false,
            analyze: false,
            empty_trash: false,
            empty_trash_max_items: 100,
            rewrite: None,
            timer: None,
            debounce: None,
            filter: PathFilter::default(),
            request: Request::default(),
        }
    }

    #[test]
    fn test_get_search_term() {
        let plex = test_plex();

        // Test with a path that has a file name and season directory
        let path = "/media/TV Shows/Breaking Bad/Season 1/S01E01.mkv";
        assert_eq!(plex.get_search_term(path).unwrap(), "Breaking Bad");

        // Test with a path that has parentheses and brackets
        let path = "/media/Movies/The Matrix (1999) [1080p]/matrix.mkv";
        assert_eq!(plex.get_search_term(path).unwrap(), "The Matrix");

        // Test with a simple path
        let path = "/media/Movies/Inception/inception.mkv";
        assert_eq!(plex.get_search_term(path).unwrap(), "Inception");

        // Test with a directory path
        let path = "/media/TV Shows/Game of Thrones/Season 2";
        assert_eq!(plex.get_search_term(path).unwrap(), "Game of Thrones");

        // Test with no directory path
        let path = "/media/TV Shows/Game of Thrones";
        assert_eq!(plex.get_search_term(path).unwrap(), "Game of Thrones");

        // Test with multiple levels of season directories
        let path = "/media/TV Shows/Doctor Who/Season 10/Season 10 Part 2/S10E12.mkv";
        assert_eq!(plex.get_search_term(path).unwrap(), "Doctor Who");
    }

    #[test]
    fn test_get_library() {
        let plex = Plex {
            url: String::new(),
            token: String::new(),
            refresh: false,
            analyze: false,
            empty_trash: false,
            empty_trash_max_items: 100,
            rewrite: None,
            timer: None,
            debounce: None,
            filter: PathFilter::default(),
            request: Request::default(),
        };

        let libraries = [Library {
            title: "Movies".to_string(),
            key: "library_key_movies".to_string(),
            kind: "show".to_string(),
            location: vec![Location {
                path: "/media/movies".to_string(),
            }],
        }];

        let path = "/media/movies/Inception.mkv";
        let libraries = plex.get_libraries(&libraries, path);
        assert!(libraries[0].key == "library_key_movies");

        let nested_libraries = [
            Library {
                title: "Movies".to_string(),
                key: "library_key_movies".to_string(),
                kind: "show".to_string(),
                location: vec![Location {
                    path: "/media/movies".to_string(),
                }],
            },
            Library {
                title: "Movies".to_string(),
                key: "library_key_movies_4k".to_string(),
                kind: "show".to_string(),
                location: vec![Location {
                    path: "/media/movies/4k".to_string(),
                }],
            },
        ];

        let path = "/media/movies/4k/Inception.mkv";

        let libraries = plex.get_libraries(&nested_libraries, path);
        assert!(libraries[0].key == "library_key_movies_4k");
        assert!(libraries[1].key == "library_key_movies");
    }

    #[test]
    fn windows_library_matching_prefers_the_most_specific_location() {
        let libraries = [
            Library {
                title: "Movies".to_string(),
                key: "movies".to_string(),
                kind: "show".to_string(),
                location: vec![Location {
                    path: r"\\server\media".to_string(),
                }],
            },
            Library {
                title: "4K Movies".to_string(),
                key: "movies-4k".to_string(),
                kind: "show".to_string(),
                location: vec![Location {
                    path: r"\\SERVER\MEDIA\4K".to_string(),
                }],
            },
        ];

        let matches = test_plex().get_libraries(&libraries, r"\\server\media\4k\Film\Film.mkv");

        assert_eq!(
            matches
                .iter()
                .map(|library| library.key.as_str())
                .collect::<Vec<_>>(),
            ["movies-4k", "movies"]
        );
    }

    #[test]
    fn unc_file_produces_a_non_empty_scan_directory_in_original_syntax() {
        assert_eq!(
            scan_directory(r"\\server\media\TV\Show\Season 1\S01E01.mkv"),
            r"\\server\media\TV\Show\Season 1"
        );
    }

    #[test]
    fn windows_search_term_skips_season_components() {
        assert_eq!(
            test_plex()
                .get_search_term(r"D:\TV Shows\Breaking Bad\Season 1\S01E01.mkv")
                .unwrap(),
            "Breaking Bad"
        );
    }

    #[test]
    fn windows_media_matching_uses_runtime_case_and_boundaries() {
        assert!(path_matches(
            r"D:\MEDIA\Movies\Film\Film.mkv",
            r"d:\media\movies\film\film.MKV"
        ));
        assert!(path_matches(
            r"\\server\media\Shows\Show\Episode.mkv",
            r"\\SERVER\MEDIA\SHOWS\SHOW"
        ));
        assert!(!path_matches(
            r"\\server\media-archive\Film.mkv",
            r"\\server\media"
        ));
    }

    #[test]
    fn unix_search_term_without_a_non_season_parent_uses_the_directory_name() {
        assert_eq!(
            test_plex().get_search_term("/Season 1/file.mkv").unwrap(),
            "Season 1"
        );
    }

    #[test]
    fn windows_search_term_without_a_non_season_parent_uses_the_directory_name() {
        assert_eq!(
            test_plex()
                .get_search_term(r"D:\Season 1\S01E01.mkv")
                .unwrap(),
            "Season 1"
        );

        // Same fallback, but called directly on the Season directory rather
        // than a file within it: `parent_or_self` takes its other branch
        // (`is_file()` is false, so the source is used unchanged) and must
        // still resolve to the directory name.
        assert_eq!(
            test_plex().get_search_term(r"D:\Season 1").unwrap(),
            "Season 1"
        );
    }
}

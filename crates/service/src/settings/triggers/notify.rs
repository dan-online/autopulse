//! Notify - Notify trigger
//!
//! Cross-platform monitoring for a directory to process based on file events
//!
//! # Example
//!
//! ```yml
//! triggers:
//!   my_notify:
//!     type: notify
//!     paths:
//!       - "/path/to/monitor"
//! ```
//!
//! or
//!
//! ```yml
//! triggers:
//!   my_notify:
//!     type: notify
//!     paths:
//!       - "/downloads"
//!     recursive: false
//!     rewrite:
//!       from: "/downloads"
//!       to: "/media"
//!     timer:
//!       wait: 30
//!     excludes: [ "ignored_target" ]
//! ```
//!
//! See [`Notify`] for all options

use crate::settings::options::TriggerOptions;
use autopulse_utils::{Pattern, RuntimePath};
use notify_debouncer_full::{
    new_debouncer_opt,
    notify::{
        event::{AccessKind, AccessMode, ModifyKind, RemoveKind, RenameMode},
        Config, EventKind, PollWatcher, RecommendedWatcher, RecursiveMode,
    },
    Config as DebouncerConfig, DebounceEventResult, Debouncer, NoCache, RecommendedCache,
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tracing::{error, trace};

#[derive(Serialize, Deserialize, Clone, Eq, PartialEq, Debug, Default)]
pub enum NotifyBackendType {
    #[serde(rename = "recommended")]
    /// Uses the recommended backend such as `inotify` on Linux, `FSEvents` on macOS, and `ReadDirectoryChangesW` on Windows
    #[default]
    Recommended,
    #[serde(rename = "polling")]
    /// Uses a polling backend (useful for rclone/nfs/etc mounts), which will be extremely inefficient with a high number of files
    Polling,
}

#[doc(hidden)]
pub enum NotifyBackend {
    Recommended(Debouncer<RecommendedWatcher, RecommendedCache>),
    Polling(Debouncer<PollWatcher, NoCache>),
}

impl NotifyBackend {
    pub fn watch(&mut self, path: String, mode: RecursiveMode) -> anyhow::Result<()> {
        let path = std::path::Path::new(&path);

        match self {
            Self::Recommended(debouncer) => debouncer.watch(path, mode).map_err(Into::into),
            Self::Polling(debouncer) => debouncer.watch(path, mode).map_err(Into::into),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Notify {
    /// Paths to monitor
    pub paths: Vec<String>,
    /// Recursive monitoring (default: true)
    pub recursive: Option<bool>,
    /// Backend to use
    /// - `recommended`: Uses the recommended backend such as `inotify` on Linux, `FSEvents` on macOS, and `ReadDirectoryChangesW` on Windows
    /// - `polling`: Uses a polling backend (useful for rclone/nfs/etc mounts), which will be extremely inefficient with a high number of files
    #[serde(default)]
    pub backend: NotifyBackendType,
    /// Filter by regex. Folder deletes skip this and `filter.include` when `recursive` is on
    pub filters: Option<Vec<Pattern>>,

    /// Debounce timeout in seconds (default: 2)
    pub debounce: Option<u64>,
    /// Options every trigger accepts, set next to the ones above
    #[serde(flatten)]
    pub options: TriggerOptions,
}

impl Notify {
    pub fn send_event(
        &self,
        tx: UnboundedSender<(String, EventKind)>,
        path: Option<&PathBuf>,
        reason: EventKind,
    ) -> anyhow::Result<()> {
        if path.is_none() {
            return Ok(());
        }

        let mut path = path.unwrap().to_string_lossy().to_string();

        let matches_filters = self
            .filters
            .as_ref()
            .is_none_or(|filters| filters.iter().any(|filter| filter.is_match(&path)));
        let removes_watched_folder = self.removes_watched_folder(&path, reason);

        if let Some(rewrite) = &self.options.rewrite {
            path = rewrite.rewrite_path(path);
        }

        let filter = &self.options.filter;
        let allowed = (matches_filters && filter.allows(&path))
            || (removes_watched_folder && !filter.excludes_folder(&path));

        if !allowed {
            trace!("notify trigger filtered path '{path}'");
            return Ok(());
        }

        tx.send((path, reason)).map_err(|e| anyhow::anyhow!(e))
    }

    fn removes_watched_folder(&self, path: &str, reason: EventKind) -> bool {
        let is_folder = match reason {
            EventKind::Remove(RemoveKind::Folder) => true,
            // Windows does not say whether it was a folder.
            EventKind::Remove(RemoveKind::Any) => RuntimePath::new(path).is_directory(),
            _ => false,
        };

        is_folder && self.recursive.unwrap_or(true)
    }

    pub fn async_watcher(
        &self,
    ) -> anyhow::Result<(NotifyBackend, UnboundedReceiver<DebounceEventResult>)> {
        let (tx, rx) = unbounded_channel();

        let event_handler = move |result: DebounceEventResult| {
            if let Err(e) = tx.send(result) {
                error!("failed to process notify event: {e}");
            }
        };

        let timeout = Duration::from_secs(self.debounce.unwrap_or(2));

        // notify's default config keeps access events, which the debouncer's own default drops.
        // `watcher` relies on them to see a file closed after writing.
        let config = DebouncerConfig::default().with_timeout(timeout);

        if self.backend == NotifyBackendType::Recommended {
            let debouncer = new_debouncer_opt::<_, RecommendedWatcher, RecommendedCache>(
                config.with_notify_config(Config::default()),
                event_handler,
                RecommendedCache::new(),
            )?;

            Ok((NotifyBackend::Recommended(debouncer), rx))
        } else {
            let debouncer = new_debouncer_opt::<_, PollWatcher, NoCache>(
                config.with_notify_config(
                    Config::default().with_poll_interval(Duration::from_secs(10)),
                ),
                event_handler,
                NoCache,
            )?;

            Ok((NotifyBackend::Polling(debouncer), rx))
        }
    }

    pub async fn watcher(&self, tx: UnboundedSender<(String, EventKind)>) -> anyhow::Result<()> {
        let (mut watcher, mut rx) = self.async_watcher()?;

        for path in &self.paths {
            let start = std::time::Instant::now();

            let recursive_mode = self.recursive.unwrap_or(true);

            watcher.watch(
                path.clone(),
                if recursive_mode {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                },
            )?;

            if let NotifyBackend::Polling(_) = watcher {
                trace!("watching '{}' took: {:?}", path, start.elapsed());
            }
        }

        while let Some(result) = rx.recv().await {
            match result {
                Ok(events) => {
                    for debounced_event in events {
                        let kind = debounced_event.event.kind;

                        match kind {
                            EventKind::Access(AccessKind::Close(AccessMode::Write))
                            | EventKind::Modify(
                                ModifyKind::Metadata(_) | ModifyKind::Name(RenameMode::Both),
                            )
                            | EventKind::Create(_)
                            | EventKind::Remove(_) => {
                                for path in debounced_event.event.paths {
                                    self.send_event(tx.clone(), Some(&path), kind)?;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(errors) => {
                    for error in errors {
                        error!("failed to process notify event: {error}");
                    }
                }
            }
        }

        Ok(())
    }
}

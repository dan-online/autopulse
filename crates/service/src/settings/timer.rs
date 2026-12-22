use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Timer {
    /// Time to wait before processing
    pub wait: Option<u64>,
}

impl Timer {
    pub fn chain(&self, link: &Self) -> Self {
        Self {
            wait: match (self.wait, link.wait) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            },
        }
    }
}

/// Event timers
///
/// Define timers that apply to only specific events
///
/// Note: Keys are case insensitive
///
/// -rr events:
/// - `Download` - when a download is completed
/// - `Rename` - when a file is renamed
///
/// Lidarr:
/// - `ArtistDelete` - when an artist is deleted
/// - `Retag` - when a track file's tags are written (also sent by Manual Import)
///
/// Radarr:
/// - `MovieDelete` - when a movie is deleted
/// - `MovieFileDelete` - when a movie file is deleted
///
/// Readarr:
/// - `AuthorDelete` - when an author is deleted
/// - `BookDelete` - when a book is deleted
/// - `BookFileDelete` - when a book file is deleted
///
/// Sonarr:
/// - `SeriesDelete` - when a series is deleted
/// - `EpisodeFileDelete` - when an episode file is deleted
///
/// **Note: These timers apply on top of the original timer**
///
/// Example:
/// ```yaml
/// event_timers:
///   download:
///     wait: 10
///   
///   seriesdelete:
///     wait: 5
///
///   EpisodeFileDelete:
///     wait: 2
/// ```
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(from = "HashMap<String, Timer>", into = "HashMap<String, Timer>")]
pub struct EventTimers {
    timers: HashMap<String, Timer>,
}

impl EventTimers {
    pub fn get(&self, event_name: &str) -> Option<&Timer> {
        self.timers.get(event_name.to_lowercase().as_str())
    }
}

impl From<HashMap<String, Timer>> for EventTimers {
    fn from(timers: HashMap<String, Timer>) -> Self {
        Self {
            timers: timers
                .into_iter()
                .map(|(event, timer)| (event.to_lowercase(), timer))
                .collect(),
        }
    }
}

impl From<EventTimers> for HashMap<String, Timer> {
    fn from(event_timers: EventTimers) -> Self {
        event_timers.timers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_timer_chain() {
        let timer1 = Timer { wait: Some(10) };
        let timer2 = Timer { wait: Some(5) };
        let chained_timer = timer1.chain(&timer2);

        assert_eq!(chained_timer.wait, Some(15));
    }

    #[test]
    fn test_timer_chain_none_self() {
        let timer1 = Timer { wait: None };
        let timer2 = Timer { wait: Some(5) };
        let chained = timer1.chain(&timer2);
        assert_eq!(chained.wait, Some(5));
    }

    #[test]
    fn test_timer_chain_none_link() {
        let timer1 = Timer { wait: Some(10) };
        let timer2 = Timer { wait: None };
        let chained = timer1.chain(&timer2);
        assert_eq!(chained.wait, Some(10));
    }

    #[test]
    fn test_timer_chain_both_none() {
        let timer1 = Timer { wait: None };
        let timer2 = Timer { wait: None };
        let chained = timer1.chain(&timer2);
        assert_eq!(chained.wait, None);
    }

    #[test]
    fn test_event_timers_get() {
        let mut event_timers = EventTimers {
            timers: HashMap::new(),
        };

        event_timers
            .timers
            .insert("download".to_string(), Timer { wait: Some(10) });

        assert_eq!(event_timers.get("download").unwrap().wait, Some(10));
        assert!(event_timers.get("unknown").is_none());
    }
}

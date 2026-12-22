use crate::schedule::{TargetSchedule, TargetState};
use crate::settings::Settings;
use autopulse_database::models::{FoundStatus, ProcessStatus, ScanEvent};
use chrono::{NaiveDateTime, TimeDelta};
use serde_json::{json, Value};

fn start() -> NaiveDateTime {
    chrono::DateTime::UNIX_EPOCH.naive_utc()
}

fn at(seconds: i64) -> NaiveDateTime {
    start() + TimeDelta::seconds(seconds)
}

fn event(path: &str, can_process: i64) -> ScanEvent {
    ScanEvent {
        id: path.to_string(),
        event_source: "sonarr".to_string(),
        event_timestamp: start(),
        file_path: path.to_string(),
        file_hash: None,
        process_status: ProcessStatus::Pending.into(),
        found_status: FoundStatus::Found.into(),
        failed_times: 0,
        next_retry_at: None,
        targets_hit: String::new(),
        found_at: None,
        processed_at: None,
        created_at: start(),
        updated_at: start(),
        can_process: at(can_process),
    }
}

fn settings(plex: Value) -> Settings {
    let mut target = json!({"type": "plex", "url": "http://plex", "token": "t"});
    target
        .as_object_mut()
        .unwrap()
        .extend(plex.as_object().unwrap().clone());
    let mut settings = Settings::default();
    settings.opts.check_path = false;
    settings
        .targets
        .insert("plex".to_string(), serde_json::from_value(target).unwrap());
    settings
}

fn batch_ids(settings: &Settings, queued: &[ScanEvent], now: i64) -> Vec<String> {
    TargetSchedule::new(settings, queued, at(now))
        .batch(queued.to_vec())
        .into_iter()
        .map(|ev| ev.id)
        .collect()
}

#[test]
fn timer_starts_after_the_trigger_wait() {
    let settings = settings(json!({"timer": {"wait": 30}}));
    let queued = [event("/tv/a/1.mkv", 60)];

    assert!(batch_ids(&settings, &queued, 89).is_empty());
    assert_eq!(batch_ids(&settings, &queued, 90), ["/tv/a/1.mkv"]);
}

#[test]
fn timer_starts_when_a_checked_file_is_found() {
    let mut settings = settings(json!({"timer": {"wait": 30}}));
    settings.opts.check_path = true;
    let mut late = event("/tv/a/1.mkv", 0);
    late.found_at = Some(at(100));
    let queued = [late];

    assert!(batch_ids(&settings, &queued, 129).is_empty());
    assert_eq!(batch_ids(&settings, &queued, 130), ["/tv/a/1.mkv"]);
}

#[test]
fn debounce_holds_a_folder_until_its_newest_file_settles() {
    let settings = settings(json!({"debounce": {"wait": 60}}));
    let queued = [
        event("/tv/a/1.mkv", 0),
        event("/tv/a/2.mkv", 50),
        event("/tv/b/1.mkv", 0),
    ];

    assert_eq!(batch_ids(&settings, &queued, 60), ["/tv/b/1.mkv"]);
    assert_eq!(
        batch_ids(&settings, &queued, 110),
        ["/tv/a/1.mkv", "/tv/a/2.mkv", "/tv/b/1.mkv"]
    );
}

#[test]
fn debounce_groups_by_the_path_the_target_sees() {
    let settings = settings(json!({
        "debounce": {"wait": 60},
        "rewrite": {"from": "^/(one|two)/", "to": "/tv/"}
    }));
    let queued = [event("/one/a/1.mkv", 0), event("/two/a/2.mkv", 50)];

    assert!(batch_ids(&settings, &queued, 60).is_empty());
    assert_eq!(batch_ids(&settings, &queued, 110).len(), 2);
}

#[test]
fn file_the_target_already_handled_does_not_hold_its_folder() {
    let settings = settings(json!({"debounce": {"wait": 60}}));
    let mut handled = event("/tv/a/2.mkv", 50);
    handled.targets_hit = "plex".to_string();
    let queued = [event("/tv/a/1.mkv", 0), handled];
    let schedule = TargetSchedule::new(&settings, &queued, at(60));

    assert_eq!(
        schedule.state("plex", &settings.targets["plex"], &queued[0]),
        TargetState::Ready
    );
}

#[test]
fn waiting_events_do_not_crowd_out_ready_ones() {
    let settings = settings(json!({"debounce": {"wait": 60}}));
    let mut queued: Vec<ScanEvent> = (0..150)
        .map(|n| event(&format!("/tv/busy/{n}.mkv"), 0))
        .collect();
    queued.push(event("/tv/busy/last.mkv", 50));
    queued.push(event("/tv/quiet/1.mkv", 0));

    assert_eq!(batch_ids(&settings, &queued, 60), ["/tv/quiet/1.mkv"]);
}

#[test]
fn debounced_folder_is_not_split_across_batches() {
    let debounced = settings(json!({"debounce": {"wait": 60}}));
    let queued: Vec<ScanEvent> = (0..150)
        .map(|n| event(&format!("/tv/a/{n}.mkv"), 0))
        .collect();

    assert_eq!(batch_ids(&debounced, &queued, 60).len(), 150);
    assert_eq!(batch_ids(&settings(json!({})), &queued, 60).len(), 100);
}

#[test]
fn folder_brought_in_by_another_target_is_kept_whole() {
    let mut settings = settings(json!({"debounce": {"wait": 60}}));
    settings.targets.insert(
        "merged".to_string(),
        serde_json::from_value(json!({
            "type": "plex", "url": "http://merged", "token": "t",
            "debounce": {"wait": 60},
            "rewrite": {"from": "^/tv/(a|b)/", "to": "/tv/all/"}
        }))
        .unwrap(),
    );
    let mut queued: Vec<ScanEvent> = (0..100)
        .map(|n| {
            let mut ev = event(&format!("/tv/a/{n}.mkv"), 0);
            ev.targets_hit = "merged".to_string();
            ev
        })
        .collect();
    // Joins through plex's /tv/a, and shares merged's /tv/all with the last event.
    queued.push(event("/tv/a/last.mkv", 0));
    queued.push(event("/tv/b/1.mkv", 0));

    assert_eq!(batch_ids(&settings, &queued, 60).len(), 102);
}

#[test]
fn event_without_applicable_targets_is_dispatched() {
    let settings = settings(json!({
        "timer": {"wait": 60},
        "filter": {"include": ["^/movies/"]}
    }));

    assert_eq!(
        batch_ids(&settings, &[event("/tv/a/1.mkv", 0)], 0),
        ["/tv/a/1.mkv"]
    );
}

#[test]
fn retry_backoff_is_respected() {
    let settings = settings(json!({}));
    let mut retrying = event("/tv/a/1.mkv", 0);
    retrying.next_retry_at = Some(at(10));
    let queued = [retrying];

    assert!(batch_ids(&settings, &queued, 9).is_empty());
    assert_eq!(batch_ids(&settings, &queued, 10), ["/tv/a/1.mkv"]);
}

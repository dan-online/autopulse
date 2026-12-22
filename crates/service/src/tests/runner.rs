use crate::manager::PulseManager;
use crate::runner::PulseRunner;
use crate::settings::Settings;
use crate::tests::util::manager_with_settings;
use autopulse_database::{
    diesel::{self, ExpressionMethods, QueryDsl, RunQueryDsl},
    models::{FoundStatus, NewScanEvent, ProcessStatus, ScanEvent},
    schema::scan_events::dsl::{can_process, created_at, next_retry_at, scan_events},
};
use chrono::{NaiveDateTime, TimeDelta};
use serde_json::json;
use tempfile::NamedTempFile;

const LATER_WAIT: TimeDelta = TimeDelta::hours(1);

fn ago(age: TimeDelta) -> NaiveDateTime {
    chrono::Utc::now().naive_utc() - age
}

/// `first` runs at once, logs each call and exits with `first_exit`. `later` waits, then succeeds.
fn settings(calls: &NamedTempFile, first_exit: i32) -> Settings {
    let first = format!(
        "echo call >> '{}'; exit {first_exit}",
        calls.path().display()
    );
    let mut settings = Settings::default();
    settings.opts.check_path = false;
    settings.targets = serde_json::from_value(json!({
        "first": {"type": "command", "raw": first},
        "later": {"type": "command", "raw": "true", "timer": {"wait": LATER_WAIT.num_seconds()}}
    }))
    .unwrap();
    settings
}

fn call_count(calls: &NamedTempFile) -> usize {
    std::fs::read_to_string(calls.path())
        .unwrap()
        .lines()
        .count()
}

async fn queue(manager: &PulseManager, age: TimeDelta) -> ScanEvent {
    manager
        .add_event(&NewScanEvent {
            can_process: ago(age),
            ..Default::default()
        })
        .await
        .unwrap()
}

async fn run(manager: &PulseManager, ev: &ScanEvent) -> Option<ScanEvent> {
    PulseRunner::new(manager).run().await.unwrap();
    manager.get_event(&ev.id).await.unwrap()
}

/// Moves the event's stored times back, as if `LATER_WAIT` had gone by.
async fn pass_later_wait(manager: &PulseManager, ev: &ScanEvent) {
    let ev = ev.clone();
    manager
        .database(move |conn| {
            Ok(diesel::update(scan_events.find(ev.id))
                .set((
                    can_process.eq(ev.can_process - LATER_WAIT),
                    next_retry_at.eq(ev.next_retry_at.map(|at| at - LATER_WAIT)),
                ))
                .execute(conn)?)
        })
        .await
        .unwrap();
}

async fn outlive_cleanup(manager: &PulseManager, ev: &ScanEvent) {
    let event_id = ev.id.clone();
    let expired = ago(TimeDelta::days(
        manager.settings.opts.cleanup_days as i64 + 1,
    ));
    manager
        .database(move |conn| {
            Ok(diesel::update(scan_events.find(event_id))
                .set(created_at.eq(expired))
                .execute(conn)?)
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn waiting_target_leaves_the_event_pending_without_using_a_retry() {
    let calls = NamedTempFile::new().unwrap();
    let manager = manager_with_settings("target-timer", settings(&calls, 0));
    let ev = queue(&manager, TimeDelta::seconds(1)).await;

    let waiting = run(&manager, &ev).await.unwrap();
    assert_eq!(waiting.process_status, ProcessStatus::Pending);
    assert_eq!(waiting.targets_hit, "first");
    assert_eq!(waiting.failed_times, 0);
    assert_eq!(waiting.next_retry_at, None);
    assert_eq!(waiting.processed_at, None);

    pass_later_wait(&manager, &waiting).await;
    let complete = run(&manager, &ev).await.unwrap();
    assert_eq!(complete.process_status, ProcessStatus::Complete);
    assert_eq!(complete.targets_hit, "first,later");
    assert_eq!(call_count(&calls), 1);
}

#[tokio::test]
async fn exhausted_target_rests_until_the_waiting_one_is_due() {
    let calls = NamedTempFile::new().unwrap();
    let mut settings = settings(&calls, 1);
    settings.opts.max_retries = 1;
    let manager = manager_with_settings("target-timer-exhausted", settings);
    let ev = queue(&manager, TimeDelta::seconds(1)).await;

    let resting = run(&manager, &ev).await.unwrap();
    assert_eq!(resting.process_status, ProcessStatus::Retry);
    assert_eq!(resting.next_retry_at, Some(ev.can_process + LATER_WAIT));

    run(&manager, &ev).await;
    assert_eq!(call_count(&calls), 1);

    pass_later_wait(&manager, &resting).await;
    let failed = run(&manager, &ev).await.unwrap();
    assert_eq!(failed.process_status, ProcessStatus::Failed);
    assert_eq!(failed.targets_hit, "later");
    assert_eq!(call_count(&calls), 2);
}

#[tokio::test]
async fn backoff_does_not_hold_up_a_target_that_comes_due_during_it() {
    let calls = NamedTempFile::new().unwrap();
    let manager = manager_with_settings("target-timer-backoff", settings(&calls, 1));
    // `later` is due in 2 seconds, inside the first 4 second backoff.
    let ev = queue(&manager, LATER_WAIT - TimeDelta::seconds(2)).await;

    let retrying = run(&manager, &ev).await.unwrap();
    assert_eq!(retrying.process_status, ProcessStatus::Retry);
    assert_eq!(retrying.next_retry_at, Some(ev.can_process + LATER_WAIT));
}

#[tokio::test]
async fn cleanup_keeps_waiting_events_but_not_finished_ones() {
    let calls = NamedTempFile::new().unwrap();
    let manager = manager_with_settings("cleanup-waiting", settings(&calls, 0));
    let ev = queue(&manager, TimeDelta::seconds(1)).await;
    assert_eq!(ev.found_status, FoundStatus::NotFound);
    outlive_cleanup(&manager, &ev).await;

    let waiting = run(&manager, &ev).await.expect("a waiting event is kept");

    pass_later_wait(&manager, &waiting).await;
    assert_eq!(run(&manager, &ev).await, None);
}

#[tokio::test]
async fn cleanup_removes_files_that_never_appeared() {
    let calls = NamedTempFile::new().unwrap();
    let mut settings = settings(&calls, 0);
    settings.opts.check_path = true;
    let manager = manager_with_settings("cleanup-missing", settings);
    let ev = queue(&manager, TimeDelta::seconds(1)).await;
    outlive_cleanup(&manager, &ev).await;

    assert_eq!(run(&manager, &ev).await, None);
}

use crate::manager::PulseManager;
use crate::runner::PulseRunner;
use crate::settings::Settings;
use crate::tests::util::manager_with_settings;
use autopulse_database::{
    diesel::{self, ExpressionMethods, QueryDsl, RunQueryDsl},
    models::{NewScanEvent, ScanEvent},
    schema::scan_events::dsl::{can_process, next_retry_at, scan_events},
};
use chrono::{NaiveDateTime, TimeDelta};
use serde_json::json;

fn ago(seconds: i64) -> NaiveDateTime {
    chrono::Utc::now().naive_utc() - TimeDelta::seconds(seconds)
}

/// One target that runs `first_command` at once, and one that succeeds after an hour.
fn manager(scope: &str, first_command: &str) -> PulseManager {
    let mut settings = Settings::default();
    settings.opts.check_path = false;
    settings.opts.max_retries = 1;
    settings.targets = serde_json::from_value(json!({
        "first": {"type": "command", "raw": first_command},
        "later": {"type": "command", "raw": "true", "timer": {"wait": 3600}}
    }))
    .unwrap();
    manager_with_settings(scope, settings)
}

async fn queue(manager: &PulseManager) -> ScanEvent {
    manager
        .add_event(&NewScanEvent {
            can_process: ago(1),
            ..Default::default()
        })
        .await
        .unwrap()
}

async fn run(manager: &PulseManager, ev: &ScanEvent) -> ScanEvent {
    PulseRunner::new(manager).run().await.unwrap();
    manager.get_event(&ev.id).await.unwrap().unwrap()
}

async fn pass_an_hour(manager: &PulseManager, ev: &ScanEvent) {
    let event_id = ev.id.clone();
    manager
        .database(move |conn| {
            Ok(diesel::update(scan_events.find(event_id))
                .set((
                    can_process.eq(ago(3601)),
                    next_retry_at.eq(None::<NaiveDateTime>),
                ))
                .execute(conn)?)
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn waiting_target_leaves_the_event_pending_without_using_a_retry() {
    let manager = manager("target-timer", "true");
    let ev = queue(&manager).await;

    let waiting = run(&manager, &ev).await;
    assert_eq!(waiting.process_status, "pending");
    assert_eq!(waiting.targets_hit, "first");
    assert_eq!(waiting.failed_times, 0);
    assert_eq!(waiting.processed_at, None);

    pass_an_hour(&manager, &ev).await;
    let complete = run(&manager, &ev).await;
    assert_eq!(complete.process_status, "complete");
    assert_eq!(complete.targets_hit, "first,later");
}

#[tokio::test]
async fn exhausted_target_does_not_cancel_a_waiting_one() {
    let manager = manager("target-timer-failure", "false");
    let ev = queue(&manager).await;

    let retrying = run(&manager, &ev).await;
    assert_eq!(retrying.process_status, "retry");
    assert_eq!(retrying.targets_hit, "");

    pass_an_hour(&manager, &ev).await;
    let failed = run(&manager, &ev).await;
    assert_eq!(failed.process_status, "failed");
    assert_eq!(failed.targets_hit, "later");
}

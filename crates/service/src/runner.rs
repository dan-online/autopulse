use crate::manager::PulseManager;
use crate::schedule::{TargetSchedule, TargetState};
use crate::settings::targets::TargetProcess;
use crate::settings::webhooks::EventType;
use autopulse_database::{
    diesel::{
        self, BoolExpressionMethods, ExpressionMethods, IntoSql, QueryDsl, RunQueryDsl,
        SelectableHelper,
    },
    models::{FoundStatus, ProcessStatus, ScanEvent},
    schema::scan_events::{
        can_process, created_at, dsl::scan_events, found_status, process_status,
    },
};
use autopulse_utils::sha256checksum;
use autopulse_utils::sify;
use std::path::PathBuf;
use std::slice;
use tracing::{debug, error, info, info_span, warn, Instrument};

/// Looks for the event's file, and compares its hash when the event came with one.
fn check_file(ev: &ScanEvent) -> anyhow::Result<FoundStatus> {
    let file_path = PathBuf::from(&ev.file_path);

    if !file_path.exists() {
        return Ok(FoundStatus::NotFound);
    }

    match &ev.file_hash {
        Some(hash) if *hash != sha256checksum(&file_path)? => Ok(FoundStatus::HashMismatch),
        _ => Ok(FoundStatus::Found),
    }
}

pub(super) struct PulseRunner<'a> {
    manager: &'a PulseManager,
    anchors_available: bool,
}

impl<'a> PulseRunner<'a> {
    pub fn new(manager: &'a PulseManager) -> Self {
        Self {
            manager,
            anchors_available: true,
        }
    }

    /// Tells the webhooks and the live event stream about one event.
    async fn announce(&self, kind: EventType, ev: &ScanEvent) {
        self.manager
            .webhooks
            .add_event(
                kind.clone(),
                Some(ev.event_source.clone()),
                slice::from_ref(&ev.file_path),
            )
            .await;
        self.manager.publish(kind, ev);
    }

    async fn update_found_status(&self) -> anyhow::Result<()> {
        if !self.manager.settings.opts.check_path {
            return Ok(());
        }

        let mut found_files = vec![];
        let mut mismatched_files = vec![];

        let evs = self
            .manager
            .database(|conn| {
                Ok(scan_events
                    .filter(found_status.ne(FoundStatus::Found))
                    .filter(process_status.eq(ProcessStatus::Pending))
                    .select(ScanEvent::as_select())
                    .load(conn)?)
            })
            .await?;

        for ev in evs {
            let checked = ev.clone();
            let status = tokio::task::spawn_blocking(move || check_file(&checked))
                .await
                .map_err(|e| anyhow::anyhow!("file check task failed: {e}"))??;

            // Only a transition is written: every poll sees the same missing or mismatched
            // files, and must not clobber `found_at` or churn `updated_at` (and UI ordering).
            if status == FoundStatus::NotFound || status == ev.found_status {
                continue;
            }

            let at = chrono::Utc::now().naive_utc();
            let Some(saved) = self
                .manager
                .database(move |conn| conn.update_found(&ev, status, at))
                .await?
            else {
                continue;
            };

            if status == FoundStatus::Found {
                self.announce(EventType::Found, &saved).await;
                found_files.push(saved);
            } else {
                self.announce(EventType::HashMismatch, &saved).await;
                mismatched_files.push(saved);
            }
        }

        if !found_files.is_empty() {
            info!("found {} new file{}", found_files.len(), sify(&found_files));

            for ev in &found_files {
                debug!("file '{}' found from '{}'", ev.file_path, ev.event_source);
            }
        }

        if !mismatched_files.is_empty() {
            warn!(
                "found {} mismatched file{}",
                mismatched_files.len(),
                sify(&mismatched_files)
            );

            for ev in &mismatched_files {
                debug!(
                    "file '{}' hash mismatch from '{}'",
                    ev.file_path, ev.event_source
                );
            }
        }

        Ok(())
    }

    pub async fn update_process_status(&self) -> anyhow::Result<()> {
        let check_path = self.manager.settings.opts.check_path;
        let queued = self
            .manager
            .database(move |conn| {
                let base_query = scan_events
                    .order(can_process.asc())
                    .filter(process_status.eq_any(ProcessStatus::QUEUED));

                let evs = if check_path {
                    base_query
                        .filter(found_status.eq(FoundStatus::Found))
                        .select(ScanEvent::as_select())
                        .load(conn)?
                } else {
                    base_query.select(ScanEvent::as_select()).load(conn)?
                };
                Ok(evs)
            })
            .await?;

        let schedule = TargetSchedule::new(
            &self.manager.settings,
            &queued,
            chrono::Utc::now().naive_utc(),
        );
        let mut evs = schedule.batch(queued);

        if evs.is_empty() {
            return Ok(());
        }

        let saved = self.process_events(&mut evs, &schedule).await?;

        for status in [
            ProcessStatus::Complete,
            ProcessStatus::Retry,
            ProcessStatus::Failed,
        ] {
            let evs: Vec<_> = saved
                .iter()
                .filter(|ev| ev.process_status == status)
                .collect();

            if evs.is_empty() {
                continue;
            }

            let (count, s) = (evs.len(), sify(&evs));
            let kind = match status {
                ProcessStatus::Complete => {
                    info!("sent {count} file{s} to targets");
                    EventType::Processed
                }
                ProcessStatus::Retry => {
                    warn!("retrying {count} file{s}");
                    EventType::Retrying
                }
                ProcessStatus::Failed => {
                    error!("failed to send {count} file{s} to targets");
                    EventType::Failed
                }
                // Some targets are done and the rest are still waiting.
                ProcessStatus::Pending => continue,
            };

            for ev in evs {
                debug!(
                    "{} file '{}' from '{}'",
                    kind.key(),
                    ev.file_path,
                    ev.event_source
                );
                self.announce(kind.clone(), ev).await;
            }
        }

        Ok(())
    }

    /// Sends the events to their ready targets, and returns them as saved afterwards.
    async fn process_events(
        &self,
        evs: &mut [ScanEvent],
        schedule: &TargetSchedule<'_>,
    ) -> anyhow::Result<Vec<ScanEvent>> {
        let previous = evs.to_vec();
        let mut failed_ids = vec![];

        for (name, target) in &self.manager.settings.targets {
            let evs = evs
                .iter_mut()
                .filter(|x| schedule.state(name, target, x) == TargetState::Ready)
                .collect::<Vec<&mut ScanEvent>>();

            if evs.is_empty() {
                continue;
            }

            let res = target
                .process(
                    // TODO: Somehow clean this up
                    evs.iter()
                        .map(|x| &**x)
                        .collect::<Vec<&ScanEvent>>()
                        .as_slice(),
                )
                .instrument(info_span!("process ", target = name))
                .await;

            match res {
                Ok(s) => {
                    for ev in evs {
                        if s.contains(&ev.id) {
                            ev.add_target_hit(name);
                        } else {
                            failed_ids.push(ev.id.clone());
                        }
                    }
                }
                Err(e) => {
                    failed_ids.extend(evs.iter().map(|x| x.id.clone()));

                    error!("failed to process target '{}': {:?}", name, e);
                }
            }
        }

        let mut saved = vec![];

        for (ev, previous) in evs.iter_mut().zip(previous) {
            ev.updated_at = chrono::Utc::now().naive_utc();
            let waiting_until = schedule.waiting_until(ev);

            if failed_ids.contains(&ev.id) {
                ev.failed_times += 1;

                ev.next_retry_at = if ev.failed_times >= self.manager.settings.opts.max_retries {
                    // Failing the event now would cancel its waiting targets, so sleep until
                    // one is due. The exhausted target gets one more attempt alongside it.
                    waiting_until
                } else {
                    let backoff = chrono::Utc::now().naive_utc()
                        + chrono::Duration::seconds(2_i64.pow(ev.failed_times as u32 + 1));

                    // The backoff must not hold up a target that comes due during it.
                    Some(waiting_until.map_or(backoff, |due| due.min(backoff)))
                };
                ev.process_status = if ev.next_retry_at.is_some() {
                    ProcessStatus::Retry
                } else {
                    ProcessStatus::Failed
                };
            } else if waiting_until.is_some() {
                ev.process_status = ProcessStatus::Pending;
                ev.next_retry_at = None;
            } else {
                ev.process_status = ProcessStatus::Complete;
                ev.next_retry_at = None;
                ev.processed_at = Some(chrono::Utc::now().naive_utc());
            }
            let updated = ev.clone();
            saved.extend(
                self.manager
                    .database(move |conn| conn.update_process(&previous, &updated))
                    .await?,
            );
        }

        Ok(saved)
    }

    async fn cleanup(&self) -> anyhow::Result<()> {
        let time_before_cleanup = chrono::Utc::now().naive_utc()
            - chrono::Duration::days(self.manager.settings.opts.cleanup_days as i64);
        let check_path = self.manager.settings.opts.check_path;

        self.manager
            .database(move |conn| {
                let delete_old_events = diesel::delete(
                    scan_events
                        .filter(
                            (found_status.eq(FoundStatus::NotFound))
                                // Without path checks, a queued event is waiting for a
                                // target, not for its file.
                                .and(
                                    process_status
                                        .ne_all(ProcessStatus::QUEUED)
                                        .or(check_path.into_sql::<diesel::sql_types::Bool>()),
                                )
                                .or(process_status.eq(ProcessStatus::Failed)),
                        )
                        .filter(created_at.lt(time_before_cleanup)),
                );

                if let Err(e) = delete_old_events.execute(conn) {
                    error!("failed to delete old events: {:?}", e);
                }

                Ok(())
            })
            .await
    }

    pub async fn run(&mut self) -> anyhow::Result<()> {
        let set_anchors_available = self
            .manager
            .settings
            .anchors
            .iter()
            .all(|anchor| anchor.exists());

        if set_anchors_available != self.anchors_available {
            if set_anchors_available {
                info!("anchors are available again, continuing");
            } else {
                warn!("anchors are not available, pausing");
            }
            self.anchors_available = set_anchors_available;
        }

        if !self.anchors_available {
            return Ok(());
        }

        self.update_found_status().await?;
        self.update_process_status().await?;
        self.cleanup().await?;

        Ok(())
    }
}

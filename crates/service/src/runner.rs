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
use tracing::{debug, error, info, info_span, warn, Instrument};

enum FileCheckResult {
    NotFound,
    Found,
    HashMatch,
    HashMismatch,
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

    async fn update_found_status(&self) -> anyhow::Result<()> {
        if !self.manager.settings.opts.check_path {
            return Ok(());
        }

        let mut found_files: Vec<(String, String)> = vec![];
        let mut mismatched_files: Vec<(String, String)> = vec![];

        let evs = self
            .manager
            .database(|conn| {
                Ok(scan_events
                    .filter(found_status.ne::<String>(FoundStatus::Found.into()))
                    .filter(process_status.eq::<String>(ProcessStatus::Pending.into()))
                    .select(ScanEvent::as_select())
                    .load(conn)?)
            })
            .await?;

        for ev in evs {
            let file_path = PathBuf::from(&ev.file_path);

            let expected_hash = ev.file_hash.clone();
            let result: FileCheckResult =
                tokio::task::spawn_blocking(move || -> anyhow::Result<FileCheckResult> {
                    if !file_path.exists() {
                        return Ok(FileCheckResult::NotFound);
                    }
                    match expected_hash {
                        Some(hash) => {
                            let file_hash = sha256checksum(&file_path)?;
                            if hash == file_hash {
                                Ok(FileCheckResult::HashMatch)
                            } else {
                                Ok(FileCheckResult::HashMismatch)
                            }
                        }
                        None => Ok(FileCheckResult::Found),
                    }
                })
                .await
                .map_err(|e| anyhow::anyhow!("file check task failed: {e}"))??;

            let (status, bus_kind) = match result {
                FileCheckResult::NotFound => {
                    // Nothing transitioned; skip the write so we don't
                    // churn `updated_at` (and UI ordering) every poll.
                    continue;
                }
                FileCheckResult::Found | FileCheckResult::HashMatch => {
                    // The outer query filters out rows already in Found,
                    // so reaching this arm is always a real transition.
                    (FoundStatus::Found, EventType::Found)
                }
                FileCheckResult::HashMismatch => {
                    // Only persist on the *first* time we see a mismatch.
                    // Re-polls of an already-mismatched row must not
                    // clobber the original `found_at` or churn the row.
                    if ev.found_status == FoundStatus::HashMismatch.to_string() {
                        continue;
                    }
                    (FoundStatus::HashMismatch, EventType::HashMismatch)
                }
            };

            let status = status.to_string();
            let at = chrono::Utc::now().naive_utc();
            let Some(saved) = self
                .manager
                .database(move |conn| conn.update_found(&ev, &status, at))
                .await?
            else {
                continue;
            };
            match bus_kind {
                EventType::Found => {
                    found_files.push((saved.file_path.clone(), saved.event_source.clone()))
                }
                EventType::HashMismatch => {
                    mismatched_files.push((saved.file_path.clone(), saved.event_source.clone()))
                }
                _ => unreachable!(),
            }
            self.manager.publish(bus_kind, &saved);
        }

        if !found_files.is_empty() {
            info!("found {} new file{}", found_files.len(), sify(&found_files));

            for (file, trigger) in found_files {
                debug!("file '{file}' found from '{trigger}'");

                self.manager
                    .webhooks
                    .add_event(EventType::Found, Some(trigger), &[file])
                    .await;
            }
        }

        if !mismatched_files.is_empty() {
            warn!(
                "found {} mismatched file{}",
                mismatched_files.len(),
                sify(&mismatched_files)
            );

            for (file, trigger) in &mismatched_files {
                debug!("file '{file}' hash mismatch from '{trigger}'");

                self.manager
                    .webhooks
                    .add_event(
                        EventType::HashMismatch,
                        Some(trigger.clone()),
                        std::slice::from_ref(file),
                    )
                    .await;
            }
        }

        Ok(())
    }

    pub async fn update_process_status(&self) -> anyhow::Result<()> {
        let check_path = self.manager.settings.opts.check_path;
        let queued = self
            .manager
            .database(move |conn| {
                let base_query =
                    scan_events
                        .order(can_process.asc())
                        .filter(process_status.eq_any([
                            String::from(ProcessStatus::Pending),
                            String::from(ProcessStatus::Retry),
                        ]));

                let evs = if check_path {
                    base_query
                        .filter(found_status.eq::<String>(FoundStatus::Found.into()))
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

        let (processed, retrying, failed) = self.process_events(&mut evs, &schedule).await?;

        if !processed.is_empty() {
            info!(
                "sent {} file{} to targets",
                processed.len(),
                sify(&processed)
            );

            for ev in &processed {
                debug!(
                    "processed file '{}' from '{}'",
                    ev.file_path, ev.event_source
                );

                self.manager
                    .webhooks
                    .add_event(
                        EventType::Processed,
                        Some(ev.event_source.clone()),
                        std::slice::from_ref(&ev.file_path),
                    )
                    .await;
                self.manager.publish(EventType::Processed, ev);
            }
        }

        if !retrying.is_empty() {
            warn!("retrying {} file{}", retrying.len(), sify(&retrying));

            for ev in &retrying {
                debug!(
                    "retrying file '{}' from '{}'",
                    ev.file_path, ev.event_source
                );

                self.manager
                    .webhooks
                    .add_event(
                        EventType::Retrying,
                        Some(ev.event_source.clone()),
                        std::slice::from_ref(&ev.file_path),
                    )
                    .await;
                self.manager.publish(EventType::Retrying, ev);
            }
        }

        if !failed.is_empty() {
            error!(
                "failed to send {} file{} to targets",
                failed.len(),
                sify(&failed)
            );

            for ev in &failed {
                debug!("failed file '{}' from '{}'", ev.file_path, ev.event_source);

                self.manager
                    .webhooks
                    .add_event(
                        EventType::Failed,
                        Some(ev.event_source.clone()),
                        std::slice::from_ref(&ev.file_path),
                    )
                    .await;
                self.manager.publish(EventType::Failed, ev);
            }
        }

        Ok(())
    }

    async fn process_events(
        &self,
        evs: &mut [ScanEvent],
        schedule: &TargetSchedule<'_>,
    ) -> anyhow::Result<(Vec<ScanEvent>, Vec<ScanEvent>, Vec<ScanEvent>)> {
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

        let mut succeeded = vec![];
        let mut retrying = vec![];
        let mut failed = vec![];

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
                    ProcessStatus::Retry.into()
                } else {
                    ProcessStatus::Failed.into()
                };
            } else if waiting_until.is_some() {
                ev.process_status = ProcessStatus::Pending.into();
                ev.next_retry_at = None;
            } else {
                ev.process_status = ProcessStatus::Complete.into();
                ev.next_retry_at = None;
                ev.processed_at = Some(chrono::Utc::now().naive_utc());
            }
            let updated = ev.clone();
            let Some(saved) = self
                .manager
                .database(move |conn| conn.update_process(&previous, &updated))
                .await?
            else {
                continue;
            };
            match saved.process_status.as_str() {
                "complete" => succeeded.push(saved),
                "retry" => retrying.push(saved),
                "failed" => failed.push(saved),
                // Some targets are done and the rest are still waiting.
                "pending" => {}
                _ => unreachable!(),
            }
        }

        Ok((succeeded, retrying, failed))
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
                            (found_status.eq::<String>(FoundStatus::NotFound.into()))
                                // Without path checks, a queued event is waiting for a
                                // target, not for its file.
                                .and(
                                    process_status
                                        .ne_all([
                                            String::from(ProcessStatus::Pending),
                                            String::from(ProcessStatus::Retry),
                                        ])
                                        .or(check_path.into_sql::<diesel::sql_types::Bool>()),
                                )
                                .or(process_status.eq::<String>(ProcessStatus::Failed.into())),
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

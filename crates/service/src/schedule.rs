use crate::settings::{targets::Target, timer::Timer, Settings};
use autopulse_database::models::ScanEvent;
use chrono::{NaiveDateTime, TimeDelta};
use std::collections::{HashMap, HashSet};

/// Events taken per pass, so results are saved regularly during a large backlog.
/// Carried over from the runner's original query limit; no measurement is recorded for it.
/// A debounced folder may exceed it, because splitting one would scan it twice.
const BATCH_SIZE: usize = 100;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum TargetState {
    /// Already hit, excluded by the trigger, or filtered out by the target.
    NotApplicable,
    Waiting,
    Ready,
}

#[derive(Hash, PartialEq, Eq)]
struct TargetFolder<'a> {
    target: &'a str,
    folder: String,
}

/// Decides which targets may process which queued events at one moment.
///
/// Every deadline derives from stored event times, so waits survive a restart.
pub(super) struct TargetSchedule<'a> {
    settings: &'a Settings,
    now: NaiveDateTime,
    latest_admission: HashMap<TargetFolder<'a>, NaiveDateTime>,
}

impl<'a> TargetSchedule<'a> {
    /// `queued` must include events that are not due yet: they keep their folder waiting.
    pub fn new(settings: &'a Settings, queued: &[ScanEvent], now: NaiveDateTime) -> Self {
        let mut schedule = Self {
            settings,
            now,
            latest_admission: HashMap::new(),
        };

        for (name, target) in &settings.targets {
            for ev in queued {
                if !schedule.applies(name, target, ev) {
                    continue;
                }
                if let Some(folder) = debounced_folder(name, target, ev) {
                    let admitted_at = schedule.admitted_at(ev);
                    schedule
                        .latest_admission
                        .entry(folder)
                        .and_modify(|latest| *latest = admitted_at.max(*latest))
                        .or_insert(admitted_at);
                }
            }
        }

        schedule
    }

    pub fn state(&self, name: &'a str, target: &Target, ev: &ScanEvent) -> TargetState {
        if !self.applies(name, target, ev) {
            TargetState::NotApplicable
        } else if self.ready_at(name, target, ev) <= self.now {
            TargetState::Ready
        } else {
            TargetState::Waiting
        }
    }

    /// When the first of the event's waiting targets is due, or `None` if none are waiting.
    pub fn waiting_until(&self, ev: &ScanEvent) -> Option<NaiveDateTime> {
        self.settings
            .targets
            .iter()
            .filter(|(name, target)| self.state(name, target, ev) == TargetState::Waiting)
            .map(|(name, target)| self.ready_at(name, target, ev))
            .min()
    }

    /// Picks the events to process now, keeping the ready events of a debounced folder together.
    pub fn batch(&self, queued: Vec<ScanEvent>) -> Vec<ScanEvent> {
        let mut batch: Vec<ScanEvent> = queued
            .into_iter()
            .filter(|ev| self.is_dispatchable(ev))
            .collect();
        let mut rest = batch.split_off(batch.len().min(BATCH_SIZE));
        let mut folders: HashSet<TargetFolder> =
            batch.iter().flat_map(|ev| self.ready_folders(ev)).collect();

        // An event added for one target's folder can bring in another target's folder, so
        // repeat until every folder is whole.
        loop {
            let (joining, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|ev| {
                self.ready_folders(ev)
                    .iter()
                    .any(|folder| folders.contains(folder))
            });
            if joining.is_empty() {
                return batch;
            }
            folders.extend(joining.iter().flat_map(|ev| self.ready_folders(ev)));
            batch.extend(joining);
            rest = others;
        }
    }

    fn is_dispatchable(&self, ev: &ScanEvent) -> bool {
        self.admitted_at(ev) <= self.now
            && ev.next_retry_at.is_none_or(|at| at <= self.now)
            // An event with no applicable targets still has to be completed.
            && (self.has_ready_target(ev) || self.waiting_until(ev).is_none())
    }

    fn has_ready_target(&self, ev: &ScanEvent) -> bool {
        self.settings
            .targets
            .iter()
            .any(|(name, target)| self.state(name, target, ev) == TargetState::Ready)
    }

    fn ready_at(&self, name: &'a str, target: &Target, ev: &ScanEvent) -> NaiveDateTime {
        let start = match debounced_folder(name, target, ev) {
            Some(folder) => self.latest_admission[&folder],
            None => self.admitted_at(ev),
        };
        start + wait(target.options().timer.as_ref()).max(wait(target.debounce()))
    }

    fn ready_folders(&self, ev: &ScanEvent) -> Vec<TargetFolder<'a>> {
        self.settings
            .targets
            .iter()
            .filter(|(name, target)| self.state(name, target, ev) == TargetState::Ready)
            .filter_map(|(name, target)| debounced_folder(name, target, ev))
            .collect()
    }

    fn applies(&self, name: &str, target: &Target, ev: &ScanEvent) -> bool {
        !ev.get_targets_hit().iter().any(|hit| hit == name)
            && self
                .settings
                .triggers
                .get(&ev.event_source)
                .is_none_or(|trigger| !trigger.excludes().iter().any(|target| target == name))
            && target.should_process_event(ev)
    }

    fn admitted_at(&self, ev: &ScanEvent) -> NaiveDateTime {
        match ev.found_at {
            Some(found_at) if self.settings.opts.check_path => ev.can_process.max(found_at),
            _ => ev.can_process,
        }
    }
}

fn wait(timer: Option<&Timer>) -> TimeDelta {
    TimeDelta::seconds(timer.and_then(|timer| timer.wait).unwrap_or(0) as i64)
}

fn debounced_folder<'a>(
    name: &'a str,
    target: &Target,
    ev: &ScanEvent,
) -> Option<TargetFolder<'a>> {
    (wait(target.debounce()) > TimeDelta::zero()).then(|| TargetFolder {
        target: name,
        folder: target.folder(ev),
    })
}

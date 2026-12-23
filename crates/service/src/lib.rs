/// The order events are listed in
pub mod event_sort;
#[doc(hidden)]
pub mod manager;
#[doc(hidden)]
pub mod runner;
mod schedule;

/// Settings for the service
pub mod settings;

#[cfg(test)]
mod tests {
    mod database;
    mod manager_add_event;
    #[cfg(feature = "sqlite")]
    mod runner;
    mod schedule;
    mod targets;
    mod triggers;
    #[cfg(feature = "sqlite")]
    pub mod util;
}

use autopulse_utils::{generate_uuid, Rewrite};
use chrono::NaiveDateTime;
use diesel::{
    backend::Backend,
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    prelude::*,
    serialize::{self, Output, ToSql},
    sql_types::Text,
};
use serde::{Deserialize, Serialize};

/// Declares a status enum that the database and the API both write as the given names.
macro_rules! text_status {
    (
        $(#[$meta:meta])*
        pub enum $status:ident { $($variant:ident => $name:literal),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(
            Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, AsExpression, FromSqlRow,
        )]
        #[diesel(sql_type = Text)]
        pub enum $status {
            $(#[serde(rename = $name)] $variant),+
        }

        impl $status {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }
        }

        impl<DB: Backend> ToSql<Text, DB> for $status
        where
            str: ToSql<Text, DB>,
        {
            fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, DB>) -> serialize::Result {
                self.as_str().to_sql(out)
            }
        }

        impl<DB: Backend> FromSql<Text, DB> for $status
        where
            String: FromSql<Text, DB>,
        {
            fn from_sql(bytes: DB::RawValue<'_>) -> deserialize::Result<Self> {
                match String::from_sql(bytes)?.as_str() {
                    $($name => Ok(Self::$variant),)+
                    unknown => {
                        Err(format!("unknown {} '{unknown}'", stringify!($status)).into())
                    }
                }
            }
        }
    };
}

text_status! {
    /// The status of a scan event being processed by [Targets](/autopulse_service/settings/targets/index.html).
    pub enum ProcessStatus {
        Pending => "pending",
        Complete => "complete",
        Retry => "retry",
        Failed => "failed",
    }
}

impl ProcessStatus {
    /// Events that still have targets to reach.
    pub const QUEUED: [Self; 2] = [Self::Pending, Self::Retry];
}

text_status! {
    /// Whether a file was found or not.
    ///
    /// Note: only used if [`opts.check_path`](/autopulse_service/settings/opts/struct.Opts.html#structfield.check_path) is set.
    pub enum FoundStatus {
        Found => "found",
        NotFound => "not_found",
        HashMismatch => "hash_mismatch",
    }
}

/// Represents a scan event.
///
/// A scan event is created when a file is added by [Triggers](/autopulse_service/settings/triggers/index.html).
#[derive(Queryable, Selectable, Serialize, Clone, Debug, Identifiable, Hash, Eq, PartialEq)]
#[diesel(table_name = crate::schema::scan_events)]
#[cfg_attr(feature = "postgres", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "sqlite", diesel(check_for_backend(diesel::sqlite::Sqlite)))]
pub struct ScanEvent {
    /// The [uuid](autopulse_utils::generate_uuid) of the scan event.
    pub id: String,

    /// The name of the Trigger that created the scan event.
    pub event_source: String,
    /// The time the scan event was created.
    pub event_timestamp: NaiveDateTime,

    /// The rewritten path of the file.
    pub file_path: String,
    /// Optional hash of the file.
    pub file_hash: Option<String>,
    /// The status of the scan event being processed.
    pub process_status: ProcessStatus,
    /// The status of the file being found.
    pub found_status: FoundStatus,

    /// The number of times the scan event has failed. Used for retries and is limited to [`opts.max_retries`](/autopulse_service/settings/opts/struct.Opts.html#structfield.max_retries).
    pub failed_times: i32,
    /// The time the scan event will be retried.
    pub next_retry_at: Option<chrono::NaiveDateTime>,

    /// The targets that have been hit by the scan event delimited by a comma.
    pub targets_hit: String,

    /// The time the file was found.
    pub found_at: Option<chrono::NaiveDateTime>,
    /// The time the scan event was processed.
    pub processed_at: Option<chrono::NaiveDateTime>,

    /// The time the scan event was created.
    pub created_at: NaiveDateTime,
    /// The time the scan event was updated.
    pub updated_at: NaiveDateTime,

    /// The time the scan event can be processed.
    pub can_process: NaiveDateTime,
}

impl ScanEvent {
    pub fn get_targets_hit(&self) -> Vec<String> {
        self.targets_hit
            .split(',')
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    pub fn add_target_hit(&mut self, target: &str) {
        let mut targets = self.get_targets_hit();
        targets.push(target.to_string());
        targets.sort();
        targets.dedup();
        self.targets_hit = targets.join(",");
    }

    pub fn get_path(&self, rewrite: &Option<Rewrite>) -> String {
        rewrite.as_ref().map_or_else(
            || self.file_path.clone(),
            |rewrite| rewrite.rewrite_path(self.file_path.clone()),
        )
    }
}

#[derive(Clone, Insertable)]
#[diesel(table_name = crate::schema::scan_events)]
#[doc(hidden)]
pub struct NewScanEvent {
    pub id: String,
    pub event_source: String,

    pub file_path: String,
    pub file_hash: Option<String>,

    pub found_status: FoundStatus,
    pub can_process: NaiveDateTime,
}

impl Default for NewScanEvent {
    fn default() -> Self {
        Self {
            id: generate_uuid(),
            event_source: "unknown".to_string(),
            file_path: "unknown".to_string(),
            file_hash: None,
            found_status: FoundStatus::NotFound,
            can_process: chrono::Utc::now().naive_utc(),
        }
    }
}

/// Key/value store; currently holds only the UI session-signing key.
#[derive(Queryable, Selectable, Insertable, Clone, Debug)]
#[cfg_attr(feature = "postgres", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "sqlite", diesel(check_for_backend(diesel::sqlite::Sqlite)))]
#[diesel(table_name = crate::schema::app_state)]
pub struct AppState {
    pub key: String,
    pub value: Vec<u8>,
    pub updated_at: NaiveDateTime,
}

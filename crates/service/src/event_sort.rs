use serde::{
    de::{value::Error, IntoDeserializer},
    Deserialize,
};

/// A column that events can be sorted by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    Id,
    FilePath,
    ProcessStatus,
    EventSource,
    CreatedAt,
    UpdatedAt,
}

/// The order events are listed in, newest first by default.
///
/// Written as a column name for descending order, or with a leading `-` for
/// ascending order: `created_at`, `-file_path`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct EventSort {
    pub column: SortColumn,
    pub ascending: bool,
}

impl Default for EventSort {
    fn default() -> Self {
        Self {
            column: SortColumn::CreatedAt,
            ascending: false,
        }
    }
}

impl TryFrom<String> for EventSort {
    type Error = Error;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let (name, ascending) = match text.strip_prefix('-') {
            Some(name) => (name, true),
            None => (text.as_str(), false),
        };

        Ok(Self {
            column: SortColumn::deserialize(name.into_deserializer())?,
            ascending,
        })
    }
}

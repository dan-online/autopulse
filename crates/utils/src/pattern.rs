use regex::Regex;
use serde::{Deserialize, Serialize};

/// A regex from the config, compiled once when the config loads.
///
/// An invalid regex fails the load. Serializing gives back the configured text.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Pattern(Regex);

impl Pattern {
    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text)
    }

    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        self.0.replace_all(text, replacement).into_owned()
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<String> for Pattern {
    type Error = anyhow::Error;

    fn try_from(source: String) -> Result<Self, Self::Error> {
        Regex::new(&source)
            .map(Self)
            .map_err(|e| anyhow::anyhow!("invalid regex `{source}`: {e}"))
    }
}

impl From<Pattern> for String {
    fn from(pattern: Pattern) -> Self {
        pattern.as_str().to_string()
    }
}

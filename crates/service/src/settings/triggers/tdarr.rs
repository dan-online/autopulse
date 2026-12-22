use crate::settings::options::TriggerOptions;
use crate::settings::triggers::{ScanPath, TriggerRequest};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Tdarr {
    #[serde(flatten)]
    pub options: TriggerOptions,
}

/// JSON body: `path` (new file), `original_path` (replaced original, queued without
/// an existence check unless equal to `path`), `dir`. Values are preserved exactly;
/// blank or whitespace-only values are ignored. At least one path is required.
#[derive(Deserialize, Clone)]
pub struct TdarrRequest {
    pub path: Option<String>,
    pub original_path: Option<String>,
    pub dir: Option<String>,
}

impl TriggerRequest for TdarrRequest {
    fn from_json(json: serde_json::Value) -> anyhow::Result<Self> {
        let request: Self = serde_json::from_value(json)?;
        anyhow::ensure!(!request.paths().is_empty(), "Tdarr request has no paths");
        Ok(request)
    }

    fn paths(&self) -> Vec<ScanPath> {
        // Tdarr renders missing template variables as "", so blank values count as absent.
        let present =
            |value: &Option<String>| value.clone().filter(|value| !value.trim().is_empty());
        let path = present(&self.path);
        let original_path =
            present(&self.original_path).filter(|original| Some(original) != path.as_ref());
        [
            path.map(ScanPath::existing),
            original_path.map(ScanPath::removed),
            present(&self.dir).map(ScanPath::existing),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

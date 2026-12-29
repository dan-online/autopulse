use autopulse_utils::{Pattern, RuntimePath, RuntimePathFlavor};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PathFilter {
    /// Path regex patterns to include. Empty includes all paths unless excluded.
    pub include: Vec<Pattern>,
    /// Path regex patterns to exclude. Excludes win over includes.
    pub exclude: Vec<Pattern>,
}

impl PathFilter {
    pub fn allows(&self, path: &str) -> bool {
        (self.include.is_empty() || matches_any(&self.include, path))
            && !matches_any(&self.exclude, path)
    }

    /// The trailing separator lets `/samples/` exclude the folder itself.
    pub fn excludes_folder(&self, path: &str) -> bool {
        let separator = match RuntimePath::new(path).flavor() {
            RuntimePathFlavor::Unix => '/',
            RuntimePathFlavor::Windows => '\\',
        };

        matches_any(&self.exclude, path)
            || matches_any(&self.exclude, &format!("{path}{separator}"))
    }
}

fn matches_any(patterns: &[Pattern], path: &str) -> bool {
    patterns.iter().any(|pattern| pattern.is_match(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_match_any_pattern() {
        let filter: PathFilter = serde_json::from_value(serde_json::json!({
            "include": ["^/books/", "^/podcasts/"]
        }))
        .unwrap();

        assert!(filter.allows("/books/Novel.m4b"));
        assert!(filter.allows("/podcasts/Episode.mp3"));
        assert!(!filter.allows("/movies/Movie.mkv"));
    }

    #[test]
    fn excludes_match_any_pattern() {
        let filter: PathFilter = serde_json::from_value(serde_json::json!({
            "exclude": ["/samples/", "\\.tmp$"]
        }))
        .unwrap();

        assert!(!filter.allows("/books/samples/Sample.m4b"));
        assert!(!filter.allows("/books/file.tmp"));
        assert!(filter.allows("/books/Novel.m4b"));
    }

    #[test]
    fn exclude_wins_over_include() {
        let filter: PathFilter = serde_json::from_value(serde_json::json!({
            "include": ["^/books/"],
            "exclude": ["^/books/samples/"]
        }))
        .unwrap();

        assert!(filter.allows("/books/Novel.m4b"));
        assert!(!filter.allows("/books/samples/Sample.m4b"));
    }

    #[test]
    fn invalid_include_regex_rejected_at_config_load() {
        let res: Result<PathFilter, _> = serde_json::from_value(serde_json::json!({
            "include": ["[unclosed"]
        }));

        assert!(res.is_err());
        let msg = format!("{}", res.err().unwrap());
        assert!(msg.contains("invalid regex `[unclosed`"));
    }

    #[test]
    fn invalid_exclude_regex_rejected_at_config_load() {
        let res: Result<PathFilter, _> = serde_json::from_value(serde_json::json!({
            "exclude": ["[unclosed"]
        }));

        assert!(res.is_err());
        let msg = format!("{}", res.err().unwrap());
        assert!(msg.contains("invalid regex `[unclosed`"));
    }
}

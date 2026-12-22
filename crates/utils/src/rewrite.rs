use crate::Pattern;
use serde::{Deserialize, Serialize};

/// Rewrites
///
/// This struct allows for a flexible way to define path rewrites using regex.
///
/// It can handle both single and multiple rewrites, where each rewrite consists of a `from` regex pattern and a `to` replacement string.
///
/// ```yml
/// rewrite:
///   from: '^/old/path/(.*)$'
///   to: '/new/path/$1'
/// ```
/// or
/// ```yml
/// rewrite:
///   - from: /testing
///     to: /production
///   - from: '^/old/path/(.*)$'
///     to: '/new/path/$1'
/// ```
#[derive(Serialize, Deserialize, Clone)]
#[serde(try_from = "RewriteConfig", into = "Vec<SingleRewrite>")]
pub struct Rewrite {
    pub(crate) rewrites: Vec<SingleRewrite>,
}

#[derive(Serialize, Clone)]
pub struct SingleRewrite {
    /// Path to rewrite from
    pub from: Pattern,
    /// Path to rewrite to
    pub to: String,
}

/// The accepted config shapes, holding plain text so that an invalid regex is
/// reported as itself instead of as "did not match any variant".
#[derive(Deserialize)]
#[serde(untagged)]
enum RewriteConfig {
    Single(RewriteText),
    Multiple(Vec<RewriteText>),
}

#[derive(Deserialize)]
struct RewriteText {
    from: String,
    to: String,
}

impl TryFrom<RewriteText> for SingleRewrite {
    type Error = anyhow::Error;

    fn try_from(text: RewriteText) -> Result<Self, Self::Error> {
        Ok(Self {
            from: text.from.try_into()?,
            to: text.to,
        })
    }
}

impl TryFrom<RewriteConfig> for Rewrite {
    type Error = anyhow::Error;

    fn try_from(config: RewriteConfig) -> Result<Self, Self::Error> {
        let texts = match config {
            RewriteConfig::Single(text) => vec![text],
            RewriteConfig::Multiple(texts) => texts,
        };

        Ok(Self {
            rewrites: texts
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
        })
    }
}

impl From<Rewrite> for Vec<SingleRewrite> {
    fn from(rewrite: Rewrite) -> Self {
        rewrite.rewrites
    }
}

impl Rewrite {
    pub fn rewrite_path(&self, path: String) -> String {
        self.rewrites.iter().fold(path, |path, rewrite| {
            rewrite.from.replace_all(&path, &rewrite.to)
        })
    }

    #[cfg(test)]
    pub fn single(from: &str, to: &str) -> Self {
        Self::multiple(vec![(from, to)])
    }

    #[cfg(test)]
    pub fn multiple(rewrites: Vec<(&str, &str)>) -> Self {
        let texts = rewrites
            .into_iter()
            .map(|(from, to)| RewriteText {
                from: from.to_string(),
                to: to.to_string(),
            })
            .collect();

        RewriteConfig::Multiple(texts)
            .try_into()
            .expect("test rewrites should be valid regexes")
    }
}

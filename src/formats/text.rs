use std::{borrow::Cow, collections::HashSet, sync::OnceLock};

use regex::{Captures, Regex};
use unicode_normalization::UnicodeNormalization;
use url::Url;

use crate::config::{Config, InvisibleMode};

use super::TransformStats;

const INVISIBLE_CHARACTERS: [char; 8] = [
    '\u{00AD}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}', '\u{180E}', '\u{034F}',
];

#[must_use]
pub fn sanitize_text(input: &str, config: &Config) -> (String, TransformStats) {
    let mut stats = TransformStats::default();
    let invisible_count = input
        .chars()
        .filter(|character| INVISIBLE_CHARACTERS.contains(character))
        .count();

    let mut output: Cow<'_, str> = if config.invisible_characters == InvisibleMode::Remove {
        stats.removed_invisible_characters = invisible_count;
        Cow::Owned(
            input
                .chars()
                .filter(|character| !INVISIBLE_CHARACTERS.contains(character))
                .collect(),
        )
    } else {
        Cow::Borrowed(input)
    };

    if config.normalize_unicode {
        let normalized: String = output.nfc().collect();
        if normalized != output {
            stats.normalized_unicode = true;
            output = Cow::Owned(normalized);
        }
    }

    if config.clean_tracking_urls {
        let parameters: HashSet<String> = config
            .tracking_parameters
            .iter()
            .map(|value| value.to_ascii_lowercase())
            .collect();
        let replaced = url_regex().replace_all(&output, |captures: &Captures<'_>| {
            let original = captures.get(0).map_or("", |matched| matched.as_str());
            clean_url(original, &parameters).map_or_else(
                || original.to_owned(),
                |cleaned| {
                    stats.cleaned_urls += 1;
                    cleaned
                },
            )
        });
        output = Cow::Owned(replaced.into_owned());
    }

    (output.into_owned(), stats)
}

#[must_use]
pub fn count_invisible_characters(input: &str) -> usize {
    input
        .chars()
        .filter(|character| INVISIBLE_CHARACTERS.contains(character))
        .count()
}

fn url_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r#"(?i)https?://[^\s<>\"']+"#).expect("URL regex is a compile-time constant")
    })
}

fn clean_url(raw: &str, tracking_parameters: &HashSet<String>) -> Option<String> {
    let punctuation_start = raw.trim_end_matches(['.', ',', ';', ':', '!', '?']).len();
    let (candidate, punctuation) = raw.split_at(punctuation_start);
    let mut url = Url::parse(candidate).ok()?;
    let retained: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| !tracking_parameters.contains(&name.to_ascii_lowercase()))
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    let original_count = url.query_pairs().count();
    if retained.len() == original_count {
        return None;
    }

    url.set_query(None);
    if !retained.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (name, value) in retained {
            pairs.append_pair(&name, &value);
        }
    }
    Some(format!("{url}{punctuation}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_mode_does_not_mutate_invisible_characters() {
        let config = Config::default();
        let (output, stats) = sanitize_text("a\u{200b}b", &config);
        assert_eq!(output, "a\u{200b}b");
        assert_eq!(stats.removed_invisible_characters, 0);
        assert_eq!(count_invisible_characters(&output), 1);
    }

    #[test]
    fn remove_mode_strips_invisibles_and_tracking_parameters() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let (output, stats) = sanitize_text(
            "a\u{200b}b https://example.test/p?q=ok&utm_source=x#part.",
            &config,
        );
        assert_eq!(output, "ab https://example.test/p?q=ok#part.");
        assert_eq!(stats.removed_invisible_characters, 1);
        assert_eq!(stats.cleaned_urls, 1);
    }
}

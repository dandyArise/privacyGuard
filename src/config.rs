use std::{collections::HashSet, fs, path::Path};

use serde::{Deserialize, Serialize};
use thiserror::Error;

const DEFAULT_MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024;
const MIN_MAX_CLIPBOARD_BYTES: usize = 1024;
const MAX_MAX_CLIPBOARD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationMode {
    #[default]
    Standard,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvisibleMode {
    Off,
    #[default]
    Audit,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub mode: OperationMode,
    pub invisible_characters: InvisibleMode,
    pub normalize_unicode: bool,
    pub clean_tracking_urls: bool,
    pub tracking_parameters: Vec<String>,
    pub ignored_apps: Vec<String>,
    pub max_clipboard_bytes: usize,
    pub start_with_windows: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: OperationMode::Standard,
            invisible_characters: InvisibleMode::Audit,
            normalize_unicode: true,
            clean_tracking_urls: true,
            tracking_parameters: [
                "utm_source",
                "utm_medium",
                "utm_campaign",
                "utm_term",
                "utm_content",
                "fbclid",
                "gclid",
                "msclkid",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            ignored_apps: [
                "KeePass.exe",
                "KeePassXC.exe",
                "Bitwarden.exe",
                "1Password.exe",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            max_clipboard_bytes: DEFAULT_MAX_CLIPBOARD_BYTES,
            start_with_windows: false,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }

        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let config: Self = serde_saphyr::from_str(&raw).map_err(ConfigError::Parse)?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(MIN_MAX_CLIPBOARD_BYTES..=MAX_MAX_CLIPBOARD_BYTES).contains(&self.max_clipboard_bytes)
        {
            return Err(ConfigError::InvalidMaxClipboardBytes {
                value: self.max_clipboard_bytes,
                min: MIN_MAX_CLIPBOARD_BYTES,
                max: MAX_MAX_CLIPBOARD_BYTES,
            });
        }

        validate_unique_values("tracking_parameters", &self.tracking_parameters)?;
        validate_unique_values("ignored_apps", &self.ignored_apps)?;
        if self
            .tracking_parameters
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(ConfigError::EmptyValue("tracking_parameters"));
        }
        if self
            .ignored_apps
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(ConfigError::EmptyValue("ignored_apps"));
        }
        Ok(())
    }

    #[must_use]
    pub fn ignores_process(&self, process_name: Option<&str>) -> bool {
        process_name.is_some_and(|process| {
            self.ignored_apps
                .iter()
                .any(|ignored| ignored.eq_ignore_ascii_case(process))
        })
    }
}

fn validate_unique_values(field: &'static str, values: &[String]) -> Result<(), ConfigError> {
    let mut seen = HashSet::with_capacity(values.len());
    for value in values {
        let normalized = value.trim().to_ascii_lowercase();
        if !seen.insert(normalized) {
            return Err(ConfigError::DuplicateValue {
                field,
                value: value.clone(),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read configuration {path}: {source}")]
    Read {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid YAML configuration: {0}")]
    Parse(serde_saphyr::Error),
    #[error("max_clipboard_bytes must be between {min} and {max}, got {value}")]
    InvalidMaxClipboardBytes {
        value: usize,
        min: usize,
        max: usize,
    },
    #[error("{0} contains an empty value")]
    EmptyValue(&'static str),
    #[error("{field} contains duplicate value {value:?}")]
    DuplicateValue { field: &'static str, value: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_non_destructive() {
        let config = Config::default();
        assert_eq!(config.invisible_characters, InvisibleMode::Audit);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn ignored_process_comparison_is_case_insensitive() {
        assert!(Config::default().ignores_process(Some("keepassxc.EXE")));
        assert!(!Config::default().ignores_process(Some("notepad.exe")));
        assert!(!Config::default().ignores_process(None));
    }
}

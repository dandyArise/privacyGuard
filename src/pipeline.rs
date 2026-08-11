use crate::{
    config::{Config, InvisibleMode},
    detection::scan_text,
    domain::{
        ClipboardFormat, ClipboardSnapshot, FindingKind, FindingSummary, FormatKind,
        PreparedClipboard, ProcessingReport,
    },
    formats::{
        FormatError, TransformStats,
        cf_html::sanitize_cf_html,
        text::{count_invisible_characters, sanitize_text},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineOutcome {
    Ignored,
    NoChange {
        report: ProcessingReport,
    },
    Preserve {
        reason: PreserveReason,
        report: ProcessingReport,
    },
    Prepared(PreparedClipboard),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreserveReason {
    UnsafeFormatSet,
    InvalidFormat { format_id: u32, message: String },
}

#[derive(Debug, Clone)]
pub struct SanitizationPipeline {
    config: Config,
}

impl SanitizationPipeline {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    #[must_use]
    pub fn prepare(&self, snapshot: &ClipboardSnapshot) -> PipelineOutcome {
        if self
            .config
            .ignores_process(snapshot.source_process.as_deref())
        {
            return PipelineOutcome::Ignored;
        }

        let mut report = scan_report(snapshot, &self.config);
        if !snapshot.can_rewrite_safely {
            return PipelineOutcome::Preserve {
                reason: PreserveReason::UnsafeFormatSet,
                report,
            };
        }

        let mut formats = Vec::with_capacity(snapshot.formats.len());
        let mut changed = false;
        for format in &snapshot.formats {
            match transform_format(format, &self.config) {
                Ok((rewritten, stats)) => {
                    merge_stats(&mut report, stats);
                    changed |= rewritten.bytes != format.bytes;
                    formats.push(rewritten);
                }
                Err(error) => {
                    report.format_fallbacks += 1;
                    return PipelineOutcome::Preserve {
                        reason: PreserveReason::InvalidFormat {
                            format_id: format.id,
                            message: error.to_string(),
                        },
                        report,
                    };
                }
            }
        }

        if !changed {
            return PipelineOutcome::NoChange { report };
        }
        PipelineOutcome::Prepared(PreparedClipboard {
            expected_sequence: snapshot.sequence,
            formats,
            changed,
            report,
        })
    }
}

fn transform_format(
    format: &ClipboardFormat,
    config: &Config,
) -> Result<(ClipboardFormat, TransformStats), FormatError> {
    match &format.kind {
        FormatKind::UnicodeText => {
            let (text, stats) = sanitize_text(format.text()?, config);
            Ok((
                ClipboardFormat::new(format.id, format.kind.clone(), text.into_bytes()),
                stats,
            ))
        }
        FormatKind::Html => {
            let (bytes, stats) = sanitize_cf_html(format.bytes.as_slice(), config)?;
            Ok((
                ClipboardFormat::new(format.id, format.kind.clone(), bytes),
                stats,
            ))
        }
        FormatKind::Rtf => Err(FormatError::InvalidRtf(
            "RTF mutation is disabled in V1; the complete clipboard is preserved".to_owned(),
        )),
        FormatKind::Opaque { .. } => Ok((format.clone(), TransformStats::default())),
    }
}

fn scan_report(snapshot: &ClipboardSnapshot, config: &Config) -> ProcessingReport {
    let preferred = snapshot
        .formats
        .iter()
        .find(|format| format.kind == FormatKind::UnicodeText)
        .and_then(|format| format.text().ok())
        .or_else(|| {
            snapshot
                .formats
                .iter()
                .find_map(|format| format.text().ok())
        });
    let Some(text) = preferred else {
        return ProcessingReport::default();
    };
    let mut findings = scan_text(text);
    let invisible_count = count_invisible_characters(text);
    if !matches!(config.invisible_characters, InvisibleMode::Off) && invisible_count > 0 {
        findings.push(FindingSummary {
            kind: FindingKind::InvisibleCharacter,
            count: invisible_count,
        });
    }
    ProcessingReport {
        findings,
        ..ProcessingReport::default()
    }
}

fn merge_stats(report: &mut ProcessingReport, stats: TransformStats) {
    report.removed_invisible_characters += stats.removed_invisible_characters;
    report.cleaned_urls += stats.cleaned_urls;
    report.normalized_unicode |= stats.normalized_unicode;
}

#[cfg(test)]
mod tests {
    use crate::{config::InvisibleMode, domain::CF_UNICODETEXT_ID};

    use super::*;

    fn snapshot(text: &str) -> ClipboardSnapshot {
        ClipboardSnapshot {
            sequence: 7,
            source_process: Some("notepad.exe".to_owned()),
            formats: vec![ClipboardFormat::new(
                CF_UNICODETEXT_ID,
                FormatKind::UnicodeText,
                text.as_bytes().to_vec(),
            )],
            can_rewrite_safely: true,
        }
    }

    #[test]
    fn default_audit_mode_detects_but_does_not_remove() {
        let outcome = SanitizationPipeline::new(Config::default()).prepare(&snapshot("a\u{200b}b"));
        assert!(matches!(outcome, PipelineOutcome::NoChange { .. }));
    }

    #[test]
    fn remove_mode_prepares_changed_content() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let PipelineOutcome::Prepared(prepared) =
            SanitizationPipeline::new(config).prepare(&snapshot("a\u{200b}b"))
        else {
            panic!("expected prepared output");
        };
        assert_eq!(prepared.formats[0].text().unwrap(), "ab");
    }

    #[test]
    fn unsafe_format_set_is_never_rewritten() {
        let mut input = snapshot("https://x.test/?utm_source=a");
        input.can_rewrite_safely = false;
        assert!(matches!(
            SanitizationPipeline::new(Config::default()).prepare(&input),
            PipelineOutcome::Preserve {
                reason: PreserveReason::UnsafeFormatSet,
                ..
            }
        ));
    }

    #[test]
    fn off_mode_does_not_report_invisible_characters() {
        let config = Config {
            invisible_characters: InvisibleMode::Off,
            normalize_unicode: false,
            clean_tracking_urls: false,
            ..Config::default()
        };
        let PipelineOutcome::NoChange { report } =
            SanitizationPipeline::new(config).prepare(&snapshot("a\u{200b}b"))
        else {
            panic!("off mode must leave the clipboard unchanged");
        };
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.kind != FindingKind::InvisibleCharacter)
        );
    }

    #[test]
    fn rtf_presence_preserves_the_complete_snapshot_in_v1() {
        let input = ClipboardSnapshot {
            sequence: 9,
            source_process: Some("word.exe".to_owned()),
            formats: vec![
                ClipboardFormat::unicode_text("https://x.test/?utm_source=a"),
                ClipboardFormat::new(49_001, FormatKind::Rtf, b"{\\rtf1 text}".to_vec()),
            ],
            can_rewrite_safely: true,
        };
        assert!(matches!(
            SanitizationPipeline::new(Config::default()).prepare(&input),
            PipelineOutcome::Preserve {
                reason: PreserveReason::InvalidFormat {
                    format_id: 49_001,
                    ..
                },
                ..
            }
        ));
    }
}

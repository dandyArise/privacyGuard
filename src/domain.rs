use std::fmt;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const CF_UNICODETEXT_ID: u32 = 13;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatKind {
    UnicodeText,
    Html,
    Rtf,
    Opaque { name: Option<String> },
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClipboardFormat {
    pub id: u32,
    pub kind: FormatKind,
    pub bytes: Zeroizing<Vec<u8>>,
}

impl ClipboardFormat {
    #[must_use]
    pub fn new(id: u32, kind: FormatKind, bytes: Vec<u8>) -> Self {
        Self {
            id,
            kind,
            bytes: Zeroizing::new(bytes),
        }
    }

    #[must_use]
    pub fn unicode_text(text: impl Into<String>) -> Self {
        Self::new(
            CF_UNICODETEXT_ID,
            FormatKind::UnicodeText,
            text.into().into_bytes(),
        )
    }

    pub fn text(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(self.bytes.as_slice())
    }
}

impl fmt::Debug for ClipboardFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClipboardFormat")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("byte_len", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub sequence: u32,
    pub source_process: Option<String>,
    pub formats: Vec<ClipboardFormat>,
    pub can_rewrite_safely: bool,
}

impl ClipboardSnapshot {
    #[must_use]
    pub fn total_bytes(&self) -> usize {
        self.formats.iter().map(|format| format.bytes.len()).sum()
    }

    #[must_use]
    pub fn content_hash(&self) -> [u8; 32] {
        hash_formats(&self.formats)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindingKind {
    Secret,
    Email,
    Ipv4,
    Ipv6,
    PhoneNumber,
    InvisibleCharacter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingSummary {
    pub kind: FindingKind,
    pub count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessingReport {
    pub findings: Vec<FindingSummary>,
    pub removed_invisible_characters: usize,
    pub cleaned_urls: usize,
    pub normalized_unicode: bool,
    pub format_fallbacks: usize,
}

impl ProcessingReport {
    #[must_use]
    pub fn has_findings(&self) -> bool {
        self.findings.iter().any(|finding| finding.count > 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedClipboard {
    pub expected_sequence: u32,
    pub formats: Vec<ClipboardFormat>,
    pub changed: bool,
    pub report: ProcessingReport,
}

#[must_use]
pub fn hash_formats(formats: &[ClipboardFormat]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for format in formats {
        digest.update(format.id.to_le_bytes());
        digest.update(format.bytes.len().to_le_bytes());
        digest.update(format.bytes.as_slice());
    }
    digest.finalize().into()
}

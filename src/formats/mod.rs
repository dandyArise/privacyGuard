pub mod cf_html;
pub mod html;
#[cfg(test)]
mod rtf;
pub mod text;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransformStats {
    pub removed_invisible_characters: usize,
    pub cleaned_urls: usize,
    pub normalized_unicode: bool,
}

impl TransformStats {
    pub fn merge(&mut self, other: Self) {
        self.removed_invisible_characters += other.removed_invisible_characters;
        self.cleaned_urls += other.cleaned_urls;
        self.normalized_unicode |= other.normalized_unicode;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("invalid UTF-8 content")]
    InvalidUtf8(#[from] std::str::Utf8Error),
    #[error("invalid CF_HTML envelope: {0}")]
    InvalidCfHtml(String),
    #[error("HTML input is ambiguous or malformed: {0}")]
    InvalidHtml(String),
    #[error("RTF input is unsupported or malformed: {0}")]
    InvalidRtf(String),
}

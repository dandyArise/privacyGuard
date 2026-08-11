use std::sync::OnceLock;

use regex::RegexSet;

fn patterns() -> &'static RegexSet {
    static PATTERNS: OnceLock<RegexSet> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        RegexSet::new([
            r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{12,}",
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b",
            r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b",
            r"\bgh(?:p|o|u|s|r)_[A-Za-z0-9]{20,255}\b",
            r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----",
            r"(?i)\b(?:password|passwd|pwd|api[_-]?key|secret)\s*[:=]\s*[^\s;,]{8,}",
            r"(?i)\b(?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis)://[^\s]+",
        ])
        .expect("secret patterns are compile-time constants")
    })
}

pub(super) fn count_secrets(text: &str) -> usize {
    patterns().matches(text).iter().count()
}

mod pii;
mod secrets;

use crate::domain::{FindingKind, FindingSummary};

#[must_use]
pub fn scan_text(text: &str) -> Vec<FindingSummary> {
    let secret_count = secrets::count_secrets(text);
    let pii = pii::count_pii(text);
    [
        (FindingKind::Secret, secret_count),
        (FindingKind::Email, pii.email),
        (FindingKind::Ipv4, pii.ipv4),
        (FindingKind::Ipv6, pii.ipv6),
        (FindingKind::PhoneNumber, pii.phone),
    ]
    .into_iter()
    .filter_map(|(kind, count)| (count > 0).then_some(FindingSummary { kind, count }))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_categories_without_returning_matched_secrets() {
        let findings = scan_text(
            "Authorization: Bearer abcdefghijklmnop and contact dev@example.com at 192.0.2.1",
        );
        assert!(findings.iter().any(|item| item.kind == FindingKind::Secret));
        assert!(findings.iter().any(|item| item.kind == FindingKind::Email));
        assert!(findings.iter().any(|item| item.kind == FindingKind::Ipv4));
    }
}

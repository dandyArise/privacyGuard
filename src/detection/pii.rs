use std::{net::Ipv6Addr, str::FromStr, sync::OnceLock};

use regex::Regex;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct PiiCounts {
    pub email: usize,
    pub ipv4: usize,
    pub ipv6: usize,
    pub phone: usize,
}

pub(super) fn count_pii(text: &str) -> PiiCounts {
    PiiCounts {
        email: email_regex().find_iter(text).count(),
        ipv4: ipv4_regex()
            .find_iter(text)
            .filter(|candidate| candidate.as_str().parse::<std::net::Ipv4Addr>().is_ok())
            .count(),
        ipv6: ipv6_candidates(text)
            .into_iter()
            .filter(|candidate| is_valid_ipv6_candidate(candidate))
            .count(),
        phone: phone_regex().find_iter(text).count(),
    }
}

fn email_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?i)\b[A-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[A-Z0-9-]+(?:\.[A-Z0-9-]+)+\b")
            .expect("email regex is a compile-time constant")
    })
}

fn ipv4_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b")
            .expect("IPv4 regex is a compile-time constant")
    })
}

fn phone_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?x)(?:\+?[1-9][0-9]{0,2}[ .-]?)?(?:\(?[0-9]{2,4}\)?[ .-]?){2,4}[0-9]{2,4}")
            .expect("phone regex is a compile-time constant")
    })
}

fn ipv6_candidates(text: &str) -> Vec<&str> {
    let mut candidates = Vec::new();
    let mut start = None;
    let mut in_zone = false;
    for (index, character) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        let allowed = if in_zone {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        } else {
            character.is_ascii_hexdigit() || matches!(character, ':' | '.' | '%')
        };
        if allowed {
            start.get_or_insert(index);
            in_zone |= character == '%';
            continue;
        }
        if let Some(candidate_start) = start.take() {
            let candidate = &text[candidate_start..index];
            let previous_is_word = text[..candidate_start]
                .chars()
                .next_back()
                .is_some_and(|value| value.is_ascii_alphanumeric() || value == '_');
            let next_is_word = text[index..]
                .chars()
                .next()
                .is_some_and(|value| value.is_ascii_alphanumeric() || value == '_');
            if !previous_is_word
                && !next_is_word
                && candidate.bytes().filter(|byte| *byte == b':').count() >= 2
            {
                candidates.push(candidate);
            }
        }
        in_zone = false;
    }
    candidates
}

fn is_valid_ipv6_candidate(candidate: &str) -> bool {
    let (address, zone) = candidate
        .split_once('%')
        .map_or((candidate, None), |(address, zone)| (address, Some(zone)));
    let valid_zone = zone.is_none_or(|zone| {
        !zone.is_empty()
            && zone.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
            })
    });
    valid_zone && Ipv6Addr::from_str(address).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_compressed_mapped_and_zoned_ipv6() {
        let counts = count_pii("::1 2001:db8::1 ::ffff:192.0.2.1 fe80::1%eth0");
        assert_eq!(counts.ipv6, 4);
    }

    #[test]
    fn rejects_invalid_ipv6_like_tokens() {
        assert_eq!(count_pii("abc:def variable::name 2001:::1").ipv6, 0);
    }
}

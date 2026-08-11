use std::ops::Range;

use crate::config::Config;

use super::{FormatError, TransformStats, text::sanitize_text};

pub fn sanitize_html(
    input: &str,
    config: &Config,
) -> Result<(String, TransformStats), FormatError> {
    let mut output = String::with_capacity(input.len());
    let mut stats = TransformStats::default();
    let mut cursor = 0;
    let mut raw_text_element: Option<String> = None;

    while cursor < input.len() {
        let Some(relative_tag_start) = input[cursor..].find('<') else {
            append_text(
                &mut output,
                &input[cursor..],
                raw_text_element.is_some(),
                config,
                &mut stats,
            );
            break;
        };
        let tag_start = cursor + relative_tag_start;
        append_text(
            &mut output,
            &input[cursor..tag_start],
            raw_text_element.is_some(),
            config,
            &mut stats,
        );

        if input[tag_start..].starts_with("<!--") {
            let end = input[tag_start + 4..]
                .find("-->")
                .map(|position| tag_start + 4 + position + 3)
                .ok_or_else(|| FormatError::InvalidHtml("unterminated comment".to_owned()))?;
            output.push_str(&input[tag_start..end]);
            cursor = end;
            continue;
        }

        let tag_end = find_tag_end(input, tag_start)?;
        let tag = &input[tag_start..tag_end];
        let tag_name = tag_name(tag);
        let closing = tag.starts_with("</");
        let self_closing = tag.trim_end().ends_with("/>");

        if raw_text_element.is_none() {
            let (rewritten, tag_stats) = sanitize_tag(tag, config)?;
            output.push_str(&rewritten);
            stats.merge(tag_stats);
        } else {
            output.push_str(tag);
        }

        if let Some(name) = tag_name {
            if closing && raw_text_element.as_deref() == Some(name) {
                raw_text_element = None;
            } else if !closing
                && !self_closing
                && raw_text_element.is_none()
                && matches!(name, "script" | "style")
            {
                raw_text_element = Some(name.to_owned());
            }
        }
        cursor = tag_end;
    }

    if raw_text_element.is_some() {
        return Err(FormatError::InvalidHtml(
            "unterminated script or style element".to_owned(),
        ));
    }
    Ok((output, stats))
}

fn append_text(
    output: &mut String,
    text: &str,
    preserve: bool,
    config: &Config,
    stats: &mut TransformStats,
) {
    if preserve || text.is_empty() {
        output.push_str(text);
    } else {
        let decoded = decode_text_entities(text);
        let (rewritten, text_stats) = sanitize_text(&decoded, config);
        if rewritten == decoded {
            output.push_str(text);
        } else {
            output.push_str(&encode_text_entities(&rewritten));
        }
        stats.merge(text_stats);
    }
}

fn decode_text_entities(text: &str) -> String {
    const MAX_ENTITY_BYTES: usize = 32;
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < text.len() {
        let character = char_at(text, cursor).expect("cursor is on a character boundary");
        if character != '&' {
            output.push(character);
            cursor += character.len_utf8();
            continue;
        }
        let tail = &text[cursor + 1..];
        let semicolon = tail
            .char_indices()
            .take_while(|(offset, _)| *offset <= MAX_ENTITY_BYTES)
            .find_map(|(offset, character)| (character == ';').then_some(offset));
        let Some(end) = semicolon else {
            output.push('&');
            cursor += 1;
            continue;
        };
        let entity = &tail[..end];
        if let Some(decoded) = decode_entity(entity) {
            output.push(decoded);
        } else {
            output.push_str(&text[cursor..cursor + end + 2]);
        }
        cursor += end + 2;
    }
    output
}

fn decode_entity(entity: &str) -> Option<char> {
    let normalized = entity.to_ascii_lowercase();
    match normalized.as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00a0}'),
        "zerowidthspace"
        | "negativemediumspace"
        | "negativethickspace"
        | "negativethinspace"
        | "negativeverythinspace" => Some('\u{200b}'),
        "zwnj" => Some('\u{200c}'),
        "zwj" => Some('\u{200d}'),
        "lrm" => Some('\u{200e}'),
        "rlm" => Some('\u{200f}'),
        _ => {
            let numeric = entity.strip_prefix('#')?;
            let value = if let Some(hex) = numeric
                .strip_prefix('x')
                .or_else(|| numeric.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                numeric.parse().ok()?
            };
            Some(char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER))
        }
    }
}

fn encode_text_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < text.len() {
        let character = char_at(text, cursor).expect("cursor is on a character boundary");
        match character {
            '&' if starts_entity(text, cursor) => output.push('&'),
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\u{00a0}' => output.push_str("&nbsp;"),
            _ => output.push(character),
        }
        cursor += character.len_utf8();
    }
    output
}

fn find_tag_end(input: &str, start: usize) -> Result<usize, FormatError> {
    let mut quote = None;
    for (offset, character) in input[start + 1..].char_indices() {
        match (quote, character) {
            (None, '\'' | '"') => quote = Some(character),
            (Some(active), current) if active == current => quote = None,
            (None, '>') => return Ok(start + 1 + offset + 1),
            _ => {}
        }
    }
    Err(FormatError::InvalidHtml("unterminated tag".to_owned()))
}

fn tag_name(tag: &str) -> Option<&str> {
    let inner = tag
        .strip_prefix('<')?
        .strip_prefix('/')
        .unwrap_or_else(|| &tag[1..])
        .trim_start();
    let end = inner
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
        .unwrap_or(inner.len());
    (end > 0)
        .then(|| &inner[..end])
        .map(str::to_ascii_lowercase)
        .map(|name| {
            // The names used for state tracking are ASCII constants below. Leaking a handful of
            // distinct tag names would be wrong, so return only the two names we need.
            if name == "script" {
                "script"
            } else if name == "style" {
                "style"
            } else {
                ""
            }
        })
        .filter(|name| !name.is_empty())
}

fn sanitize_tag(tag: &str, config: &Config) -> Result<(String, TransformStats), FormatError> {
    let href_values = href_value_ranges(tag)?;
    if href_values.is_empty() {
        return Ok((tag.to_owned(), TransformStats::default()));
    }

    let mut output = String::with_capacity(tag.len());
    let mut stats = TransformStats::default();
    let mut cursor = 0;
    for range in href_values {
        output.push_str(&tag[cursor..range.start]);
        let decoded = decode_href_ampersands(&tag[range.clone()]);
        let (rewritten, value_stats) = sanitize_text(&decoded, config);
        output.push_str(&encode_attribute_ampersands(&rewritten));
        stats.merge(value_stats);
        cursor = range.end;
    }
    output.push_str(&tag[cursor..]);
    Ok((output, stats))
}

fn href_value_ranges(tag: &str) -> Result<Vec<Range<usize>>, FormatError> {
    if tag.starts_with("</") || tag.starts_with("<!") || tag.starts_with("<?") {
        return Ok(Vec::new());
    }
    let mut cursor = 1;
    skip_whitespace(tag, &mut cursor);
    consume_until(tag, &mut cursor, |character| {
        character.is_whitespace() || matches!(character, '/' | '>')
    });
    let mut ranges = Vec::new();
    loop {
        skip_whitespace(tag, &mut cursor);
        let Some(character) = char_at(tag, cursor) else {
            return Err(FormatError::InvalidHtml("unterminated tag".to_owned()));
        };
        if character == '>' || (character == '/' && char_at(tag, cursor + 1) == Some('>')) {
            break;
        }

        let name_start = cursor;
        consume_until(tag, &mut cursor, |character| {
            character.is_whitespace() || matches!(character, '=' | '/' | '>')
        });
        if cursor == name_start {
            return Err(FormatError::InvalidHtml(
                "invalid attribute name".to_owned(),
            ));
        }
        let name = &tag[name_start..cursor];
        skip_whitespace(tag, &mut cursor);
        if char_at(tag, cursor) != Some('=') {
            continue;
        }
        cursor += 1;
        skip_whitespace(tag, &mut cursor);
        let Some(first) = char_at(tag, cursor) else {
            return Err(FormatError::InvalidHtml(
                "missing attribute value".to_owned(),
            ));
        };
        if matches!(first, '\'' | '"') {
            cursor += first.len_utf8();
            let value_start = cursor;
            consume_until(tag, &mut cursor, |character| character == first);
            if char_at(tag, cursor) != Some(first) {
                return Err(FormatError::InvalidHtml(
                    "unterminated quoted attribute".to_owned(),
                ));
            }
            if name.eq_ignore_ascii_case("href") {
                ranges.push(value_start..cursor);
            }
            cursor += first.len_utf8();
        } else {
            let value_start = cursor;
            consume_until(tag, &mut cursor, |character| {
                character.is_whitespace() || character == '>'
            });
            if cursor == value_start {
                return Err(FormatError::InvalidHtml(
                    "empty unquoted attribute".to_owned(),
                ));
            }
            if name.eq_ignore_ascii_case("href") {
                return Err(FormatError::InvalidHtml(
                    "unquoted href attributes are preserved without mutation".to_owned(),
                ));
            }
        }
    }
    Ok(ranges)
}

fn char_at(input: &str, index: usize) -> Option<char> {
    input.get(index..)?.chars().next()
}

fn skip_whitespace(input: &str, cursor: &mut usize) {
    while let Some(character) = char_at(input, *cursor) {
        if !character.is_whitespace() {
            break;
        }
        *cursor += character.len_utf8();
    }
}

fn consume_until(input: &str, cursor: &mut usize, stop: impl Fn(char) -> bool) {
    while let Some(character) = char_at(input, *cursor) {
        if stop(character) {
            break;
        }
        *cursor += character.len_utf8();
    }
}

fn decode_href_ampersands(value: &str) -> String {
    const MAX_ENTITY_BYTES: usize = 32;
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    while cursor < value.len() {
        let character = char_at(value, cursor).expect("cursor is on a character boundary");
        if character != '&' {
            output.push(character);
            cursor += character.len_utf8();
            continue;
        }
        let tail = &value[cursor + 1..];
        let semicolon = tail
            .char_indices()
            .take_while(|(offset, _)| *offset <= MAX_ENTITY_BYTES)
            .find_map(|(offset, character)| (character == ';').then_some(offset));
        let Some(end) = semicolon else {
            output.push('&');
            cursor += 1;
            continue;
        };
        let entity = &tail[..end];
        if decode_entity(entity) == Some('&') {
            output.push('&');
        } else {
            output.push_str(&value[cursor..cursor + end + 2]);
        }
        cursor += end + 2;
    }
    output
}

fn encode_attribute_ampersands(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    while cursor < value.len() {
        let character = char_at(value, cursor).expect("cursor is on a character boundary");
        if character == '&' && !starts_entity(value, cursor) {
            output.push_str("&amp;");
        } else {
            output.push(character);
        }
        cursor += character.len_utf8();
    }
    output
}

fn starts_entity(value: &str, ampersand: usize) -> bool {
    const MAX_ENTITY_BYTES: usize = 32;
    let tail = &value[ampersand + 1..];
    let mut end = None;
    for (offset, character) in tail.char_indices() {
        if offset > MAX_ENTITY_BYTES {
            return false;
        }
        if character == ';' {
            end = Some(offset);
            break;
        }
        if !(character.is_ascii_alphanumeric() || matches!(character, '#' | 'x' | 'X')) {
            return false;
        }
    }
    let Some(end) = end else { return false };
    let entity = &tail[..end];
    if let Some(numeric) = entity.strip_prefix('#') {
        let digits = numeric
            .strip_prefix(['x', 'X'])
            .map_or((numeric, false), |digits| (digits, true));
        return !digits.0.is_empty()
            && if digits.1 {
                digits
                    .0
                    .chars()
                    .all(|character| character.is_ascii_hexdigit())
            } else {
                digits.0.chars().all(|character| character.is_ascii_digit())
            };
    }
    !entity.is_empty()
        && entity.starts_with(char::is_alphabetic)
        && entity.chars().all(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use crate::config::InvisibleMode;

    use super::*;

    #[test]
    fn preserves_markup_and_sanitizes_text_and_href() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let html = format!(
            r#"<p>A{}<b>B</b><a href="https://example.test/?utm_source=x&q=1">C</a></p>"#,
            '\u{200b}'
        );
        let (output, stats) = sanitize_html(&html, &config).unwrap();
        assert_eq!(
            output,
            r#"<p>A<b>B</b><a href="https://example.test/?q=1">C</a></p>"#
        );
        assert_eq!(stats.removed_invisible_characters, 1);
        assert_eq!(stats.cleaned_urls, 1);
    }

    #[test]
    fn does_not_rewrite_script_contents() {
        let html = "<script>const u='https://x.test/?utm_source=a';</script><p>ok</p>";
        assert_eq!(sanitize_html(html, &Config::default()).unwrap().0, html);
    }

    #[test]
    fn rewrites_only_real_href_attributes_and_handles_amp_entities() {
        let html = concat!(
            "<a data-note='href=\"https://x.test/?utm_source=keep\"' ",
            "href=\"https://x.test/?q=1&amp;utm_source=drop\">ok</a>"
        );
        let (output, stats) = sanitize_html(html, &Config::default()).unwrap();
        assert!(output.contains("data-note='href=\"https://x.test/?utm_source=keep\"'"));
        assert!(output.contains("href=\"https://x.test/?q=1\""));
        assert_eq!(stats.cleaned_urls, 1);
    }

    #[test]
    fn declines_unquoted_href_mutation() {
        assert!(sanitize_html("<a href=https://x.test/>x</a>", &Config::default()).is_err());
    }

    #[test]
    fn unicode_href_is_processed_without_panicking() {
        let html = "<a href=\"https://x.test/ééé?q=1&amp;utm_source=x\">x</a>";
        let result = std::panic::catch_unwind(|| sanitize_html(html, &Config::default()));
        assert!(result.is_ok());
        assert_eq!(
            result.unwrap().unwrap().0,
            "<a href=\"https://x.test/%C3%A9%C3%A9%C3%A9?q=1\">x</a>"
        );
    }

    #[test]
    fn many_ampersands_are_processed_in_linear_bounded_work() {
        let value = "&".repeat(100_000);
        let html = format!("<a href=\"https://x.test/?q={value}\">x</a>");
        let output = sanitize_html(&html, &Config::default()).unwrap().0;
        assert!(output.len() > html.len());
    }

    #[test]
    fn sanitizes_entities_in_visible_text_nodes() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let html = "<span>https://x.test/?q=1&amp;utm_source=x&#x200B;</span>";
        let (output, stats) = sanitize_html(html, &config).unwrap();
        assert_eq!(output, "<span>https://x.test/?q=1</span>");
        assert_eq!(stats.cleaned_urls, 1);
        assert_eq!(stats.removed_invisible_characters, 1);
    }

    #[test]
    fn href_supports_numeric_ampersand_entities() {
        for separator in ["&#38;", "&#x26;"] {
            let html = format!("<a href=\"https://x.test/?q=1{separator}utm_source=drop\">x</a>");
            assert_eq!(
                sanitize_html(&html, &Config::default()).unwrap().0,
                "<a href=\"https://x.test/?q=1\">x</a>"
            );
        }
    }

    #[test]
    fn unknown_named_entities_do_not_block_other_cleanup() {
        let html = "<p>&copy; AT&amp;T; https://x.test/?utm_source=drop</p>";
        assert_eq!(
            sanitize_html(html, &Config::default()).unwrap().0,
            "<p>&copy; AT&T; https://x.test/</p>"
        );
    }

    #[test]
    fn html5_security_entities_follow_browser_semantics() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let html = concat!(
            "<p>https://x.test/?q=1&AMP;utm_source=drop",
            "&ZeroWidthSpace;&#0;</p>"
        );
        let (output, stats) = sanitize_html(html, &config).unwrap();
        assert_eq!(output, "<p>https://x.test/?q=1</p>");
        assert_eq!(stats.cleaned_urls, 1);
        assert_eq!(stats.removed_invisible_characters, 1);
        assert!(!output.contains('\0'));
    }
}

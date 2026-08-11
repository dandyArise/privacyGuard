use crate::config::Config;

use super::{FormatError, TransformStats, text::sanitize_text};

const SKIPPED_DESTINATIONS: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "header",
    "footer",
    "generator",
    "xmlnstbl",
    "themedata",
    "datastore",
];

#[derive(Debug, Clone, Copy, Default)]
struct GroupState {
    skip: bool,
    at_start: bool,
    ignorable: bool,
}

pub fn sanitize_rtf(input: &str, config: &Config) -> Result<(String, TransformStats), FormatError> {
    if !input.starts_with("{\\rtf") {
        return Err(FormatError::InvalidRtf("missing RTF header".to_owned()));
    }
    let mut output = String::with_capacity(input.len());
    let mut stats = TransformStats::default();
    let mut groups = vec![GroupState {
        at_start: true,
        ..GroupState::default()
    }];
    let mut cursor = 0;

    while cursor < input.len() {
        let byte = input.as_bytes()[cursor];
        match byte {
            b'{' => {
                let parent = *groups.last().expect("root group exists");
                groups.push(GroupState {
                    skip: parent.skip,
                    at_start: true,
                    ignorable: false,
                });
                output.push('{');
                cursor += 1;
            }
            b'}' => {
                if groups.len() == 1 {
                    return Err(FormatError::InvalidRtf(
                        "unbalanced closing brace".to_owned(),
                    ));
                }
                groups.pop();
                output.push('}');
                cursor += 1;
            }
            b'\\' => {
                let end =
                    parse_control(input, cursor, groups.last_mut().expect("root group exists"))?;
                output.push_str(&input[cursor..end]);
                cursor = end;
            }
            _ => {
                let end = input.as_bytes()[cursor..]
                    .iter()
                    .position(|byte| matches!(*byte, b'{' | b'}' | b'\\'))
                    .map_or(input.len(), |offset| cursor + offset);
                let text = &input[cursor..end];
                let group = groups.last_mut().expect("root group exists");
                if group.skip {
                    output.push_str(text);
                } else {
                    let (rewritten, text_stats) = sanitize_text(text, config);
                    output.push_str(&rewritten);
                    stats.merge(text_stats);
                }
                if !text.trim().is_empty() {
                    group.at_start = false;
                }
                cursor = end;
            }
        }
    }
    if groups.len() != 1 {
        return Err(FormatError::InvalidRtf("unclosed group".to_owned()));
    }
    Ok((output, stats))
}

fn parse_control(input: &str, start: usize, state: &mut GroupState) -> Result<usize, FormatError> {
    let bytes = input.as_bytes();
    let next = *bytes
        .get(start + 1)
        .ok_or_else(|| FormatError::InvalidRtf("trailing backslash".to_owned()))?;
    if matches!(next, b'\\' | b'{' | b'}' | b'~' | b'-' | b'_') {
        state.at_start = false;
        return Ok(start + 2);
    }
    if next == b'*' {
        state.ignorable = true;
        state.skip = true;
        return Ok(start + 2);
    }
    if next == b'\'' {
        let hex = bytes
            .get(start + 2..start + 4)
            .ok_or_else(|| FormatError::InvalidRtf("truncated hex escape".to_owned()))?;
        if !hex.iter().all(u8::is_ascii_hexdigit) {
            return Err(FormatError::InvalidRtf("invalid hex escape".to_owned()));
        }
        state.at_start = false;
        return Ok(start + 4);
    }
    if !next.is_ascii_alphabetic() {
        if next >= 0x80 {
            return Err(FormatError::InvalidRtf(
                "non-ASCII control symbols are unsupported".to_owned(),
            ));
        }
        return Ok(start + 2);
    }

    let mut cursor = start + 1;
    while bytes.get(cursor).is_some_and(u8::is_ascii_alphabetic) {
        cursor += 1;
    }
    let word = &input[start + 1..cursor];
    if word.eq_ignore_ascii_case("bin") {
        return Err(FormatError::InvalidRtf(
            "binary RTF payloads are preserved without mutation".to_owned(),
        ));
    }
    if bytes.get(cursor) == Some(&b'-') {
        cursor += 1;
    }
    while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b' ') {
        cursor += 1;
    }
    if state.at_start
        && SKIPPED_DESTINATIONS
            .iter()
            .any(|item| word.eq_ignore_ascii_case(item))
    {
        state.skip = true;
    }
    if !word.eq_ignore_ascii_case("rtf") && !word.eq_ignore_ascii_case("ansi") {
        state.at_start = false;
    }
    Ok(cursor)
}

#[cfg(test)]
mod tests {
    use crate::config::InvisibleMode;

    use super::*;

    #[test]
    fn changes_only_visible_literal_text() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let input = "{\\rtf1\\ansi{\\fonttbl{\\f0 Arial;}}A\u{200b}B}";
        let (output, stats) = sanitize_rtf(input, &config).unwrap();
        assert_eq!(output, "{\\rtf1\\ansi{\\fonttbl{\\f0 Arial;}}AB}");
        assert_eq!(stats.removed_invisible_characters, 1);
    }

    #[test]
    fn malformed_or_binary_rtf_is_rejected() {
        assert!(sanitize_rtf("{\\rtf1 unclosed", &Config::default()).is_err());
        assert!(sanitize_rtf("{\\rtf1\\bin4 abcd}", &Config::default()).is_err());
    }

    #[test]
    fn non_ascii_control_symbol_is_rejected_without_panicking() {
        let input = "{\\rtf1\\é}";
        let result = std::panic::catch_unwind(|| sanitize_rtf(input, &Config::default()));
        assert!(result.is_ok());
        assert!(result.unwrap().is_err());
    }
}

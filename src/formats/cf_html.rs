use std::ops::Range;

use crate::config::Config;

use super::{FormatError, TransformStats, html::sanitize_html};

const START_MARKER: &[u8] = b"<!--StartFragment-->";
const END_MARKER: &[u8] = b"<!--EndFragment-->";

#[derive(Debug, Clone)]
struct OffsetField {
    value: usize,
    digits: Range<usize>,
}

pub fn sanitize_cf_html(
    input: &[u8],
    config: &Config,
) -> Result<(Vec<u8>, TransformStats), FormatError> {
    let envelope = Envelope::parse(input)?;
    let html = std::str::from_utf8(&input[envelope.start_html.value..envelope.end_html.value])?;
    let relative_start = envelope.start_fragment.value - envelope.start_html.value;
    let relative_end = envelope.end_fragment.value - envelope.start_html.value;
    let fragment = html.get(relative_start..relative_end).ok_or_else(|| {
        FormatError::InvalidCfHtml("fragment offsets split a UTF-8 character".to_owned())
    })?;
    let (rewritten_fragment, stats) = sanitize_html(fragment, config)?;
    if rewritten_fragment == fragment {
        return Ok((input.to_vec(), stats));
    }

    let mut rewritten_html =
        String::with_capacity(html.len() - fragment.len() + rewritten_fragment.len());
    rewritten_html.push_str(&html[..relative_start]);
    rewritten_html.push_str(&rewritten_fragment);
    rewritten_html.push_str(&html[relative_end..]);

    let relative_start = find_unique(rewritten_html.as_bytes(), START_MARKER)? + START_MARKER.len();
    let relative_end = find_unique(rewritten_html.as_bytes(), END_MARKER)?;
    if relative_start > relative_end {
        return Err(FormatError::InvalidCfHtml(
            "fragment markers are out of order".to_owned(),
        ));
    }

    let new_end_html = envelope.start_html.value + rewritten_html.len();
    let new_start_fragment = envelope.start_html.value + relative_start;
    let new_end_fragment = envelope.start_html.value + relative_end;
    let mut header = input[..envelope.start_html.value].to_vec();
    write_offset(&mut header, &envelope.end_html.digits, new_end_html)?;
    write_offset(
        &mut header,
        &envelope.start_fragment.digits,
        new_start_fragment,
    )?;
    write_offset(&mut header, &envelope.end_fragment.digits, new_end_fragment)?;

    let mut output = Vec::with_capacity(
        header.len() + rewritten_html.len() + input.len() - envelope.end_html.value,
    );
    output.extend_from_slice(&header);
    output.extend_from_slice(rewritten_html.as_bytes());
    output.extend_from_slice(&input[envelope.end_html.value..]);
    Ok((output, stats))
}

#[derive(Debug)]
struct Envelope {
    start_html: OffsetField,
    end_html: OffsetField,
    start_fragment: OffsetField,
    end_fragment: OffsetField,
}

impl Envelope {
    fn parse(input: &[u8]) -> Result<Self, FormatError> {
        let header_probe = &input[..input.len().min(16 * 1024)];
        let start_html = parse_field(header_probe, b"StartHTML:")?;
        let end_html = parse_field(header_probe, b"EndHTML:")?;
        let start_fragment = parse_field(header_probe, b"StartFragment:")?;
        let end_fragment = parse_field(header_probe, b"EndFragment:")?;
        if start_html.value > header_probe.len() {
            return Err(FormatError::InvalidCfHtml(
                "StartHTML exceeds the bounded header".to_owned(),
            ));
        }
        if [&start_html, &end_html, &start_fragment, &end_fragment]
            .iter()
            .any(|field| field.digits.end > start_html.value)
        {
            return Err(FormatError::InvalidCfHtml(
                "offset field lies outside the header".to_owned(),
            ));
        }
        let header = &input[..start_html.value];

        if find_field(header, b"StartSelection:").is_some()
            || find_field(header, b"EndSelection:").is_some()
        {
            return Err(FormatError::InvalidCfHtml(
                "selection offsets are preserved by declining mutation".to_owned(),
            ));
        }
        if !(start_html.value <= start_fragment.value
            && start_fragment.value <= end_fragment.value
            && end_fragment.value <= end_html.value
            && end_html.value <= input.len())
        {
            return Err(FormatError::InvalidCfHtml(
                "offsets are out of bounds or out of order".to_owned(),
            ));
        }
        let html = &input[start_html.value..end_html.value];
        let relative_start = start_fragment.value - start_html.value;
        let relative_end = end_fragment.value - start_html.value;
        if relative_start < START_MARKER.len()
            || &html[relative_start - START_MARKER.len()..relative_start] != START_MARKER
            || relative_end + END_MARKER.len() > html.len()
            || &html[relative_end..relative_end + END_MARKER.len()] != END_MARKER
        {
            return Err(FormatError::InvalidCfHtml(
                "fragment offsets do not match the required markers".to_owned(),
            ));
        }
        Ok(Self {
            start_html,
            end_html,
            start_fragment,
            end_fragment,
        })
    }
}

fn parse_field(input: &[u8], name: &[u8]) -> Result<OffsetField, FormatError> {
    let matches = find_fields(input, name);
    if matches.len() > 1 {
        return Err(FormatError::InvalidCfHtml(format!(
            "duplicate {}",
            String::from_utf8_lossy(name)
        )));
    }
    let start = matches.first().copied().ok_or_else(|| {
        FormatError::InvalidCfHtml(format!("missing {}", String::from_utf8_lossy(name)))
    })? + name.len();
    let mut digits_start = start;
    while input.get(digits_start).is_some_and(u8::is_ascii_whitespace)
        && !matches!(input[digits_start], b'\r' | b'\n')
    {
        digits_start += 1;
    }
    let mut end = digits_start;
    while input.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    if end == digits_start {
        return Err(FormatError::InvalidCfHtml(format!(
            "{} is not a non-negative offset",
            String::from_utf8_lossy(name)
        )));
    }
    let value = std::str::from_utf8(&input[digits_start..end])?
        .parse::<usize>()
        .map_err(|_| FormatError::InvalidCfHtml("offset overflows usize".to_owned()))?;
    Ok(OffsetField {
        value,
        digits: digits_start..end,
    })
}

fn find_field(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    find_fields(haystack, needle).into_iter().next()
}

fn find_fields(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    haystack
        .windows(needle.len())
        .enumerate()
        .filter_map(|(index, window)| {
            (window == needle && (index == 0 || haystack[index - 1] == b'\n')).then_some(index)
        })
        .collect()
}

fn find_unique(haystack: &[u8], needle: &[u8]) -> Result<usize, FormatError> {
    let mut matches = haystack
        .windows(needle.len())
        .enumerate()
        .filter_map(|(index, window)| (window == needle).then_some(index));
    let first = matches
        .next()
        .ok_or_else(|| FormatError::InvalidCfHtml("missing fragment marker".to_owned()))?;
    if matches.next().is_some() {
        return Err(FormatError::InvalidCfHtml(
            "multiple fragment markers are unsupported".to_owned(),
        ));
    }
    Ok(first)
}

fn write_offset(buffer: &mut [u8], range: &Range<usize>, value: usize) -> Result<(), FormatError> {
    if range.start > range.end || range.end > buffer.len() {
        return Err(FormatError::InvalidCfHtml(
            "offset field lies outside the header".to_owned(),
        ));
    }
    let width = range.len();
    let encoded = value.to_string();
    if encoded.len() > width {
        return Err(FormatError::InvalidCfHtml(
            "rewritten offset exceeds its header field width".to_owned(),
        ));
    }
    buffer[range.clone()].fill(b'0');
    let start = range.end - encoded.len();
    buffer[start..range.end].copy_from_slice(encoded.as_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::config::InvisibleMode;

    use super::*;

    fn fixture(fragment: &str) -> Vec<u8> {
        let html =
            format!("<html><body><!--StartFragment-->{fragment}<!--EndFragment--></body></html>");
        let template = "Version:1.0\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
        let start_html = template.len();
        let start_fragment =
            start_html + html.find("<!--StartFragment-->").unwrap() + START_MARKER.len();
        let end_fragment = start_html + html.find("<!--EndFragment-->").unwrap();
        let end_html = start_html + html.len();
        let mut bytes = format!(
            "Version:1.0\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n{html}"
        )
        .into_bytes();
        bytes.push(0);
        bytes
    }

    #[test]
    fn recalculates_byte_offsets_after_utf8_change() {
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let original = fixture("é\u{200b}<b>x</b>");
        let (rewritten, stats) = sanitize_cf_html(&original, &config).unwrap();
        assert_eq!(stats.removed_invisible_characters, 1);
        assert!(
            std::str::from_utf8(&rewritten)
                .unwrap()
                .contains("é<b>x</b>")
        );
        Envelope::parse(&rewritten).unwrap();
    }

    #[test]
    fn rejects_inconsistent_offsets() {
        let mut invalid = fixture("hello");
        invalid[24..34].copy_from_slice(b"9999999999");
        assert!(sanitize_cf_html(&invalid, &Config::default()).is_err());
    }

    #[test]
    fn rejects_duplicate_or_non_header_offset_fields_without_panicking() {
        let original = fixture("hello");
        let start_html = Envelope::parse(&original).unwrap().start_html.value;

        let mut duplicate = original.clone();
        duplicate.splice(
            start_html..start_html,
            b"EndHTML:0000000000\r\n".iter().copied(),
        );
        assert!(sanitize_cf_html(&duplicate, &Config::default()).is_err());

        let hostile = b"Version:1.0\r\nStartHTML:0000000038\r\n<html>EndHTML:0000000099</html>";
        assert!(std::panic::catch_unwind(|| sanitize_cf_html(hostile, &Config::default())).is_ok());
        assert!(sanitize_cf_html(hostile, &Config::default()).is_err());
    }

    #[test]
    fn rewrites_only_the_declared_fragment() {
        let original = fixture("<p>https://fragment.test/?utm_source=drop</p>");
        let envelope = Envelope::parse(&original).unwrap();
        let html_start = envelope.start_html.value;
        let marker_start = html_start + "<html><body>".len();
        let mut with_context = original;
        with_context.splice(
            marker_start..marker_start,
            b"https://context.test/?utm_source=keep".iter().copied(),
        );
        let added = b"https://context.test/?utm_source=keep".len();
        for (name, value) in [
            (b"EndHTML:".as_slice(), envelope.end_html.value + added),
            (
                b"StartFragment:".as_slice(),
                envelope.start_fragment.value + added,
            ),
            (
                b"EndFragment:".as_slice(),
                envelope.end_fragment.value + added,
            ),
        ] {
            let field = parse_field(&with_context[..html_start], name).unwrap();
            write_offset(&mut with_context, &field.digits, value).unwrap();
        }
        let (rewritten, _) = sanitize_cf_html(&with_context, &Config::default()).unwrap();
        let output = std::str::from_utf8(&rewritten).unwrap();
        assert!(output.contains("https://context.test/?utm_source=keep"));
        assert!(output.contains("https://fragment.test/"));
        assert!(!output.contains("fragment.test/?utm_source"));
    }
}

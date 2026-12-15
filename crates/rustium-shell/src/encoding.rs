//! Text decoding for fetched bodies (ADR-0060).
//!
//! Determination order for documents follows the HTML standard's
//! encoding sniffing, restricted to what the shell can observe:
//! BOM, then the `charset` parameter of the response `Content-Type`
//! header, then a prescan of the first 1024 bytes for a
//! `<meta charset>` (or `http-equiv` content-type) declaration.
//! Subresource text (stylesheets, classic scripts) skips the prescan
//! step: BOM, then header.
//!
//! Deliberate deviation from the spec fallback: when no encoding is
//! determined and the bytes are valid UTF-8, UTF-8 wins instead of
//! the spec's windows-1252 default. Declared encodings always win,
//! so this only affects undeclared bodies, preserving the previous
//! lossy-UTF-8 behavior for them while invalid bytes decode as
//! windows-1252 rather than replacement characters.

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};

/// Decodes an HTML document body using BOM, response header, then
/// meta prescan (ADR-0060).
pub(crate) fn decode_document(bytes: &[u8], headers: &[(String, String)]) -> String {
    decode(bytes, headers, true)
}

/// Decodes subresource text using BOM, then response header.
pub(crate) fn decode_text(bytes: &[u8], headers: &[(String, String)]) -> String {
    decode(bytes, headers, false)
}

fn decode(bytes: &[u8], headers: &[(String, String)], prescan: bool) -> String {
    if let Some(encoding) = bom_encoding(bytes) {
        return encoding.decode_with_bom_removal(bytes).0.into_owned();
    }
    determine(bytes, headers, prescan).map_or_else(
        || match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => WINDOWS_1252.decode(bytes).0.into_owned(),
        },
        |encoding| encoding.decode(bytes).0.into_owned(),
    )
}

fn determine(
    bytes: &[u8],
    headers: &[(String, String)],
    prescan: bool,
) -> Option<&'static Encoding> {
    header_encoding(headers).or_else(|| {
        if prescan {
            prescan_meta_encoding(bytes)
        } else {
            None
        }
    })
}

fn bom_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some(UTF_8)
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some(encoding_rs::UTF_16LE)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some(encoding_rs::UTF_16BE)
    } else {
        None
    }
}

fn header_encoding(headers: &[(String, String)]) -> Option<&'static Encoding> {
    let content_type = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))?
        .1
        .as_str();
    content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        if name.trim().eq_ignore_ascii_case("charset") {
            label_encoding(value)
        } else {
            None
        }
    })
}

fn label_encoding(label: &str) -> Option<&'static Encoding> {
    let label = label
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'')
        .trim();
    Encoding::for_label(label.as_bytes())
}

/// Simplified HTML prescan over the first 1024 bytes: finds `<meta>`
/// tags and reads a `charset` token from the tag's attributes, which
/// covers both `<meta charset="...">` and the `content` attribute of
/// `<meta http-equiv="Content-Type" ...>`. A UTF-16 label found this
/// way maps to UTF-8, per the prescan algorithm.
fn prescan_meta_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    let window = &bytes[..bytes.len().min(1024)];
    let lower: Vec<u8> = window.iter().map(u8::to_ascii_lowercase).collect();
    let mut pos = 0_usize;
    while let Some(relative) = find_subslice(&lower[pos..], b"<meta") {
        let start = pos + relative;
        let after = start + b"<meta".len();
        match lower.get(after) {
            Some(byte) if byte.is_ascii_whitespace() || *byte == b'/' || *byte == b'>' => {}
            _ => {
                pos = after;
                continue;
            }
        }
        let end = lower[after..]
            .iter()
            .position(|&byte| byte == b'>')
            .map_or(lower.len(), |index| after + index);
        if let Some(encoding) = charset_in_tag(&lower[after..end]) {
            return Some(encoding);
        }
        pos = end.max(after);
    }
    None
}

fn charset_in_tag(tag: &[u8]) -> Option<&'static Encoding> {
    let mut search = tag;
    while let Some(relative) = find_subslice(search, b"charset") {
        let rest = &search[relative + b"charset".len()..];
        if let Some(encoding) = parse_charset_value(rest) {
            return Some(encoding);
        }
        search = &search[relative + b"charset".len()..];
    }
    None
}

/// Parses the `= value` suffix after a `charset` token (already
/// ASCII-lowercased): optional whitespace, `=`, optional whitespace,
/// optional quote, then the label token up to its delimiter.
fn parse_charset_value(rest: &[u8]) -> Option<&'static Encoding> {
    let rest = trim_ascii_start(rest);
    let rest = rest.strip_prefix(b"=")?;
    let rest = trim_ascii_start(rest);
    let (token, quote) = match rest.first() {
        Some(quote @ (b'"' | b'\'')) => (&rest[1..], Some(*quote)),
        Some(_) => (rest, None),
        None => return None,
    };
    let end = token
        .iter()
        .position(|&byte| {
            Some(byte) == quote
                || byte.is_ascii_whitespace()
                || matches!(byte, b';' | b'/' | b'>' | b'<')
        })
        .unwrap_or(token.len());
    let label = String::from_utf8_lossy(&token[..end]).into_owned();
    let encoding = label_encoding(&label)?;
    if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
        Some(UTF_8)
    } else {
        Some(encoding)
    }
}

fn trim_ascii_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::{decode_document, decode_text};

    fn headers(content_type: &str) -> Vec<(String, String)> {
        vec![("Content-Type".to_owned(), content_type.to_owned())]
    }

    /// "Привет" in windows-1251.
    const CP1251_PRIVET: &[u8] = &[0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2];

    #[test]
    fn header_charset_decodes_windows_1251() {
        let text = decode_document(CP1251_PRIVET, &headers("text/html; charset=windows-1251"));
        assert_eq!(text, "Привет");
    }

    #[test]
    fn header_charset_label_is_case_and_quote_insensitive() {
        let text = decode_document(
            CP1251_PRIVET,
            &headers("text/html; CHARSET=\"Windows-1251\""),
        );
        assert_eq!(text, "Привет");
    }

    #[test]
    fn meta_charset_decodes_windows_1251() {
        let mut bytes = b"<html><head><meta charset=\"windows-1251\"></head><body>".to_vec();
        bytes.extend_from_slice(CP1251_PRIVET);
        let text = decode_document(&bytes, &[]);
        assert!(text.ends_with("Привет"), "{text}");
    }

    #[test]
    fn http_equiv_meta_charset_decodes_windows_1251() {
        let mut bytes =
            b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1251\">"
                .to_vec();
        bytes.extend_from_slice(CP1251_PRIVET);
        let text = decode_document(&bytes, &[]);
        assert!(text.ends_with("Привет"), "{text}");
    }

    #[test]
    fn iso_8859_1_label_maps_to_windows_1252() {
        // 0x93 is a control in ISO-8859-1 but a quote in windows-1252;
        // the Encoding standard maps the label to windows-1252.
        let text = decode_document(&[0x93], &headers("text/html; charset=iso-8859-1"));
        assert_eq!(text, "\u{201C}");
    }

    #[test]
    fn utf16_bom_decodes_via_bom_sniffing() {
        let mut bytes = vec![0xFF, 0xFE];
        for ch in "Hi".encode_utf16() {
            bytes.extend_from_slice(&ch.to_le_bytes());
        }
        assert_eq!(decode_document(&bytes, &[]), "Hi");
    }

    #[test]
    fn undeclared_valid_utf8_is_preserved() {
        assert_eq!(decode_document("Привет".as_bytes(), &[]), "Привет");
    }

    #[test]
    fn undeclared_invalid_utf8_falls_back_to_windows_1252() {
        assert_eq!(decode_document(&[0xE9], &[]), "é");
    }

    #[test]
    fn meta_utf16_label_is_treated_as_utf8() {
        let mut bytes = b"<meta charset=\"utf-16\">".to_vec();
        bytes.extend_from_slice("Привет".as_bytes());
        let text = decode_document(&bytes, &[]);
        assert!(text.ends_with("Привет"), "{text}");
    }

    #[test]
    fn subresource_text_uses_header_but_not_meta_prescan() {
        let mut bytes = b"<meta charset=\"utf-8\">".to_vec();
        bytes.extend_from_slice(CP1251_PRIVET);
        let no_header = decode_text(&bytes, &[]);
        assert!(!no_header.contains("Привет"), "{no_header}");
        let with_header = decode_text(&bytes, &headers("text/css; charset=windows-1251"));
        assert!(with_header.ends_with("Привет"), "{with_header}");
    }
}

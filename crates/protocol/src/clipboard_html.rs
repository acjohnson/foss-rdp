//! Win32 `HTML Format` container codec. This only handles framing; an extracted
//! fragment is untrusted HTML and must be sanitized before republishing it.

pub const MAX_HTML_BYTES: usize = 256 * 1024;
const MAX_HEADER_BYTES: usize = 4096;
const PREFIX: &str = "<html><body><!--StartFragment-->";
const SUFFIX: &str = "<!--EndFragment--></body></html>";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum HtmlFormatError {
    Oversized,
    InvalidHeader,
    InvalidFragment,
}

/// Accept a conservative subset of clipboard HTML. Only attribute-free
/// formatting elements are emitted; other markup is shown as literal text.
/// This is not a general-purpose HTML sanitizer and does not preserve links.
pub fn sanitize_fragment(fragment: &str) -> Result<String, HtmlFormatError> {
    if fragment.len() > MAX_HTML_BYTES {
        return Err(HtmlFormatError::Oversized);
    }
    if fragment.contains('\0') {
        return Err(HtmlFormatError::InvalidFragment);
    }
    const TAGS: &[&str] = &[
        "b",
        "strong",
        "i",
        "em",
        "u",
        "s",
        "p",
        "div",
        "span",
        "br",
        "ul",
        "ol",
        "li",
        "blockquote",
        "pre",
        "code",
        "sub",
        "sup",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
    ];
    let mut out = String::with_capacity(fragment.len());
    let mut remaining = fragment;
    while let Some((text, markup)) = remaining.split_once('<') {
        out.push_str(text);
        remaining = markup;
        // No attributes, comments, raw-text elements, or foreign namespaces.
        // Looking ahead only a few bytes also avoids repeatedly scanning the
        // remainder of the input when malformed markup contains many '<'s.
        let end = markup.bytes().take(16).position(|byte| byte == b'>');
        if let Some(end) = end {
            let token = &markup[..end];
            let name = token.strip_prefix('/').unwrap_or(token);
            if TAGS.contains(&name) && token != "/br" {
                out.push('<');
                out.push_str(token);
                out.push('>');
                remaining = &markup[end + 1..];
                continue;
            }
        }
        out.push_str("&lt;");
        if out.len() > MAX_HTML_BYTES {
            return Err(HtmlFormatError::Oversized);
        }
    }
    out.push_str(remaining);
    if out.len() > MAX_HTML_BYTES {
        return Err(HtmlFormatError::Oversized);
    }
    Ok(out)
}

fn header(start: usize, end: usize, fragment_start: usize, fragment_end: usize) -> String {
    format!(
        "Version:1.0\r\nStartHTML:{start:010}\r\nEndHTML:{end:010}\r\n\
         StartFragment:{fragment_start:010}\r\nEndFragment:{fragment_end:010}\r\n"
    )
}

/// Wrap previously sanitized UTF-8 HTML for the Win32 registered clipboard
/// format. Offsets are byte positions and exclude the terminating NUL.
pub fn encode_win32_html(fragment: &str) -> Result<Vec<u8>, HtmlFormatError> {
    if fragment.len() > MAX_HTML_BYTES {
        return Err(HtmlFormatError::Oversized);
    }
    if fragment.contains('\0') {
        return Err(HtmlFormatError::InvalidFragment);
    }
    let start = header(0, 0, 0, 0).len();
    let fragment_start = start + PREFIX.len();
    let fragment_end = fragment_start + fragment.len();
    let end = fragment_end + SUFFIX.len();
    let mut result = Vec::with_capacity(end + 1);
    result.extend_from_slice(header(start, end, fragment_start, fragment_end).as_bytes());
    result.extend_from_slice(PREFIX.as_bytes());
    result.extend_from_slice(fragment.as_bytes());
    result.extend_from_slice(SUFFIX.as_bytes());
    result.push(0);
    Ok(result)
}

/// Extract a bounded UTF-8 fragment from a Win32 clipboard allocation. This
/// ignores trailing allocation padding and does not export SourceURL metadata.
pub fn decode_win32_html(data: &[u8]) -> Result<&str, HtmlFormatError> {
    let mut fields = [None; 4];
    let names: [&[u8]; 4] = [b"StartHTML", b"EndHTML", b"StartFragment", b"EndFragment"];
    let limit = data.len().min(MAX_HEADER_BYTES);
    let mut cursor = 0;
    while cursor < limit {
        let boundary = fields[0]
            .unwrap_or(limit)
            .min(fields[2].unwrap_or(limit))
            .min(limit);
        if cursor >= boundary {
            break;
        }
        let Some(newline) = data[cursor..boundary]
            .iter()
            .position(|&byte| byte == b'\n')
        else {
            break;
        };
        let next = cursor + newline + 1;
        let line = &data[cursor..next - 1];
        cursor = next;
        let Some(split) = line.iter().position(|&byte| byte == b':') else {
            continue;
        };
        let Some(index) = names.iter().position(|name| *name == &line[..split]) else {
            continue;
        };
        if fields[index].is_some() {
            return Err(HtmlFormatError::InvalidHeader);
        }
        let value = std::str::from_utf8(&line[split + 1..])
            .map_err(|_| HtmlFormatError::InvalidHeader)?
            .trim();
        let value = if index < 2 && value == "-1" {
            // Some apps omit the surrounding HTML context. The fragment
            // offsets are still mandatory and independently validated.
            usize::MAX
        } else if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
            value.parse().map_err(|_| HtmlFormatError::InvalidHeader)?
        } else {
            return Err(HtmlFormatError::InvalidHeader);
        };
        fields[index] = Some(value);
    }
    let [Some(start), Some(end), Some(first), Some(last)] = fields else {
        return Err(HtmlFormatError::InvalidHeader);
    };
    let no_context = start == usize::MAX && end == usize::MAX;
    if cursor > first || first > last || last > data.len() {
        return Err(HtmlFormatError::InvalidHeader);
    }
    if !no_context && (cursor > start || start > first || last > end || end > data.len()) {
        return Err(HtmlFormatError::InvalidHeader);
    }
    if last - first > MAX_HTML_BYTES {
        return Err(HtmlFormatError::Oversized);
    }
    let fragment =
        std::str::from_utf8(&data[first..last]).map_err(|_| HtmlFormatError::InvalidFragment)?;
    if fragment.contains('\0') {
        return Err(HtmlFormatError::InvalidFragment);
    }
    Ok(fragment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_only_emits_inert_attribute_free_tags() {
        let input = "<b>bold &amp; italic <i>yes</i></b><img src=x onerror=y><script>x</script>";
        let output = sanitize_fragment(input).unwrap();
        assert_eq!(
            output,
            "<b>bold &amp; italic <i>yes</i></b>&lt;img src=x onerror=y>&lt;script>x&lt;/script>"
        );
        assert_eq!(sanitize_fragment(&output).unwrap(), output);
        assert_eq!(
            sanitize_fragment(&"<".repeat(MAX_HTML_BYTES)),
            Err(HtmlFormatError::Oversized)
        );
    }

    #[test]
    fn offsets_are_bytes_and_nul_is_not_part_of_fragment() {
        let html = "<b>日本語 📝</b>\r\n<a href=\"https://example.com\">link</a>";
        let mut wire = encode_win32_html(html).unwrap();
        assert_eq!(wire.last(), Some(&0));
        wire.extend_from_slice(&[0xff; 12]);
        assert_eq!(decode_win32_html(&wire), Ok(html));
    }

    #[test]
    fn invalid_offsets_utf8_and_allocation_truncation_are_rejected() {
        let mut wire = encode_win32_html("é").unwrap();
        let offset = header(0, 0, 0, 0).len() + PREFIX.len();
        wire[offset] = 0xff;
        assert_eq!(
            decode_win32_html(&wire),
            Err(HtmlFormatError::InvalidFragment)
        );
        assert_eq!(
            decode_win32_html(&wire[..offset]),
            Err(HtmlFormatError::InvalidHeader)
        );
        let invalid = header(0, 1, usize::MAX, usize::MAX);
        assert_eq!(
            decode_win32_html(invalid.as_bytes()),
            Err(HtmlFormatError::InvalidHeader)
        );
    }

    #[test]
    fn oversized_and_embedded_nul_fragments_are_rejected() {
        assert_eq!(
            encode_win32_html("a\0b"),
            Err(HtmlFormatError::InvalidFragment)
        );
        assert_eq!(
            encode_win32_html(&"a".repeat(MAX_HTML_BYTES + 1)),
            Err(HtmlFormatError::Oversized)
        );
    }
}

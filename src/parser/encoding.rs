//! Input encoding detection and transcoding to UTF-8.
//!
//! The parsers work on UTF-8 internally. This module sniffs the BOM and the
//! XML declaration's `encoding` pseudo-attribute and transcodes non-UTF-8
//! input up front, so the rest of the pipeline never sees other encodings.

use std::borrow::Cow;

use std::io::{self, BufRead, Read};

use encoding_rs::{Decoder, Encoding};

/// Transcodes `input` to UTF-8 when it is recognizably in another encoding;
/// returns the input unchanged otherwise.
pub(crate) fn to_utf8(input: &[u8]) -> Cow<'_, [u8]> {
    match detect(input) {
        Some(encoding) => transcode(encoding, input),
        None => Cow::Borrowed(input),
    }
}

/// The encoding other than UTF-8 that the start of `input` is recognizably
/// in: by its BOM, by the `<` of a BOM-less UTF-16 prolog, or by the XML
/// declaration's `encoding`. `None` for UTF-8 and for anything else.
fn detect(input: &[u8]) -> Option<&'static Encoding> {
    // BOM-based detection (UTF-8 BOM is handled by quick-xml itself).
    if let Some((encoding, _)) = Encoding::for_bom(input) {
        return (encoding != encoding_rs::UTF_8).then_some(encoding);
    }

    // BOM-less UTF-16 detection via the mandatory '<' of the prolog.
    if input.len() >= 2 {
        if input[0] == 0x3C && input[1] == 0x00 {
            return Some(encoding_rs::UTF_16LE);
        }
        if input[0] == 0x00 && input[1] == 0x3C {
            return Some(encoding_rs::UTF_16BE);
        }
    }

    // ASCII-compatible prolog: honor the declared encoding.
    let label = declared_encoding(input)?;
    let lower = label.to_ascii_lowercase();
    if lower == "utf-8" || lower == "us-ascii" || lower == "ascii" {
        return None;
    }
    Encoding::for_label(label.as_bytes()).filter(|&encoding| encoding != encoding_rs::UTF_8)
}

/// Reads `inner` as UTF-8: decoded from the encoding [`to_utf8`] would
/// detect at its start, with malformed sequences replaced by U+FFFD.
///
/// For the scans that read only the prolog and the root start tag of a
/// stream: quick-xml rejects bytes that are not UTF-8, which those scans
/// used to read past. The encoding is detected from the first chunk `inner`
/// fills; UTF-8 input, BOM included, passes through unchanged.
pub(crate) struct Utf8Reader<R> {
    inner: R,
    decoder: Option<Decoder>,
    /// Decoded bytes; `decoded[pos..]` are not consumed yet.
    decoded: Vec<u8>,
    pos: usize,
    done: bool,
}

impl<R: BufRead> Utf8Reader<R> {
    /// Wraps `inner`.
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            decoder: None,
            decoded: Vec::new(),
            pos: 0,
            done: false,
        }
    }
}

impl<R: BufRead> BufRead for Utf8Reader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        /// Input decoded per call, so a large in-memory input is not
        /// decoded as a whole when only its start is read.
        const CHUNK: usize = 8 * 1024;
        while self.pos == self.decoded.len() && !self.done {
            let input = self.inner.fill_buf()?;
            let last = input.is_empty();
            let input = &input[..input.len().min(CHUNK)];
            let decoder = self.decoder.get_or_insert_with(|| match detect(input) {
                Some(encoding) => encoding.new_decoder(),
                None => encoding_rs::UTF_8.new_decoder_without_bom_handling(),
            });
            let capacity = decoder
                .max_utf8_buffer_length(input.len())
                .unwrap_or(input.len() * 3 + 16);
            self.decoded.clear();
            self.decoded.resize(capacity, 0);
            let (_, read, written, _) = decoder.decode_to_utf8(input, &mut self.decoded, last);
            self.decoded.truncate(written);
            self.pos = 0;
            self.inner.consume(read);
            self.done = last;
        }
        Ok(&self.decoded[self.pos..])
    }

    fn consume(&mut self, amt: usize) {
        self.pos = (self.pos + amt).min(self.decoded.len());
    }
}

impl<R: BufRead> Read for Utf8Reader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let available = self.fill_buf()?;
        let n = available.len().min(buf.len());
        buf[..n].copy_from_slice(&available[..n]);
        self.consume(n);
        Ok(n)
    }
}

/// Extracts the `encoding` pseudo-attribute from an ASCII-compatible XML
/// declaration at the start of the input.
fn declared_encoding(input: &[u8]) -> Option<String> {
    let head = &input[..input.len().min(256)];
    if !head.starts_with(b"<?xml") {
        return None;
    }
    let end = head.windows(2).position(|w| w == b"?>")?;
    let decl = std::str::from_utf8(&head[..end]).ok()?;
    let pos = decl.find("encoding")?;
    let rest = decl[pos + "encoding".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let value = &rest[1..];
    let close = value.find(quote)?;
    Some(value[..close].to_string())
}

fn transcode<'a>(encoding: &'static Encoding, input: &'a [u8]) -> Cow<'a, [u8]> {
    let (text, _, _) = encoding.decode(input);
    Cow::Owned(text.into_owned().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_input_is_borrowed() {
        let xml = b"<?xml version=\"1.0\"?><root/>";
        assert!(matches!(to_utf8(xml), Cow::Borrowed(_)));
    }

    #[test]
    fn utf16le_bom_is_transcoded() {
        let text = "<?xml version=\"1.0\"?><root>\u{e9}</root>";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let out = to_utf8(&bytes);
        assert_eq!(std::str::from_utf8(&out).unwrap(), text);
    }

    #[test]
    fn bomless_utf16be_is_transcoded() {
        let text = "<?xml version=\"1.0\"?><root/>";
        let mut bytes = Vec::new();
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        let out = to_utf8(&bytes);
        assert_eq!(std::str::from_utf8(&out).unwrap(), text);
    }

    #[test]
    fn declared_latin1_is_transcoded() {
        let xml = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><root>\xe9</root>";
        let out = to_utf8(xml);
        assert_eq!(
            std::str::from_utf8(&out).unwrap(),
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><root>\u{e9}</root>"
        );
    }

    fn read_utf8(input: &[u8], capacity: usize) -> String {
        let mut out = String::new();
        Utf8Reader::new(io::BufReader::with_capacity(capacity, input))
            .read_to_string(&mut out)
            .unwrap();
        out
    }

    #[test]
    fn utf8_reader_passes_utf8_through() {
        let xml = "\u{feff}<?xml version=\"1.0\"?><root a=\"\u{3042}\"/>";
        for capacity in [1, 2, 7, 64] {
            assert_eq!(
                read_utf8(xml.as_bytes(), capacity),
                xml,
                "capacity {capacity}"
            );
        }
    }

    #[test]
    fn utf8_reader_decodes_the_detected_encoding() {
        let xml = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><root>\xe9</root>";
        assert_eq!(
            read_utf8(xml, 64),
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><root>\u{e9}</root>"
        );
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in "<root/>".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(read_utf8(&utf16, 64), "<root/>");
    }

    #[test]
    fn utf8_reader_replaces_malformed_bytes() {
        assert_eq!(
            read_utf8(b"<!-- \xff --><root/>", 4),
            "<!-- \u{fffd} --><root/>"
        );
    }
}

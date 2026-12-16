//! Joins the text pieces quick-xml reports around references.
//!
//! quick-xml reports a reference in text (`&amp;`, `&#38;`, `&custom;`) as an
//! [`Event::GeneralRef`] of its own and splits the text around it into
//! several [`Event::Text`] events. fastxml checks and expands references
//! itself, on the raw text of a whole text run (see [`super::expand`]). The
//! readers here therefore join a run of text and reference events back into
//! one `Text` event that holds the raw text, references included.
//!
//! A run is joined only while the input continues with more text: after a
//! text piece or a reference, the next byte is either `<`, which starts
//! markup, or the start of the next piece. Text without references is read
//! as a single piece and passes through without a copy.
//!
//! Joining needs quick-xml to report every byte of the text, so readers are
//! [configured](configure) to report a `&` without a closing `;` as text,
//! and not to trim the pieces. [`trim`] trims a whole run instead.

use std::borrow::Cow;
use std::io::BufRead;

use quick_xml::Reader;
use quick_xml::events::{BytesText, Event};

/// Configures `reader` for joining: every byte of text reported, no piece
/// trimmed.
pub(crate) fn configure<R>(reader: &mut Reader<R>) {
    let config = reader.config_mut();
    config.allow_dangling_amp = true;
    config.trim_text(false);
}

/// Reads the next event into `buf`, joining a run of text and references.
pub(crate) fn read_event_into<'b, R: BufRead>(
    reader: &mut Reader<R>,
    buf: &'b mut Vec<u8>,
) -> quick_xml::Result<Event<'b>> {
    let event = reader.read_event_into(buf)?;
    join(reader, event)
}

/// Reads the next event of an in-memory input in place, joining a run of
/// text and references.
pub(crate) fn read_event<'i>(reader: &mut Reader<&'i [u8]>) -> quick_xml::Result<Event<'i>> {
    let event = reader.read_event()?;
    join(reader, event)
}

/// Joins `first` with the text and references that follow it.
fn join<'b, R: BufRead>(reader: &mut Reader<R>, first: Event<'b>) -> quick_xml::Result<Event<'b>> {
    match first {
        Event::Text(_) if !more_text(reader) => Ok(first),
        Event::Text(_) | Event::GeneralRef(_) => {
            let mut text = String::new();
            push_piece(&mut text, &first);
            let mut scratch = Vec::new();
            while more_text(reader) {
                scratch.clear();
                let piece = reader.read_event_into(&mut scratch)?;
                push_piece(&mut text, &piece);
            }
            Ok(Event::Text(BytesText::from_escaped(text)))
        }
        other => Ok(other),
    }
}

/// Whether the text run goes on: the input continues, and not with markup.
fn more_text<R: BufRead>(reader: &mut Reader<R>) -> bool {
    // A read error is left for the next read to report.
    matches!(reader.get_mut().fill_buf(), Ok(rest) if rest.first().is_some_and(|&b| b != b'<'))
}

/// Appends a piece of a text run as it was written.
fn push_piece(text: &mut String, piece: &Event<'_>) {
    match piece {
        Event::Text(t) => text.push_str(t),
        Event::GeneralRef(r) => {
            text.push('&');
            text.push_str(r);
            text.push(';');
        }
        // Before the next `<`, quick-xml reads only text and references.
        other => unreachable!("expected text or a reference in a text run, got {other:?}"),
    }
}

/// Replaces the predefined entities and the character references in `raw`
/// text, as quick-xml 0.37 unescaped text events and attribute values.
///
/// quick-xml's `Attribute::unescape_value` now also normalizes whitespace,
/// so attribute values are unescaped here too, to keep them as they were.
pub(crate) fn unescape(raw: &str) -> quick_xml::Result<Cow<'_, str>> {
    quick_xml::escape::unescape(raw).map_err(quick_xml::Error::Escape)
}

/// Trims XML whitespace from both ends of a text run, as quick-xml's
/// `trim_text(true)` trimmed a whole text event; `None` when nothing is left.
pub(crate) fn trim(text: BytesText<'_>) -> Option<BytesText<'_>> {
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    match text.into_inner() {
        Cow::Borrowed(s) => {
            let s = s.trim_matches(is_space);
            (!s.is_empty()).then(|| BytesText::from_escaped(s))
        }
        Cow::Owned(s) => {
            let t = s.trim_matches(is_space);
            (!t.is_empty()).then(|| BytesText::from_escaped(t.to_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events of `xml` read in place, text as written.
    fn events(xml: &str) -> Vec<String> {
        let mut reader = Reader::from_str(xml);
        configure(&mut reader);
        let mut out = Vec::new();
        loop {
            match read_event(&mut reader).unwrap() {
                Event::Eof => break,
                Event::Text(t) => out.push(format!("text:{}", &*t)),
                Event::Start(s) => out.push(format!("start:{}", s.name().as_ref())),
                Event::End(e) => out.push(format!("end:{}", e.name().as_ref())),
                other => out.push(format!("{other:?}")),
            }
        }
        out
    }

    /// The same, read through a buffer that is filled `chunk` bytes at a time.
    fn buffered_events(xml: &str, chunk: usize) -> Vec<String> {
        let input = std::io::BufReader::with_capacity(chunk, xml.as_bytes());
        let mut reader = Reader::from_reader(input);
        configure(&mut reader);
        let mut buf = Vec::new();
        let mut out = Vec::new();
        loop {
            buf.clear();
            match read_event_into(&mut reader, &mut buf).unwrap() {
                Event::Eof => break,
                Event::Text(t) => out.push(format!("text:{}", &*t)),
                Event::Start(s) => out.push(format!("start:{}", s.name().as_ref())),
                Event::End(e) => out.push(format!("end:{}", e.name().as_ref())),
                other => out.push(format!("{other:?}")),
            }
        }
        out
    }

    #[test]
    fn joins_text_around_references() {
        let xml = "<a>x &amp; y&#38;&e;z</a>";
        let expected = ["start:a", "text:x &amp; y&#38;&e;z", "end:a"];
        assert_eq!(events(xml), expected);
        for chunk in 1..=xml.len() {
            assert_eq!(buffered_events(xml, chunk), expected, "chunk {chunk}");
        }
    }

    #[test]
    fn keeps_a_dangling_ampersand_as_text() {
        for (xml, text) in [
            ("<a>x & y</a>", "text:x & y"),
            ("<a>&x&amp;</a>", "text:&x&amp;"),
            ("<a>&</a>", "text:&"),
        ] {
            assert_eq!(events(xml), ["start:a", text, "end:a"], "{xml}");
            assert_eq!(buffered_events(xml, 2), ["start:a", text, "end:a"], "{xml}");
        }
        assert_eq!(events("<a/>tail &x").last().unwrap(), "text:tail &x");
    }

    #[test]
    fn text_without_references_is_borrowed() {
        let mut reader = Reader::from_str("<a>plain</a>");
        configure(&mut reader);
        read_event(&mut reader).unwrap();
        match read_event(&mut reader).unwrap() {
            Event::Text(t) => assert!(matches!(t.into_inner(), Cow::Borrowed("plain"))),
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn trims_a_whole_run() {
        let text = |s: &'static str| BytesText::from_escaped(s);
        assert_eq!(trim(text("  a &amp; b \n")).as_deref(), Some("a &amp; b"));
        assert_eq!(trim(text(" \t\r\n ")), None);
        assert_eq!(trim(text("\u{a0}a")).as_deref(), Some("\u{a0}a"));
    }
}

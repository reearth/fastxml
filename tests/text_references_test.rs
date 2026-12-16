//! Text around references, attribute values and lenient prolog scans read
//! the same as with quick-xml 0.37.
//!
//! quick-xml reports each reference in text as an event of its own and
//! checks UTF-8 as it reads; fastxml joins the pieces back into one run of
//! text, so values, positions and errors stay as they were.

use std::io::Cursor;

use fastxml::event::XmlEvent;
use fastxml::transform::Transformer;
use fastxml::{Parser, ParserOptions, XmlDocument, XmlNode};

/// `(name, line, column)` of every element, in document order.
fn element_positions(doc: &XmlDocument) -> Vec<(String, Option<usize>, Option<usize>)> {
    fn walk(node: &XmlNode, out: &mut Vec<(String, Option<usize>, Option<usize>)>) {
        if node.get_type() == fastxml::NodeType::Element {
            out.push((node.get_name(), node.line(), node.column()));
        }
        for child in node.get_child_nodes() {
            walk(&child, out);
        }
    }
    let mut out = Vec::new();
    walk(&doc.document_node(), &mut out);
    out
}

/// `(name, line, column)` of every start tag the streaming parser reports.
fn streamed_positions(xml: &str) -> Vec<(String, Option<usize>, Option<usize>)> {
    let mut out = Vec::new();
    Parser::from_reader(Cursor::new(xml.as_bytes()))
        .for_each_event(|event| {
            if let XmlEvent::StartElement {
                name, line, column, ..
            } = event
            {
                out.push((name.to_string(), *line, *column));
            }
            Ok(())
        })
        .unwrap();
    out
}

fn positions(list: &[(&str, usize, usize)]) -> Vec<(String, Option<usize>, Option<usize>)> {
    list.iter()
        .map(|(name, line, column)| (name.to_string(), Some(*line), Some(*column)))
        .collect()
}

#[test]
fn text_with_references_is_one_text_node() {
    let doc = Parser::from("<r>x &amp; y&#33;&#x3C;z</r>".as_bytes())
        .parse()
        .unwrap();
    let root = doc.get_root_element().unwrap();
    let children = root.get_child_nodes();
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].get_content().as_deref(), Some("x & y!<z"));
}

#[test]
fn elements_from_an_entity_in_text_keep_their_position() {
    // An element an entity reference expands to is placed just past the
    // `<` that ends the text holding the reference.
    let cases = [
        (
            "<!DOCTYPE r [<!ENTITY e \"<b/>\">]>\n<r>x &amp; y\n  &e;</r>",
            positions(&[("r", 2, 4), ("b", 3, 7)]),
        ),
        (
            "<!DOCTYPE r [<!ENTITY e \"<b/>\">]><r>&e;<c/></r>",
            positions(&[("r", 1, 37), ("b", 1, 41), ("c", 1, 44)]),
        ),
    ];
    for (xml, expected) in cases {
        let slice = Parser::from(xml.as_bytes()).parse().unwrap();
        assert_eq!(element_positions(&slice), expected, "{xml}");
        let reader = Parser::from_reader(Cursor::new(xml.as_bytes()))
            .parse()
            .unwrap();
        assert_eq!(element_positions(&reader), expected, "{xml}");
        assert_eq!(streamed_positions(xml), expected, "{xml}");
    }
}

#[test]
fn trimming_keeps_the_space_around_references() {
    let options = ParserOptions {
        trim_text: true,
        ..ParserOptions::default()
    };
    let xml = "<r> a &amp; b <i>\n</i></r>";
    let doc = Parser::from(xml.as_bytes())
        .options(options.clone())
        .parse()
        .unwrap();
    let root = doc.get_root_element().unwrap();
    let children = root.get_child_nodes();
    assert_eq!(children.len(), 2, "whitespace-only text is dropped");
    assert_eq!(children[0].get_content().as_deref(), Some("a & b"));
    let reader = Parser::from_reader(Cursor::new(xml.as_bytes()))
        .options(options)
        .parse()
        .unwrap();
    let root = reader.get_root_element().unwrap();
    assert_eq!(
        root.get_child_nodes()[0].get_content().as_deref(),
        Some("a & b")
    );
}

#[test]
fn an_unterminated_reference_reports_the_same_error() {
    let message = "parse error: text decode error: '&' must start a reference terminated by ';'";
    let err = Parser::from("<r>x & y</r>".as_bytes()).parse().unwrap_err();
    assert_eq!(err.to_string(), message);
    let err = Parser::from_reader(Cursor::new("<r>x & y</r>".as_bytes()))
        .for_each_event(|_| Ok(()))
        .unwrap_err();
    assert_eq!(err.to_string(), message);
}

#[test]
fn transforms_read_text_around_references() {
    let xml = "<r><a>x &amp; y</a><b>&#x3C;&#60;z</b></r>";
    let contents = Transformer::from(xml)
        .collect("//r/*", |node| node.get_content())
        .unwrap();
    assert_eq!(
        contents,
        vec![Some("x & y".to_string()), Some("<<z".to_string())]
    );
    // Unmatched text is echoed as written.
    let out = Transformer::from(xml)
        .on("//b", |node| node.set_attribute("seen", "1"))
        .to_string()
        .unwrap();
    assert_eq!(out, "<r><a>x &amp; y</a><b seen=\"1\">&lt;&lt;z</b></r>");
}

#[test]
fn transforms_keep_literal_whitespace_in_attribute_values() {
    // Attribute values are unescaped only, not normalized.
    let values = Transformer::from("<r a=\"x\ny\tz &amp; w\"/>")
        .collect("/r", |node| node.get_attribute("a"))
        .unwrap();
    assert_eq!(values, vec![Some("x\ny\tz & w".to_string())]);
}

#[test]
fn schema_locations_are_read_past_bytes_that_are_not_utf8() {
    // A Shift_JIS comment before the root element.
    let xml = b"<?xml version=\"1.0\" encoding=\"Shift_JIS\"?>\n<!-- \x82\xa0 -->\n\
        <r xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"urn:a a.xsd\"/>";
    let locations = fastxml::parser::parse_schema_locations_from_reader(Cursor::new(xml)).unwrap();
    assert_eq!(locations, vec![("urn:a".to_string(), "a.xsd".to_string())]);
    // An undeclared Latin-1 byte before the root element is read past too.
    let xml = b"<!-- \xe9 --><r xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"urn:b b.xsd\"/>";
    let locations = fastxml::parser::parse_schema_locations_from_reader(Cursor::new(xml)).unwrap();
    assert_eq!(locations, vec![("urn:b".to_string(), "b.xsd".to_string())]);
}

#[test]
fn bytes_that_are_not_utf8_are_a_utf8_error() {
    // Read from a stream, the input is not transcoded: invalid UTF-8 is
    // reported as `Error::Utf8`, as before.
    let err = Parser::from_reader(Cursor::new(b"<r>\xff</r>".as_slice()))
        .parse()
        .unwrap_err();
    assert!(matches!(err, fastxml::Error::Utf8(_)), "{err:?}");
}

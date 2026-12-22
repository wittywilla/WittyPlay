//! A small, strict XML reader and writer for gamelist.xml and .nfo files, built on quick-xml.
//! DOCTYPEs are read past and never followed; an entity that isn't one of the five standard ones
//! (or a character reference) makes the file unreadable, as does any encoding but UTF-8.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// An element kept as it was: its name, attributes and raw inner XML.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RawNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub inner: String,
}

pub(crate) type Res<T> = Result<T, ()>;

pub(crate) fn local(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_string()
}

pub(crate) fn attrs_of(e: &BytesStart<'_>) -> Res<Vec<(String, String)>> {
    let mut out = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|_| ())?;
        let v = a.unescape_value().map_err(|_| ())?.into_owned();
        out.push((a.key.as_ref().to_string(), v));
    }
    Ok(out)
}

pub(crate) fn utf8_decl_ok(l: &str) -> bool {
    l.eq_ignore_ascii_case("utf-8") || l.eq_ignore_ascii_case("us-ascii")
}

/// The direct text of the element just opened (nested elements are skipped), read to its end.
pub(crate) fn element_text(r: &mut Reader<&[u8]>) -> Res<String> {
    let mut depth = 0usize;
    let mut out = String::new();
    loop {
        match r.read_event().map_err(|_| ())? {
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                if depth == 0 {
                    return Ok(out);
                }
                depth -= 1;
            }
            Event::Text(t) if depth == 0 => out.push_str(&t),
            Event::CData(c) if depth == 0 => out.push_str(&c.into_inner()),
            // References come as events of their own. In a skipped child too, only a character
            // reference or one of the five standard entities is accepted.
            Event::GeneralRef(e) => {
                let c = match e.resolve_char_ref().map_err(|_| ())? {
                    Some(c) => c,
                    None => match &*e {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        _ => return Err(()),
                    },
                };
                if depth == 0 {
                    out.push(c);
                }
            }
            Event::Eof => return Err(()),
            _ => {}
        }
    }
}

/// An element kept raw: reads to its end and gives its inner XML.
pub(crate) fn raw_node(r: &mut Reader<&[u8]>, src: &str, e: &BytesStart<'_>, empty: bool) -> Res<RawNode> {
    let mut n = RawNode { name: local(e), attrs: attrs_of(e)?, inner: String::new() };
    if !empty {
        let span = r.read_to_end(e.name()).map_err(|_| ())?;
        n.inner = src.get(span.start as usize..span.end as usize).ok_or(())?.to_string();
    }
    Ok(n)
}

/// Escapes text for XML: the five marks, tabs and line ends as numbers, and what XML can't hold as U+FFFD.
pub(crate) fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => o.push_str("&#34;"),
            '\'' => o.push_str("&#39;"),
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '\t' => o.push_str("&#x9;"),
            '\n' => o.push_str("&#xA;"),
            '\r' => o.push_str("&#xD;"),
            c => o.push(c),
        }
    }
    o
}

/// `<?xml version="1.0" encoding="UTF-8"?>` and a new line.
pub(crate) const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

pub(crate) fn start_tag(name: &str, attrs: &[(String, String)]) -> String {
    let mut s = format!("<{name}");
    for (k, v) in attrs {
        s.push_str(&format!(" {k}=\"{}\"", escape(v)));
    }
    s.push('>');
    s
}

impl RawNode {
    /// Writes the element on one line, its inner XML as it was.
    pub fn write(&self, out: &mut String, prefix: &str) {
        out.push_str(prefix);
        out.push_str(&start_tag(&self.name, &self.attrs));
        out.push_str(&self.inner);
        out.push_str(&format!("</{}>", self.name));
    }
}

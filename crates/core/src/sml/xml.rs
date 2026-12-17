//! SML messages: XML documents with an `<sml>` root.
//!
//! A call looks like
//! `<sml smlversion="1.0.0" doctype="call" id="7"><command name="cmdline" output="raw"><arg param="agent" type="string">soar</arg>...</command></sml>`
//! and its response carries `ack="7"` and a `<result>` (and an `<error>` if
//! the call failed). Events from the kernel are calls with the command name
//! `event`; an XML trace event carries a `<trace>` element beside the command.

use std::fmt::Write as _;

/// An owned XML element.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// The element's own text (not its children's).
    pub text: String,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// The value of `<arg param="name">` among the children.
    pub fn arg(&self, param: &str) -> Option<&str> {
        self.children
            .iter()
            .find(|c| c.name == "arg" && c.attr("param") == Some(param))
            .map(|c| c.text.as_str())
    }

    /// All the element's text, its children's included, in document order.
    pub fn all_text(&self) -> String {
        let mut out = self.text.clone();
        for c in &self.children {
            out.push_str(&c.all_text());
        }
        out
    }

    pub fn parse(xml: &str) -> Result<Element, String> {
        let xml = replace_forbidden_chars(xml);
        let xml = protect_attribute_newlines(&xml);
        let doc = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
        Ok(Self::from_node(doc.root_element()))
    }

    fn from_node(node: roxmltree::Node<'_, '_>) -> Element {
        let mut el = Element {
            name: node.tag_name().name().to_owned(),
            attrs: node
                .attributes()
                .map(|a| (a.name().to_owned(), a.value().to_owned()))
                .collect(),
            ..Element::default()
        };
        for child in node.children() {
            if child.is_element() {
                el.children.push(Self::from_node(child));
            } else if child.is_text() {
                el.text.push_str(child.text().unwrap_or(""));
            }
        }
        el
    }
}

/// The kernel writes newlines inside attribute values as they are (for
/// example in `<rhs_write string="...">`), and XML parsers turn those into
/// spaces. Writing them as character references keeps them.
/// Replaces the characters XML 1.0 forbids (control characters other than
/// tab, newline and carriage return) with U+FFFD. Some kernels send them:
/// Soar-Rust 0.0.5 puts an internal U+0002 marker in the text of a
/// `(cmd ...)` inside `(log ...)`, and one bad character would otherwise
/// make the whole message unreadable.
pub fn replace_forbidden_chars(xml: &str) -> std::borrow::Cow<'_, str> {
    let forbidden = |c: char| {
        (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{FFFE}' | '\u{FFFF}')
    };
    if !xml.contains(forbidden) {
        return std::borrow::Cow::Borrowed(xml);
    }
    std::borrow::Cow::Owned(
        xml.chars()
            .map(|c| if forbidden(c) { '\u{FFFD}' } else { c })
            .collect(),
    )
}

/// An attribute of a message's root element, read without parsing the
/// message: for a message that is not well-formed XML, so that it can still
/// be acknowledged or matched to its request.
pub fn root_attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find('<')?;
    let tag = &xml[start..start + xml[start..].find('>')?];
    let key = format!(" {name}=");
    let at = tag.find(&key)? + key.len();
    let quote = tag[at..]
        .chars()
        .next()
        .filter(|q| matches!(q, '"' | '\''))?;
    let rest = &tag[at + 1..];
    Some(&rest[..rest.find(quote)?])
}

fn protect_attribute_newlines(xml: &str) -> std::borrow::Cow<'_, str> {
    if !xml.contains(['\n', '\r', '\t']) {
        return std::borrow::Cow::Borrowed(xml);
    }
    let mut out = String::with_capacity(xml.len() + 16);
    let mut in_tag = false;
    let mut quote: Option<char> = None;
    for c in xml.chars() {
        match (in_tag, quote, c) {
            (false, _, '<') => {
                in_tag = true;
                out.push(c);
            }
            (true, None, '>') => {
                in_tag = false;
                out.push(c);
            }
            (true, None, '"' | '\'') => {
                quote = Some(c);
                out.push(c);
            }
            (true, Some(q), c) if c == q => {
                quote = None;
                out.push(c);
            }
            (true, Some(_), '\n') => out.push_str("&#10;"),
            (true, Some(_), '\r') => out.push_str("&#13;"),
            (true, Some(_), '\t') => out.push_str("&#9;"),
            _ => out.push(c),
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Escapes text for an XML attribute or element.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

/// The SML version this client announces.
pub const SML_VERSION: &str = "1.0.0";

/// Builds a call message.
pub fn call(id: u64, command: &str, raw_output: bool, args: &[(&str, &str)]) -> String {
    let mut s = format!(
        r#"<sml smlversion="{SML_VERSION}" doctype="call" id="{id}"><command name="{}""#,
        escape(command)
    );
    if raw_output {
        s.push_str(r#" output="raw""#);
    }
    s.push('>');
    for (param, value) in args {
        let _ = write!(
            s,
            r#"<arg param="{}" type="string">{}</arg>"#,
            escape(param),
            escape(value)
        );
    }
    s.push_str("</command></sml>");
    s
}

/// Builds the acknowledgement for a call from the kernel (an event).
pub fn ack(id: u64, ack: &str) -> String {
    format!(
        r#"<sml smlversion="{SML_VERSION}" doctype="response" id="{id}" ack="{}"><result type="string">true</result></sml>"#,
        escape(ack)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_message_with_characters_xml_forbids() {
        // Soar-Rust 0.0.5: a (cmd ...) inside (log ...) leaves a U+0002 marker.
        let xml = "<sml doctype=\"call\" id=\"7\"><trace><message>\u{2}print #ID1</message></trace></sml>";
        let el = Element::parse(xml).unwrap();
        assert_eq!(el.attr("id"), Some("7"));
        assert_eq!(el.child("trace").unwrap().all_text(), "\u{FFFD}print #ID1");
    }

    #[test]
    fn finds_root_attributes_without_parsing() {
        let xml = "<sml smlversion=\"1.0\" doctype='call' id=\"42\"><bad <<</sml>";
        assert_eq!(root_attr(xml, "id"), Some("42"));
        assert_eq!(root_attr(xml, "doctype"), Some("call"));
        assert_eq!(root_attr(xml, "ack"), None);
        assert_eq!(root_attr("no xml here", "id"), None);
    }

    #[test]
    fn builds_a_cmdline_call() {
        let xml = call(
            3,
            "cmdline",
            true,
            &[("agent", "soar"), ("line", "sp {a (<s> ^x 1) --> }")],
        );
        assert_eq!(
            xml,
            r#"<sml smlversion="1.0.0" doctype="call" id="3"><command name="cmdline" output="raw"><arg param="agent" type="string">soar</arg><arg param="line" type="string">sp {a (&lt;s&gt; ^x 1) --&gt; }</arg></command></sml>"#
        );
        let parsed = Element::parse(&xml).unwrap();
        let cmd = parsed.child("command").unwrap();
        assert_eq!(cmd.arg("line"), Some("sp {a (<s> ^x 1) --> }"));
    }

    #[test]
    fn parses_a_response() {
        let el = Element::parse(
            r#"<sml ack="5" doctype="response" id="4" smlversion="9.6.50"><result output="raw">*Expected
	/tmp/bad.soar:6
</result><error code="1">bad</error></sml>"#,
        )
        .unwrap();
        assert_eq!(el.attr("ack"), Some("5"));
        assert_eq!(
            el.child("result").unwrap().text,
            "*Expected\n\t/tmp/bad.soar:6\n"
        );
        assert_eq!(el.child("error").unwrap().text, "bad");
    }

    #[test]
    fn keeps_newlines_in_attributes() {
        let el =
            Element::parse("<trace><rhs_write string=\"\nline 1\nline 2\"></rhs_write></trace>\n")
                .unwrap();
        assert_eq!(el.children[0].attr("string"), Some("\nline 1\nline 2"));
    }
}

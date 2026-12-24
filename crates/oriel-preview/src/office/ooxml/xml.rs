use super::XML_LIMIT;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::Range,
};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

pub(super) fn looks_like_xml(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xfe])
        || bytes.starts_with(&[0xfe, 0xff])
        || bytes.starts_with(&[0, b'<'])
        || bytes.starts_with(&[b'<', 0])
        || bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(bytes)
            .iter()
            .find(|b| !b.is_ascii_whitespace())
            == Some(&b'<')
}

pub(super) fn decode(bytes: &[u8]) -> Option<Cow<'_, str>> {
    if bytes.len() > XML_LIMIT * 4 + 3 {
        return None;
    }
    let text = if bytes.starts_with(&[0xff, 0xfe])
        || bytes.starts_with(&[0xfe, 0xff])
        || bytes.starts_with(&[0, b'<'])
        || bytes.starts_with(&[b'<', 0])
    {
        let little = matches!(bytes[0], 0xff | b'<');
        let bytes = if matches!(bytes[0], 0xff | 0xfe) {
            &bytes[2..]
        } else {
            bytes
        };
        let (pairs, remainder) = bytes.as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let units = pairs.iter().map(|&pair| {
            if little {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        Cow::Owned(
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()?,
        )
    } else {
        Cow::Borrowed(
            std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()?,
        )
    };
    if text.chars().count() > XML_LIMIT
        || text.contains("<!DOCTYPE")
        || text.contains("<!ENTITY")
        || !text.chars().all(valid_char)
    {
        return None;
    }
    Some(text)
}

fn valid_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Action {
    Keep,
    Unwrap,
    Remove,
}

pub(super) struct Attribute<'a> {
    pub name: &'a str,
    pub ns: &'a str,
    pub value: String,
}

pub(super) struct Tag<'a> {
    pub name: &'a str,
    pub ns: &'a str,
    pub attrs: Vec<Attribute<'a>>,
}

impl Tag<'_> {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.ns.is_empty() && a.name == name)
            .map(|a| a.value.as_str())
    }
}

type Declarations<'a> = HashMap<&'a str, (&'a str, String)>;

struct Element<'a> {
    qname: &'a str,
    declarations: Declarations<'a>,
    action: Action,
    start: usize,
}

pub(super) fn scan(
    text: &str,
    mut visit: impl FnMut(&Tag<'_>) -> Option<Action>,
) -> Option<String> {
    let mut at = 0;
    let mut root = false;
    let mut stack: Vec<Element<'_>> = Vec::new();
    let mut edits = Vec::new();
    let mut inserted = 0;
    while at < text.len() {
        let start = at + text[at..].find('<').unwrap_or(text.len() - at);
        let content = &text[at..start];
        if stack.is_empty() && !content.trim_matches(xml_space).is_empty()
            || content.contains("]]>")
            || entities(content, false).is_none()
        {
            return None;
        }
        if start == text.len() {
            break;
        }
        let tail = &text[start + 1..];
        if let Some(comment) = tail.strip_prefix("!--") {
            let end = comment.find("-->")?;
            if comment[..end].contains("--") || comment[..end].ends_with('-') {
                return None;
            }
            at = start + end + 7;
            continue;
        }
        if let Some(cdata) = tail.strip_prefix("![CDATA[") {
            if stack.is_empty() {
                return None;
            }
            at = start + cdata.find("]]>")? + 12;
            continue;
        }
        if let Some(pi) = tail.strip_prefix('?') {
            let end = pi.find("?>")?;
            let target = name_prefix(&pi[..end])?;
            if target.eq_ignore_ascii_case("xml") {
                if start != 0 || target != "xml" {
                    return None;
                }
                let attrs = attributes(&pi[target.len()..end])?;
                if attrs.values().any(|(name, value)| {
                    *name == "encoding"
                        && !["utf-8", "utf-16", "utf-16le", "utf-16be"]
                            .iter()
                            .any(|enc| value.eq_ignore_ascii_case(enc))
                }) {
                    return None;
                }
                // Rewritten XML is UTF-8 and needs no encoding declaration.
                edits.push((start..start + end + 4, String::new()));
            }
            at = start + end + 4;
            continue;
        }
        if let Some(close) = tail.strip_prefix('/') {
            let name = name_prefix(close)?;
            let suffix = close[name.len()..].trim_start_matches(xml_space);
            let rest = suffix.strip_prefix('>')?;
            at = text.len() - rest.len();
            let element = stack.pop()?;
            if element.qname != name {
                return None;
            }
            match element.action {
                Action::Keep => {}
                Action::Unwrap => edits.push((start..at, String::new())),
                Action::Remove => edits.push((element.start..at, String::new())),
            }
            continue;
        }
        if stack.is_empty() {
            if root {
                return None;
            }
            root = true;
        }
        if stack.len() >= 1024 {
            return None;
        }
        let qname = name_prefix(tail)?;
        let attr_start = start + 1 + qname.len();
        let end = tag_end(&text[attr_start..])? + attr_start;
        at = end + 1;
        let raw = &text[attr_start..end];
        let (raw, single) = raw
            .strip_suffix('/')
            .map_or((raw, false), |raw| (raw, true));
        let raw_attrs = attributes(raw)?;
        let mut declarations = HashMap::new();
        for (&name, (raw, value)) in &raw_attrs {
            if let Some(prefix) = declaration(name) {
                if prefix == "xmlns"
                    || value == XMLNS_NS
                    || (prefix == "xml") != (value == XML_NS)
                    || !prefix.is_empty() && value.is_empty()
                {
                    return None;
                }
                declarations.insert(prefix, (*raw, value.clone()));
            }
        }
        let (prefix, local) = split_name(qname)?;
        let ns = resolve(prefix, &declarations, &stack)?;
        let mut seen = HashSet::new();
        let mut attrs = Vec::new();
        for (&qname, (_, value)) in &raw_attrs {
            if declaration(qname).is_some() {
                continue;
            }
            let (prefix, name) = split_name(qname)?;
            let ns = if prefix.is_empty() {
                ""
            } else {
                resolve(prefix, &declarations, &stack)?
            };
            if !seen.insert((ns, name)) {
                return None;
            }
            attrs.push(Attribute {
                name,
                ns,
                value: value.clone(),
            });
        }
        let action = visit(&Tag {
            name: local,
            ns,
            attrs,
        })?;
        if stack.is_empty() && action != Action::Keep {
            return None;
        }
        match action {
            Action::Keep => {
                let mut seen = HashSet::new();
                let mut bindings = String::new();
                for parent in stack
                    .iter()
                    .rev()
                    .take_while(|el| el.action == Action::Unwrap)
                {
                    for (&prefix, &(raw, _)) in &parent.declarations {
                        if !declarations.contains_key(prefix) && seen.insert(prefix) {
                            inserted += raw.len() + 1;
                            if inserted > XML_LIMIT {
                                return None;
                            }
                            bindings.push(' ');
                            bindings.push_str(raw);
                        }
                    }
                }
                if !bindings.is_empty() {
                    edits.push((attr_start..attr_start, bindings));
                }
            }
            Action::Unwrap => {
                edits.push((start..at, String::new()));
            }
            Action::Remove if single => edits.push((start..at, String::new())),
            Action::Remove => {}
        }
        if !single {
            stack.push(Element {
                qname,
                declarations,
                action,
                start,
            });
        }
    }
    if !root || !stack.is_empty() {
        return None;
    }
    edits.sort_unstable_by_key(|(range, _): &(Range<usize>, String)| {
        (range.start, std::cmp::Reverse(range.end))
    });
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (range, insertion) in edits {
        if range.start >= cursor {
            out.push_str(&text[cursor..range.start]);
            out.push_str(&insertion);
            cursor = range.end;
        } else if range.end > cursor {
            return None;
        }
    }
    out.push_str(&text[cursor..]);
    (out.chars().count() <= XML_LIMIT).then_some(out)
}

fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn declaration(name: &str) -> Option<&str> {
    if name == "xmlns" {
        Some("")
    } else {
        name.strip_prefix("xmlns:")
    }
}

fn resolve<'a>(
    prefix: &str,
    declarations: &'a Declarations<'_>,
    stack: &'a [Element<'_>],
) -> Option<&'a str> {
    if prefix == "xml" {
        return Some(XML_NS);
    }
    declarations
        .get(prefix)
        .or_else(|| {
            stack
                .iter()
                .rev()
                .find_map(|el| el.declarations.get(prefix))
        })
        .map(|(_, value)| value.as_str())
        .or_else(|| prefix.is_empty().then_some(""))
}

fn split_name(qname: &str) -> Option<(&str, &str)> {
    match qname.split_once(':') {
        Some((prefix, name))
            if !prefix.is_empty()
                && !name.is_empty()
                && !name.contains(':')
                && name_prefix(name) == Some(name) =>
        {
            Some((prefix, name))
        }
        Some(_) => None,
        None => Some(("", qname)),
    }
}

fn name_prefix(text: &str) -> Option<&str> {
    let start = |c: char| {
        c.is_ascii_alphabetic()
            || matches!(c,
        '_' | ':' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' |
        '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' |
        '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' |
        '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
    };
    if !start(text.chars().next()?) {
        return None;
    }
    let end = text.char_indices().find(|&(_, c)| !(start(c) || c.is_ascii_digit()
        || matches!(c, '-' | '.' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')))
        .map_or(text.len(), |(i, _)| i);
    Some(&text[..end])
}

fn tag_end(text: &str) -> Option<usize> {
    let mut quote = 0;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'<' => return None,
            b'>' if quote == 0 => return Some(i),
            b'"' | b'\'' if quote == 0 => quote = b,
            b if b == quote => quote = 0,
            _ => {}
        }
    }
    None
}

fn attributes(mut text: &str) -> Option<HashMap<&str, (&str, String)>> {
    let mut attrs = HashMap::new();
    loop {
        let trimmed = text.trim_start_matches(xml_space);
        if trimmed.is_empty() {
            return Some(attrs);
        }
        if trimmed.len() == text.len() {
            return None;
        }
        let name = name_prefix(trimmed)?;
        split_name(name)?;
        let value = trimmed[name.len()..]
            .trim_start_matches(xml_space)
            .strip_prefix('=')?
            .trim_start_matches(xml_space);
        let quote = value.chars().next()?;
        if !matches!(quote, '"' | '\'') {
            return None;
        }
        let end = value[1..].find(quote)? + 1;
        text = &value[end + 1..];
        let raw = &trimmed[..trimmed.len() - text.len()];
        if attrs
            .insert(name, (raw, entities(&value[1..end], true)?.into_owned()))
            .is_some()
        {
            return None;
        }
    }
}

fn entities(mut text: &str, attribute: bool) -> Option<Cow<'_, str>> {
    let normalize = |c| if attribute && xml_space(c) { ' ' } else { c };
    if !text.contains('&') {
        return Some(if attribute && text.contains(['\t', '\r', '\n']) {
            Cow::Owned(text.chars().map(normalize).collect())
        } else {
            Cow::Borrowed(text)
        });
    }
    let mut out = String::with_capacity(text.len());
    while let Some((before, after)) = text.split_once('&') {
        out.extend(before.chars().map(normalize));
        let (entity, rest) = after.split_once(';')?;
        let c = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = entity.strip_prefix('#')?;
                let value = if let Some(hex) = number.strip_prefix('x') {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    number.parse().ok()?
                };
                char::from_u32(value).filter(|&c| valid_char(c))?
            }
        };
        out.push(c);
        text = rest;
    }
    out.extend(text.chars().map(normalize));
    Some(Cow::Owned(out))
}

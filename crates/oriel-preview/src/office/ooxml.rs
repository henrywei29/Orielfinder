mod xml;
mod zip;

use std::collections::{HashMap, HashSet};

const XML_LIMIT: usize = 16_000_000;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const PACKAGE_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

#[derive(Debug, Eq, PartialEq)]
pub enum Package {
    Clean,
    Rewritten(Vec<u8>),
    Protected,
    Unsafe,
}

pub fn check_package(bytes: &[u8]) -> Package {
    // Office stores encrypted OOXML in a Compound File Binary container.
    // None of these containers should reach the ZIP parser or Office.
    if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return Package::Protected;
    }
    match check(bytes) {
        Some(None) => Package::Clean,
        Some(Some(bytes)) => Package::Rewritten(bytes),
        None => Package::Unsafe,
    }
}

fn check(bytes: &[u8]) -> Option<Option<Vec<u8>>> {
    let mut entries = zip::read(bytes)?;
    let names: HashMap<_, _> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.name.to_ascii_lowercase(), i))
        .collect();
    let mut changes = HashMap::new();
    for (i, entry) in entries.iter().enumerate() {
        let name = entry.name.to_ascii_lowercase();
        let rels = name.ends_with(".rels");
        let data = entry.inflate()?;
        if !rels && !name.ends_with(".xml") && !xml::looks_like_xml(&data) {
            continue;
        }
        let text = xml::decode(&data)?;
        if !rels {
            // All XML is subject to the DTD and character limits, including
            // parts without a relationship entry.
            xml::scan(&text, |_| Some(xml::Action::Keep))?;
            continue;
        }
        let mut ids = HashSet::new();
        let mut external = HashSet::new();
        let rewritten =
            xml::scan(&text, |tag| {
                if let Some(id) = tag.attr("Id") {
                    if !ids.insert(id.to_owned()) {
                        return None;
                    }
                }
                if !tag
                    .attr("TargetMode")
                    .is_some_and(|v| v.eq_ignore_ascii_case("External"))
                {
                    return Some(xml::Action::Keep);
                }
                let id = tag.attr("Id").filter(|id| !id.is_empty())?;
                let kind = tag.attr("Type")?;
                if tag.name != "Relationship"
                    || tag.ns != PACKAGE_REL
                    || !matches!(kind,
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink"
                    | "http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink")
                {
                    return None;
                }
                external.insert(id.to_owned());
                Some(xml::Action::Remove)
            })?;
        if external.is_empty() {
            continue;
        }
        let (dir, file) = name
            .rsplit_once("/_rels/")
            .or_else(|| name.strip_prefix("_rels/").map(|file| ("", file)))?;
        let part = file.strip_suffix(".rels")?;
        if part.is_empty() || part.contains('/') {
            return None;
        }
        let owner_name = if dir.is_empty() {
            part.to_owned()
        } else {
            format!("{dir}/{part}")
        };
        let owner = *names.get(&owner_name)?;
        if owner == i || entries[owner].name.to_ascii_lowercase().ends_with(".rels") {
            return None;
        }
        let owner_data = entries[owner].inflate()?;
        let text = xml::decode(&owner_data)?;
        let owner_text = xml::scan(&text, |tag| {
            let mut action = xml::Action::Keep;
            for attr in &tag.attrs {
                if !matches!(attr.ns, REL | STRICT_REL) || !external.contains(&attr.value) {
                    continue;
                }
                action = match (attr.name, tag.name, tag.ns) {
                    (
                        "id",
                        "hyperlink",
                        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                        | "http://purl.oclc.org/ooxml/wordprocessingml/main",
                    ) => xml::Action::Unwrap,
                    (
                        "id",
                        "hyperlink",
                        "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
                        | "http://purl.oclc.org/ooxml/spreadsheetml/main",
                    )
                    | (
                        "id",
                        "hlinkClick" | "hlinkMouseOver",
                        "http://schemas.openxmlformats.org/drawingml/2006/main"
                        | "http://purl.oclc.org/ooxml/drawingml/main",
                    ) => xml::Action::Remove,
                    _ => return None,
                };
            }
            Some(action)
        })?;
        changes.insert(i, rewritten);
        if changes.insert(owner, owner_text).is_some() {
            return None;
        }
    }
    if changes.is_empty() {
        return Some(None);
    }
    for (index, text) in changes {
        entries[index].replace(text.into_bytes());
    }
    Some(Some(zip::write(&entries)?))
}

#[cfg(test)]
mod tests;

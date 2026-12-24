//! Reviewed file inventory, loaded on a settings worker. No embedded licence text.
use crate::json::{self, Value};
use std::{collections::HashSet, fs, io, path::Path};

#[derive(Debug)]
pub struct Entry {
    pub component: String,
    pub version: String,
    pub license: String,
    pub category: String,
    pub texts: Vec<String>,
    pub homepage: String,
    pub repository: String,
    pub notes: String,
}
#[derive(Debug)]
pub struct Manifest {
    pub entries: Vec<Entry>,
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid third-party inventory")
}
impl Manifest {
    pub fn parse(text: &str) -> io::Result<Self> {
        let value: Value = json::from_str(text).map_err(|_| invalid())?;
        if value["format"].as_u64() != Some(1) {
            return Err(invalid());
        }
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for e in value["entries"].as_array().ok_or_else(invalid)? {
            let field = |key| {
                e[key]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            };
            let component = field("component")?;
            let version = field("version")?;
            let category = field("category")?;
            if !["crate", "native", "font", "icon pack", "data"].contains(&category.as_str())
                || !seen.insert((component.clone(), version.clone()))
            {
                return Err(invalid());
            }
            let texts = e["texts"]
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .map(|p| {
                    let p = p.as_str().ok_or_else(invalid)?;
                    if !p.starts_with("texts/")
                        || p.contains(['\\', ':'])
                        || p.split('/').any(|s| s.is_empty() || s == ".." || s == ".")
                    {
                        return Err(invalid());
                    }
                    Ok(p.to_owned())
                })
                .collect::<io::Result<Vec<_>>>()?;
            if texts.is_empty() {
                return Err(invalid());
            }
            entries.push(Entry {
                component,
                version,
                category,
                texts,
                license: field("license")?,
                homepage: e["homepage"].as_str().unwrap_or_default().into(),
                repository: e["repository"].as_str().unwrap_or_default().into(),
                notes: e["notes"].as_str().unwrap_or_default().into(),
            });
        }
        if entries.is_empty() {
            return Err(invalid());
        }
        Ok(Self { entries })
    }
    pub fn load(root: &Path) -> io::Result<Self> {
        Self::parse(&fs::read_to_string(root.join("third-party.json"))?)
    }
    pub fn crates(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.category == "crate")
            .count()
    }
    pub fn text(&self, root: &Path, index: usize) -> io::Result<String> {
        let entry = self.entries.get(index).ok_or_else(invalid)?;
        let mut text = format!(
            "{} {}\r\n{}\r\n{}\r\n{}\r\n{}\r\n\r\n",
            entry.component,
            entry.version,
            entry.license,
            entry.homepage,
            entry.repository,
            entry.notes
        );
        for path in &entry.texts {
            let file = root.join(path);
            if fs::metadata(&file)?.len() > 4 * 1024 * 1024 {
                return Err(invalid());
            }
            let bytes = fs::read(file)?;
            text.push_str(
                &String::from_utf8_lossy(&bytes)
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n"),
            );
            text.push_str("\r\n\r\n");
        }
        Ok(text)
    }
}

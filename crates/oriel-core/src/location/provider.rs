//! Provider identities and their lexical navigation rules.
use oriel_archive::{archive_boundaries, is_browsable_archive_name};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LocationKind {
    Archive,
    Ftp,
    Ftps,
    Sftp,
    Server,
    Wsl,
    DevFake,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VirtualLocation {
    kind: LocationKind,
    /// URI prefix, archive filename or UNC server root.
    root: String,
    /// Decoded, slash-separated path below the root.
    inner: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Crumb {
    pub label: String,
    pub target: String,
}

fn archive(s: &str, end: usize) -> Option<VirtualLocation> {
    let root = s[..end].replace('/', "\\");
    Path::new(&root).is_absolute().then(|| VirtualLocation {
        kind: LocationKind::Archive,
        root,
        inner: s[end..].trim_matches(['/', '\\']).replace('\\', "/"),
    })
}
pub fn try_build_archive(
    input: &str,
    mut is_file: impl FnMut(&Path) -> bool,
) -> Option<VirtualLocation> {
    if input.contains("://") {
        return None;
    }
    let end = archive_boundaries(input).find(|&end| is_file(Path::new(&input[..end])))?;
    archive(input, end)
}
fn decode(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    let text = String::from_utf8(out).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}
fn encode(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
impl VirtualLocation {
    /// Parse external input. ZIP directory checks are supplied by a worker.
    pub fn parse_with(input: &str, mut is_dir: impl FnMut(&Path) -> bool) -> Option<Self> {
        use LocationKind::*;
        if input.chars().any(char::is_control) {
            return None;
        }
        if let Some(host) = input.strip_prefix(r"\\") {
            let host = host.trim_end_matches('\\');
            if host == ".."
                || host.contains(['<', '>', '"', '*', '|'])
                || host.is_empty()
                || host.contains(['\\', '/', ':', '?'])
                || host == "."
            {
                return None;
            }
            let root = format!(r"\\{}", host.to_ascii_lowercase());
            let kind = if host.eq_ignore_ascii_case("wsl$")
                || host.eq_ignore_ascii_case("wsl.localhost")
            {
                Wsl
            } else {
                Server
            };
            return Some(Self {
                kind,
                root,
                inner: String::new(),
            });
        }
        let (scheme, rest) = input.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        let (kind, port) = match scheme.as_str() {
            "archive" => {
                let first = archive_boundaries(rest).next()?;
                return archive(
                    rest,
                    archive_boundaries(rest)
                        .find(|&end| !is_dir(Path::new(&rest[..end])))
                        .unwrap_or(first),
                );
            }
            "devfake" => {
                return Some(Self {
                    kind: DevFake,
                    root: "devfake://".into(),
                    inner: rest.trim_matches(['/', '\\']).replace('\\', "/"),
                })
            }
            "ftp" => (Ftp, 21),
            "ftps" => (Ftps, 21),
            "sftp" => (Sftp, 22),
            _ => return None,
        };
        let (authority, path) = rest.split_once(['/', '\\']).unwrap_or((rest, ""));
        let (user, server) = authority.rsplit_once('@').unwrap_or(("", authority));
        if rest.contains(['?', '#']) || user.contains('@') || decode(user)?.contains(':') {
            return None;
        }
        let (host, port) = if server.ends_with(']') {
            (server, port)
        } else if let Some((h, p)) = server.rsplit_once(':') {
            (h, p.parse::<u16>().ok()?)
        } else {
            (server, port)
        };
        if host.is_empty()
            || host.contains([' ', '?', '#', '%'])
            || port == 0
            || (host.contains(':') && !(host.starts_with('[') && host.ends_with(']')))
        {
            return None;
        }
        let user = if user.is_empty() {
            String::new()
        } else {
            format!("{user}@")
        };
        Some(Self {
            kind,
            root: format!("{scheme}://{user}{}:{port}", host.to_ascii_lowercase()),
            inner: decode(path)?.replace('\\', "/").trim_matches('/').into(),
        })
    }
    /// Reopen a canonical identity without I/O. A slash separates the ZIP
    /// filename (Windows separators) from its inner path.
    pub fn parse(input: &str) -> Option<Self> {
        if input.as_bytes().get(1) == Some(&b':') {
            return None;
        }
        if !input.starts_with(r"\\") && !input.contains("://") {
            return None;
        }
        if let Some((scheme, rest)) = input.split_once("://") {
            if scheme.eq_ignore_ascii_case("archive") {
                let file = rest.split('/').next()?;
                if is_browsable_archive_name(file, false) {
                    return archive(rest, file.len());
                }
            }
        }
        Self::parse_with(input, |_| false)
    }
    pub fn kind(&self) -> LocationKind {
        self.kind
    }
    pub fn uri_prefix(&self) -> &str {
        &self.root
    }
    pub fn inner(&self) -> &str {
        &self.inner
    }
    pub fn remote_path(&self) -> Option<String> {
        self.remote().then(|| format!("/{}", self.inner))
    }
    fn remote(&self) -> bool {
        matches!(
            self.kind,
            LocationKind::Ftp | LocationKind::Ftps | LocationKind::Sftp
        )
    }
    fn target(&self, inner: &str) -> String {
        if self.remote() {
            return format!("{}/{}", self.root, encode(inner));
        }
        match self.kind {
            LocationKind::Archive if inner.is_empty() => format!("archive://{}", self.root),
            LocationKind::Archive => format!("archive://{}/{inner}", self.root),
            LocationKind::DevFake => format!("{}{inner}", self.root),
            _ => self.root.clone(),
        }
    }
    pub fn identity(&self) -> String {
        self.target(&self.inner)
    }
    pub fn display_text(&self) -> String {
        let id = self.identity();
        id.strip_prefix("archive://").unwrap_or(&id).to_owned()
    }
    pub fn copy_text(&self) -> String {
        self.display_text()
    }
    pub fn restore_folder(&self) -> Option<&Path> {
        if self.kind == LocationKind::Archive {
            Path::new(&self.root).parent()
        } else {
            None
        }
    }
    pub fn breadcrumbs(&self) -> Vec<Crumb> {
        let mut out = Vec::new();
        if self.kind == LocationKind::Archive {
            for path in Path::new(&self.root)
                .ancestors()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| super::path_label(path));
                let target = if path == Path::new(&self.root) {
                    self.target("")
                } else {
                    path.display().to_string()
                };
                out.push(Crumb { label, target });
            }
        } else {
            let label = if self.remote() {
                self.root
                    .split_once("://")
                    .unwrap()
                    .1
                    .rsplit('@')
                    .next()
                    .unwrap()
            } else {
                self.root.trim_end_matches("://")
            };
            out.push(Crumb {
                label: label.into(),
                target: self.target(""),
            });
        }
        let mut path = String::new();
        for part in self.inner.split('/').filter(|s| !s.is_empty()) {
            if !path.is_empty() {
                path.push('/')
            }
            path.push_str(part);
            out.push(Crumb {
                label: part.into(),
                target: self.target(&path),
            });
        }
        out
    }
    pub fn parent(&self) -> Option<String> {
        self.breadcrumbs()
            .into_iter()
            .rev()
            .nth(1)
            .map(|c| c.target)
    }
    pub fn child(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.contains(['/', '\\', '\0']) || matches!(name, "." | "..") {
            return None;
        }
        if matches!(self.kind, LocationKind::Server | LocationKind::Wsl) {
            return Some(format!(r"{}\{name}", self.root));
        }
        Some(if self.inner.is_empty() {
            self.target(name)
        } else {
            self.target(&format!("{}/{name}", self.inner))
        })
    }
}
impl VirtualLocation {
    pub fn from_path(path: &Path) -> Option<Self> {
        Self::parse(path.to_str()?)
    }
    pub fn child_path(&self, name: &str) -> Option<PathBuf> {
        self.child(name).map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zip_paths() {
        let z = VirtualLocation::parse_with(r"ARCHIVE://D:\folder.ZIP\a.zip/sub\x", |p| {
            p == Path::new(r"D:\folder.ZIP")
        })
        .unwrap();
        assert_eq!(z.copy_text(), r"D:\folder.ZIP\a.zip/sub/x");
        assert_eq!(VirtualLocation::parse(&z.identity()), Some(z.clone()));
        assert_eq!(
            z.breadcrumbs()
                .iter()
                .map(|c| c.label.as_str())
                .collect::<Vec<_>>(),
            [r"D:\", "folder.ZIP", "a.zip", "sub", "x"]
        );
        let mut cur = z.identity();
        for expected in [
            r"archive://D:\folder.ZIP\a.zip/sub",
            r"archive://D:\folder.ZIP\a.zip",
            r"D:\folder.ZIP",
        ] {
            cur = VirtualLocation::parse(&cur).unwrap().parent().unwrap();
            assert_eq!(cur, expected);
        }
        assert!(VirtualLocation::parse(r"D:\folder").is_none());
        assert_eq!(
            VirtualLocation::parse_with(r"archive://D:\a.zip\b.zip/x", |_| true)
                .unwrap()
                .uri_prefix(),
            r"D:\a.zip"
        );
        assert_eq!(
            VirtualLocation::parse(r"archive://\\server\share\a.zip/x")
                .unwrap()
                .breadcrumbs()[0]
                .target
                .trim_end_matches('\\'),
            r"\\server\share"
        );
        for (input, expected) in [
            (r"D:\a.zip\sub\x", Some(r"archive://D:\a.zip/sub/x")),
            (r"D:\a.zip", Some(r"archive://D:\a.zip")),
            (r"D:\b.7z\x", Some(r"archive://D:\b.7z/x")),
            (
                r"D:\folder.rar\a.zip\x",
                Some(r"archive://D:\folder.rar\a.zip/x"),
            ),
            (r"D:\a.tar\x", None),
            (r"D:\missing.zip\x", None),
            (r"archive://D:\a.zip", None),
            ("", None),
        ] {
            assert_eq!(
                try_build_archive(input, |p| {
                    [r"D:\a.zip", r"D:\b.7z", r"D:\folder.rar\a.zip"].contains(&p.to_str().unwrap())
                })
                .map(|v| v.identity())
                .as_deref(),
                expected
            );
        }
    }
    #[test]
    fn remote_roots() {
        assert_eq!(
            VirtualLocation::parse("ftps://host").unwrap().uri_prefix(),
            "ftps://host:21"
        );
        for (scheme, port) in [("ftp", 21), ("ftps", 21), ("sftp", 22)] {
            let loc = VirtualLocation::parse(&format!("{scheme}://user@HOST/a%20b/x")).unwrap();
            assert_eq!(loc.uri_prefix(), format!("{scheme}://user@host:{port}"));
            assert_eq!(loc.remote_path().as_deref(), Some("/a b/x"));
            assert_eq!(loc.breadcrumbs()[0].label, format!("host:{port}"));
            let root = VirtualLocation::parse(&loc.breadcrumbs()[0].target).unwrap();
            assert!(root.parent().is_none());
            assert_eq!(loc.parent().unwrap(), root.child("a b").unwrap());
            assert_eq!(VirtualLocation::parse(&loc.copy_text()), Some(loc));
        }
        assert_eq!(
            VirtualLocation::parse("sftp://u@[::1]:222/x")
                .unwrap()
                .uri_prefix(),
            "sftp://u@[::1]:222"
        );
        assert!(VirtualLocation::parse("ftp://u:p@host/x").is_none());
        assert!(VirtualLocation::parse("ftp://u%3Ap@host/x").is_none());
        assert!(VirtualLocation::parse("ftp://u@other@host/x").is_none());
    }
    #[test]
    fn unc_and_fake() {
        for (s, k) in [
            (r"\\server", LocationKind::Server),
            (r"\\server\", LocationKind::Server),
            (r"\\wsl$", LocationKind::Wsl),
            (r"\\wsl.localhost", LocationKind::Wsl),
            ("devfake://", LocationKind::DevFake),
        ] {
            let l = VirtualLocation::parse(s).unwrap();
            assert_eq!(l.kind(), k);
            assert!(l.parent().is_none());
            assert!(l.restore_folder().is_none());
        }
        for s in [r"\\?\", r"\\.\", r"\\server\share"] {
            assert!(VirtualLocation::parse(s).is_none());
        }
        assert_eq!(
            VirtualLocation::parse("devfake://a/b")
                .unwrap()
                .parent()
                .as_deref(),
            Some("devfake://a")
        );
    }
}

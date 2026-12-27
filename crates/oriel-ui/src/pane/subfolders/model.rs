//! Memory-only ordering, query splitting, LRU/TTL and edit commit policy.
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
pub(crate) const TTL: Duration = Duration::from_secs(2);
pub(crate) const CACHE_CAP: usize = 64;
#[derive(Clone, Debug)]
pub(crate) struct SubFolder {
    pub name: String,
    pub full_path: PathBuf,
    pub hidden: bool,
    pub system: bool,
    units: Vec<u16>,
}
impl SubFolder {
    pub fn new(name: &str, full_path: PathBuf, hidden: bool, system: bool) -> Self {
        Self {
            name: name.into(),
            full_path,
            hidden,
            system,
            units: name.encode_utf16().collect(),
        }
    }
}
pub(crate) fn sort(rows: &mut [SubFolder]) {
    rows.sort_by(|a, b| {
        crate::window::platform::ordinal_ignore_case(&a.units, &b.units)
            .then_with(|| a.units.cmp(&b.units))
    });
}
pub(crate) fn filter<'a>(
    rows: &'a [SubFolder],
    prefix: &str,
    suggestions: bool,
    cap: usize,
) -> Vec<&'a SubFolder> {
    let prefix: Vec<_> = prefix.encode_utf16().collect();
    rows.iter()
        .filter(|r| {
            (!suggestions || !r.hidden)
                && r.units.get(..prefix.len()).is_some_and(|s| {
                    crate::window::platform::ordinal_ignore_case(s, &prefix).is_eq()
                })
        })
        .take(cap)
        .collect()
}
pub(crate) fn split_input(text: &str) -> (String, String) {
    if text.ends_with(['\\', '/']) {
        return (text.into(), String::new());
    }
    let Some(i) = text.rfind(['\\', '/']) else {
        return (String::new(), text.into());
    };
    let end = if i == 2 && text.as_bytes().get(1) == Some(&b':') {
        i + 1
    } else {
        i
    };
    (text[..end].into(), text[i + 1..].into())
}
/// The folder whose subfolders are offered for a typed `parent`. An empty one offers drives.
/// None for a relative path on a page that is not a folder: Windows would look for it below the
/// working directory of this program.
pub(crate) fn parent_to_list(parent: &str, current: &Path) -> Option<PathBuf> {
    if parent.is_empty() {
        return Some(PathBuf::new());
    }
    if let Ok(path) = crate::pane::navigation::address_input(parent, current) {
        return Some(path);
    }
    let path = PathBuf::from(parent);
    let is_complete =
        path.is_absolute() || oriel_core::location::VirtualLocation::from_path(&path).is_some();
    is_complete.then_some(path)
}
pub(crate) fn expand(text: &str, mut env: impl FnMut(&str) -> Option<String>) -> String {
    let mut rest = text;
    let mut output = String::new();
    while let Some(i) = rest.find('%') {
        output.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(j) = after.find('%') else {
            output.push_str(&rest[i..]);
            return output;
        };
        let name = &after[..j];
        let value = if name.is_empty() { None } else { env(name) };
        output.push_str(value.as_deref().unwrap_or(&rest[i..i + j + 2]));
        rest = &after[j + 1..];
    }
    output.push_str(rest);
    output
}
pub(crate) fn drive_matches(drives: &[PathBuf], text: &str) -> Vec<PathBuf> {
    let prefix: Vec<_> = text.encode_utf16().collect();
    let mut paths: Vec<_> = drives
        .iter()
        .filter(|p| {
            let name: Vec<_> = p.to_string_lossy().encode_utf16().collect();
            name.get(..prefix.len())
                .is_some_and(|s| crate::window::platform::ordinal_ignore_case(s, &prefix).is_eq())
        })
        .cloned()
        .collect();
    paths.sort_by_key(|p| crate::pane::navigation::key(p));
    paths.truncate(10);
    paths
}
pub(crate) fn recents(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().take(15).cloned().collect()
}
#[derive(Default)]
pub(crate) struct Cache {
    entries: VecDeque<(Vec<u16>, Arc<[SubFolder]>, Instant)>,
}
impl Cache {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn get(&mut self, parent: &Path, now: Instant, offline: bool) -> Option<Arc<[SubFolder]>> {
        let key = crate::pane::navigation::key(parent);
        let i = self.entries.iter().position(|e| e.0 == key)?;
        let entry = self.entries.remove(i)?;
        if !offline && now.saturating_duration_since(entry.2) >= TTL {
            return None;
        }
        let rows = entry.1.clone();
        self.entries.push_back(entry);
        Some(rows)
    }
    pub fn put(&mut self, parent: &Path, rows: Arc<[SubFolder]>, now: Instant) {
        let key = crate::pane::navigation::key(parent);
        self.entries.retain(|e| e.0 != key);
        if self.entries.len() >= CACHE_CAP {
            self.entries.pop_front();
        }
        self.entries.push_back((key, rows, now));
    }
}
#[derive(Default)]
pub(crate) struct Choice {
    pub last_typed: String,
    pub selected: Option<PathBuf>,
}
impl Choice {
    pub fn new(last_typed: String) -> Self {
        Self {
            last_typed,
            selected: None,
        }
    }
    pub fn typed(&mut self, text: String) {
        self.last_typed = text;
        self.selected = None;
    }
    pub fn commit(&self) -> String {
        self.selected.as_ref().map_or_else(
            || self.last_typed.clone(),
            |p| p.to_string_lossy().into_owned(),
        )
    }
    pub fn accept_tab(&mut self, path: PathBuf) {
        self.typed(crate::pane::navigation::display(&path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_relative_folder_is_only_looked_for_below_a_real_one() {
        let listed = |typed, current| parent_to_list(typed, Path::new(current));
        assert_eq!(listed("sub", r"D:\work"), Some(r"D:\work\sub".into()));
        for page in ["computer://", "labels://red", "home://", ""] {
            assert_eq!(listed("sub", page), None, "{page}");
            assert_eq!(listed("", page), Some(PathBuf::new()), "{page}");
            assert_eq!(listed(r"D:\work", page), Some(r"D:\work".into()), "{page}");
        }
        let archive = r"archive://D:\a.zip/inner";
        assert_eq!(listed(archive, "computer://"), Some(archive.into()));
    }
    #[test]
    fn environment_expansion_is_single_pass_and_preserves_unknown_tokens() {
        assert_eq!(
            expand(r"%ROOT%\child\%UNKNOWN%\%%", |key| (key == "ROOT")
                .then(|| r"D:\base".into())),
            r"D:\base\child\%UNKNOWN%\%%"
        );
        assert_eq!(expand("%ROOT%", |_| Some("%OTHER%".into())), "%OTHER%");
    }
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::{Duration, Instant},
    };
    #[test]
    fn split_obeys_trailing_separator_drive_root_and_uri_parents() {
        for (text, parent, prefix) in [
            (r"C:\a\", r"C:\a\", ""),
            (r"C:\abc", r"C:\", "abc"),
            ("D:/a/b", "D:/a", "b"),
            ("sftp://host/a/b", "sftp://host/a", "b"),
            (r"archive://D:\a.zip/x", r"archive://D:\a.zip", "x"),
            ("c:", "", "c:"),
            ("word", "", "word"),
            ("", "", ""),
        ] {
            assert_eq!(split_input(text), (parent.to_owned(), prefix.to_owned()));
        }
    }
    #[test]
    fn ordinal_order_hidden_policy_prefix_and_caps_are_distinct() {
        let mut folders = vec![
            SubFolder::new("a10", r"C:\a10".into(), false, false),
            SubFolder::new("a2", r"C:\a2".into(), false, false),
            SubFolder::new("A1", r"C:\A1".into(), false, false),
            SubFolder::new("hidden", r"C:\hidden".into(), true, false),
            SubFolder::new("system", r"C:\system".into(), false, true),
        ];
        sort(&mut folders);
        assert_eq!(
            filter(&folders, "", false, 99)
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
            ["A1", "a10", "a2", "hidden", "system"]
        );
        assert_eq!(
            filter(&folders, "A", true, 2)
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
            ["A1", "a10"]
        );
        assert_eq!(filter(&folders, "", true, 99).len(), 4);
        let drives = vec![PathBuf::from(r"D:\"), r"C:\".into()];
        assert_eq!(drive_matches(&drives, "c:"), [PathBuf::from(r"C:\")]);
        assert!(drive_matches(&drives, "x").is_empty());
        assert_eq!(
            recents(
                &(0..30)
                    .map(|i| PathBuf::from(i.to_string()))
                    .collect::<Vec<_>>()
            )
            .len(),
            15
        );
    }
    #[test]
    fn cache_expires_local_and_evicts_least_recent_without_probing_offline() {
        let now = Instant::now();
        let mut cache = Cache::default();
        let rows: Arc<[SubFolder]> = Arc::from([]);
        cache.put(Path::new(r"C:\a"), rows.clone(), now);
        assert!(cache
            .get(Path::new(r"c:\A"), now + Duration::from_millis(1999), false)
            .is_some());
        assert!(cache
            .get(Path::new(r"C:\a"), now + Duration::from_secs(2), false)
            .is_none());
        cache.put(Path::new(r"\\dead\share"), rows.clone(), now);
        assert!(cache
            .get(
                Path::new(r"\\dead\share"),
                now + Duration::from_secs(300),
                true
            )
            .is_some());
        for i in 0..64 {
            cache.put(Path::new(&format!("C:\\{i}")), rows.clone(), now);
        }
        cache.get(Path::new(r"C:\0"), now, false);
        cache.put(Path::new(r"C:\new"), rows, now);
        assert!(cache.get(Path::new(r"C:\0"), now, false).is_some());
        assert!(cache.get(Path::new(r"C:\1"), now, false).is_none());
        assert_eq!(cache.len(), 64);
    }
    #[test]
    fn selected_commit_preserves_typed_text_and_tab_promotes_without_navigation() {
        let mut choice = Choice::new("typed".into());
        choice.selected = Some(r"C:\chosen".into());
        assert_eq!(choice.commit(), r"C:\chosen");
        assert_eq!(choice.last_typed, "typed");
        choice.typed("new".into());
        assert_eq!(choice.commit(), "new");
        choice.accept_tab(r"C:\tab".into());
        assert_eq!(choice.commit(), r"C:\tab");
        assert!(choice.selected.is_none());
    }
}

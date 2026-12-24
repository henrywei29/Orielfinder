//! Stable sidebar identities. Hidden or offline entries keep their saved slots.
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn key(id: &str) -> String {
    if id.contains("://") {
        id.into()
    } else {
        crate::favorites::path_key(Path::new(id))
    }
}

fn parse(saved: &str) -> Vec<String> {
    let ids: Vec<String> = serde_json::from_str(saved).unwrap_or_default();
    if ids
        .iter()
        .all(|s| !s.trim().is_empty() && crate::settings::schema::valid_startup_path(s))
    {
        ids
    } else {
        Vec::new()
    }
}

/// Sort a fresh natural list. Only the first occurrence of each saved key counts.
pub fn apply<T>(items: &mut [T], saved: &str, id: impl Fn(&T) -> String) {
    let mut ranks = HashMap::new();
    for (i, s) in parse(saved).into_iter().enumerate() {
        ranks.entry(key(&s)).or_insert(i);
    }
    if !ranks.is_empty() {
        items.sort_by_cached_key(|v| ranks.get(&key(&id(v))).copied().unwrap_or(usize::MAX));
    }
}

pub fn merge(saved: &str, visible_new: &[String]) -> String {
    let mut visible = HashSet::new();
    let ordered: Vec<_> = visible_new
        .iter()
        .filter(|id| visible.insert(key(id)))
        .collect();
    let mut seen = HashSet::new();
    let mut replacements = ordered.iter();
    let result: Vec<_> = parse(saved)
        .into_iter()
        .chain(ordered.iter().copied().cloned())
        .filter_map(|id| {
            let k = key(&id);
            if !seen.insert(k.clone()) {
                return None;
            }
            if visible.contains(&k) {
                replacements.next().map(|v| v.to_string())
            } else {
                Some(id)
            }
        })
        .collect();
    serde_json::to_string(&result).unwrap_or_else(|_| "[]".into())
}

pub fn network_id(root: &str, connection: Option<&str>) -> String {
    if let Some((scheme, rest)) = root.split_once("://") {
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        if let Some((_, host)) = rest[..end].rsplit_once('@') {
            return match connection {
                Some(id) => format!("connection:{id}"),
                None => format!("{scheme}://{host}{}", &rest[end..]),
            };
        }
    }
    root.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_order_applies_first_match_then_stable_natural_tail() {
        let natural = [r"C:\", r"D:\", r"E:\", r"F:\"];
        for saved in ["[]", "[", "[3]"] {
            let mut drives = natural;
            apply(&mut drives, saved, |s| s.to_string());
            assert_eq!(drives, natural);
        }
        let mut drives = natural;
        apply(&mut drives, r#"["e:\\","missing","D:\\","E:\\"]"#, |s| {
            s.to_string()
        });
        assert_eq!(drives, [natural[2], natural[1], natural[0], natural[3]]);
        assert_eq!(key(r"D:\Cloud\"), key(r"d:\cloud"));
        assert_ne!(key("sftp://h/A"), key("sftp://h/a"));
    }

    #[test]
    fn sidebar_order_merges_hidden_slots_and_new_items() {
        let saved = merge(
            r#"["C:\\","U:\\","D:\\","c:\\"]"#,
            &[r"D:\".into(), r"c:\".into(), r"C:\".into(), r"E:\".into()],
        );
        let mut drives = [r"C:\", r"D:\", r"E:\", r"U:\", r"Z:\"];
        apply(&mut drives, &saved, |s| s.to_string());
        assert_eq!(drives, [r"D:\", r"U:\", r"C:\", r"E:\", r"Z:\"]);
        assert_eq!(
            merge(
                r#"["favorites","cloud","network"]"#,
                &["network".into(), "favorites".into()]
            ),
            r#"["network","cloud","favorites"]"#
        );
        assert_eq!(merge("bad", &["Blue".into()]), r#"["Blue"]"#);
    }

    #[test]
    fn sidebar_order_never_persists_remote_userinfo() {
        let address = "sftp://example@host:22/path";
        assert_eq!(network_id(address, Some("42")), "connection:42");
        assert_eq!(network_id(address, None), "sftp://host:22/path");
        assert_eq!(
            merge(
                r#"["sftp://example@host:22/path"]"#,
                &["connection:42".into()]
            ),
            r#"["connection:42"]"#
        );
        for root in ["sftp://host:22/path@name", r"\\host\share"] {
            assert_eq!(network_id(root, Some("42")), root);
        }
    }
}

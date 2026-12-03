//! Lexical breadcrumbs and stable fitting from full, uncollapsed segment widths.
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Segment {
    pub label: String,
    pub path: PathBuf,
}
pub fn segments(path: &Path) -> Vec<Segment> {
    if let Some(l) = oriel_core::location::VirtualLocation::from_path(path) {
        return l
            .breadcrumbs()
            .into_iter()
            .map(|c| Segment {
                label: c.label,
                path: c.target.into(),
            })
            .collect();
    }
    let mut units: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|u| if u == 47 { 92 } else { u })
        .collect();
    if units.starts_with(&[92, 92, 63, 92]) {
        units.drain(..4);
        if units
            .get(..4)
            .is_some_and(|p| String::from_utf16_lossy(p).eq_ignore_ascii_case("UNC\\"))
        {
            units.splice(..4, [92, 92]);
        }
    }
    let root_end = if units.starts_with(&[92, 92]) {
        units
            .iter()
            .enumerate()
            .skip(2)
            .filter(|(_, u)| **u == 92)
            .nth(1)
            .map_or(units.len(), |(i, _)| i)
    } else if units.get(1) == Some(&58) {
        3.min(units.len())
    } else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut push = |end: usize, label: &[u16]| {
        out.push(Segment {
            label: String::from_utf16_lossy(label),
            path: PathBuf::from(OsString::from_wide(&units[..end])),
        });
    };
    push(root_end, &units[..root_end]);
    let mut start = root_end;
    for end in root_end..=units.len() {
        if end == units.len() || units.get(end) == Some(&92) {
            if end > start {
                push(end, &units[start..end]);
            }
            start = end + 1;
        }
    }
    out
}
pub const SEPARATOR: f32 = 12.0;
pub const COLLAPSED: f32 = 24.0;
#[derive(Clone, Debug, PartialEq)]
pub struct Fitted {
    pub index: Option<usize>,
    pub width: f32,
    pub ellipsized: bool,
}
pub fn fit(widths: &[f32], available: f32) -> Vec<Fitted> {
    let Some(&last) = widths.last() else {
        return Vec::new();
    };
    let available = available.max(0.0);
    let mut budget = if last <= available - 40.0 {
        available - 40.0
    } else {
        available
    };
    let full = widths.iter().sum::<f32>() + SEPARATOR * widths.len().saturating_sub(1) as f32;
    let mut first = 0;
    if full > budget {
        let minimum = COLLAPSED + SEPARATOR + last;
        if widths.len() > 1 && minimum > budget {
            if minimum <= available {
                budget = available;
            } else {
                return vec![Fitted {
                    index: Some(widths.len() - 1),
                    width: last.min(budget),
                    ellipsized: last > budget,
                }];
            }
        }
        first = widths.len() - 1;
        let mut used = COLLAPSED + SEPARATOR + last;
        while first > 1 && used + SEPARATOR + widths[first - 1] <= budget {
            first -= 1;
            used += SEPARATOR + widths[first];
        }
    }
    let mut out = Vec::new();
    let mut remaining = budget;
    if first > 0 && COLLAPSED + SEPARATOR + last <= budget {
        out.push(Fitted {
            index: None,
            width: COLLAPSED,
            ellipsized: false,
        });
        remaining -= COLLAPSED + SEPARATOR;
    }
    for (i, &width) in widths.iter().enumerate().skip(first) {
        let shown = width.min(remaining.max(0.0));
        out.push(Fitted {
            index: Some(i),
            width: shown,
            ellipsized: shown < width,
        });
        remaining -= shown + SEPARATOR;
    }
    out
}
pub fn title(path: &Path, identity: &str) -> String {
    let name = segments(path)
        .last()
        .map(|s| s.label.clone())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    format!("{name} - {identity}")
}

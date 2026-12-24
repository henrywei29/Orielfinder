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
    let root = PathBuf::from(OsString::from_wide(&units[..root_end]));
    let mut out = vec![Segment {
        label: oriel_core::location::path_label(&root),
        path: root,
    }];
    let mut start = root_end;
    for end in root_end..=units.len() {
        if end == units.len() || units.get(end) == Some(&92) {
            if end > start {
                out.push(Segment {
                    label: String::from_utf16_lossy(&units[start..end]),
                    path: PathBuf::from(OsString::from_wide(&units[..end])),
                });
            }
            start = end + 1;
        }
    }
    out
}
pub const PADDING: f32 = 6.;
pub const SEPARATOR: f32 = 12.0;
pub const COLLAPSED: f32 = 24.0;
/// Widths include name, padding and optional icon. Non-last chevrons add 12.
pub fn full_width(widths: &[f32]) -> f32 {
    44.0 + widths.iter().sum::<f32>() + SEPARATOR * widths.len().saturating_sub(1) as f32
}
pub fn needs_compact(full_widths: &[f32], viewport: f32) -> bool {
    full_width(full_widths) > viewport + 0.5
}
/// No grapheme dependency: keep combining/variation marks, emoji modifiers and
/// ZWJ-linked scalars with their base; pair regional indicators. This covers the
/// navigation labels' common clusters, not the entire Unicode grapheme algorithm.
pub fn compact_label(text: &str) -> String {
    let mut units = 0;
    let mut end = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((start, base)) = chars.next() {
        let code = base as u32;
        let width = if matches!(code, 0x2e80..=0xa4cf | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef)
            || code >= 0x10000
        {
            2
        } else {
            1
        };
        let mut cluster_end = start + base.len_utf8();
        let mut join = false;
        let mut regional = matches!(code, 0x1f1e6..=0x1f1ff);
        while let Some(&(i, ch)) = chars.peek() {
            let c = ch as u32;
            if join
                || ch == '\u{200d}'
                || matches!(c, 0x0300..=0x036f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f | 0x1f3fb..=0x1f3ff | 0xe0100..=0xe01ef)
                || (regional && matches!(c, 0x1f1e6..=0x1f1ff))
            {
                chars.next();
                cluster_end = i + ch.len_utf8();
                join = ch == '\u{200d}';
                regional = false;
            } else {
                break;
            }
        }
        if units + width > 10 {
            return format!("{}…", &text[..end]);
        }
        units += width;
        end = cluster_end;
    }
    text.to_owned()
}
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_and_local_drive_labels_match() {
        let local = segments(Path::new(r"D:\folder"));
        let archive = segments(Path::new(r"archive://D:\folder\a.zip/sub"));
        assert_eq!(local[0].label, r"D:\");
        assert_eq!(archive[0].label, local[0].label);
        assert_eq!(archive[0].path, local[0].path);
    }

    #[test]
    fn archive_unc_label_matches_local_share_without_trailing_separator() {
        let local = segments(Path::new(r"\\server\share\folder"));
        let archive = segments(Path::new(r"archive://\\server\share\folder\a.zip/sub"));
        assert_eq!(local[0].label, r"\\server\share");
        assert_eq!(archive[0].label, local[0].label);
    }
}

#[cfg(test)]
mod compact_tests {
    use super::*;
    #[test]
    fn labels_keep_combining_marks_and_joined_emoji_together() {
        assert_eq!(compact_label("Adobe Acrobat Pro DC 2019"), "Adobe Acro…");
        assert_eq!(compact_label("一二三四五"), "一二三四五");
        assert_eq!(compact_label("一二三四五六"), "一二三四五…");
        assert_eq!(compact_label("😀😀😀😀😀😀"), "😀😀😀😀😀…");
        assert_eq!(compact_label("123456789e\u{301}x"), "123456789e\u{301}…");
        assert_eq!(
            compact_label("12345678👩\u{200d}💻x"),
            "12345678👩\u{200d}💻…"
        );
    }
    #[test]
    fn compact_decision_is_stable_and_monotone_from_full_widths() {
        let mut seed = 37u32;
        for count in 1..12 {
            let widths: Vec<_> = (0..count)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed % 180) as f32 + 12.
                })
                .collect();
            let full = full_width(&widths);
            for w in (0..2200).step_by(7) {
                let viewport = w as f32;
                let compact = needs_compact(&widths, viewport);
                let shown: Vec<_> = widths
                    .iter()
                    .map(|w| if compact { w.min(80.) } else { *w })
                    .collect();
                let _output = fit(&shown, viewport);
                assert_eq!(compact, needs_compact(&widths, viewport));
                assert_eq!(compact, full > viewport + 0.5);
                if compact {
                    assert!(needs_compact(&widths, viewport - 1.));
                }
                assert!(!needs_compact(&widths, full));
            }
        }
    }
}

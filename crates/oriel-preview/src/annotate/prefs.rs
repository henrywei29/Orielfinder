//! `PreviewToolbarOrderJson` and `PreviewLabelPresetsJson` (08 §11), legacy formats.
use super::{format_color, parse_color, MAX_LABEL_CHARS};
use serde_json::Value;

pub const TOOLBAR_ORDER_KEY: &str = "PreviewToolbarOrderJson";
pub const LABEL_PRESETS_KEY: &str = "PreviewLabelPresetsJson";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Navigation,
    Brushes,
    Rectangles,
    Colors,
    Width,
    Opacity,
    Labels,
    Actions,
}

impl Group {
    pub const DEFAULT: [Self; 8] = [
        Self::Navigation,
        Self::Brushes,
        Self::Rectangles,
        Self::Colors,
        Self::Width,
        Self::Opacity,
        Self::Labels,
        Self::Actions,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Navigation => "group-navigation",
            Self::Brushes => "group-brushes",
            Self::Rectangles => "group-rectangles",
            Self::Colors => "group-colors",
            Self::Width => "group-width",
            Self::Opacity => "group-opacity",
            Self::Labels => "group-labels",
            Self::Actions => "group-actions",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::DEFAULT.into_iter().find(|group| group.id() == id)
    }

    /// Pre-group per-control ids saved by older builds.
    fn from_legacy(id: &str) -> Option<Self> {
        Some(match id {
            "tool-select" | "tool-pan" => Self::Navigation,
            "tool-pen" | "tool-highlighter" | "tool-mosaicPen" | "tool-redactPen" => Self::Brushes,
            "tool-rect" | "tool-mosaicRect" | "tool-redactRect" => Self::Rectangles,
            "tool-text" => Self::Labels,
            "undoAnnotation" | "copyImage" | "exportPdf" => Self::Actions,
            _ => return None,
        })
    }
}

/// Parses a saved order: all group ids or all legacy control ids (never mixed), no
/// duplicates; missing groups are appended in default order. `None` = invalid.
pub fn parse_toolbar_order(json: &str) -> Option<Vec<Group>> {
    let ids: Vec<String> = serde_json::from_str(json).ok()?;
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    if unique.len() != ids.len() {
        return None;
    }
    let groups: Vec<Group> = if ids.iter().all(|id| Group::from_id(id).is_some()) {
        ids.iter().filter_map(|id| Group::from_id(id)).collect()
    } else if ids.iter().all(|id| Group::from_legacy(id).is_some()) {
        ids.iter().filter_map(|id| Group::from_legacy(id)).collect()
    } else {
        return None;
    };
    let mut order = Vec::with_capacity(Group::DEFAULT.len());
    for group in groups.into_iter().chain(Group::DEFAULT) {
        if !order.contains(&group) {
            order.push(group);
        }
    }
    Some(order)
}

/// Order from the setting; absent or invalid → default.
pub fn toolbar_order(json: Option<&str>) -> Vec<Group> {
    json.and_then(parse_toolbar_order)
        .unwrap_or_else(|| Group::DEFAULT.to_vec())
}

pub fn toolbar_order_json(order: &[Group]) -> String {
    serde_json::to_string(&order.iter().map(|g| g.id()).collect::<Vec<_>>())
        .unwrap_or_else(|_| "[]".into())
}

/// Moves `group` before (or after) `target`; the result keeps every group once.
pub fn move_group(order: &[Group], group: Group, target: Group, after: bool) -> Vec<Group> {
    let mut next: Vec<Group> = order.iter().copied().filter(|g| *g != group).collect();
    match next.iter().position(|g| *g == target) {
        Some(index) => next.insert(index + usize::from(after), group),
        None => return order.to_vec(),
    }
    next
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelPreset {
    pub text: String,
    /// 0xRRGGBB.
    pub color: u32,
}

/// Parses `[{text, color}]`: text not blank, ≤ 2000 chars, colour `#RRGGBB`. Any bad
/// item rejects the whole list (`None`).
pub fn parse_label_presets(json: &str) -> Option<Vec<LabelPreset>> {
    let Value::Array(items) = serde_json::from_str::<Value>(json).ok()? else {
        return None;
    };
    items
        .iter()
        .map(|item| {
            let text = item.get("text")?.as_str()?;
            let color = parse_color(item.get("color")?.as_str()?)?;
            (!text.trim().is_empty() && text.chars().count() <= MAX_LABEL_CHARS).then(|| {
                LabelPreset {
                    text: text.to_owned(),
                    color,
                }
            })
        })
        .collect()
}

pub fn label_presets(json: Option<&str>) -> Vec<LabelPreset> {
    json.and_then(parse_label_presets).unwrap_or_default()
}

pub fn label_presets_json(presets: &[LabelPreset]) -> String {
    Value::Array(
        presets
            .iter()
            .map(|p| serde_json::json!({ "text": p.text, "color": format_color(p.color) }))
            .collect(),
    )
    .to_string()
}

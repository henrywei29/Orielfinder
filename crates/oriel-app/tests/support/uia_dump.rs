//! ControlViewWalker acceptance dumps. Skeletons are required subtrees:
//! two-space indentation binds a requirement to its matched ancestor; extra
//! native/custom nodes and different sibling ordering are allowed; repeated
//! requirements must match distinct nodes. Only '*' is a Name wildcard. Patterns in
//! braces are required, not an exact list. A bad/partial walk always fails.
use super::support::{
    client::{DumpNode, Limits, WalkReport},
    Client, Item,
};
use std::{fs, path::Path};
use windows::Win32::UI::Accessibility::*;

pub fn control_type(id: i32) -> String {
    [
        (UIA_ButtonControlTypeId, "Button"),
        (UIA_CheckBoxControlTypeId, "CheckBox"),
        (UIA_ComboBoxControlTypeId, "ComboBox"),
        (UIA_CustomControlTypeId, "Custom"),
        (UIA_DataGridControlTypeId, "DataGrid"),
        (UIA_DataItemControlTypeId, "DataItem"),
        (UIA_DocumentControlTypeId, "Document"),
        (UIA_EditControlTypeId, "Edit"),
        (UIA_GroupControlTypeId, "Group"),
        (UIA_HeaderControlTypeId, "Header"),
        (UIA_HeaderItemControlTypeId, "HeaderItem"),
        (UIA_HyperlinkControlTypeId, "Hyperlink"),
        (UIA_ImageControlTypeId, "Image"),
        (UIA_ListControlTypeId, "List"),
        (UIA_ListItemControlTypeId, "ListItem"),
        (UIA_MenuControlTypeId, "Menu"),
        (UIA_MenuBarControlTypeId, "MenuBar"),
        (UIA_MenuItemControlTypeId, "MenuItem"),
        (UIA_PaneControlTypeId, "Pane"),
        (UIA_ProgressBarControlTypeId, "ProgressBar"),
        (UIA_RadioButtonControlTypeId, "RadioButton"),
        (UIA_ScrollBarControlTypeId, "ScrollBar"),
        (UIA_SeparatorControlTypeId, "Separator"),
        (UIA_SliderControlTypeId, "Slider"),
        (UIA_SpinnerControlTypeId, "Spinner"),
        (UIA_SplitButtonControlTypeId, "SplitButton"),
        (UIA_StatusBarControlTypeId, "StatusBar"),
        (UIA_TabControlTypeId, "Tab"),
        (UIA_TabItemControlTypeId, "TabItem"),
        (UIA_TableControlTypeId, "Table"),
        (UIA_TextControlTypeId, "Text"),
        (UIA_ThumbControlTypeId, "Thumb"),
        (UIA_TitleBarControlTypeId, "TitleBar"),
        (UIA_ToolBarControlTypeId, "ToolBar"),
        (UIA_ToolTipControlTypeId, "ToolTip"),
        (UIA_TreeControlTypeId, "Tree"),
        (UIA_TreeItemControlTypeId, "TreeItem"),
        (UIA_WindowControlTypeId, "Window"),
    ]
    .into_iter()
    .find_map(|(ty, name)| (ty.0 == id).then_some(name.to_owned()))
    .unwrap_or_else(|| format!("Control({id})"))
}
pub fn format(nodes: &[DumpNode]) -> String {
    nodes
        .iter()
        .map(|n| {
            format!(
                "{}{} {:?} [{}] {{{}}} ({}/{}){}\n",
                "  ".repeat(n.depth),
                control_type(n.control_type),
                n.name,
                n.automation_id,
                n.patterns.join(","),
                n.accelerator,
                n.access_key,
                if n.offscreen { " offscreen" } else { "" }
            )
        })
        .collect()
}
pub fn assert_names(nodes: &[DumpNode]) -> Result<(), String> {
    for (i, n) in nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.name.trim().is_empty())
    {
        let mut level = n.depth;
        let in_edit = nodes[..i].iter().rev().any(|p| {
            if p.depth < level {
                level = p.depth;
                p.control_type == UIA_EditControlTypeId.0
            } else {
                false
            }
        });
        // The native RichEdit proxy exposes its decorative scrollbar corner as
        // an unnamed Thumb beside the NonClient*ScrollBars. Only an immediate
        // native-HWND proxy parent (numeric AutomationId) permits this Thumb.
        let native_corner = n.control_type == UIA_ThumbControlTypeId.0
            && nodes[..i]
                .iter()
                .rev()
                .find(|p| p.depth < n.depth)
                .is_some_and(|p| {
                    p.depth + 1 == n.depth
                        && !p.automation_id.is_empty()
                        && p.automation_id.bytes().all(|b| b.is_ascii_digit())
                });
        // Explicit decorative allow-list; never exempt an input or data cell.
        let decorative = n.control_type == UIA_SeparatorControlTypeId.0
            || native_corner
            || n.control_type == UIA_TitleBarControlTypeId.0
            || n.control_type == UIA_ScrollBarControlTypeId.0 && in_edit
            || n.control_type == UIA_ImageControlTypeId.0
                && !n.content
                && n.automation_id == "decorative";
        if !decorative {
            return Err(format!(
                "unnamed {} at dump line {}",
                control_type(n.control_type),
                i + 1
            ));
        }
    }
    Ok(())
}
fn wildcard(pattern: &str, value: &str) -> bool {
    let (p, v) = (pattern.as_bytes(), value.as_bytes());
    let (mut a, mut b, mut star, mut retry) = (0, 0, None, 0);
    while b < v.len() {
        if a < p.len() && p[a] == v[b] {
            a += 1;
            b += 1;
        } else if a < p.len() && p[a] == b'*' {
            star = Some(a);
            a += 1;
            retry = b;
        } else if let Some(s) = star {
            a = s + 1;
            retry += 1;
            b = retry;
        } else {
            return false;
        }
    }
    while a < p.len() && p[a] == b'*' {
        a += 1;
    }
    a == p.len()
}
pub fn matches(nodes: &[DumpNode], skeleton: &str) -> Result<(), String> {
    let mut ancestors: Vec<usize> = Vec::new();
    let mut matched = Vec::new();
    for (line_no, line) in skeleton.lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent % 2 != 0 {
            return Err(format!(
                "skeleton line {}: use two-space indentation",
                line_no + 1
            ));
        }
        let level = indent / 2;
        let text = line.trim();
        let (ty, rest) = text
            .split_once(' ')
            .ok_or_else(|| format!("skeleton line {}: missing quoted Name", line_no + 1))?;
        let rest = rest.trim_start();
        let end = rest
            .rfind('"')
            .filter(|i| *i > 0 && rest.starts_with('"'))
            .ok_or_else(|| format!("skeleton line {}: missing Name quotes", line_no + 1))?;
        let name = &rest[1..end];
        let tail = rest[end + 1..].trim();
        let patterns = if tail.is_empty() {
            Vec::new()
        } else {
            tail.strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .ok_or_else(|| format!("skeleton line {}: invalid pattern list", line_no + 1))?
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        };
        let (start, stop) = if level == 0 {
            (0, nodes.len())
        } else {
            let parent = *ancestors
                .get(level - 1)
                .ok_or_else(|| format!("skeleton line {}: missing parent", line_no + 1))?;
            let stop = (parent + 1..nodes.len())
                .find(|i| nodes[*i].depth <= nodes[parent].depth)
                .unwrap_or(nodes.len());
            (parent + 1, stop)
        };
        let found = (start..stop)
            .find(|i| {
                let n = &nodes[*i];
                !matched.contains(i)
                    && control_type(n.control_type) == ty
                    && wildcard(name, &n.name)
                    && patterns.iter().all(|p| n.patterns.contains(p))
            })
            .ok_or_else(|| format!("skeleton line {} missing: {text}", line_no + 1))?;
        ancestors.truncate(level);
        ancestors.push(found);
        matched.push(found);
    }
    Ok(())
}
pub fn capture(client: &Client, root: &Item, output: &Path, skeleton: &str) -> Result<(), String> {
    prepare(output)?;
    persist(output, client.snapshot(root, Limits::default()), skeleton)
}
pub fn prepare(output: &Path) -> Result<(), String> {
    fs::create_dir_all(output.parent().ok_or("dump path has no parent")?)
        .map_err(|e| e.to_string())?;
    fs::write(output, "# UIA capture not completed\n").map_err(|e| e.to_string())
}
fn persist(output: &Path, report: WalkReport, skeleton: &str) -> Result<(), String> {
    let mut text = format(&report.nodes);
    if let Some(error) = &report.error {
        text.push_str(&format!("# UIA walk error: {error}\n"));
    }
    fs::write(output, text).map_err(|e| e.to_string())?;
    let errors = report
        .error
        .into_iter()
        .map(|e| format!("UIA walk: {e}"))
        .chain(assert_names(&report.nodes).err())
        .chain(matches(&report.nodes, skeleton).err())
        .collect::<Vec<_>>();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}
pub fn capture_hwnd(
    client: &Client,
    hwnd: isize,
    pid: u32,
    output: &Path,
    skeleton: &str,
) -> Result<(), String> {
    prepare(output)?;
    match client.window_by_hwnd(hwnd, pid) {
        Ok(root) => capture(client, &root, output, skeleton),
        Err(e) => persist(
            output,
            WalkReport {
                nodes: Vec::new(),
                error: Some(format!("UIA attach HWND: {e}")),
            },
            skeleton,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skeleton_successful_null_interfaces_are_absent_not_failures() {
        use super::super::support::client::nullable;
        use windows::{
            core::{Error, HRESULT},
            Win32::Foundation::{E_ACCESSDENIED, E_POINTER},
        };
        assert_eq!(
            nullable::<u32>(Err(Error::from_hresult(HRESULT(0)))).unwrap(),
            None
        );
        assert_eq!(
            nullable::<u32>(Err(Error::from_hresult(E_POINTER))).unwrap(),
            None
        );
        assert_eq!(nullable(Ok(7u32)).unwrap(), Some(7));
        assert_eq!(
            nullable::<u32>(Err(Error::from_hresult(E_ACCESSDENIED)))
                .unwrap_err()
                .code(),
            E_ACCESSDENIED
        );
    }
    #[test]
    fn skeleton_partial_dump_is_written_before_walk_and_name_failures_return() {
        let fixture = super::super::support::Fixture::new();
        let output = fixture.root.join("partial.txt");
        prepare(&output).unwrap();
        let report = WalkReport {
            nodes: vec![node(0, UIA_WindowControlTypeId, "", vec![])],
            error: Some("test walk failure".into()),
        };
        let error = persist(&output, report, "Window \"required\"").unwrap_err();
        let written = fs::read_to_string(output).unwrap();
        assert!(written.contains("Window \"\""));
        assert!(written.contains("test walk failure"));
        assert!(error.contains("unnamed Window") && error.contains("missing"));
    }
    fn node(
        depth: usize,
        ty: UIA_CONTROLTYPE_ID,
        name: &str,
        patterns: Vec<&'static str>,
    ) -> DumpNode {
        DumpNode {
            depth,
            control_type: ty.0,
            name: name.into(),
            automation_id: String::new(),
            patterns,
            accelerator: String::new(),
            access_key: String::new(),
            offscreen: false,
            content: true,
        }
    }
    #[test]
    fn skeleton_matches_required_descendants_wildcards_and_pattern_subsets() {
        let nodes = vec![
            node(0, UIA_WindowControlTypeId, "fixture", vec![]),
            node(1, UIA_PaneControlTypeId, "native wrapper", vec![]),
            node(
                2,
                UIA_ListControlTypeId,
                "Files (2)",
                vec!["Selection", "ItemContainer"],
            ),
            node(
                3,
                UIA_ListItemControlTypeId,
                "alpha.txt",
                vec!["Invoke", "SelectionItem"],
            ),
        ];
        assert!(matches(&nodes,"Window \"*\"\n  List \"Files (*)\" {Selection}\n    ListItem \"*.txt\" {Invoke,SelectionItem}").is_ok());
        assert!(matches(&nodes, "Window \"*\"\n  List \"Files (*)\" {Toggle}").is_err());
        assert!(!wildcard("*.png", "alpha.txt"));
    }
    #[test]
    fn skeleton_rejects_matching_names_outside_the_required_parent() {
        let nodes = vec![
            node(0, UIA_WindowControlTypeId, "root", vec![]),
            node(1, UIA_ListControlTypeId, "A", vec![]),
            node(1, UIA_ListItemControlTypeId, "outside", vec!["Invoke"]),
        ];
        assert!(matches(
            &nodes,
            "Window \"*\"\n  List \"A\"\n    ListItem \"outside\" {Invoke}"
        )
        .is_err());
    }
    #[test]
    fn skeleton_name_rule_rejects_unnamed_headers_inputs_and_unmarked_images() {
        for ty in [
            UIA_HeaderControlTypeId,
            UIA_EditControlTypeId,
            UIA_ImageControlTypeId,
        ] {
            assert!(assert_names(&[node(0, ty, "", vec![])]).is_err());
        }
        assert!(assert_names(&[node(0, UIA_SeparatorControlTypeId, "", vec![])]).is_ok());
    }
    #[test]
    fn skeleton_scrollbar_allowance_is_limited_to_native_edit_ancestors() {
        assert!(assert_names(&[
            node(0, UIA_EditControlTypeId, "Address", vec![]),
            node(1, UIA_ScrollBarControlTypeId, "", vec![])
        ])
        .is_ok());
        assert!(assert_names(&[
            node(0, UIA_ListControlTypeId, "Files", vec![]),
            node(1, UIA_ScrollBarControlTypeId, "", vec![])
        ])
        .is_err());
    }
    #[test]
    fn skeleton_unnamed_native_scroll_corner_thumb_allowance_is_narrow() {
        let mut document = node(1, UIA_DocumentControlTypeId, "Licences", vec!["Text"]);
        document.automation_id = "319".into();
        let thumb = node(2, UIA_ThumbControlTypeId, "", vec![]);
        let root = node(0, UIA_WindowControlTypeId, "Settings", vec![]);
        assert!(assert_names(&[
            root.clone(),
            document.clone(),
            node(2, UIA_ScrollBarControlTypeId, "Vertical", vec![]),
            node(3, UIA_ThumbControlTypeId, "Position", vec![]),
            node(2, UIA_ScrollBarControlTypeId, "Horizontal", vec![]),
            node(3, UIA_ThumbControlTypeId, "Position", vec![]),
            thumb.clone(),
        ])
        .is_ok());
        for id in ["", "Licences", "319x", "+319", " 319", "319 "] {
            let mut parent = document.clone();
            parent.automation_id = id.into();
            assert!(assert_names(&[root.clone(), parent, thumb.clone()]).is_err());
        }
        assert!(assert_names(&[
            root.clone(),
            document.clone(),
            node(2, UIA_GroupControlTypeId, "Content", vec![]),
            node(3, UIA_ThumbControlTypeId, "", vec![]),
        ])
        .is_err());
        assert!(assert_names(&[node(0, UIA_ThumbControlTypeId, "", vec![])]).is_err());
        assert!(assert_names(&[
            document.clone(),
            node(3, UIA_ThumbControlTypeId, "", vec![]),
        ])
        .is_err());
        for ty in [
            UIA_ButtonControlTypeId,
            UIA_EditControlTypeId,
            UIA_ImageControlTypeId,
            UIA_TextControlTypeId,
            UIA_SliderControlTypeId,
        ] {
            assert!(
                assert_names(&[root.clone(), document.clone(), node(2, ty, "", vec![]),]).is_err()
            );
        }
    }
}

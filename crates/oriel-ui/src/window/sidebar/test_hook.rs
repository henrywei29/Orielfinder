use super::*;
use crate::pane::{context_menu::Node, drag::TestDrop};
use std::path::{Path, PathBuf};

impl App {
    pub(in crate::window) fn test_sidebar_step(&mut self, step: &str) {
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "state" => {
                let drives: String = self.sidebar.drives.iter().map(|d| d.letter).collect();
                let items = self
                    .sidebar
                    .items()
                    .map_or_else(|| "unknown".into(), |n| n.to_string());
                record(
                    &self.diag,
                    "sidebar_state",
                    &[
                        ("visible", &self.sidebar.visible.to_string()),
                        ("width", &self.sidebar.width.to_string()),
                        ("expanded", &self.sidebar.expanded.to_string()),
                        ("scroll", &self.sidebar.scroll.to_string()),
                        ("drives", &drives),
                        ("bin_items", &items),
                        ("left_px", &SHELL_LEFT.get().to_string()),
                    ],
                );
            }
            "refresh" => self.signal_sidebar_device(),
            "width" => {
                if let Ok(width) = arg.parse::<f64>() {
                    if self.sidebar.visible && !self.strip_blocked() && !self.sidebar.owns_pointer()
                    {
                        let x = self.sidebar.width;
                        self.start_sidebar_resize(x);
                        let resized = self.move_sidebar_resize(clamp_width(width));
                        self.finish_sidebar_resize();
                        if resized {
                            self.defer_sidebar_hosts();
                        }
                    }
                }
            }
            "scroll" => {
                if let Ok(scroll) = arg.parse::<f32>() {
                    if scroll.is_finite() && self.sidebar.visible {
                        self.scroll_sidebar(scroll - self.sidebar.scroll);
                    }
                }
            }
            "drop" => self.test_sidebar_drop(arg, "drop", SideHit::Bin),
            // OLE hover only (enter + over, the session stays) over the bin row / the Home row.
            "hover" => self.test_sidebar_drop(arg, "hover", SideHit::Bin),
            "hoverhome" => self.test_sidebar_drop(arg, "hover", SideHit::Home),
            "leave" => {
                self.win.services.drag.test = Some(TestDrop {
                    paths: Vec::new(),
                    point: [0.0, 0.0],
                    keys: 1,
                    stage: "leave".into(),
                });
                let _ = platform::post(self.hwnd, crate::pane::drag::WM_DND_TEST);
            }
            "menu" => {
                if let Some(hit) = self.test_drive(arg) {
                    if let Some(popup) = self.sidebar_popup(Some(hit), [0, 0]) {
                        let labels = popup
                            .nodes
                            .iter()
                            .filter_map(|node| match node {
                                Node::Item { label, .. }
                                | Node::Sub { label, .. }
                                | Node::Loading(label) => Some(label.as_str()),
                                Node::Separator => None,
                            })
                            .collect::<Vec<_>>()
                            .join("|");
                        record(&self.diag, "sidebar_menu", &[("items", &labels)]);
                    }
                }
            }
            "home" | "bin" | "toggle" | "help" | "log" | "drive" | "mid" => {
                let hit = match verb {
                    "home" => Some(SideHit::Home),
                    "bin" => Some(SideHit::Bin),
                    "toggle" => Some(SideHit::GroupToggle),
                    "log" => Some(SideHit::Log),
                    "help" => Some(SideHit::Help),
                    _ => self.test_drive(arg),
                };
                if let Some(hit) = hit.filter(|&hit| self.sidebar_layout().rect(hit).is_some()) {
                    if self.sidebar_click(hit, verb == "mid") {
                        let _ = platform::post(self.hwnd, navigate::WM_PATH_DISPLAY);
                    }
                }
            }
            _ => record(&self.diag, "sidebar_test", &[("verb", verb)]),
        }
    }

    fn test_drive(&self, arg: &str) -> Option<SideHit> {
        let letter = arg.parse::<char>().ok()?.to_ascii_uppercase();
        self.sidebar
            .drives
            .iter()
            .position(|d| d.letter == letter)
            .map(SideHit::Drive)
    }

    fn test_sidebar_drop(&mut self, arg: &str, stage: &str, target: SideHit) {
        let Some([left, top, right, bottom]) = self
            .sidebar_layout()
            .visible_rect(target)
            .filter(|_| self.sidebar.visible && !self.strip_blocked())
        else {
            record(
                &self.diag,
                "sidebar_test",
                &[("drop", "bin row not available")],
            );
            return;
        };
        let Some(paths) = test_drop_paths(arg) else {
            record(
                &self.diag,
                "sidebar_test",
                &[("drop", "paths must be under D:\\codex")],
            );
            return;
        };
        let scale = self.sidebar_scale();
        self.win.services.drag.test = Some(TestDrop {
            paths,
            point: [(left + right) * 0.5 * scale, (top + bottom) * 0.5 * scale],
            keys: 1,
            stage: stage.into(),
        });
        let _ = platform::post(self.hwnd, crate::pane::drag::WM_DND_TEST);
    }
}

fn test_drop_paths(arg: &str) -> Option<Vec<PathBuf>> {
    let root = Path::new(r"D:\codex");
    let resolved_root = root.canonicalize().ok()?;
    arg.split(',')
        .map(|path| {
            let path = path.trim();
            let rest = path.get(9..)?;
            if !path.get(..9)?.eq_ignore_ascii_case(r"D:\codex\")
                || rest.is_empty()
                || rest.contains([':', '/'])
                || rest
                    .split('\\')
                    .any(|part| part.trim_end_matches(['.', ' ']).is_empty())
            {
                return None;
            }
            let path = PathBuf::from(path);
            let resolved = path.canonicalize().ok()?;
            (resolved != resolved_root && resolved.starts_with(&resolved_root)).then_some(path)
        })
        .collect()
}

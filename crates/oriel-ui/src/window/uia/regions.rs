//! F6 follows the visible rows. Pane-local addresses follow the shared command
//! bar, while a single address row precedes it.
//! Read-only status text is skipped. Reverse traverses exactly the same order.
//! Consecutive panes retain their M5 relative order; overlays trap the command.
use super::*;
use crate::workspace::PaneId;
use chrome::Surface;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Region {
    Chrome(Surface),
    Address,
    Pane(PaneId),
    Preview,
    Shelf,
}
fn order(
    panes: impl IntoIterator<Item = PaneId>,
    pane_headers: bool,
    sidebar: bool,
    preview: bool,
    shelf: bool,
    git: bool,
) -> Vec<Region> {
    let mut out = vec![
        Region::Chrome(Surface::Tabs),
        Region::Address,
        Region::Chrome(Surface::CommandBar),
    ];
    if pane_headers {
        out.swap(1, 2);
    }
    if sidebar {
        out.push(Region::Chrome(Surface::Sidebar));
    }
    out.extend(panes.into_iter().map(Region::Pane));
    if preview {
        out.push(Region::Preview);
    }
    if shelf {
        out.push(Region::Shelf);
    }
    if git {
        out.push(Region::Chrome(Surface::GitBar));
    }
    out
}
fn next(order: &[Region], current: Region, reverse: bool) -> Option<Region> {
    if order.is_empty() {
        return None;
    }
    let index = order.iter().position(|r| *r == current).unwrap_or(0);
    Some(
        order[if reverse {
            (index + order.len() - 1) % order.len()
        } else {
            (index + 1) % order.len()
        }],
    )
}
pub(in crate::window) fn cycle(app: &mut App, reverse: bool) -> bool {
    if app.palette.is_open()
        || app.help.is_some()
        || app.nav_popup.popup.is_open()
        || app.win.active().git_bar.open
        || app.with_pane(|p, _| p.overlay_modal() || p.s.menu.is_open())
    {
        return true;
    }
    let panes: Vec<_> = app.win.panes.active_tab().workspace.pane_ids().collect();
    let mut regions = order(
        panes,
        app.ui.rects.get(app.ui.toolbar).is_none(),
        app.sidebar.visible,
        app.win.panes.active_tab().workspace.pane_ids().any(|id| {
            app.win
                .panes
                .get(id)
                .is_some_and(|p| p.preview.keyboard_visible())
        }),
        app.shelf_keyboard_visible(),
        app.win.panes.active_tab().workspace.pane_ids().any(|id| {
            app.win
                .panes
                .get(id)
                .is_some_and(|p| p.git_bar.bar.is_some())
        }),
    );
    let elements = chrome::snapshot(app);
    regions.retain(|r| match r {
        Region::Chrome(surface) => elements.iter().any(|e| {
            e.enabled
                && e.focusable
                && matches!(e.node.kind,node::Kind::Chrome {surface:s,..} if s==*surface)
        }),
        _ => true,
    });
    let current = if let Some((surface, _, _)) = chrome::focused() {
        match surface {
            Surface::Shelf => Region::Shelf,
            Surface::Preview => Region::Preview,
            Surface::AddressBar => Region::Address,
            _ => Region::Chrome(surface),
        }
    } else if app.ui.input.focused == Some(app.ui.path) {
        Region::Address
    } else if app.preview_keyboard_focused() {
        Region::Preview
    } else if app.shelf_keyboard_focused() {
        Region::Shelf
    } else {
        Region::Pane(app.win.panes.active_id())
    };
    let Some(region) = next(&regions, current, reverse) else {
        return false;
    };
    chrome::clear_focus();
    app.blur_preview();
    app.blur_shelf_keyboard();
    match region {
        Region::Chrome(surface) => {
            if surface == Surface::Sidebar {
                app.reveal_for_keyboard();
            }
            chrome::focus_first(app, surface);
        }
        Region::Address => {
            chrome::focus_first(app, Surface::AddressBar);
        }
        Region::Pane(id) => {
            app.activate_pane(id, true);
            app.with_pane_id(id, |p, ctx| p.focus_pane_content(ctx));
        }
        Region::Preview => {
            app.focus_preview_keyboard();
        }
        Region::Shelf => {
            app.focus_shelf_keyboard();
            chrome::focus_first(app, Surface::Shelf);
        }
    }
    #[cfg(not(feature = "release"))]
    super::super::record(
        &app.diag,
        "focus_region",
        &[("region", &format!("{region:?}"))],
    );
    super::super::changed(app, true);
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_region_cycle_skips_hidden_and_preserves_consecutive_panes() {
        for count in [1, 2, 6] {
            let panes: Vec<_> = (1..=count).map(PaneId).collect();
            let regions = order(panes.clone(), count > 1, false, false, false, false);
            let command = Region::Chrome(Surface::CommandBar);
            let address = Region::Address;
            assert_eq!(
                regions[1..3],
                if count == 1 {
                    [address, command]
                } else {
                    [command, address]
                }
            );
            assert_eq!(
                &regions[3..],
                panes.iter().copied().map(Region::Pane).collect::<Vec<_>>()
            );
            for pair in panes.windows(2) {
                assert_eq!(
                    next(&regions, Region::Pane(pair[0]), false),
                    Some(Region::Pane(pair[1]))
                );
            }
            for region in &regions {
                let forward = next(&regions, *region, false).unwrap();
                assert_eq!(next(&regions, forward, true), Some(*region));
            }
        }
        let regions = order([PaneId(1), PaneId(2)], true, true, true, true, true);
        assert_eq!(
            regions,
            vec![
                Region::Chrome(Surface::Tabs),
                Region::Chrome(Surface::CommandBar),
                Region::Address,
                Region::Chrome(Surface::Sidebar),
                Region::Pane(PaneId(1)),
                Region::Pane(PaneId(2)),
                Region::Preview,
                Region::Shelf,
                Region::Chrome(Surface::GitBar)
            ]
        );
    }
}

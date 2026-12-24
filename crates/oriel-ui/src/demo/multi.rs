use super::*;
use crate::workspace::{
    geometry::{self, Bounds},
    multi::{self, Divider, LIMIT},
    Layout as WorkspaceLayout,
};
use oriel_render::Frame;

pub(super) struct PaneBank {
    pub(super) column: ElementId,
    pub(super) bank: Bank,
}

#[derive(Default)]
pub(super) struct MultiHost {
    pub(super) banks: Vec<PaneBank>,
    pub(super) count: usize,
    order: [usize; LIMIT],
    dividers: Vec<Divider>,
    floating: bool,
}

impl MultiHost {
    pub(super) fn draw_order(&self) -> impl DoubleEndedIterator<Item = Slot> + '_ {
        self.order[..self.count].iter().copied().map(Slot::Multi)
    }
}

impl Demo {
    pub(super) fn set_multi_count(&mut self, count: usize) {
        let count = count.min(LIMIT);
        self.multi.count = count;
        self.multi.floating = false;
        while self.multi.banks.len() < count {
            let column = insert(
                &mut self.tree,
                self.host,
                Kind::Container,
                fixed(0.0, 0.0),
                "",
            );
            let row = insert(
                &mut self.tree,
                column,
                Kind::Container,
                Layout::default(),
                "",
            );
            let button = |tree: &mut Tree| insert(tree, row, Kind::Button, Layout::default(), "");
            let grip = button(&mut self.tree);
            if let Some(e) = self.tree.get_mut(grip) {
                e.focusable = false;
            }
            let up = button(&mut self.tree);
            let refresh = button(&mut self.tree);
            let back = button(&mut self.tree);
            let forward = button(&mut self.tree);
            let path = insert(&mut self.tree, row, Kind::EditHost, Layout::default(), "");
            let copy = button(&mut self.tree);
            let view = button(&mut self.tree);
            let close = button(&mut self.tree);
            let content = insert(
                &mut self.tree,
                column,
                Kind::Placeholder,
                Layout::default(),
                "",
            );
            let bank = Bank {
                back,
                forward,
                up,
                refresh,
                path,
                content,
                copy: Some(copy),
                header: None,
                multi: Some(MultiHeaderIds {
                    row,
                    grip,
                    view,
                    close,
                }),
            };
            bind_bank(&mut self.keymap, bank);
            self.multi.banks.push(PaneBank { column, bank });
        }
        for (i, bank) in self.multi.banks.iter().enumerate() {
            if let Some(e) = self.tree.get_mut(bank.column) {
                e.visible = i < count;
            }
        }
        self.multi.dividers.clear();
    }

    fn scale(&self) -> f64 {
        f64::from(self.dpi.max(96)) / 96.0
    }

    pub(crate) fn multi_host_size(&self) -> Option<[f64; 2]> {
        let host = self.rects.get(self.host)?;
        let scale = self.scale();
        Some([
            f64::from((host.right - host.left).max(0)) / scale,
            f64::from((host.bottom - host.top).max(0)) / scale,
        ])
    }

    pub(crate) fn is_floating(&self) -> bool {
        self.multi.floating
    }

    pub(crate) fn sort_multi_panes(&mut self, workspace: &Workspace) {
        let order = &mut self.multi.order[..self.multi.count];
        for (index, entry) in order.iter_mut().enumerate() {
            *entry = index;
        }
        if let Workspace::Multi {
            layout: WorkspaceLayout::Floating,
            panes,
            ..
        } = workspace
        {
            order.sort_unstable_by_key(|&i| (panes[i].z, i));
        }
    }

    pub(crate) fn floating_edge_at(&self, x: i32, y: i32) -> Option<(Slot, multi::Edge)> {
        if !self.is_floating() {
            return None;
        }
        let slot = self.slot_at(x, y)?;
        let rect = self.column_rect(slot)?;
        let scale = self.scale();
        let edge = multi::Edge::hit(
            [
                f64::from(x - rect.left) / scale,
                f64::from(y - rect.top) / scale,
            ],
            [
                f64::from(rect.right - rect.left) / scale,
                f64::from(rect.bottom - rect.top) / scale,
            ],
        )?;
        Some((slot, edge))
    }

    pub(crate) fn layout_multi(&mut self, workspace: &mut Workspace) {
        let Some(host) = self.rects.get(self.host) else {
            return;
        };
        let Some([w, h]) = self.multi_host_size() else {
            return;
        };
        let usable = w > 0.0 && h > 0.0;
        if usable {
            multi::constrain_workspace(workspace, [w, h]);
        }
        let Workspace::Multi {
            panes,
            layout,
            arrangement,
            col_weights,
            row_weights,
            ..
        } = workspace
        else {
            return;
        };
        let scale = self.scale();
        let count = self.multi.count;
        self.multi.floating = *layout == WorkspaceLayout::Floating;
        self.multi.dividers.clear();
        let tiled = if *layout == WorkspaceLayout::Tiled {
            let tiled = multi::tiles(count, *arrangement, w, h, col_weights, row_weights);
            self.multi
                .dividers
                .extend(multi::dividers(&tiled, *arrangement));
            tiled
        } else {
            Vec::new()
        };
        let px = |b: Bounds| {
            Rect::new(
                host.left + (b.x * scale).round() as i32,
                host.top + (b.y * scale).round() as i32,
                host.left + ((b.x + b.w) * scale).round() as i32,
                host.top + ((b.y + b.h) * scale).round() as i32,
            )
        };
        for (i, (pane, elements)) in panes.iter().zip(&self.multi.banks[..count]).enumerate() {
            let b = tiled.get(i).copied().unwrap_or_else(|| {
                if usable {
                    pane.bounds
                } else {
                    geometry::constrain_floating(pane.bounds, w, h)
                }
            });
            let header = b.h.min(f64::from(HEADER_DIP));
            self.rects.set(elements.column, px(b));
            let bank = elements.bank;
            self.rects.set(
                bank.content,
                px(Bounds::new(b.x, b.y + header, b.w, b.h - header)),
            );
            let Some(ids) = bank.multi else { continue };
            self.rects
                .set(ids.row, px(Bounds::new(b.x, b.y, b.w, header)));
            let shrink = (b.w / 230.0).min(1.0);
            let gap = 2.0 * shrink;
            let pad = ((b.w - 234.0) / 2.0).clamp(0.0, 3.0);
            let path = (b.w - 2.0 * pad - 8.0 * gap - 210.0 * shrink).max(0.0);
            let height = header.min(26.0);
            let y = b.y + (header - height) / 2.0;
            let mut x = b.x + pad;
            for (id, width) in [
                (ids.grip, 18.0 * shrink),
                (bank.back, 24.0 * shrink),
                (bank.forward, 24.0 * shrink),
                (bank.up, 24.0 * shrink),
                (bank.refresh, 24.0 * shrink),
                (bank.path, path),
                (bank.copy.unwrap_or(bank.path), 24.0 * shrink),
                (ids.view, 48.0 * shrink),
                (ids.close, 24.0 * shrink),
            ] {
                self.rects.set(id, px(Bounds::new(x, y, width, height)));
                x += width + gap;
            }
        }
        self.sort_multi_panes(workspace);
    }

    pub(crate) fn multi_draw_order(&self) -> impl Iterator<Item = Slot> + '_ {
        self.multi.draw_order()
    }

    pub(crate) fn multi_dividers(&self) -> &[Divider] {
        &self.multi.dividers
    }

    pub(crate) fn multi_divider_hit(&self, x: i32, y: i32) -> Option<Divider> {
        let host = self.rects.get(self.host)?;
        let scale = f64::from(self.dpi.max(96)) / 96.0;
        multi::divider_hit(
            self.multi_dividers(),
            f64::from(host.right - host.left) / scale,
            f64::from(host.bottom - host.top) / scale,
            f64::from(x - host.left) / scale,
            f64::from(y - host.top) / scale,
        )
    }

    pub(crate) fn hit_test(&self, x: i32, y: i32) -> Option<ElementId> {
        self.hit_element(x, y, false)
    }

    pub(crate) fn hover_test(&self, x: i32, y: i32) -> Option<ElementId> {
        self.hit_element(x, y, true)
    }

    fn hit_element(&self, x: i32, y: i32, include_disabled: bool) -> Option<ElementId> {
        if self.multi.count == 0 {
            return crate::input::hit_test(&self.tree, &self.rects, x, y);
        }
        let bank = self.bank(self.slot_at(x, y)?);
        let header = bank.multi?;
        [
            header.grip,
            bank.up,
            bank.refresh,
            bank.path,
            header.view,
            header.close,
            bank.content,
        ]
        .into_iter()
        .find(|&id| {
            self.tree
                .get(id)
                .is_some_and(|e| e.enabled || include_disabled)
                && self.rects.get(id).is_some_and(|r| r.contains(x, y))
        })
    }

    pub(crate) fn dip_rect(&self, rect: Rect) -> [f32; 4] {
        let scale = 96.0 / self.dpi.max(96) as f32;
        [rect.left, rect.top, rect.right, rect.bottom].map(|p| p as f32 * scale)
    }

    pub(crate) fn draw_multi_bank(&self, frame: &Frame<'_>, bank: Bank) {
        let Some(h) = bank.multi else { return };
        for id in [
            h.row,
            h.grip,
            bank.back,
            bank.forward,
            bank.up,
            bank.refresh,
            bank.path,
            h.view,
            h.close,
            bank.content,
        ]
        .into_iter()
        .chain(bank.copy)
        {
            let (Some(element), Some(rect)) = (self.tree.get(id), self.rects.get(id)) else {
                continue;
            };
            let r = self.dip_rect(rect);
            match element.kind {
                Kind::Container => frame.fill(r, theme::palette().chrome.rgb),
                Kind::EditHost => {
                    frame.rounded_fill(
                        r,
                        theme::metrics::CONTROL_RADIUS,
                        theme::palette().content.rgb,
                    );
                    frame.rounded_outline(
                        r,
                        theme::metrics::CONTROL_RADIUS,
                        1.,
                        if self.input.focused == Some(id) && self.input.active {
                            theme::palette().textbox_focus_border
                        } else {
                            theme::palette().border_subtle
                        },
                    );
                }
                Kind::Button if element.enabled => {
                    if self.input.pressed == Some(id) {
                        frame.rounded_fill(
                            r,
                            theme::metrics::CONTROL_RADIUS,
                            theme::palette().bg_active,
                        );
                    } else if self.input.hovered == Some(id) {
                        frame.rounded_fill(
                            r,
                            theme::metrics::CONTROL_RADIUS,
                            theme::palette().bg_hover,
                        );
                    }
                }
                _ => {}
            }
            if self.input.focused == Some(id) && self.input.active && self.input.keyboard_cues {
                frame.rounded_outline(
                    [r[0] + 1.0, r[1] + 1.0, r[2] - 1.0, r[3] - 1.0],
                    theme::metrics::CONTROL_RADIUS,
                    theme::palette().focus_stroke_width,
                    theme::palette().focus_visual,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{Arrangement, PaneId, Tab, TabId};

    fn create(layout: WorkspaceLayout, count: u32) -> Workspace {
        let mut tab = Tab::new(TabId(1), Workspace::Single(PaneId(1)));
        multi::enter(&mut tab, layout, Arrangement::Grid, PaneId(2));
        for i in 3..=count {
            multi::add(&mut tab.workspace, PaneId(i));
        }
        tab.workspace
    }

    #[test]
    fn tiled_banks_and_headers_share_dpi_rounded_edges() {
        let mut workspace = create(WorkspaceLayout::Tiled, 4);
        for dpi in [96, 144, 192] {
            let scale = dpi / 48;
            let mut ui = Demo::new(((1200 * scale / 2) as i32, (800 * scale / 2) as i32), dpi);
            assert!(ui.multi.banks.is_empty());
            ui.set_workspace(&mut workspace);
            assert!(ui.rects.get(ui.toolbar).is_none());
            let host = ui.rects.get(ui.host).unwrap();
            assert_eq!(host.top, (74 * scale / 2) as i32);
            let first = ui.column_rect(Slot::Multi(0)).unwrap();
            let last = ui.column_rect(Slot::Multi(3)).unwrap();
            assert_eq!(
                (first.left, first.top, last.right, last.bottom),
                (host.left, host.top, host.right, host.bottom)
            );
            assert_eq!((first.right, first.bottom), (last.left, last.top));
            assert_eq!(
                ui.multi_divider_hit(first.right, first.top + 10)
                    .unwrap()
                    .axis,
                multi::Axis::Column
            );
            assert_eq!(
                ui.multi_divider_hit(first.left + 10, first.bottom)
                    .unwrap()
                    .axis,
                multi::Axis::Row
            );
            for i in 0..4 {
                let slot = Slot::Multi(i);
                let bank = ui.bank(slot);
                let ids = bank.multi.unwrap();
                let path = ui.rects.get(bank.path).unwrap();
                let content = ui.rects.get(bank.content).unwrap();
                let row = ui.rects.get(ids.row).unwrap();
                let up = ui.rects.get(bank.up).unwrap();
                assert_eq!(row.bottom - row.top, (32 * scale / 2) as i32);
                assert_eq!(content.top, row.bottom);
                assert_eq!(path.bottom - path.top, (26 * scale / 2) as i32);
                assert_eq!(up.right - up.left, (24 * scale / 2) as i32);
                assert_eq!(ui.hit_test(path.left + 1, path.top + 1), Some(bank.path));
                assert_eq!(ui.slot_of(ids.close), Some(slot));
            }
            ui.set_workspace(&mut create(WorkspaceLayout::Tiled, 3));
            assert_eq!(ui.slot_at(last.left + 1, last.top + 1), None);
            ui.set_workspace(&mut Workspace::Single(PaneId(1)));
            assert!(ui.rects.get(ui.toolbar).is_some());
            assert_eq!(ui.multi.banks.len(), 4, "banks are reused on re-entry");
        }
    }

    #[test]
    fn controls_dispatch_only_in_their_bank_and_floating_hit_follows_z() {
        let mut workspace = create(WorkspaceLayout::Floating, 2);
        let mut ui = Demo::new((1200, 800), 96);
        ui.set_workspace(&mut workspace);
        let first = ui.bank(Slot::Multi(0));
        let second = ui.bank(Slot::Multi(1));
        let h = second.multi.unwrap();
        ui.select(Slot::Multi(1));
        assert_eq!(ui.button_command(h.close), Some(Command::ClosePane));
        assert_eq!(ui.button_command(h.view), Some(Command::PaneViewMenu));
        assert_eq!(ui.button_command(first.up), None);
        ui.set_navigation(false, false, false, true);
        assert_eq!(ui.button_command(second.up), None);
        assert_eq!(ui.button_command(second.back), None);
        assert_eq!(ui.button_command(second.forward), None);
        assert!(ui.tree.get(first.up).unwrap().enabled);
        assert!(ui.tree.get(first.back).unwrap().enabled);
        assert_eq!(
            ui.button_command(second.copy.unwrap()),
            Some(Command::PaneCopyPath)
        );
        for (id, key, command) in [
            (first.path, "Enter", Command::SubmitPath),
            (second.path, "Esc", Command::FocusContent),
            (h.close, "Space", Command::ClosePane),
            (h.view, "Enter", Command::PaneViewMenu),
        ] {
            ui.input.focus(&ui.tree, Some(id), true);
            assert_eq!(ui.command(key.parse().unwrap()), Some(command));
        }
        let overlap = ui.column_rect(Slot::Multi(1)).unwrap();
        let x = overlap.left + 4;
        let y = overlap.top + 40;
        assert_eq!(ui.hit_test(x, y), Some(second.content));
        if let Workspace::Multi { panes, .. } = &mut workspace {
            panes[0].z = 2;
        }
        ui.layout_multi(&mut workspace);
        assert_eq!(ui.hit_test(x, y), Some(first.content));
    }

    #[test]
    fn floating_rects_and_resize_zones_scale_with_dpi() {
        for dpi in [96, 144, 192] {
            let px = |dip| dip * dpi as i32 / 96;
            let mut ui = Demo::new((px(1200), px(800)), dpi);
            let mut workspace = create(WorkspaceLayout::Floating, 2);
            ui.set_workspace(&mut workspace);
            let host = ui.rects.get(ui.host).unwrap();
            let slot = Slot::Multi(1);
            let rect = ui.column_rect(slot).unwrap();
            assert_eq!(
                rect,
                Rect::new(
                    host.left + px(48),
                    host.top + px(48),
                    host.left + px(468),
                    host.top + px(348)
                )
            );
            use multi::Edge::*;
            for (x, y, edge) in [
                (6, 6, Nw),
                (414, 6, Ne),
                (6, 294, Sw),
                (414, 294, Se),
                (2, 160, W),
                (418, 160, E),
                (210, 2, N),
                (210, 298, S),
            ] {
                assert_eq!(
                    ui.floating_edge_at(rect.left + px(x), rect.top + px(y)),
                    Some((slot, edge))
                );
            }
            assert_eq!(
                ui.floating_edge_at(rect.left + px(6), rect.top + px(14)),
                None
            );
            assert_eq!(ui.floating_edge_at(rect.right, rect.top + px(160)), None);
            assert!(ui.multi_dividers().is_empty());
            multi::raise(&mut workspace, PaneId(1));
            ui.sort_multi_panes(&workspace);
            assert_eq!(
                ui.slot_at(rect.left + px(6), rect.top + px(6)),
                Some(Slot::Multi(0))
            );
            assert_eq!(
                ui.floating_edge_at(rect.left + px(6), rect.top + px(6)),
                None
            );
            let mut tiled = create(WorkspaceLayout::Tiled, 2);
            ui.set_workspace(&mut tiled);
            assert_eq!(
                ui.floating_edge_at(host.left + px(2), host.top + px(2)),
                None
            );
        }
    }

    #[test]
    fn floating_host_resize_writes_back_the_constrained_rect() {
        let mut ui = Demo::new((1000, 750), 96);
        let mut workspace = create(WorkspaceLayout::Floating, 2);
        ui.set_workspace(&mut workspace);
        let initial = workspace.clone();
        ui.resize((450, 300), 96);
        ui.layout_multi(&mut workspace);
        assert_ne!(initial, workspace);
        let small_host = ui.rects.get(ui.host).unwrap();
        let small_pane = ui.column_rect(Slot::Multi(1)).unwrap();
        assert_eq!(small_pane, small_host);
        let small_shape = workspace.clone();
        ui.resize((1000, 750), 96);
        ui.layout_multi(&mut workspace);
        assert_eq!(workspace, small_shape);
        assert_eq!(ui.column_rect(Slot::Multi(1)), Some(small_pane));
    }
}

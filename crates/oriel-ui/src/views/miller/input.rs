use super::*;

impl Miller {
    pub(crate) fn wheel_at(
        &mut self,
        model: &FolderModel,
        index: usize,
        delta: i16,
        horizontal: bool,
        lines: u32,
        now: f64,
    ) {
        let row = self.row();
        if horizontal {
            self.spacer_end = self.x.position;
            let max = self.max_x();
            let target =
                scroll::wheel_target(self.x.target, delta, lines, row, self.viewport(), max);
            if self.animations {
                self.x.retarget(target, now);
            } else {
                self.x.jump(target, max);
            }
        } else if let Some(c) = self.columns.get_mut(index) {
            let count = c.model.as_ref().unwrap_or(model).indices.len();
            let max = c.max_y(count, row);
            let target = scroll::wheel_target(
                c.y.target,
                delta,
                lines,
                row,
                c.bounds[3] - c.bounds[1],
                max,
            );
            if self.animations {
                c.y.retarget(target, now);
            } else {
                c.y.jump(target, max);
            }
        }
        self.relayout(model);
    }

    pub(super) fn scroll_column(&mut self, model: &FolderModel, index: usize, step: f32) {
        let scale = self.scale();
        let row = self.row();
        if let Some(c) = self.columns.get_mut(index) {
            let count = c.model.as_ref().unwrap_or(model).indices.len();
            let max = c.max_y(count, row);
            let next = c.y.position + step * scale;
            c.y.jump(next.clamp(0.0, max), max);
        }
        self.relayout(model);
    }

    pub(super) fn press_bar(&mut self, model: &FolderModel, p: [f32; 2]) -> bool {
        if let Some(bar) = self
            .bar
            .filter(|bar| scroll::contains(bar.track, p[0], p[1]))
        {
            if scroll::contains(bar.thumb, p[0], p[1]) {
                self.drag = Some(Drag::Horizontal(p[0] - bar.thumb[0]));
                return true;
            }
            let delta = self.viewport() * if p[0] < bar.thumb[0] { -1.0 } else { 1.0 };
            self.x.jump(self.x.position + delta, self.max_x());
            self.spacer_end = self.x.position;
            self.relayout(model);
            return true;
        }
        let Some(i) = self.column_at(p) else {
            return false;
        };
        let Some(bar) = self.columns[i]
            .bar
            .filter(|bar| scroll::contains(bar.track, p[0], p[1]))
        else {
            return false;
        };
        if scroll::contains(bar.thumb, p[0], p[1]) {
            self.drag = Some(Drag::Vertical(i, p[1] - bar.thumb[1]));
        } else {
            self.scroll_column(
                model,
                i,
                (bar.track[3] - bar.track[1]) / self.scale()
                    * if p[1] < bar.thumb[1] { -1.0 } else { 1.0 },
            );
        }
        true
    }

    pub(super) fn move_pointer(&mut self, model: &FolderModel, p: [f32; 2]) -> bool {
        let scale = self.scale();
        let row = self.row();
        if let Some(drag) = self.drag {
            match drag {
                Drag::Resize {
                    index,
                    x,
                    width,
                    all,
                    outer,
                    moved,
                } => {
                    if (p[0] - x).abs() < 0.5 && !moved {
                        return false;
                    }
                    self.drag = Some(Drag::Resize {
                        index,
                        x,
                        width,
                        all,
                        outer,
                        moved: true,
                    });
                    let delta = p[0] - x;
                    if let Some((original, min, max)) = outer {
                        let wanted = original
                            .saturating_add(delta.round() as i32)
                            .clamp(min, max);
                        self.outer_resize = Some(wanted);
                    }
                    let applied = self
                        .outer_resize
                        .zip(outer)
                        .map_or(delta, |(wanted, (original, _, _))| {
                            (wanted - original) as f32
                        });
                    let next = column_width(width + applied / scale, false);
                    if outer.is_some() {
                        self.spacer_end = self.x.position;
                    }
                    self.set_width(index, next, all, true);
                }
                Drag::Horizontal(grab) => {
                    if let Some(bar) = self.bar {
                        self.x
                            .jump(bar.drag_offset(p[0], grab, self.max_x()), self.max_x());
                    }
                }
                Drag::Vertical(index, grab) => {
                    if let Some(c) = self.columns.get_mut(index) {
                        if let Some(bar) = c.bar {
                            let count = c.model.as_ref().unwrap_or(model).indices.len();
                            let max = c.max_y(count, row);
                            c.y.jump(bar.drag_offset(p[1], grab, max), max);
                        }
                    }
                }
            }
            self.relayout(model);
            return true;
        }
        let at = self.column_at(p);
        let grip = self.grip_at(p);
        let mut changed = std::mem::replace(&mut self.grip, grip) != grip;
        for (i, c) in self.columns.iter_mut().enumerate() {
            let m = c.model.as_ref().unwrap_or(model);
            let hover = if at == Some(i) {
                c.hit(m, p, scale, row).map(|(_, id)| id)
            } else {
                None
            };
            changed |= std::mem::replace(&mut c.hover, hover) != hover;
        }
        changed
    }
}

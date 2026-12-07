use super::*;

impl Miller {
    pub(super) fn scale(&self) -> f32 {
        self.dpi.max(96) as f32 / 96.0
    }

    pub(super) fn row(&self) -> f32 {
        (self.metrics.row * self.scale()).round().max(1.0)
    }

    pub(super) fn viewport(&self) -> f32 {
        (self.rect[2] - self.rect[0]).max(0.0)
    }

    pub(super) fn width(&self) -> f32 {
        self.columns.iter().map(|column| column.width).sum::<f32>() * self.scale()
    }

    pub(super) fn max_x(&self) -> f32 {
        self.spacer_end.max(self.width() - self.viewport()).max(0.0)
    }

    pub(super) fn relayout(&mut self, model: &FolderModel) {
        let scale = self.scale();
        let row = self.row();
        let viewport = self.viewport();
        let maximum = self.max_x();
        self.x.clamp(maximum);
        self.bottom = if maximum > 0.0 {
            (self.rect[3] - 10.0 * scale).max(self.rect[1])
        } else {
            self.rect[3]
        };
        let mut x = self.rect[0] - self.x.position;
        for column in &mut self.columns {
            let right = x + column.width * scale;
            column.bounds = [x, self.rect[1], right, self.bottom];
            column.layout(
                column.model.as_ref().unwrap_or(model).indices.len(),
                scale,
                row,
            );
            x = right;
        }
        self.bar = (maximum > 0.0).then(|| {
            Bar::new(
                [self.rect[0], self.bottom, self.rect[2], self.rect[3]],
                true,
                viewport,
                viewport + maximum,
                self.x.position,
                24.0 * scale,
            )
        });
    }

    pub(crate) fn column_at(&self, p: [f32; 2]) -> Option<usize> {
        if !scroll::contains(self.rect, p[0], p[1]) {
            return None;
        }
        self.columns
            .iter()
            .position(|c| scroll::contains(c.bounds, p[0], p[1]))
    }

    pub(crate) fn grip_at(&self, p: [f32; 2]) -> Option<usize> {
        let index = self.column_at(p)?;
        (p[0] >= self.columns[index].bounds[2] - 4.0 * self.scale()).then_some(index)
    }

    pub(super) fn shown(&self, c: &Column) -> bool {
        c.bounds[2] > self.rect[0] && c.bounds[0] < self.rect[2]
    }

    pub(super) fn align(&mut self, model: &FolderModel) {
        let scale = self.scale();
        let widths: Vec<_> = self.columns.iter().map(|c| c.width).collect();
        let target = open_offset(&widths, self.alignment, self.x.position / scale) * scale;
        self.spacer_end = target;
        self.x.jump(target, self.max_x());
        self.relayout(model);
    }

    pub(crate) fn reveal(&mut self, model: &FolderModel, index: usize) {
        let Some(c) = self.columns.get(index) else {
            return;
        };
        let delta = if c.bounds[0] < self.rect[0] || c.bounds[2] - c.bounds[0] > self.viewport() {
            c.bounds[0] - self.rect[0]
        } else {
            (c.bounds[2] - self.rect[2]).max(0.0)
        };
        self.x.jump(self.x.position + delta, self.max_x());
        self.relayout(model);
    }

    pub(crate) fn start_resize(
        &mut self,
        index: usize,
        x: f32,
        all: bool,
        outer: Option<(i32, i32, i32)>,
    ) {
        if let Some(c) = self.columns.get(index) {
            self.drag = Some(Drag::Resize {
                index,
                x,
                width: c.width,
                all,
                outer,
                moved: false,
            });
        }
    }

    pub(crate) fn outer_grip(&self, index: usize) -> bool {
        self.columns.get(index).is_some_and(|c| {
            index + 1 == self.columns.len()
                && (c.bounds[2] - self.rect[2]).abs() <= 12.0 * self.scale()
        })
    }

    pub(crate) fn take_outer_resize(&mut self) -> Option<i32> {
        self.outer_resize.take()
    }

    pub(crate) fn fit(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
        index: usize,
        all: bool,
    ) -> windows::core::Result<()> {
        if let Some(c) = self.columns.get(index) {
            let width = c.measure(
                model,
                engine,
                self.metrics,
                self.checkboxes.inset(self.metrics),
            )?;
            self.set_width(index, width, all, true);
            self.relayout(model);
        }
        Ok(())
    }

    pub(crate) fn fit_each(
        &mut self,
        model: &FolderModel,
        engine: &TextEngine,
    ) -> windows::core::Result<()> {
        for index in 0..self.columns.len() {
            if let Some(column) = self.columns.get(index) {
                let width = column.measure(
                    model,
                    engine,
                    self.metrics,
                    self.checkboxes.inset(self.metrics),
                )?;
                self.set_width(index, width, false, false);
            }
        }
        self.relayout(model);
        Ok(())
    }

    pub(crate) fn equalize(&mut self, model: &FolderModel) {
        self.set_width(0, self.metrics.miller_column_width(), true, false);
        self.relayout(model);
    }

    pub(super) fn set_width(&mut self, index: usize, width: f32, all: bool, remember: bool) {
        for (i, column) in self.columns.iter_mut().enumerate() {
            if i == index || all {
                column.width = width;
                column.fitted = true;
                if remember {
                    self.widths.set(&column.path, width);
                }
            }
        }
    }
}

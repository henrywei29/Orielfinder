//! Sidebar layout and event rules in window DIPs, with no HWND dependencies.

use crate::geometry::Rect;
use oriel_ops::jobs::JobSpec;
use std::path::PathBuf;

pub const DEFAULT_WIDTH: f32 = 200.0;
pub const MIN_WIDTH: f32 = 150.0;
pub const MAX_WIDTH: f32 = 400.0;
pub const SPLITTER: f32 = 6.0;
pub const DEBOUNCE_MS: u64 = 1000;

pub fn clamp_width(width: f64) -> f32 {
    if width.is_finite() {
        width.clamp(f64::from(MIN_WIDTH), f64::from(MAX_WIDTH)) as f32
    } else {
        DEFAULT_WIDTH
    }
}

pub struct ShellColumns {
    pub sidebar: Rect,
    pub splitter: Rect,
    pub main_left_px: i32,
}

impl ShellColumns {
    pub fn compute(_client_w_px: i32, client_h_px: i32, dpi: u32, sidebar: Option<f32>) -> Self {
        let empty = Rect::new(0, 0, 0, 0);
        let Some(width) = sidebar else {
            return Self {
                sidebar: empty,
                splitter: empty,
                main_left_px: 0,
            };
        };
        // Like layout.rs, fixed columns retain their size even in a narrow client.
        let scale = dpi.max(96) as f32 / 96.0;
        let edge = (width * scale).round() as i32;
        let main_left_px = ((width + SPLITTER) * scale).round() as i32;
        let height = client_h_px.max(0);
        Self {
            sidebar: Rect::new(0, 0, edge, height),
            splitter: Rect::new(edge, 0, main_left_px, height),
            main_left_px,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Show {
    pub dots: bool,
    pub color_labels: bool,
    pub labels_expanded: bool,
    pub home: bool,
    pub favorites: Option<usize>,
    pub drives: bool,
    pub cloud: Option<usize>,
    pub cloud_expanded: bool,
    pub network: Option<usize>,
    pub network_expanded: bool,
    pub bin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideHit {
    Home,
    TagDot(usize),
    ColorLabelsToggle,
    ColorLabel(usize),
    FavoritesCaption,
    Favorite(usize),
    GroupToggle,
    Drive(usize),
    CloudToggle,
    Cloud(usize),
    NetworkCaption,
    Network(usize),
    Bin,
    Help,
    Log,
    Workspace,
    Settings,
}

#[derive(Clone)]
pub struct SidebarLayout {
    row_scale: f32,
    pub viewport: [f32; 4],
    pub header_line: Option<f32>,
    pub group_line: Option<f32>,
    pub bottom_line: f32,
    pub scroll: f32,
    pub max_scroll: f32,
    favorites_height: f32,
    labels_height: f32,
    drive_rows: usize,
    drives_height: f32,
    cloud_height: f32,
    show: Show,
}

impl SidebarLayout {
    pub fn compute_scaled(
        width: f32,
        height: f32,
        scroll: f32,
        expanded: bool,
        show: Show,
        drive_count: usize,
        row_scale: f32,
    ) -> Self {
        let row_scale = row_scale.max(1.);
        let mut layout = Self::compute(
            width,
            height / row_scale,
            scroll / row_scale,
            expanded,
            show,
            drive_count,
        );
        layout.scale_y(row_scale);
        layout.row_scale = row_scale;
        layout
    }
    fn scale_y(&mut self, factor: f32) {
        self.viewport[1] *= factor;
        self.viewport[3] *= factor;
        self.header_line = self.header_line.map(|v| v * factor);
        self.group_line = self.group_line.map(|v| v * factor);
        self.bottom_line *= factor;
        self.scroll *= factor;
        self.max_scroll *= factor;
        self.favorites_height *= factor;
        self.labels_height *= factor;
        self.drives_height *= factor;
        self.cloud_height *= factor;
    }
    pub fn compute(
        width: f32,
        height: f32,
        scroll: f32,
        expanded: bool,
        mut show: Show,
        drive_count: usize,
    ) -> Self {
        show.cloud = show.cloud.filter(|&n| n > 0);
        show.network = show.network.filter(|&n| n > 0);
        let cloud_height = show.cloud.map_or(0., |n| {
            24. + if show.cloud_expanded {
                n as f32 * 26.
            } else {
                0.
            }
        });
        let network_height = show.network.map_or(0., |n| {
            24. + if show.network_expanded {
                n as f32 * 26.
            } else {
                0.
            }
        });
        let drive_rows = if expanded && show.drives {
            drive_count
        } else {
            0
        };
        let drives_height = if show.drives {
            24.0 + drive_rows as f32 * 26.0
        } else {
            0.0
        };
        let favorites_height = show.favorites.map_or(0.0, |n| 24.0 + n as f32 * 26.0);
        let labels_height = if show.color_labels {
            25. + if show.labels_expanded { 7. * 26. } else { 0. }
        } else {
            0.
        };
        let bin_height = if show.bin { 36.0 } else { 0.0 };
        let separator = if show.bin
            && (show.drives
                || show.cloud.is_some()
                || show.network.is_some()
                || show.favorites.is_some()
                || show.color_labels)
        {
            25.0
        } else {
            0.0
        };
        let top: f32 = if show.home && show.dots {
            73.
        } else if show.home {
            49.0
        } else {
            0.0
        };
        let bottom_line = (height - 33.0).max(0.0);
        let bottom = bottom_line.max(top);
        let max_scroll = (favorites_height
            + labels_height
            + drives_height
            + cloud_height
            + network_height
            + separator
            + bin_height
            - (bottom - top))
            .max(0.0);
        let scroll = scroll.clamp(0.0, max_scroll);
        Self {
            row_scale: 1.,
            viewport: [0.0, top, width, bottom],
            header_line: show.home.then_some(top - 1.),
            group_line: (separator > 0.0).then_some(
                top - scroll
                    + favorites_height
                    + labels_height
                    + drives_height
                    + cloud_height
                    + network_height
                    + 12.0,
            ),
            bottom_line,
            scroll,
            max_scroll,
            favorites_height,
            labels_height,
            drive_rows,
            drives_height,
            cloud_height,
            show,
        }
    }

    pub fn rect(&self, item: SideHit) -> Option<[f32; 4]> {
        if self.row_scale != 1. {
            let mut base = self.clone();
            base.scale_y(1. / self.row_scale);
            base.row_scale = 1.;
            let [l, t, r, b] = base.rect(item)?;
            return Some([l, t * self.row_scale, r, b * self.row_scale]);
        }
        use SideHit::*;
        let top = self.viewport[1] - self.scroll;
        let row = |y, h| [4.0, y, self.viewport[2] - 4.0, y + h];
        let button = |x| [x, self.bottom_line + 5.0, x + 28.0, self.bottom_line + 29.0];
        match item {
            Home if self.show.home => Some(row(12.0, 28.0)),
            TagDot(i) if self.show.home && self.show.dots && i < 8 => {
                let w = self.viewport[2] / 8.;
                Some([w * i as f32, 42., w * (i + 1) as f32, 68.])
            }
            ColorLabelsToggle if self.show.color_labels => {
                Some(row(top + self.favorites_height + 1., 24.))
            }
            ColorLabel(i) if self.show.color_labels && self.show.labels_expanded && i < 7 => {
                Some(row(top + self.favorites_height + 25. + i as f32 * 26., 26.))
            }
            FavoritesCaption if self.show.favorites.is_some() => Some(row(top, 24.0)),
            Favorite(i) if self.show.favorites.is_some_and(|n| i < n) => {
                Some(row(top + 24.0 + i as f32 * 26.0, 26.0))
            }
            GroupToggle if self.show.drives => {
                Some(row(top + self.favorites_height + self.labels_height, 24.0))
            }
            Drive(i) if i < self.drive_rows => Some(row(
                top + self.favorites_height + self.labels_height + 24.0 + i as f32 * 26.0,
                26.0,
            )),
            CloudToggle if self.show.cloud.is_some() => Some(row(
                top + self.favorites_height + self.labels_height + self.drives_height,
                24.,
            )),
            Cloud(i) if self.show.cloud_expanded && self.show.cloud.is_some_and(|n| i < n) => {
                Some(row(
                    top + self.favorites_height
                        + self.labels_height
                        + self.drives_height
                        + 24.
                        + i as f32 * 26.,
                    26.,
                ))
            }
            NetworkCaption if self.show.network.is_some() => Some(row(
                top + self.favorites_height
                    + self.labels_height
                    + self.drives_height
                    + self.cloud_height,
                24.,
            )),
            Network(i)
                if self.show.network_expanded && self.show.network.is_some_and(|n| i < n) =>
            {
                Some(row(
                    top + self.favorites_height
                        + self.labels_height
                        + self.drives_height
                        + self.cloud_height
                        + 24.
                        + i as f32 * 26.,
                    26.,
                ))
            }
            Bin if self.show.bin => Some(row(self.group_line.map_or(top, |y| y + 13.0), 36.0)),
            Help => Some(button(8.0)),
            Log => Some(button(40.0)),
            Workspace => Some(button(72.0)),
            Settings => Some(button(self.viewport[2] - 36.0)),
            _ => None,
        }
    }

    pub fn visible_rect(&self, item: SideHit) -> Option<[f32; 4]> {
        let mut rect = self.rect(item)?;
        if matches!(
            item,
            SideHit::FavoritesCaption
                | SideHit::ColorLabel(_)
                | SideHit::ColorLabelsToggle
                | SideHit::Favorite(_)
                | SideHit::GroupToggle
                | SideHit::Drive(_)
                | SideHit::CloudToggle
                | SideHit::Cloud(_)
                | SideHit::NetworkCaption
                | SideHit::Network(_)
                | SideHit::Bin
        ) {
            rect[1] = rect[1].max(self.viewport[1]);
            rect[3] = rect[3].min(self.viewport[3]);
        } else if matches!(item, SideHit::Home | SideHit::TagDot(_)) {
            rect[3] = rect[3].min(self.bottom_line);
        }
        (rect[3] > rect[1]).then_some(rect)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<SideHit> {
        if self.row_scale != 1. {
            let mut base = self.clone();
            base.scale_y(1. / self.row_scale);
            base.row_scale = 1.;
            return base.hit(x, y / self.row_scale);
        }
        use SideHit::*;
        let fav = ((y - (self.viewport[1] - self.scroll + 24.0)) / 26.0).floor() as usize;
        let label = ((y - (self.viewport[1] - self.scroll + self.favorites_height + 25.)) / 26.)
            .floor() as usize;
        let drive = ((y
            - (self.viewport[1] - self.scroll + self.favorites_height + self.labels_height + 24.0))
            / 26.0)
            .floor() as usize;
        let cloud = ((y
            - (self.viewport[1] - self.scroll
                + self.favorites_height
                + self.labels_height
                + self.drives_height
                + 24.))
            / 26.)
            .floor() as usize;
        let network = ((y
            - (self.viewport[1] - self.scroll
                + self.favorites_height
                + self.labels_height
                + self.drives_height
                + self.cloud_height
                + 24.))
            / 26.)
            .floor() as usize;
        [
            Home,
            TagDot((x / (self.viewport[2] / 8.)).floor() as usize),
            ColorLabelsToggle,
            ColorLabel(label),
            FavoritesCaption,
            Favorite(fav),
            GroupToggle,
            Drive(drive),
            CloudToggle,
            Cloud(cloud),
            NetworkCaption,
            Network(network),
            Bin,
            Help,
            Log,
            Workspace,
            Settings,
        ]
        .into_iter()
        .find(|&item| {
            self.visible_rect(item)
                .is_some_and(|[l, t, r, b]| x >= l && x < r && y >= t && y < b)
        })
    }
}

pub fn keep_scroll(old_scroll: f32, new_layout: &SidebarLayout) -> f32 {
    old_scroll.clamp(0.0, new_layout.max_scroll)
}

#[derive(Default)]
pub struct Debounce(Option<u64>);

impl Debounce {
    pub fn signal(&mut self, now: u64) -> u64 {
        let due = now.saturating_add(DEBOUNCE_MS);
        self.0 = Some(due);
        due
    }

    pub fn fire(&mut self, now: u64) -> bool {
        self.0.is_some_and(|due| now >= due) && self.fire_timer()
    }

    /// The window timer is itself the clock and can arrive a tick before Instant is due.
    pub fn fire_timer(&mut self) -> bool {
        self.0.take().is_some()
    }
}

pub struct DriveMask(u32);

impl DriveMask {
    pub fn new(mask: u32) -> Self {
        Self(mask)
    }

    pub fn changed(&mut self, mask: u32) -> bool {
        std::mem::replace(&mut self.0, mask) != mask
    }
}

pub fn badge_text(items: Option<u64>) -> Option<String> {
    items
        .filter(|&count| count > 0)
        .map(|count| count.to_string())
}

pub fn bin_glyph(_items: Option<u64>) -> u16 {
    0xE74D
}

pub fn bin_full(items: Option<u64>) -> bool {
    items.is_some_and(|count| count > 0)
}

pub fn bin_drop_spec(paths: Vec<PathBuf>) -> Option<JobSpec> {
    (!paths.is_empty()).then_some(JobSpec::Delete {
        paths,
        recycle: true,
    })
}

#[cfg(test)]
mod tests;

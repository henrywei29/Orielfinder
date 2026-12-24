//! On-demand disk usage. All I/O, aggregation, sorting and layout run off the UI thread.
mod scan;
mod session;
#[cfg(test)]
mod tests;
mod tree;
mod treemap;

pub use session::DiskUsageScan;
use std::{ffi::OsString, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct NodeId(u32);
impl NodeId {
    pub const ROOT: Self = Self(0);
    pub fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Metric {
    #[default]
    Size,
    Allocated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewRequest {
    pub directory: NodeId,
    pub metric: Metric,
    pub width: f32,
    pub height: f32,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub size: u64,
    pub allocated: u64,
    pub files: u32,
    pub folders: u32,
    pub errors: u32,
    pub complete: bool,
}
impl Summary {
    pub fn bytes(self, metric: Metric) -> u64 {
        match metric {
            Metric::Size => self.size,
            Metric::Allocated => self.allocated,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScanState {
    #[default]
    Scanning,
    Done,
    Cancelled,
    /// Win32 error at the scan root.
    Failed(u32),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Progress {
    pub state: ScanState,
    pub summary: Summary,
    pub elapsed: Duration,
    /// Arena, UTF-16 buffer and approximate hard-link index capacity; excludes views.
    pub tree_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub id: NodeId,
    pub name: OsString,
    pub is_dir: bool,
    pub is_link: bool,
    pub cloud_only: bool,
    pub inaccessible: bool,
    pub summary: Summary,
    /// Fraction of the immediate parent, in the requested metric.
    pub fraction: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug)]
pub struct Tile {
    pub rect: Rect,
    /// None on the first layer, otherwise the enclosing first-layer row.
    pub parent: Option<NodeId>,
    /// None for the combined small items, whose localized label belongs to the UI.
    pub item: Option<Row>,
    pub other_count: usize,
    pub bytes: u64,
}

#[derive(Debug)]
pub struct DirView {
    pub request: ViewRequest,
    pub path: PathBuf,
    pub parent: Option<NodeId>,
    pub breadcrumbs: Vec<(NodeId, OsString)>,
    pub summary: Summary,
    pub rows: Vec<Row>,
    pub tiles: Vec<Tile>,
}

impl DirView {
    /// For direct rows of this directory. Nested tiles also need their parent's name.
    pub fn row_path(&self, row: &Row) -> PathBuf {
        self.path.join(&row.name)
    }
}

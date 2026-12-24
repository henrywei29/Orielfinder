//! Details view (spec 03 §5): header + rows over the shared pane model.
pub mod columns;
mod header;
mod rows;
pub use crate::pane::model::{permutation, toggle_sort};
pub use crate::pane::{
    address, bench, breadcrumb, double_click, format, icons, navigation, selection, state, status,
    typeahead, types,
};
pub use crate::views::scroll;
pub use header::HeaderRelease;
pub use rows::{Details, RowKind};

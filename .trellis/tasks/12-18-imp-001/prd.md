# IMP-001 Compact main window chrome

## Goal

Reorder address and command rows, remove dividers, align search and navigation, verify Dev tests only.

## Requirements

- Keep tabs at 40 DIP. Show the single-pane address row at 36 DIP before the 34 DIP command row. Keep search on the right of the command row.
- Preserve the pane headers, title hit testing, appearance scaling and tool windows. Remove only the tab and command bottom lines and command group dividers.

## Acceptance Criteria

- [x] Check 110 DIP single-pane and 74 DIP split chrome, 28 DIP targets, menu anchors, Tab and F6 order.
- [x] Run scoped Dev tests, Clippy and formatting. Hand off interactive desktop checks to Claude.

## Notes

- No packaging, staging, changes to the bug register or developer journals.

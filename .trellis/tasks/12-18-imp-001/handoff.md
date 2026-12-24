# Handoff — IMP-001

## Current State
- Codex, 2026-12-18, rewrite/v2 at bc3e3a0. Dev implementation complete. Desktop verification pending. Nothing staged or committed.
- Existing M9 task metadata, developer journals and skills-lock.json belong to other work. Leave untouched.
- Changes under crates/oriel-ui include src/demo.rs, src/layout.rs and src/demo/multi.rs for row order, padding, address background and layout tests. src/command_bar.rs, src/window/command_bar/paint.rs, src/window/render.rs and src/window/tab_strip.rs remove dividers and set the command height. src/window/search.rs centres search using the actual row, with DirectWrite and alignment tests. src/window/uia/regions.rs orders F6 by toolbar visibility. src/command_bar/tests.rs and tests/navigation.rs cover geometry and keyboard order.
- Single pane uses tabs 40, address 36 and commands 34 DIP. Split and multi use tabs and shared commands above pane-local headers. Fullscreen retains the active layout. Tools retain only their caption above content.
- Popup and tooltip anchors, the native EDIT, workspace host, caption hit testing and UIA root sorting already use live rectangles or the unchanged 40 DIP caption. Tab keeps its existing within-region traversal.

### Checks

- `cargo test --offline -p oriel-ui --lib -- command_bar:: demo:: sidebar:: pane::address:: pane::breadcrumb:: pane::nav_popup:: window::search:: window::tab_strip:: window::split:: window::uia:: fullscreen log_tool_layout_uses_the_entire_area_below_the_caption` passed 103 with only owner_bench ignored. No dedicated window::split tests matched. Demo and command tests cover split.
- `cargo test --offline -p oriel-ui --test geometry --test navigation --test ui -- fullscreen caption_ hit_test_classifies tiny_windows sidebar_top toolbar_buttons breadcrumbs_carry demo_regions stack_fixed_fill vertical_stack` passed 10. `cargo clippy -p oriel-ui --all-targets -- -D warnings`, `cargo fmt --check` and `git diff --check` passed. The sandbox copied Cargo cache files when hard links were unavailable.
- `cargo test --offline -p oriel-app --test nav_completion --test uia_tree --test uia_smoke --no-fail-fast -- --include-ignored --test-threads=1` ran the three Dev targets serially. LOCALAPPDATA, ORIEL_INDEX_ROOTS and temporary files were isolated under build. First run passed 4/6 nav_completion, 1/1 uia_smoke and 9/11 uia_tree.
- Retried only failed tests with the built test executables and default build/m99-tests fixture root. The explicit ORIEL_TEST_ROOT had removed the parent components expected by the PDF path fixture. That test and the breadcrumb case passed. The split toggle passed on retry. Captures under build/imp-001/uia-dumps show single tabs/address/commands/search and split tabs/commands/search/two addresses. The 19 earlier diagnostic files were preserved in place.
- Final result after retries was 5/6 nav_completion, 1/1 uia_smoke, 10/11 uia_tree (18/19 interactive states). The history case timed out waiting for pane_path_copied after copy pane path returned 0x80070005. The Quick Look PDF case timed out after pdfhost_start_failed reported access denied. See build/imp-001/nav-retry.log and tree-retry.log. No timeout or assertion was relaxed.

### Next step for Claude

Use the isolated Dev harness on the ordinary desktop with the default build fixture root. Rerun `cargo test -p oriel-app --test nav_completion -- history_jump_preserves_forward_copy_folder_and_commands_are_dry_run --exact` and `cargo test -p oriel-app --test uia_tree -- --ignored uia_tree_all_top_level_windows_match_required_skeletons_and_have_names --exact`. The first writes the clipboard. Check light, dark and Mica screenshots at 150%, including maximum font zoom, address tint, button grouping, popup placement and tab dragging. No package or build-dev script was run.

## Checkpoint Log
- 2026-12-18 [Codex] Confirmed existing layout, appearance metrics and anchor sources. Updated geometry expectations before changing production code.
- 2026-12-18 [Codex] Both new layout checks failed on the old rows (76..128 and 40..76). Implemented the compact rows, bg_layer2 behind the single address row, dynamic search centring and F6 ordering. UIA roots already sort by screen y/x. Module tests passed 103 with one ignored benchmark. Geometry, navigation and layout integration tests passed 10. Formatting now passes.
- 2026-12-18 [Codex] Reviewed diff and completed scoped Dev checks. Two sandbox access denials and visual acceptance remain. The user reserved the developer journals, so the session record stays here.
- 2026-12-18 [Claude] Outside the sandbox: nav_completion history/copy case 1/1 passed; uia_tree full run first hit the split cleanup TogglePattern timeout (seen once by Codex too), rerun of only that test 1/1 passed incl. quicklook-pdf. tools/build-dev.ps1 OK; before/after screenshots in D:\codex\improve-zone\. User accepted ("可以，就这样"): search stays in the command bar, address row keeps bg_layer2. Committed on rewrite/v2 with user approval. Dark/Mica and split/multi screenshots not taken.

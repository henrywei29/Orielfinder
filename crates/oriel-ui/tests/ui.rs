use oriel_ui::{
    command::{Bindings, Command, KeyChord, Keymap, Scope, ShortcutIndex},
    geometry::Rect,
    input::{focus_order, hit_test, CharSuppression, Input},
    layout::{layout, Axis, Layout, Size},
    tree::{Element, Kind, Tree},
};

fn child(
    tree: &mut Tree,
    parent: oriel_ui::tree::ElementId,
    kind: Kind,
    props: Layout,
) -> oriel_ui::tree::ElementId {
    let mut element = Element::new(kind);
    element.layout = props;
    tree.insert(Some(parent), element).unwrap()
}

#[test]
fn generational_ids_reject_removed_subtrees_and_reused_slots() {
    let mut tree = Tree::new(Element::new(Kind::Container));
    let root = tree.root();
    let old = child(&mut tree, root, Kind::Button, Layout::default());
    let nested = child(&mut tree, old, Kind::Text, Layout::default());
    assert!(tree.remove(old));
    assert!(tree.get(old).is_none());
    assert!(tree.get(nested).is_none());
    let new = child(&mut tree, root, Kind::Button, Layout::default());
    assert_ne!(old, new);
    assert!(!tree.remove(old));
    assert!(tree.get(new).is_some());
    assert!(!tree.remove(root));
}

#[test]
fn stack_fixed_fill_padding_spacing_and_dpi() {
    for dpi in [96, 144, 192] {
        let scale = dpi as f32 / 96.0;
        let mut root = Element::new(Kind::Container);
        root.layout.axis = Axis::Horizontal;
        root.layout.padding = 8.0;
        root.layout.spacing = 4.0;
        let mut tree = Tree::new(root);
        let root = tree.root();
        let a = child(
            &mut tree,
            root,
            Kind::Button,
            Layout {
                width: Size::Fixed(40.0),
                ..Layout::default()
            },
        );
        let b = child(&mut tree, root, Kind::EditHost, Layout::default());
        let c = child(
            &mut tree,
            root,
            Kind::Button,
            Layout {
                width: Size::Fixed(60.0),
                ..Layout::default()
            },
        );
        let rects = layout(&tree, (300, 100), dpi);
        let px = |dip: f32| (dip * scale).round() as i32;
        assert_eq!(
            rects.get(a),
            Some(Rect::new(px(8.0), px(8.0), px(48.0), 100 - px(8.0)))
        );
        assert_eq!(
            rects.get(b),
            Some(Rect::new(px(52.0), px(8.0), 300 - px(72.0), 100 - px(8.0)))
        );
        assert_eq!(
            rects.get(c),
            Some(Rect::new(
                300 - px(68.0),
                px(8.0),
                300 - px(8.0),
                100 - px(8.0)
            ))
        );
    }
}

#[test]
fn vertical_stack_minimums_and_hidden_children() {
    let mut root = Element::new(Kind::Container);
    root.layout.spacing = 5.0;
    let mut tree = Tree::new(root);
    let root = tree.root();
    let a = child(
        &mut tree,
        root,
        Kind::Text,
        Layout {
            height: Size::Fixed(10.0),
            min_height: 20.0,
            ..Layout::default()
        },
    );
    let hidden = child(
        &mut tree,
        root,
        Kind::Button,
        Layout {
            height: Size::Fixed(200.0),
            ..Layout::default()
        },
    );
    tree.get_mut(hidden).unwrap().visible = false;
    let b = child(&mut tree, root, Kind::Placeholder, Layout::default());
    let rects = layout(&tree, (100, 80), 96);
    assert_eq!(rects.get(a), Some(Rect::new(0, 0, 100, 20)));
    assert_eq!(rects.get(b), Some(Rect::new(0, 25, 100, 80)));
    assert_eq!(rects.get(hidden), None);
    tree.get_mut(b).unwrap().layout.min_height = 70.0;
    assert_eq!(layout(&tree, (100, 80), 96).get(b).unwrap().bottom, 95);
}

#[test]
fn focus_wrap_reverse_and_effective_visibility_and_enabled() {
    let mut tree = Tree::new(Element::new(Kind::Container));
    let root = tree.root();
    let a = child(&mut tree, root, Kind::EditHost, Layout::default());
    let b = child(&mut tree, root, Kind::Button, Layout::default());
    let container = child(&mut tree, root, Kind::Container, Layout::default());
    let c = child(&mut tree, container, Kind::Button, Layout::default());
    assert_eq!(focus_order(&tree), vec![a, b, c]);
    let mut input = Input::default();
    assert!(input.tab(&tree, false));
    assert_eq!(input.focused, Some(a));
    input.tab(&tree, true);
    assert_eq!(input.focused, Some(c));
    tree.get_mut(container).unwrap().visible = false;
    tree.get_mut(b).unwrap().enabled = false;
    assert_eq!(focus_order(&tree), vec![a]);
    input.tab(&tree, false);
    assert_eq!(input.focused, Some(a));
    tree.get_mut(root).unwrap().enabled = false;
    assert!(focus_order(&tree).is_empty());
}

#[test]
fn hit_test_and_press_release_cancel_are_pure_and_edge_triggered() {
    let mut tree = Tree::new(Element::new(Kind::Container));
    let root = tree.root();
    let a = child(
        &mut tree,
        root,
        Kind::Button,
        Layout {
            height: Size::Fixed(30.0),
            ..Layout::default()
        },
    );
    let b = child(&mut tree, root, Kind::Button, Layout::default());
    let rects = layout(&tree, (100, 60), 96);
    assert_eq!(hit_test(&tree, &rects, 10, 10), Some(a));
    assert_eq!(hit_test(&tree, &rects, 10, 30), Some(b));
    assert_eq!(hit_test(&tree, &rects, 100, 30), None);
    let mut input = Input::default();
    assert!(input.hover(Some(a)));
    assert!(!input.hover(Some(a)));
    input.press(&tree, Some(a));
    assert_eq!(input.release(Some(b)), None);
    input.press(&tree, Some(a));
    assert_eq!(input.release(Some(a)), Some(a));
    input.press(&tree, Some(a));
    assert!(input.cancel_press());
    assert_eq!(input.release(Some(a)), None);
    tree.get_mut(a).unwrap().visible = false;
    assert_eq!(
        hit_test(&tree, &layout(&tree, (100, 60), 96), 10, 10),
        Some(b)
    );
    tree.get_mut(b).unwrap().enabled = false;
    assert_eq!(hit_test(&tree, &layout(&tree, (100, 60), 96), 10, 10), None);
}

#[test]
fn chords_round_trip_and_reject_invalid_strings() {
    for text in [
        "Ctrl+L",
        "Alt+D",
        "Shift+F10",
        "F6",
        "Shift+F6",
        "Tab",
        "Enter",
        "Space",
        "Escape",
    ] {
        let chord: KeyChord = text.parse().unwrap();
        assert_eq!(chord.to_string(), text);
        assert_eq!(chord.to_string().parse::<KeyChord>().unwrap(), chord);
    }
    for text in [
        "",
        "Ctrl",
        "Ctrl+",
        "Ctrl+Ctrl+L",
        "F0",
        "F25",
        "Ctrl+Unknown",
        "L+D",
        "Alt++D",
    ] {
        assert!(text.parse::<KeyChord>().is_err(), "{text}");
    }
}

#[test]
fn focused_scope_beats_global_and_unbound_keys_are_not_handled() {
    let tree = Tree::new(Element::new(Kind::Button));
    let id = tree.root();
    let chord = "Enter".parse().unwrap();
    let mut map = Keymap::default();
    map.bind(Scope::Global, chord, Command::Refresh);
    map.bind(Scope::Element(id), chord, Command::Back);
    assert_eq!(map.dispatch(Some(id), chord), Some(Command::Back));
    assert_eq!(map.dispatch(None, chord), Some(Command::Refresh));
    for key in ["Alt+Space", "F10", "Shift+F10", "F9"] {
        assert_eq!(map.dispatch(Some(id), key.parse().unwrap()), None);
    }
}

#[test]
fn handled_characters_match_source_and_scan_independent_of_caps_lock_or_layout() {
    let mut chars = CharSuppression::default();
    let alt_d = "Alt+D".parse().unwrap();
    chars.key_down(1, true, 0x20, alt_d, true);
    assert!(!chars.take_char(2, true, 0x20, b'D' as usize));
    assert!(!chars.take_char(1, false, 0x20, b'D' as usize));
    assert!(!chars.take_char(1, true, 0x21, b'D' as usize));
    assert!(chars.take_char(1, true, 0x20, b'D' as usize));
    assert!(!chars.take_char(1, true, 0x20, b'D' as usize));
    chars.key_down(1, true, 0x20, alt_d, true);
    assert!(chars.take_char(1, true, 0x20, 0x4E2D));
}

#[test]
fn queued_character_suppression_survives_later_keydowns_and_auto_repeat() {
    let mut chars = CharSuppression::default();
    chars.key_down(1, false, 0x0F, "Tab".parse().unwrap(), true);
    chars.key_down(1, false, 0x26, "Ctrl+L".parse().unwrap(), true);
    chars.key_down(1, false, 0x26, "Ctrl+L".parse().unwrap(), true);
    chars.key_down(1, false, 0x40, "F6".parse().unwrap(), true);
    chars.key_down(1, false, 0x1E, "A".parse().unwrap(), false);
    assert!(chars.take_char(1, false, 0x0F, 9));
    assert!(chars.take_char(1, false, 0x26, 12));
    assert!(chars.take_char(1, false, 0x26, 12));
    assert!(!chars.take_char(1, false, 0x26, 12));
    assert!(!chars.take_char(1, false, 0x40, b'x' as usize));
    assert!(!chars.take_char(1, false, 0x1E, b'a' as usize));
}

#[test]
fn demo_regions_commands_and_keyboard_cues() {
    let mut demo = oriel_ui::demo::Demo::new((800, 600), 144);
    assert_eq!(
        focus_order(&demo.tree),
        vec![
            demo.back,
            demo.forward,
            demo.up,
            demo.refresh,
            demo.path,
            // M9.12: main-bar copy-path button.
            demo.current().copy.expect("main-bar copy-path button"),
            demo.content
        ]
    );
    assert_eq!(demo.input.focused, Some(demo.content));
    assert!(!demo.input.keyboard_cues);
    let shortcuts = ShortcutIndex::new(&Bindings::default(), |_, _, _| {});
    assert_eq!(
        shortcuts
            .resolve("Ctrl+L".parse().unwrap(), 0)
            .map(|entry| &entry.command),
        Some(&Command::FocusPath)
    );
    demo.execute_focus(&Command::FocusPath);
    assert_eq!(demo.input.focused, Some(demo.path));
    assert!(demo.input.keyboard_cues);
    demo.execute_focus(&Command::CycleRegion(true));
    assert_eq!(demo.input.focused, Some(demo.content));
    demo.execute_focus(&Command::CycleRegion(false));
    assert_eq!(demo.input.focused, Some(demo.path));
    demo.execute_focus(&Command::FocusContent);
    assert_eq!(demo.input.focused, Some(demo.content));
    demo.input.focus(&demo.tree, Some(demo.back), false);
    assert_eq!(demo.command("Space".parse().unwrap()), Some(Command::Back));
    assert!(!demo.input.keyboard_cues);
    let content = demo.rects.get(demo.content).unwrap();
    assert!(content.top >= 60);
    assert!(!demo.display_list().0.is_empty());
}

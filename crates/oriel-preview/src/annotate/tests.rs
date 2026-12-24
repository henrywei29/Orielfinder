use super::{geometry::*, masks::*, naming::*, prefs::*, vector::*, *};

fn item(tool: Tool, points: &[[f32; 2]]) -> Annotation {
    Annotation {
        tool,
        color: DEFAULT_COLOR,
        width: 0.004,
        opacity: None,
        points: points.to_vec(),
        text: if tool == Tool::Text {
            DEFAULT_LABEL.into()
        } else {
            String::new()
        },
        page: 0,
    }
}

#[test]
fn validation_accepts_each_tool_and_rejects_each_rule() {
    for tool in Tool::ALL.into_iter().filter(|t| t.draws()) {
        let points: &[[f32; 2]] = match tool {
            t if t.rectangle() => &[[0.1, 0.1], [0.5, 0.6]],
            Tool::Text => &[[0.2, 0.3]],
            _ => &[[0., 0.], [1., 1.], [0.5, 0.5]],
        };
        assert_eq!(validate_one(&item(tool, points), false), Ok(()), "{tool:?}");
    }
    let ok = item(Tool::Pen, &[[0.1, 0.1]]);
    let check = |change: &dyn Fn(&mut Annotation), image: bool| {
        let mut bad = ok.clone();
        change(&mut bad);
        validate_one(&bad, image)
    };
    assert_eq!(check(&|a| a.page = MAX_PAGE, false), Ok(()));
    assert_eq!(check(&|a| a.page = MAX_PAGE + 1, false), Err(Invalid::Page));
    assert_eq!(check(&|a| a.page = 1, true), Err(Invalid::Page));
    assert_eq!(check(&|a| a.tool = Tool::Pan, false), Err(Invalid::Tool));
    assert_eq!(check(&|a| a.tool = Tool::Select, false), Err(Invalid::Tool));
    assert_eq!(check(&|a| a.width = 0.0, false), Err(Invalid::Width));
    assert_eq!(check(&|a| a.width = 0.1, false), Ok(()));
    assert_eq!(check(&|a| a.width = 0.1001, false), Err(Invalid::Width));
    assert_eq!(check(&|a| a.width = f32::NAN, false), Err(Invalid::Width));
    assert_eq!(check(&|a| a.opacity = Some(0.0), false), Ok(()));
    assert_eq!(
        check(&|a| a.opacity = Some(1.01), false),
        Err(Invalid::Opacity)
    );
    assert_eq!(
        check(&|a| a.opacity = Some(f32::INFINITY), false),
        Err(Invalid::Opacity)
    );
    assert_eq!(check(&|a| a.color = 0x1_000000, false), Err(Invalid::Color));
    assert_eq!(check(&|a| a.points.clear(), false), Err(Invalid::Points));
    assert_eq!(
        check(&|a| a.points[0] = [1.01, 0.], false),
        Err(Invalid::Points)
    );
    assert_eq!(
        check(&|a| a.points[0] = [f32::NAN, 0.], false),
        Err(Invalid::Points)
    );
    assert_eq!(
        check(&|a| a.tool = Tool::RedactRect, false),
        Err(Invalid::Points)
    );
    let text = item(Tool::Text, &[[0.5, 0.5]]);
    let mut blank = text.clone();
    blank.text = "  ".into();
    assert_eq!(validate_one(&blank, false), Err(Invalid::Text));
    let mut long = text.clone();
    long.text = "字".repeat(MAX_TEXT_CHARS);
    assert_eq!(validate_one(&long, false), Ok(()));
    long.text.push('x');
    assert_eq!(validate_one(&long, false), Err(Invalid::Text));
    let mut two = text;
    two.points.push([0.6, 0.6]);
    assert_eq!(validate_one(&two, false), Err(Invalid::Points));

    assert_eq!(validate(&vec![ok.clone(); MAX_ANNOTATIONS], false), Ok(()));
    assert_eq!(
        validate(&vec![ok.clone(); MAX_ANNOTATIONS + 1], false),
        Err(Invalid::TooMany)
    );
    let mut heavy = ok.clone();
    heavy.points = vec![[0.5, 0.5]; MAX_POINTS / 2 + 1];
    assert_eq!(
        validate(&[heavy.clone(), heavy], false),
        Err(Invalid::TooManyPoints)
    );
    assert_eq!(parse_color("#E53e3E"), Some(0xE53E3E));
    for bad in ["e53e3e", "#e53e3", "#e53e3e0", "#g53e3e", "#+1234a"] {
        assert_eq!(parse_color(bad), None, "{bad}");
    }
    assert_eq!(format_color(0x0A0B0C), "#0a0b0c");
}

#[test]
fn sheet_undo_limits_and_drafts() {
    let mut sheet = Sheet::default();
    let pen = item(Tool::Pen, &[[0.1, 0.1], [0.2, 0.2]]);
    sheet.push(pen.clone(), false).unwrap();
    let mut mask = item(Tool::RedactRect, &[[0.1, 0.1], [0.2, 0.2]]);
    mask.page = 2;
    sheet.push(mask, false).unwrap();
    assert!(sheet.masked(2) && !sheet.masked(0));
    assert_eq!(sheet.on_page(0).count(), 1);
    let revision = sheet.revision();
    assert_eq!(sheet.undo().map(|a| a.tool), Some(Tool::RedactRect));
    assert!(sheet.revision() > revision);
    assert_eq!(sheet.undo(), Some(pen));
    assert_eq!(sheet.undo(), None);
    assert!(sheet.is_empty());
    let mut image = Sheet::default();
    let mut page1 = item(Tool::Pen, &[[0.1, 0.1]]);
    page1.page = 1;
    assert_eq!(image.push(page1, true), Err(Invalid::Page));

    let mut draft = item(Tool::Rect, &[[0.2, 0.2]]);
    extend_draft(&mut draft, [0.5, 0.5]);
    extend_draft(&mut draft, [1.5, -1.0]);
    assert_eq!(draft.points, [[0.2, 0.2], [1.0, 0.0]]);
    let mut text = item(Tool::Text, &[[0.2, 0.2]]);
    extend_draft(&mut text, [0.5, 0.5]);
    assert_eq!(text.points.len(), 1);
    let mut pen = item(Tool::Pen, &[[0.2, 0.2]]);
    extend_draft(&mut pen, [0.2, 0.2]);
    extend_draft(&mut pen, [0.3, 0.2]);
    assert_eq!(pen.points.len(), 2);
    let click = finish_draft(item(Tool::MosaicRect, &[[0.4, 0.4]]));
    assert_eq!(click.points, [[0.4, 0.4], [0.4, 0.4]]);
    assert_eq!(item(Tool::Highlighter, &[[0., 0.]]).alpha(), 0.3);
    let mut redact = item(Tool::RedactPen, &[[0., 0.]]);
    redact.opacity = Some(0.2);
    assert_eq!((redact.alpha(), redact.ink()), (1.0, REDACT_COLOR));
}

fn close(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
}

#[test]
fn page_mapping_honours_crop_box_and_rotation() {
    // Crop box offset from the origin: 100..400 × 50..250 (300 × 200 pt).
    let bbox = [100., 50., 400., 250.];
    let expected = [
        // rotation, display size, displayed top-left corner in user space,
        // displayed top-right corner in user space.
        (0, [300., 200.], [100., 250.], [400., 250.]),
        (90, [200., 300.], [100., 50.], [100., 250.]),
        (180, [300., 200.], [400., 50.], [100., 50.]),
        (270, [200., 300.], [400., 250.], [400., 50.]),
    ];
    for (rotation, size, top_left, top_right) in expected {
        let frame = PageFrame::new(bbox, rotation).unwrap();
        assert_eq!(frame.display_size(), size, "{rotation}");
        assert!(close(frame.to_page([0., 0.]), top_left), "{rotation}");
        assert!(close(frame.to_page([1., 0.]), top_right), "{rotation}");
        for point in [[0.25, 0.75], [0., 1.], [0.6, 0.1]] {
            assert!(close(frame.to_display(frame.to_page(point)), point));
        }
        let char_box = frame.char_box([100., 240., 110., 250.]);
        assert!(char_box.iter().all(|v| v.is_finite()));
        assert!(char_box[0] <= char_box[2] && char_box[1] <= char_box[3]);
    }
    // Unrotated: a char box at the crop top-left ends at the displayed top-left.
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
    let frame = PageFrame::new(bbox, 0).unwrap();
    assert!(near(
        frame.char_box([100., 240., 110., 250.]),
        [0., 0., 10., 10.]
    ));
    let rotated = PageFrame::new(bbox, 90).unwrap();
    let got = rotated.char_box([100., 50., 110., 60.]);
    assert!(near(got, [0., 0., 10., 10.]), "{got:?}");
    assert!(PageFrame::new([0., 0., 0., 10.], 0).is_none());
    assert!(PageFrame::new([0., 0., 10., 10.], 45).is_none());
}

#[test]
fn image_rotation_and_exif_mapping() {
    for turns in 0..4 {
        for point in [[0.1, 0.2], [0.9, 0.4], [0., 1.]] {
            assert!(close(
                unrotate_point(rotate_point(point, turns), turns),
                point
            ));
        }
    }
    assert_eq!(rotate_point([0., 0.], 1), [1., 0.]);
    assert_eq!(rotate_point([0., 0.], 2), [1., 1.]);
    assert_eq!(rotate_point([0., 0.], 3), [0., 1.]);
    assert_eq!(oriented_size([400, 300], 1), [400, 300]);
    assert_eq!(oriented_size([400, 300], 6), [300, 400]);
    assert_eq!(oriented_size([400, 300], 8), [300, 400]);
    // Orientation 6 = stored pixels rotated 90° clockwise for display: the displayed
    // top-left corner is the stored bottom-left.
    assert_eq!(oriented_to_raw([0., 0.], 6), [0., 1.]);
    assert_eq!(oriented_to_raw([0., 0.], 8), [1., 0.]);
    assert_eq!(oriented_to_raw([0., 0.], 3), [1., 1.]);
    assert_eq!(oriented_to_raw([0.2, 0.7], 1), [0.2, 0.7]);
    assert_eq!(oriented_to_raw([0.2, 0.7], 2), [0.8, 0.7]);
    assert_eq!(oriented_to_raw([0.2, 0.7], 5), [0.7, 0.2]);
}

#[test]
fn formulas_mosaic_raster_and_image_page() {
    assert_eq!(mosaic_block(100), 8);
    assert_eq!(mosaic_block(1600), 20);
    assert_eq!(mosaic_block(1601), 20);
    assert_eq!(mosaic_block(1700), 21);
    // A4: capped at 2 px / pt.
    assert_eq!(raster_scale([595., 842.]), 2.);
    assert_eq!(raster_size([595., 842.]), [1190, 1684]);
    // Large poster: area cap sqrt(16 MP / area).
    let poster = raster_size([2384., 3370.]);
    assert!(u64::from(poster[0]) * u64::from(poster[1]) <= 16_000_000);
    assert!(crate::pdf::pixel_bytes(poster).is_some());
    // Very long strip: the 16 384 px side limit wins over 32768 / long edge.
    let strip = raster_size([200., 14_400.]);
    assert!(strip[1] <= crate::pdf::MAX_SIDE);
    assert!(crate::pdf::pixel_bytes(strip).is_some());
    assert_eq!(image_page_size([4000, 3000]), [3000., 2250.]);
    assert_eq!(image_page_size([40_000, 1000]), [14_400., 360.]);
    assert_eq!(brush_radius(0.004, 1000.), 16.);
    assert_eq!(text_size(0.004, 1000.), 24.);
}

fn char_box(l: f32, t: f32, r: f32, b: f32) -> [f32; 4] {
    [l, t, r, b]
}

#[test]
fn masks_hide_overlapping_text_only() {
    let mut rect = item(Tool::RedactRect, &[[0.5, 0.5], [0.2, 0.2]]);
    rect.page = 0;
    let mut brush = item(Tool::MosaicPen, &[[0.8, 0.1], [0.9, 0.1]]);
    brush.width = 0.01;
    let pen = item(Tool::Pen, &[[0., 0.], [1., 1.]]);
    let all = [rect, brush, pen];
    let masks = page_masks(all.iter(), 0.5);
    assert_eq!(masks.len(), 2);
    assert!(hidden(&masks, char_box(0.3, 0.3, 0.35, 0.32)));
    assert!(
        hidden(&masks, char_box(0.1, 0.1, 0.2, 0.2)),
        "touching edge"
    );
    assert!(!hidden(&masks, char_box(0.51, 0.51, 0.6, 0.6)));
    // Brush radius 0.04 in x, 0.02 in y (aspect 0.5).
    assert!(hidden(&masks, char_box(0.92, 0.11, 0.95, 0.115)));
    assert!(!hidden(&masks, char_box(0.95, 0.11, 0.99, 0.115)));
    assert!(!hidden(&masks, char_box(0.8, 0.13, 0.85, 0.14)));
    assert!(page_masks(all[2..].iter(), 1.).is_empty());
}

#[test]
fn output_names_are_sanitised_capped_and_numbered() {
    assert_eq!(output_stem("报告.pdf"), "报告");
    assert_eq!(output_stem("季度 汇总.v2.docx"), "季度 汇总.v2");
    assert_eq!(output_stem("a<b>c:d\"e|f?g*h.pdf"), "a_b_c_d_e_f_g_h");
    assert_eq!(output_stem("tab\there.pdf"), "tab_here");
    assert_eq!(output_stem("trailing. . .pdf"), "trailing");
    assert_eq!(output_stem(".pdf"), "file");
    assert_eq!(output_stem("   .pdf"), "file");
    assert_eq!(output_stem("noext"), "noext");
    let long = "长".repeat(130);
    assert_eq!(
        output_stem(&format!("{long}.pdf")).chars().count(),
        MAX_STEM_CHARS
    );
    assert_eq!(candidate("报告", 1), "报告_标记.pdf");
    assert_eq!(candidate("报告", 2), "报告_标记 (2).pdf");
    assert_eq!(candidate("报告", 3), "报告_标记 (3).pdf");
}

#[test]
fn toolbar_order_accepts_groups_and_legacy_ids() {
    let default = Group::DEFAULT.to_vec();
    assert_eq!(toolbar_order(None), default);
    assert_eq!(toolbar_order(Some("[]")), default);
    assert_eq!(toolbar_order(Some("not json")), default);
    let order = parse_toolbar_order(r#"["group-actions","group-colors"]"#).unwrap();
    assert_eq!(
        order[..3],
        [Group::Actions, Group::Colors, Group::Navigation]
    );
    assert_eq!(order.len(), 8);
    let legacy =
        parse_toolbar_order(r#"["exportPdf","tool-text","tool-pen","undoAnnotation"]"#).unwrap();
    assert_eq!(legacy[..3], [Group::Actions, Group::Labels, Group::Brushes]);
    assert_eq!(legacy.len(), 8);
    assert_eq!(
        parse_toolbar_order(r#"["group-colors","group-colors"]"#),
        None
    );
    assert_eq!(parse_toolbar_order(r#"["group-colors","tool-pen"]"#), None);
    assert_eq!(parse_toolbar_order(r#"["group-unknown"]"#), None);
    assert_eq!(parse_toolbar_order(r#"[1]"#), None);
    assert_eq!(
        parse_toolbar_order(&toolbar_order_json(&order)),
        Some(order.clone())
    );
    let moved = move_group(&default, Group::Actions, Group::Navigation, false);
    assert_eq!(moved[0], Group::Actions);
    assert_eq!(moved.len(), 8);
    let after = move_group(&default, Group::Navigation, Group::Width, true);
    assert_eq!(after[3..5], [Group::Width, Group::Navigation]);
}

#[test]
fn label_presets_validate_every_item() {
    let presets = parse_label_presets(
        r##"[{"text":"已审","color":"#2F9E44"},{"text":"x","color":"#000000"}]"##,
    )
    .unwrap();
    assert_eq!(
        presets[0],
        LabelPreset {
            text: "已审".into(),
            color: 0x2F9E44
        }
    );
    assert_eq!(
        parse_label_presets(&label_presets_json(&presets)),
        Some(presets)
    );
    assert_eq!(parse_label_presets("[]"), Some(Vec::new()));
    for bad in [
        r##"[{"text":" ","color":"#000000"}]"##,
        r##"[{"text":"a","color":"000000"}]"##,
        r##"[{"text":"a"}]"##,
        r##"{"text":"a","color":"#000000"}"##,
        "nope",
    ] {
        assert_eq!(parse_label_presets(bad), None, "{bad}");
    }
    let long = format!(r##"[{{"text":"{}","color":"#000000"}}]"##, "a".repeat(2001));
    assert_eq!(parse_label_presets(&long), None);
    assert!(label_presets(Some("bad")).is_empty());
}

#[test]
fn vectors_round_trip_and_reject_malformed_payloads() {
    let pen = item(Tool::Pen, &[[0.1, 0.1], [0.4, 0.2]]);
    let mut highlighter = item(Tool::Highlighter, &[[0.2, 0.2], [0.3, 0.3]]);
    highlighter.color = 0xFFD43B;
    let dot = item(Tool::Pen, &[[0.5, 0.5]]);
    let rect = item(Tool::Rect, &[[0.6, 0.6], [0.2, 0.3]]);
    let mut hidden = pen.clone();
    hidden.opacity = Some(0.0);
    assert!(from_annotation(&hidden, 1.).is_none());
    assert!(from_annotation(&item(Tool::RedactRect, &[[0., 0.], [1., 1.]]), 1.).is_none());
    assert!(from_annotation(&item(Tool::Text, &[[0., 0.]]), 1.).is_none());
    let items: Vec<_> = [pen, highlighter, dot, rect]
        .iter()
        .filter_map(|a| from_annotation(a, 0.75))
        .collect();
    assert_eq!(items.len(), 4);
    match &items[1] {
        Vector::Stroke { rgba, .. } => assert_eq!(*rgba, 0xFFD43B4D),
        _ => panic!("stroke"),
    }
    assert!(matches!(&items[2], Vector::Fill { ops, .. } if ops.len() == 6));
    assert!(matches!(&items[3], Vector::Stroke { closed: true, points, .. } if points.len() == 4));
    let bytes = encode(&items);
    assert_eq!(decode(&bytes).unwrap(), items);
    // Truncation, trailing bytes, bad magic, bad op, huge counts, zero alpha.
    assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(decode(&trailing).is_err());
    let mut magic = bytes.clone();
    magic[0] = b'X';
    assert!(decode(&magic).is_err());
    let fill = encode(&[Vector::Fill {
        rgba: 0x112233FF,
        ops: vec![PathOp::Line([0., 0.])],
    }]);
    assert!(decode(&fill).is_err(), "fill must start with a move");
    let mut huge = encode(&[]);
    huge[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&huge).is_err());
    let far = encode(&[Vector::Stroke {
        rgba: 0x000000FF,
        width: 0.01,
        closed: false,
        points: vec![[0., 100.]],
    }]);
    assert!(decode(&far).is_err());
    let transparent = encode(&[Vector::Stroke {
        rgba: 0x00000000,
        width: 0.01,
        closed: false,
        points: vec![[0., 0.]],
    }]);
    assert!(decode(&transparent).is_err());
    let mut count = encode(&[Vector::Stroke {
        rgba: 0x000000FF,
        width: 0.01,
        closed: false,
        points: vec![[0., 0.]],
    }]);
    // Point count far larger than the bytes that follow.
    count[20..24].copy_from_slice(&1_000_000u32.to_le_bytes());
    assert!(decode(&count).is_err());
}

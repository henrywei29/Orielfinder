use super::*;

#[test]
fn reader_fit_zoom_anchor_visible_area_and_prefetch() {
    let mut layout = Layout::new(
        vec![[100., 100.], [200., 200.], [100., 100.], [100., 100.]],
        [212., 90.],
    );
    assert_eq!(layout.zoom(), 1.);
    assert_eq!(layout.current(), 0);
    assert_eq!(layout.prefetch(), 0..2);
    layout.resize([212., 85.]);
    assert_eq!(layout.rect(0)[1], 6.);
    layout.resize([212., 90.]);
    layout.jump(1);
    assert_eq!(layout.current(), 1);
    assert_eq!(layout.prefetch(), 0..3);
    let anchor = [106., 45.];
    let point = layout.page_point(1, anchor);
    layout.set_zoom(2., anchor);
    assert_eq!(layout.page_point(1, anchor), point);
    assert!(pixel_bytes(render_bound([10000., 10000.], 4., 2.)).is_some());
    assert_eq!(render_bound([100., 200.], 0.5, 1.), [50, 100]);
    layout.set_zoom(0., anchor);
    assert_eq!(percent(layout.zoom()), "0.1%");
}

#[test]
fn reveal_scrolls_the_least_to_show_a_whole_page() {
    // Thumbnail column: 6 pages of 100 pt, viewport 250 pt tall.
    let mut layout = Layout::new(vec![[100., 100.]; 6], [112., 250.]);
    let visible = |l: &Layout, p: usize| {
        let [_, t, _, b] = l.rect(p);
        t >= 0. && b <= 250.
    };
    assert!(!layout.reveal(0));
    // Page 2 is partly visible at the bottom: reveal scrolls just enough.
    assert!(!visible(&layout, 2));
    assert!(layout.reveal(2));
    assert!(visible(&layout, 2) && visible(&layout, 1));
    // Far page, then back up to the first one.
    assert!(layout.reveal(5));
    assert!(visible(&layout, 5));
    assert!(layout.reveal(0));
    assert!(visible(&layout, 0));
    assert!(!layout.reveal(0));
}

#[test]
fn reader_selection_preserves_cjk_and_infers_line_breaks() {
    let chars: Vec<_> = [
        ('中', [0., 0., 10., 10.]),
        ('文', [10., 0., 20., 10.]),
        ('字', [0., 12., 10., 22.]),
    ]
    .into_iter()
    .map(|(unicode, bounds)| TextChar {
        unicode: Some(unicode),
        bounds: Some(bounds),
        generated: false,
        unicode_error: false,
    })
    .collect();
    assert_eq!(caret(&chars, [8., 5.]), Some(1));
    assert_eq!(caret(&chars, [17., 5.]), Some(2));
    assert_eq!(caret(&chars, [4., 17.]), Some(2));
    assert_eq!(copy_chars(&chars), "中文\n字");
    let range = Selection::new(Caret { page: 2, index: 1 }, Caret { page: 0, index: 2 });
    assert_eq!(range.on_page(0, 3), 2..3);
    assert_eq!(range.on_page(1, 3), 0..3);
    assert_eq!(range.on_page(2, 3), 0..1);
}

#[test]
fn thumbnails_order_and_lru_are_bounded() {
    assert_eq!(near_first(2..7, 4), [4, 3, 5, 2, 6]);
    let mut lru = ThumbnailLru::default();
    for page in 0..12 {
        assert_eq!(lru.touch(page), None);
    }
    assert_eq!(lru.touch(0), None);
    assert_eq!(lru.touch(12), Some(1));
}

#[test]
fn wire_round_trips_and_keeps_frame_boundaries() {
    let frame = Frame {
        req_id: 42,
        message: Message::Open {
            doc_id: 13,
            section: 256,
            section_len: MAX_PDF_BYTES,
        },
    };
    let reply = Frame {
        req_id: 42,
        message: Message::TextReply {
            chars: vec![TextChar {
                unicode: Some('𠀀'),
                bounds: Some([1.0, 2.0, 3.0, 4.0]),
                generated: false,
                unicode_error: true,
            }],
        },
    };
    let mut bytes = Vec::new();
    frame.write_to(&mut bytes).unwrap();
    reply.write_to(&mut bytes).unwrap();
    let mut reader = bytes.as_slice();
    assert_eq!(Frame::read_from(&mut reader).unwrap(), frame);
    assert_eq!(Frame::read_from(&mut reader).unwrap(), reply);
    assert!(reader.is_empty());
    for len in 0..bytes.len() {
        let mut reader = &bytes[..len];
        assert!(Frame::read_from(&mut reader)
            .and_then(|_| Frame::read_from(&mut reader))
            .is_err());
    }
}

#[test]
fn sizing_preserves_aspect_and_bounds_both_slots() {
    assert_eq!(
        fit_page([600.0, 800.0], [400, 400], Rotation::R0),
        Some([300, 400])
    );
    assert_eq!(
        fit_page([600.0, 800.0], [400, 400], Rotation::R90),
        Some([400, 300])
    );
    assert_eq!(fit_page([f32::NAN, 800.0], [400, 400], Rotation::R0), None);
    assert_eq!(fit_page([1.0, 1.0], [0, 400], Rotation::R0), None);
    let large = fit_page([1.0, 1.0], [u32::MAX; 2], Rotation::R0).unwrap();
    assert!(pixel_bytes(large).unwrap() <= MAX_SLOT_BYTES);
    assert_eq!(pixel_bytes([MAX_SIDE + 1, 1]), None);
    assert_eq!(pixel_bytes([4096, 4096]), None);
    assert_eq!(slot_range(1, 128, 16), Some(128..144));
    assert_eq!(slot_range(2, 128, 16), None);
    assert_eq!(slot_range(1, 128, 129), None);
}

#[test]
fn cache_rules_are_exact_and_age_based() {
    let root = Path::new("preview-cache-v2");
    let path = root.join("0123456789abcdef0123456789abcdef");
    assert!(cache_child(root, &path));
    assert!(!cache_child(root, &path.join("source.pdf")));
    assert!(!cache_child(
        root,
        &root.join("{01234567-89ab-cdef-0123-456789abcdef}")
    ));
    assert!(!cache_child(
        root,
        &root.join("0123456789abcdef0123456789abcdeg")
    ));
    assert!(!cache_child(
        root,
        &root
            .with_file_name("preview-cache")
            .join(path.file_name().unwrap())
    ));
    assert!(cache_leaf("source.pdf", false, false));
    for leaf in [
        "source.doc",
        "source.docx",
        "source.xls",
        "source.xlsx",
        "source.ppt",
        "source.pptx",
        "preview.pending.pdf",
        "preview.pdf",
    ] {
        assert!(cache_leaf(leaf, false, false));
        assert!(!cache_leaf(leaf, true, false));
        assert!(!cache_leaf(leaf, false, true));
    }
    assert!(!cache_leaf("source.docm", false, false));
    assert!(!cache_leaf("office-owner.json", false, false));
    assert!(!cache_leaf("source.pdf", true, false));
    assert!(!cache_leaf("source.pdf", false, true));
    assert!(!cache_leaf("unrecognized.pdf", false, false));
    assert!(stale_snapshot(false, Some(STALE_AFTER)));
    assert!(!stale_snapshot(true, Some(STALE_AFTER)));
    assert!(!stale_snapshot(
        false,
        Some(STALE_AFTER - Duration::from_secs(1))
    ));
    assert!(!stale_snapshot(false, None));
}

fn packed(message: Message) -> Vec<u8> {
    let mut bytes = Vec::new();
    Frame {
        req_id: 725,
        message,
    }
    .write_to(&mut bytes)
    .unwrap();
    bytes
}

#[test]
fn framed_messages_and_unknown_requests_are_forward_compatible() {
    let messages = [
        Message::PixelSection {
            section: 4,
            slot_bytes: MAX_SLOT_BYTES,
        },
        Message::Render {
            doc_id: 4,
            page: MAX_PAGES - 1,
            size: [MAX_SIDE, 1],
            rotation: Rotation::R270,
            slot: 1,
        },
        Message::Text { doc_id: 4, page: 0 },
        Message::Opened {
            pages: vec![[1.0, 2.0]; MAX_PAGES as usize],
        },
        Message::Rendered {
            slot: 1,
            size: [4, 9],
            stride: 16,
        },
        Message::Close { doc_id: 4 },
        Message::Quit,
        Message::Crash,
        Message::Hang,
        Message::Ready {
            integrity_rid: 4096,
        },
        Message::InitFailed {
            integrity_rid: 4096,
            os_error: 1114,
        },
        Message::Ack,
        Message::Error(ErrorCode::Unsupported),
        Message::ExportOpen {
            export_id: 9,
            section: 12,
            section_len: MAX_PDF_BYTES,
            rebuild: true,
        },
        Message::ExportImage {
            export_id: 9,
            section: 12,
            size: [8000, 8000],
            page: [6000., 6000.],
        },
        Message::ExportAnnotate {
            export_id: 9,
            page: 3,
            section: 12,
            len: 77,
        },
        Message::ExportRender {
            export_id: 9,
            page: 3,
            size: [1190, 1684],
            section: 12,
        },
        Message::ExportReplace {
            export_id: 9,
            page: 3,
            size: [1190, 1684],
            section: 12,
        },
        Message::ExportFlatten {
            export_id: 9,
            page: 0,
        },
        Message::ExportSave { export_id: 9 },
        Message::ExportRead {
            export_id: 9,
            section: 12,
            len: 4096,
        },
        Message::ExportClose { export_id: 9 },
        Message::ExportSaved {
            len: MAX_EXPORT_BYTES,
        },
    ];
    for message in messages {
        assert_eq!(
            Frame::read_from(packed(message.clone()).as_slice()).unwrap(),
            Frame {
                req_id: 725,
                message
            }
        );
    }
    let mut bytes = packed(Message::UnknownRequest(0x100));
    bytes[0..4].copy_from_slice(&20u32.to_le_bytes());
    bytes.extend([4, 3, 2, 1]);
    bytes.extend(packed(Message::Close { doc_id: 8 }));
    let mut stream = bytes.as_slice();
    assert!(matches!(
        Frame::read_from(&mut stream).unwrap().message,
        Message::UnknownRequest(0x100)
    ));
    assert!(matches!(
        Frame::read_from(&mut stream).unwrap().message,
        Message::Close { doc_id: 8 }
    ));
    assert!(stream.is_empty());
}

#[test]
fn rejects_bad_headers_lengths_and_payloads() {
    for (offset, value) in [(4, b'X'), (8, 9), (9, 1), (11, 0xff)] {
        let mut bytes = packed(Message::Quit);
        bytes[offset] = value;
        assert!(Frame::read_from(bytes.as_slice()).is_err());
    }
    for claimed in [0, 15, 1024 * 1024 + 1, 8 * 1024 * 1024 + 1] {
        let mut bytes = packed(Message::UnknownRequest(0x7000));
        bytes[0..4].copy_from_slice(&u32::to_le_bytes(claimed));
        assert_eq!(
            Frame::read_from(bytes.as_slice()).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
    let mut render = packed(Message::Render {
        doc_id: 4,
        page: 0,
        size: [2, 2],
        rotation: Rotation::R0,
        slot: 0,
    });
    render[40] = 91;
    assert!(Frame::read_from(render.as_slice()).is_err());
    let mut doc = packed(Message::Open {
        doc_id: 2,
        section: 16,
        section_len: 40,
    });
    doc[36..40].copy_from_slice(&(MAX_PDF_BYTES + 1).to_le_bytes());
    assert!(Frame::read_from(doc.as_slice()).is_err());
    let mut pages = packed(Message::Opened {
        pages: vec![[3.0, 4.0]],
    });
    pages[20..24].copy_from_slice(&(MAX_PAGES + 1).to_le_bytes());
    assert!(Frame::read_from(pages.as_slice()).is_err());
    let mut bitmap = packed(Message::Rendered {
        slot: 0,
        size: [2, 2],
        stride: 8,
    });
    bitmap[29] = 0;
    assert!(Frame::read_from(bitmap.as_slice()).is_err());
    let mut text = packed(Message::TextReply { chars: vec![] });
    text[20..24].copy_from_slice(&((MAX_TEXT_CHARS + 1) as u32).to_le_bytes());
    assert!(Frame::read_from(text.as_slice()).is_err());
}

#[test]
fn encoding_checks_document_pages_pixels_and_text_limits() {
    let ch = TextChar {
        unicode: Some(' '),
        bounds: None,
        generated: true,
        unicode_error: false,
    };
    let text = Message::TextReply {
        chars: vec![ch.clone(); MAX_TEXT_CHARS],
    };
    let encoded = packed(text.clone());
    assert!(encoded.len() > 1024 * 1024);
    assert_eq!(Frame::read_from(encoded.as_slice()).unwrap().message, text);
    let mut bad_ch = ch.clone();
    bad_ch.bounds = Some([f32::NAN, 1.0, 2.0, 3.0]);
    for message in [
        Message::Open {
            doc_id: 1,
            section: 4,
            section_len: 0,
        },
        Message::Open {
            doc_id: 1,
            section: 0,
            section_len: 10,
        },
        Message::Open {
            doc_id: 1,
            section: 4,
            section_len: MAX_PDF_BYTES + 1,
        },
        Message::Opened {
            pages: vec![[1.0, 2.0]; MAX_PAGES as usize + 1],
        },
        Message::Opened {
            pages: vec![[1.0, f32::INFINITY]],
        },
        Message::Text {
            doc_id: 4,
            page: MAX_PAGES,
        },
        Message::Render {
            doc_id: 4,
            page: 0,
            size: [4096, 4096],
            rotation: Rotation::R0,
            slot: 0,
        },
        Message::Render {
            doc_id: 4,
            page: 0,
            size: [4, 4],
            rotation: Rotation::R0,
            slot: 2,
        },
        Message::Rendered {
            slot: 0,
            size: [1, 1],
            stride: 8,
        },
        Message::PixelSection {
            section: 4,
            slot_bytes: MAX_SLOT_BYTES + 1,
        },
        Message::TextReply {
            chars: vec![ch; MAX_TEXT_CHARS + 1],
        },
        Message::TextReply {
            chars: vec![bad_ch],
        },
    ] {
        let mut bytes = Vec::new();
        assert!(Frame { req_id: 1, message }.write_to(&mut bytes).is_err());
        assert!(bytes.is_empty());
    }
}

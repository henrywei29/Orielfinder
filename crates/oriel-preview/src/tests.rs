use super::*;
use PreviewType::*;

#[test]
fn classifies_every_documented_extension() {
    let groups = [
        (Image, ".jpg .jpeg .png .bmp .gif .tiff .tif .webp .ico .jfif .heic .heif .clip"),
        (Markdown, ".md .markdown"),
        (Csv, ".csv .tsv"),
        (Text, ".txt .cs .json .xml .log .ini .cfg .yaml .yml .toml .html .htm .css .js .ts .py .java .cpp .c .h .go .rs .sh .bat .ps1 .sql .gitignore .editorconfig .env .dockerfile .xaml .csproj .sln .php .jsx .tsx .hpp .psm1 .vb .fs .fsx .svg .cc .cxx .hh .hxx .m .mm .ino .asm .pas .d .rb .lua .pl .pm .r .kt .kts .swift .dart .scala .groovy .ex .exs .erl .clj .hs .ml .nim .zig .jl .vbs .zsh .bash .fish .cmd .vue .svelte .scss .sass .less .styl .astro .mjs .cjs .cts .conf .properties .gradle .tf .tfvars .hcl .proto .graphql .gql .prisma .cmake .mk .nix .bzl .rc .sum .npmrc .nvmrc .prettierrc .eslintrc .babelrc .gitattributes .gitmodules .rst .adoc .tex .bib .srt .vtt .po .diff .patch .reg .inf"),
        (Pdf, ".pdf"),
        (Office, ".doc .docx .xls .xlsx .ppt .pptx"),
        (Media, ".mp4 .mp3 .wav .wma .avi .mkv .flac .ogg .aac .m4a .m4v .mov .wmv .webm"),
        (Font, ".ttf .otf .woff .woff2 .ttc"),
        (Archive, ".zip .7z .rar .tar .gz .bz2 .xz .tgz .tbz2 .txz .cab"),
        (HexBinary, ".dll .exe .sys .bin .so .dylib .o .obj .class .pyc .pdb .lib .a .wasm"),
    ];
    for (kind, extensions) in groups {
        for extension in extensions.split_whitespace() {
            let name = format!("file{}", extension.to_ascii_uppercase());
            assert_eq!(detect(Path::new(&name), false, || false), kind, "{name}");
        }
    }
    for extension in [
        "dat", "data", "out", "sav", "bak", "tmp", "temp", "cache", "db",
    ] {
        let name = format!("code.{extension}");
        assert_eq!(detect(Path::new(&name), false, || true), Text);
        assert_eq!(detect(Path::new(&name), false, || false), HexBinary);
    }
    for dotfile in [".gitignore", ".env", ".editorconfig", ".npmrc"] {
        assert_eq!(detect(Path::new(dotfile), false, || panic!()), Text);
    }
    assert_eq!(detect(Path::new(""), false, || panic!()), None);
    assert_eq!(detect(Path::new("folder.jpg"), true, || panic!()), Folder);
}

#[test]
fn unknown_and_excluded_extensions_need_sniffing() {
    for name in [
        "Makefile", "x.mts", "x.mod", "x.pot", "x.plist", "x.lock", "x.psd",
    ] {
        assert_eq!(detect(Path::new(name), false, || false), Generic);
        assert_eq!(detect(Path::new(name), false, || true), Text);
    }
    assert_eq!(detect(Path::new("x.txt"), false, || panic!()), Text);
}

#[test]
fn sniff_handles_boms_binary_threshold_and_high_bytes() {
    for bytes in [
        &[][..],
        &[0xef, 0xbb, 0xbf, 0],
        &[0xff, 0xfe, 0],
        &[0xfe, 0xff, 0],
        "中文".as_bytes(),
        &[0xd6, 0xd0, 0xce, 0xc4],
        b"\t\n\r",
    ] {
        assert!(looks_like_text(bytes), "{bytes:?}");
    }
    assert!(!looks_like_text(b"abc\0def"));
    let mut bytes = [b'a'; 100];
    bytes[..5].copy_from_slice(&[1, 8, 14, 31, 127]);
    assert!(looks_like_text(&bytes));
    bytes[5] = 1;
    assert!(!looks_like_text(&bytes));
}

#[test]
fn gates_content_and_sniffing() {
    assert!(Facts::default().may_sniff());
    for facts in [
        Facts {
            cloud: true,
            ..Facts::default()
        },
        Facts {
            network: true,
            ..Facts::default()
        },
        Facts {
            optical: true,
            ..Facts::default()
        },
        Facts {
            unc: true,
            ..Facts::default()
        },
        Facts {
            symlink: true,
            ..Facts::default()
        },
    ] {
        assert!(!facts.may_sniff());
    }
    let cloud = Facts {
        cloud: true,
        hex: true,
        ..Facts::default()
    };
    for kind in [
        Text, Pdf, Office, Archive, Font, Markdown, Csv, HexBinary, Media,
    ] {
        assert_eq!(cloud.effective(kind), Generic);
    }
    for kind in [Image, Folder, Generic, None] {
        assert_eq!(cloud.effective(kind), kind);
    }
    assert_eq!(Facts::default().effective(HexBinary), Generic);
    assert_eq!(
        Facts {
            hex: true,
            ..Facts::default()
        }
        .effective(HexBinary),
        HexBinary
    );
}

#[test]
fn formats_metadata() {
    for (bytes, expected) in [
        (0, "0 B"),
        (999, "999 B"),
        (1024, "1 KB"),
        (1536, "1.5 KB"),
        (1_050_000, "1 MB"),
        (1 << 30, "1 GB"),
        (1 << 40, "1 TB"),
    ] {
        assert_eq!(format_size(bytes), expected);
    }
    assert_eq!(format_date(2026, 2, 3, 4, 5), "2026-02-03 04:05");
}

#[test]
fn visibility_follows_view_selection_and_folder_setting() {
    use Selection as S;
    use Surface::*;
    use Visibility as V;
    for folder_info in [false, true] {
        assert_eq!(visibility(Miller, S::File, true, folder_info), V::Item);
        for selection in [S::Folder, S::Empty] {
            assert_eq!(
                visibility(Miller, selection, true, folder_info),
                V::Collapsed
            );
        }
        for view in [Details, List, Icon] {
            assert_eq!(visibility(view, S::File, true, folder_info), V::Item);
            assert_eq!(
                visibility(view, S::Folder, true, folder_info),
                if folder_info { V::Item } else { V::Empty }
            );
            assert_eq!(
                visibility(view, S::Empty, true, folder_info),
                if folder_info {
                    V::CurrentFolder
                } else {
                    V::Empty
                }
            );
            assert_eq!(visibility(view, S::File, false, folder_info), V::Collapsed);
        }
        for mode in [Bin, Home, Log, Settings, Multi] {
            assert_eq!(visibility(mode, S::File, true, folder_info), V::Inert);
        }
    }
}

#[test]
fn split_restores_default_and_hidden_width_is_retained() {
    assert_eq!(split_enabled(true, true), [false, false]);
    assert_eq!(split_enabled(false, true), [true, false]);
    assert_eq!(split_enabled(false, false), [false, false]);
    assert_eq!(width(Some(35.0)), 160.0);
    assert_eq!(width(Option::None), 320.0);
    assert_eq!(width(Some(420.0)), 420.0);
    assert_eq!(width(Some(200.0)), 200.0);
    assert_eq!(remember_width(200.0, 0.0), 200.0);
    assert_eq!(remember_width(420.0, 0.0), 420.0);
    assert_eq!(remember_width(420.0, 460.0), 460.0);
}

#[test]
fn injected_time_debounces_only_the_final_selection_and_invalidates_on_clear() {
    let mut preview = Debounce::default();
    let first = preview.change(0, true);
    let second = preview.change(199, true);
    assert!(!preview.accepts(first));
    assert_eq!(preview.fire(398), Option::None);
    assert_eq!(preview.fire(399), Some(second));
    assert_eq!(preview.fire(400), Option::None);
    assert!(preview.accepts(second));
    preview.change(401, false);
    assert!(!preview.accepts(second));
    assert_eq!(preview.fire(1000), Option::None);
}

#[test]
fn preview_width_reserves_the_full_list_and_splitter() {
    use crate::panel::clamp_width;

    assert_eq!(clamp_width(100.0, 800.0), 160.0);
    assert_eq!(clamp_width(480.0, 500.0), 298.0);
    assert_eq!(clamp_width(320.0, 362.0), 160.0);
    assert_eq!(clamp_width(320.0, 361.0), 0.0);
}

#[test]
fn preview_scale_preserves_the_reference_and_floors_reading_sizes() {
    use crate::panel::{scale, text_scale};

    for (width, proportional, reading) in [
        (120.0, 0.5, 0.85),
        (160.0, 0.5, 0.85),
        (240.0, 0.75, 0.85),
        (288.0, 0.9, 0.9),
        (320.0, 1.0, 1.0),
        (600.0, 1.0, 1.0),
    ] {
        assert_eq!(scale(width), proportional);
        assert_eq!(text_scale(scale(width)), reading);
    }
}

#[test]
fn preview_scroll_pages_and_chains_only_on_the_next_input_at_an_end() {
    use crate::panel::{overflow, page_size, Scroll::*};

    assert_eq!(overflow(220.0, 220.0), 0.0);
    assert_eq!(overflow(100.0, 220.0), 0.0);
    assert_eq!(overflow(240.0, 220.0), 20.0);
    assert_eq!(page_size(120.0, 16.0), 104.0);
    assert_eq!(page_size(12.0, 16.0), 0.0);
    assert_eq!(Page(1.0).offset(20.0, 240.0, 120.0, 16.0), 124.0);
    assert_eq!(Line(-1.0).offset(7.0, 240.0, 120.0, 16.0), 0.0);
    assert_eq!(Start.offset(88.0, 240.0, 120.0, 16.0), 0.0);
    assert_eq!(End.offset(88.0, 240.0, 120.0, 16.0), 240.0);
    let action = Delta(60.0);
    assert!(action.can_scroll(false, false));
    assert_eq!(action.offset(235.0, 240.0, 120.0, 16.0), 240.0);
    assert!(!action.can_scroll(false, true));
    assert!(!Start.can_scroll(true, false));
    assert!(Page(-1.0).can_scroll(false, true));
}

#[test]
fn preview_navigation_keys_map_to_axis_action_and_scope() {
    use crate::panel::{key_scroll, Axis::*, Scroll::*};

    for (vk, ctrl, expected) in [
        (38, false, Some((Vertical, Line(-1.0), false))),
        (40, false, Some((Vertical, Line(1.0), false))),
        (33, false, Some((Vertical, Page(-1.0), false))),
        (34, false, Some((Vertical, Page(1.0), false))),
        (36, false, Some((Vertical, Start, false))),
        (35, false, Some((Vertical, End, false))),
        (36, true, Some((Vertical, Start, true))),
        (35, true, Some((Vertical, End, true))),
        (37, false, Some((Horizontal, Line(-1.0), false))),
        (39, false, Some((Horizontal, Line(1.0), false))),
        (39, true, Option::None),
        (32, false, Option::None),
    ] {
        assert_eq!(key_scroll(vk, ctrl), expected);
    }
}

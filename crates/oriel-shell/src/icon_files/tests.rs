use super::*;
use oriel_core::test_root::TestDir;
use std::{fs, time::Instant};

/// A size and the one colour (blue, green, red) its picture is filled with.
type Picture = (u8, [u8; 3]);

const RED: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [255, 0, 0];
const GRAY: [u8; 3] = [128, 128, 128];

/// An opaque 32-bit bitmap the way `.ico` files store it: the header counts
/// the rows of the transparency mask that follows the colours.
fn bitmap((side, color): Picture) -> Vec<u8> {
    let side = if side == 0 { 256 } else { u32::from(side) };
    let mut bytes = Vec::new();
    for value in [40, side, side * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    let [blue, green, red] = color;
    bytes.extend([blue, green, red, 255].repeat((side * side) as usize));
    bytes.extend(vec![0; (side.div_ceil(32) * 4 * side) as usize]);
    bytes
}

fn entry(side: u8, color_depth: u16) -> Vec<u8> {
    let mut entry = vec![side, side, 0, 0, 1, 0];
    entry.extend(color_depth.to_le_bytes());
    entry
}

fn ico(pictures: &[Picture]) -> Vec<u8> {
    let mut group = ico::START.to_vec();
    group.extend((pictures.len() as u16).to_le_bytes());
    for (number, (side, _)) in pictures.iter().enumerate() {
        group.extend(entry(*side, 32));
        group.extend([0; 4]);
        group.extend((number as u16).to_le_bytes());
    }
    ico::from_group(&group, |number| Some(bitmap(pictures[usize::from(number)]))).unwrap()
}

fn colors(bitmap: &IconBitmap) -> Vec<[u8; 4]> {
    let mut colors = bitmap.pixels.as_chunks::<4>().0.to_vec();
    colors.dedup();
    colors
}

fn system_file(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(name)
}

#[test]
fn each_size_uses_the_picture_drawn_for_it() {
    let dir = TestDir::new("icon-files", "sizes");
    let path = dir.path().join("sizes.ico");
    fs::write(&path, ico(&[(32, GREEN), (0, BLUE), (16, RED)])).unwrap();
    let file = IconFile::open(&path).unwrap();
    assert_eq!(file.icon_count(), 1);
    let contents = file.ico(0).unwrap();
    assert_eq!(contents, fs::read(&path).unwrap());
    assert!(file.ico(1).is_err());

    let renderer = IconRenderer::new().unwrap();
    for (wanted, side, [blue, green, red]) in [
        (16, 16, RED),
        (17, 17, GREEN),
        (30, 30, GREEN),
        (32, 32, GREEN),
        (33, 33, BLUE),
        (256, 256, BLUE),
        (400, 256, BLUE),
    ] {
        let bitmap = renderer.render(&contents, wanted).unwrap();
        assert_eq!([bitmap.width, bitmap.height], [side; 2], "{wanted}");
        assert_eq!(colors(&bitmap), [[blue, green, red, 255]], "{wanted}");
    }
}

#[test]
fn an_icon_with_only_small_pictures_is_not_enlarged() {
    let renderer = IconRenderer::new().unwrap();
    let bitmap = renderer.render(&ico(&[(16, RED), (24, GRAY)]), 64).unwrap();
    assert_eq!([bitmap.width, bitmap.height], [24, 24]);
    assert_eq!(colors(&bitmap), [[128, 128, 128, 255]]);
}

#[test]
fn of_two_pictures_with_the_same_size_the_more_colourful_wins() {
    for depths in [[4, 32, 8], [32, 8, 4]] {
        let mut group = [&ico::START[..], &[3, 0]].concat();
        for depth in depths {
            group.extend(entry(32, depth));
            group.extend([0; 4]);
            group.extend(depth.to_le_bytes());
        }
        let ico = ico::from_group(&group, |depth| Some(vec![depth as u8; 5])).unwrap();
        let best = ico::best_picture(&ico, 20).unwrap();
        assert!(best.ends_with(&[32; 5]), "{best:?}");
    }
}

#[test]
fn windows_own_libraries_and_programs_have_their_icons() {
    let renderer = IconRenderer::new().unwrap();
    for (name, at_least) in [
        (r"System32\imageres.dll", 100),
        (r"System32\shell32.dll", 100),
        (r"SYSTEM32\ImageRes.DLL", 100),
        ("explorer.exe", 1),
    ] {
        let start = Instant::now();
        let file = IconFile::open(&system_file(name)).unwrap();
        assert!(file.icon_count() >= at_least, "{name}");
        for index in 0..file.icon_count() {
            let ico = file.ico(index).unwrap();
            for pixels in [16, 48] {
                let bitmap = renderer.render(&ico, pixels).unwrap();
                assert!(bitmap.width.max(bitmap.height) <= pixels);
            }
        }
        let folder = renderer.render(&file.ico(3.min(at_least - 1)).unwrap(), 256);
        let folder = folder.unwrap();
        let opaque = folder.pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255);
        assert!(opaque, "{name}");
        println!(
            "{name}: {} icons in {:?}",
            file.icon_count(),
            start.elapsed()
        );
    }
}

#[test]
fn a_kept_copy_shows_the_same_picture() {
    let dir = TestDir::new("icon-files", "copy");
    let source = IconFile::open(&system_file(r"System32\shell32.dll")).unwrap();
    let original = source.ico(3).unwrap();
    let copy = dir.path().join("copy.ico");
    fs::write(&copy, &original).unwrap();
    let kept = IconFile::open(&copy).unwrap().ico(0).unwrap();
    let renderer = IconRenderer::new().unwrap();
    for pixels in [16, 32, 256] {
        assert_eq!(
            renderer.render(&original, pixels).unwrap().pixels,
            renderer.render(&kept, pixels).unwrap().pixels
        );
    }
}

#[test]
fn files_without_icons_are_errors() {
    let dir = TestDir::new("icon-files", "bad");
    let path = dir.path().join("file");
    let whole = ico(&[(16, RED)]);
    for bytes in [&b""[..], b"MZ", b"text, not an icon", &[0; 100]] {
        fs::write(&path, bytes).unwrap();
        assert!(IconFile::open(&path).is_err(), "{bytes:?}");
    }
    assert!(IconFile::open(&dir.path().join("missing.ico")).is_err());

    let renderer = IconRenderer::new().unwrap();
    for length in [4, 6, 10, 22, 40, 100, whole.len() - 1] {
        assert!(renderer.render(&whole[..length], 16).is_err(), "{length}");
    }
    assert!(renderer
        .render(&[&ico::START[..], &[0, 0]].concat(), 16)
        .is_err());

    let huge = fs::File::create(&path).unwrap();
    huge.set_len(MAX_ICO_BYTES + 1).unwrap();
    huge.seek_write(&ico::START, 0).unwrap();
    drop(huge);
    assert!(IconFile::open(&path).is_err());
}

/// Every position a damaged file gives must be checked before it is used.
#[test]
fn a_damaged_program_is_never_worse_than_an_error() {
    let dir = TestDir::new("icon-files", "damaged");
    let path = dir.path().join("damaged.exe");
    let program = fs::read(system_file(r"System32\msiexec.exe")).unwrap();
    let healthy = IconFile::open(&system_file(r"System32\msiexec.exe")).unwrap();
    assert!(healthy.icon_count() > 0);

    let table = {
        let marker = b".rsrc\0\0\0";
        let section = program.windows(8).position(|name| name == marker).unwrap();
        let position = &program[section + 20..section + 24];
        u32::from_le_bytes(position.try_into().unwrap()) as usize
    };
    let headers = (0x3C..0x40).chain(0xF0..0x300).step_by(3);
    let tables = (table..table + 0x400).step_by(5);
    for position in headers.chain(tables) {
        for value in [0, 0x7F, 0xFF] {
            let mut damaged = program.clone();
            damaged[position] = value;
            fs::write(&path, damaged).unwrap();
            if let Ok(file) = IconFile::open(&path) {
                for index in 0..file.icon_count().min(20) {
                    let _ = file.ico(index);
                }
            }
        }
    }
    for length in [table, table + 0x20, table + 0x200, program.len() / 2] {
        fs::write(&path, &program[..length.min(program.len())]).unwrap();
        if let Ok(file) = IconFile::open(&path) {
            let _ = file.ico(0);
        }
    }
}

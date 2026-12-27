//! Icons that a test can recognise in a picture of its own window: squares of
//! one bright colour.
#![allow(dead_code)] // Each test file uses only some of these.
use crate::{
    client::Client,
    sidebar::*,
    support::{count, Fixture, Run},
};
use std::{
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetWindowRect},
};

/// Blue, green and red. Nothing else in the window has these colours.
pub type Color = [u8; 3];
pub const MAGENTA: Color = [255, 0, 255];
pub const CYAN: Color = [255, 255, 0];
pub const LIME: Color = [0, 255, 0];

/// An `.ico` file with one opaque picture in one colour.
pub fn ico([blue, green, red]: Color) -> Vec<u8> {
    const SIDE: u32 = 128;
    // The header counts the rows of the transparency mask that follows.
    let header = [40, SIDE, SIDE * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
    let mut picture: Vec<u8> = header.into_iter().flat_map(u32::to_le_bytes).collect();
    picture.extend([blue, green, red, 255].repeat((SIDE * SIDE) as usize));
    picture.extend(vec![0; (SIDE * SIDE / 8) as usize]);

    let mut file = vec![0, 0, 1, 0, 1, 0, SIDE as u8, SIDE as u8, 0, 0, 1, 0, 32, 0];
    let start = file.len() as u32 + 8;
    file.extend((picture.len() as u32).to_le_bytes());
    file.extend(start.to_le_bytes());
    file.extend(picture);
    file
}

/// What the test hook needs to give a place an icon in this colour. The file
/// lies where no window of these tests lists it: it would show the colour too.
pub fn image(fixture: &Fixture, color: Color) -> String {
    let file = fixture.paths.data.join(format!("{color:?}.ico"));
    fs::write(&file, ico(color)).unwrap();
    format!("image:{}", file.display())
}

pub fn set_icon(run: &mut Run, icon: &str, place: &Path) {
    let step = format!("icon:{icon}|{}", place.display());
    let saved = run.event(&step, "folder_icons_write");
    assert_eq!(saved["error"], "", "{step}");
}

pub fn new_folder(parent: &Path, name: &str) -> PathBuf {
    let folder = parent.join(name);
    fs::create_dir(&folder).unwrap();
    folder
}

#[derive(Clone, Copy, Debug)]
pub struct Square {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

impl Square {
    fn contains(&self, x: usize, y: usize) -> bool {
        (self.left..self.left + self.width).contains(&x)
            && (self.top..self.top + self.height).contains(&y)
    }

    /// The middle in the client pixels that mouse messages use.
    pub fn center(&self, hwnd: HWND) -> (i32, i32) {
        let x = (self.left + self.width / 2) as i32;
        let y = (self.top + self.height / 2) as i32;
        let mut window = RECT::default();
        let mut client = POINT::default();
        // SAFETY: plain queries of the test's own window.
        unsafe {
            GetWindowRect(hwnd, &mut window).unwrap();
            assert!(ClientToScreen(hwnd, &mut client).as_bool());
        }
        (x + window.left - client.x, y + window.top - client.y)
    }

    pub fn is_in(&self, hwnd: HWND, [left, top, right, bottom]: [i32; 4]) -> bool {
        let (x, y) = self.center(hwnd);
        (left..right).contains(&x) && (top..bottom).contains(&y)
    }
}

/// All squares of one colour in a window, from top to bottom.
pub fn squares(hwnd: HWND, color: Color) -> Vec<Square> {
    let shown = pixels(hwnd);
    let has_color = |x: usize, y: usize| {
        let value = shown.values.get(y * shown.width + x);
        x < shown.width && value.is_some_and(|value| value[..3] == color)
    };
    let mut found: Vec<Square> = Vec::new();
    for index in 0..shown.values.len() {
        let (left, top) = (index % shown.width, index / shown.width);
        if !has_color(left, top) || found.iter().any(|s| s.contains(left, top)) {
            continue;
        }
        found.push(Square {
            left,
            top,
            width: (left..).take_while(|&x| has_color(x, top)).count(),
            height: (top..).take_while(|&y| has_color(left, y)).count(),
        });
    }
    found
}

/// Waits until a window shows exactly these squares of one colour, from top to
/// bottom, given by their size at 100% scale.
#[track_caller]
pub fn wait_for<const N: usize>(hwnd: HWND, color: Color, sides: [usize; N]) -> [Square; N] {
    // SAFETY: plain query of the test's own window.
    let dpi = unsafe { GetDpiForWindow(hwnd) } as usize;
    let wanted = sides.map(|side| (side * dpi + 48) / 96);
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let shown = squares(hwnd, color);
        let sizes = shown.iter().map(|square| [square.width, square.height]);
        if sizes.eq(wanted.map(|side| [side; 2])) {
            return shown.try_into().unwrap();
        }
        assert!(
            Instant::now() < until,
            "{color:?}: {shown:?}, not {wanted:?}"
        );
        sleep(Duration::from_millis(50));
    }
}

pub fn go_to(run: &mut Run, folder: &Path) {
    let before = count(&run.events(), "nav_location");
    run.hook(&format!("nav:go:{}", folder.display()));
    run.wait(|events| count(events, "nav_location") > before);
}

/// Off the screen, with the details of one folder.
pub fn launch_parked(fixture: &Fixture) -> (Run, Client) {
    let (mut run, client) = launch(fixture);
    park(run.hwnd());
    resize(run.hwnd(), 1100, 900);
    wait(&mut run, true, false);
    run.hook("key:Ctrl+2");
    (run, client)
}

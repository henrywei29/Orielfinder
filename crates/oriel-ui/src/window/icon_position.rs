//! For tests: where an icon really ends up on its button. Its glyph brings its own
//! alignment, so the numbers in the code alone do not tell.

use oriel_render::{Frame, Gfx};
use windows::Win32::Foundation::HWND;

/// More than what smooth edges and the shape of a glyph make up.
const VISIBLE_DIFFERENCE: u8 = 60;

/// How far the ink on this button is to the right of its middle, in DIP. The picture has
/// to show the button without rounded corners or text over its left edge.
pub(crate) fn right_of_the_middle(
    picture: [u32; 2],
    button: [f32; 4],
    paint: impl FnOnce(&Frame<'_>),
) -> f32 {
    // SAFETY: only `draw_in_memory` uses these graphics, so they need no window.
    let graphics = unsafe { Gfx::new_quick_look(HWND::default(), 96) }.unwrap();
    let pixels = graphics.draw_in_memory(picture, paint).unwrap();
    graphics.shutdown();

    let color = |x: usize, y: usize| {
        let at = (y * picture[0] as usize + x) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    let [left, top, right, bottom] = button.map(|side| side as usize);
    let background = color(left + 2, (top + bottom) / 2);
    let is_ink = |x: usize, y: usize| {
        let differs = |(a, b): (u8, u8)| a.abs_diff(b) > VISIBLE_DIFFERENCE;
        color(x, y).into_iter().zip(background).any(differs)
    };
    let mut columns = (left..right).filter(|&x| (top..bottom).any(|y| is_ink(x, y)));
    let first = columns.next().expect("the button shows an icon");
    let last = columns.next_back().unwrap_or(first);
    (first + last + 1) as f32 / 2.0 - (button[0] + button[2]) / 2.0
}

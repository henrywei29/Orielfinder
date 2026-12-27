//! Draws one emoji into a bitmap. As text a colour emoji costs 0.5–1 ms every
//! time it is drawn, too much for each row of a list; a bitmap costs nothing.
use super::*;
use crate::offscreen::{d2d_factory, software_target, wic, write_factory, Com};
use windows::Win32::Graphics::Imaging::*;

const FONT: PCWSTR = w!("Segoe UI Emoji");
/// Leaves room for edges that the font reports slightly too small.
const FILL: f32 = 0.94;

/// Where the visible part of a layout lies, relative to the layout's origin.
struct Ink {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

/// A square of premultiplied BGRA pixels with the emoji as large as it fits,
/// drawn for exactly this size. Fails if Windows has no picture for it.
/// Call it on a worker thread.
pub fn emoji_bitmap(emoji: &str, side: u32) -> Result<Vec<u8>> {
    let write = write_factory()?;
    if !has_picture(&write, emoji)? {
        return Err(Error::from(DWRITE_E_NOFONT));
    }
    let length = side as f32;
    let trial = ink(&emoji_layout(&write, emoji, length)?)?;
    let font_size = length * length * FILL / trial.width.max(trial.height).max(1.);
    let layout = emoji_layout(&write, emoji, font_size)?;
    let ink = ink(&layout)?;
    let origin = D2D_POINT_2F {
        x: (length - ink.width) / 2. - ink.left,
        y: (length - ink.height) / 2. - ink.top,
    };
    draw(&layout, origin, side)
}

/// Later versions of Windows add emoji. Without this check an unknown one
/// would come out as an empty box or in another font, without colours.
fn has_picture(write: &IDWriteFactory, emoji: &str) -> Result<bool> {
    let first = emoji.chars().next().map_or(0, u32::from);
    // SAFETY: free-threaded factory; every output lives through its call.
    unsafe {
        let mut fonts = None;
        write.GetSystemFontCollection(&mut fonts, false)?;
        let fonts = fonts.ok_or_else(|| Error::from(DWRITE_E_NOFONT))?;
        let (mut index, mut found) = (0, BOOL(0));
        fonts.FindFamilyName(FONT, &mut index, &mut found)?;
        if !found.as_bool() {
            return Ok(false);
        }
        let font = fonts.GetFontFamily(index)?.GetFont(0)?;
        Ok(font.HasCharacter(first)?.as_bool())
    }
}

fn emoji_layout(write: &IDWriteFactory, emoji: &str, size: f32) -> Result<IDWriteTextLayout> {
    let text: Vec<u16> = emoji.encode_utf16().collect();
    // SAFETY: free-threaded factory; the text outlives the synchronous calls.
    unsafe {
        let format = write.CreateTextFormat(
            FONT,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size.max(1.),
            w!("en-US"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        write.CreateTextLayout(&text, &format, 0., 0.)
    }
}

fn ink(layout: &IDWriteTextLayout) -> Result<Ink> {
    // SAFETY: live layout. Its box is empty, so the overhang on each side is
    // the distance from the origin to the edge of the ink.
    let edges = unsafe { layout.GetOverhangMetrics()? };
    Ok(Ink {
        left: -edges.left,
        top: -edges.top,
        width: edges.left + edges.right,
        height: edges.top + edges.bottom,
    })
}

fn draw(layout: &IDWriteTextLayout, origin: D2D_POINT_2F, side: u32) -> Result<Vec<u8>> {
    let _com = Com::init();
    // SAFETY: all objects are created and released on this thread; the pixel
    // buffer holds exactly `side` rows of `side` pixels.
    unsafe {
        let bitmap = wic()?.CreateBitmap(
            side,
            side,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapCacheOnDemand,
        )?;
        let target = software_target(&d2d_factory()?, &bitmap)?;
        let brush = target.CreateSolidColorBrush(&rgb(0), None)?;
        target.BeginDraw();
        target.Clear(Some(&D2D1_COLOR_F::default()));
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        target.DrawTextLayout(
            origin,
            layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        target.EndDraw(None, None)?;
        let mut pixels = vec![0; (side * side * 4) as usize];
        bitmap.CopyPixels(std::ptr::null(), side * 4, &mut pixels)?;
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn pixels(bitmap: &[u8]) -> &[[u8; 4]] {
        bitmap.as_chunks::<4>().0
    }

    /// The first and last column and row with something visible.
    fn visible_edges(bitmap: &[u8], side: usize) -> [usize; 4] {
        let mut edges = [side, side, 0, 0];
        for (i, pixel) in pixels(bitmap).iter().enumerate() {
            if pixel[3] > 24 {
                let (x, y) = (i % side, i / side);
                edges = [
                    edges[0].min(x),
                    edges[1].min(y),
                    edges[2].max(x),
                    edges[3].max(y),
                ];
            }
        }
        edges
    }

    #[test]
    fn emoji_fill_the_square_in_colour_without_being_cut_off() {
        for emoji in ["🎮", "👍🏽", "👨‍👩‍👧", "1️⃣", "☀️", "☀", "❤️", "📏", "🖊️"]
        {
            for side in [16, 20, 32, 256] {
                let bitmap = emoji_bitmap(emoji, side).unwrap();
                let colourful = pixels(&bitmap)
                    .iter()
                    .any(|p| p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap() > 40);
                assert!(colourful, "{emoji} {side}");
                let side = side as usize;
                let on_border = |i: usize| {
                    let (x, y) = (i % side, i / side);
                    x == 0 || y == 0 || x == side - 1 || y == side - 1
                };
                let border = pixels(&bitmap).iter().enumerate();
                let strongest = border.filter(|(i, _)| on_border(*i)).map(|(_, p)| p[3]);
                // The tip of a sunbeam may touch the border; a shape that was
                // cut off would leave solid pixels there.
                assert!(strongest.max().unwrap() < 250, "{emoji} {side} is cut off");

                let [left, top, right, bottom] = visible_edges(&bitmap, side);
                let longest = (right - left).max(bottom - top) + 1;
                assert!(longest * 100 >= side * 80, "{emoji} {side}: {longest}");
                let uneven = (left + right).abs_diff(side - 1) + (top + bottom).abs_diff(side - 1);
                assert!(uneven <= side / 12 + 3, "{emoji} {side}: {uneven}");
            }
        }
    }

    /// Enlarging a small bitmap would leave equal pixels side by side.
    #[test]
    fn large_emoji_are_drawn_not_enlarged() {
        let bitmap = emoji_bitmap("🎮", 256).unwrap();
        let steps = pixels(&bitmap)
            .as_chunks::<256>()
            .0
            .iter()
            .flat_map(|row| row.windows(2))
            .filter(|pair| {
                pair[0][3] == 0 && pair[1][3] == 255 || pair[1][3].abs_diff(pair[0][3]) > 100
            })
            .count();
        assert!(steps > 200, "edges must stay one pixel wide: {steps}");
    }

    #[test]
    fn a_character_without_a_picture_is_an_error() {
        assert!(emoji_bitmap("\u{1FAFF}", 32).is_err());
        assert!(emoji_bitmap("字", 32).is_err());
        assert!(emoji_bitmap("", 32).is_err());
    }

    #[test]
    fn drawing_one_is_quick_enough_for_a_worker() {
        emoji_bitmap("🎮", 32).unwrap();
        let start = Instant::now();
        for emoji in ["🎮", "🎵", "📷", "🏠", "🚗", "🍕", "⚽", "🌙", "🔥", "⭐"]
        {
            emoji_bitmap(emoji, 32).unwrap();
        }
        let each = start.elapsed() / 10;
        println!("one emoji: {each:?}");
        assert!(each.as_millis() < 50, "{each:?}");
    }
}

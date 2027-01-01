//! Only display text gains line breaks. EDIT selection offsets count UTF-16 units.
// Each pair gives the original insertion point and the end of its display padding.
#[derive(Default)]
pub(super) struct Breaks(Vec<(usize, usize)>);

impl Breaks {
    pub fn original(&self, pos: usize) -> usize {
        let i = self.0.partition_point(|&(_, end)| end <= pos);
        let extra = i.checked_sub(1).map_or(0, |j| self.0[j].1 - self.0[j].0);
        self.0
            .get(i)
            .map_or(pos - extra, |&(next, _)| next.min(pos - extra))
    }

    pub fn display(&self, pos: usize) -> usize {
        let i = self.0.partition_point(|&(start, _)| start <= pos);
        i.checked_sub(1)
            .map_or(pos, |j| pos + self.0[j].1 - self.0[j].0)
    }
}

const SPACE: u16 = b' ' as u16;

fn indent(line: &[u16]) -> Option<usize> {
    let spaces = line.iter().take_while(|&&c| c == SPACE).count();
    let body = &line[spaces..];
    // Sentence spacing is common in licence prose. Preserve column separators.
    let ascii = |c: u16| u8::try_from(c).unwrap_or_default();
    let columns = body
        .windows(3)
        .any(|s| s[1..] == [SPACE, SPACE] && !matches!(ascii(s[0]), b'.' | b'!' | b'?'));
    if body.contains(&(b'\t' as u16)) || columns {
        return None;
    }
    let digits = body
        .iter()
        .take_while(|&&c| ascii(c).is_ascii_digit())
        .count();
    let marker = matches!(&body[digits..], [c, SPACE, ..] if digits > 0 && matches!(ascii(*c), b'.' | b')'))
        || matches!(body, [c, SPACE, ..] if matches!(ascii(*c), b'*' | b'+' | b'-') || *c == 0x2022);
    if marker {
        return Some(spaces + digits + 2);
    }
    // zlib and libpng indent ordinary list continuations by four or five
    // spaces. Keep ambiguous short indented lines and code preformatted.
    if body.iter().any(|&c| matches!(ascii(c), b'|' | b'{' | b'}'))
        || (spaces >= 4
            && (body.iter().any(|&c| matches!(ascii(c), b'=' | b'(' | b')'))
                || body.iter().filter(|&&c| c == SPACE).nth(2).is_none()))
    {
        None
    } else {
        Some(spaces)
    }
}

pub(super) fn reflow(
    source: &[u16],
    display: &mut Vec<u16>,
    fit: impl Fn(&[u16], usize) -> usize,
) -> Breaks {
    let mut breaks = Breaks::default();
    let mut offset = 0;
    let mut fenced = false;
    for line in source.split_inclusive(|&c| c == 10) {
        let body = line.strip_suffix(&[10]).unwrap_or(line);
        let body = body.strip_suffix(&[13]).unwrap_or(body);
        let trimmed = &body[body.iter().take_while(|&&c| c == SPACE).count()..];
        let fence =
            trimmed.starts_with(&[b'`' as u16; 3]) || trimmed.starts_with(&[b'~' as u16; 3]);
        if fence {
            fenced = !fenced;
        }
        let mut start = 0;
        if let Some(pad) = indent(body).filter(|_| !fence && !fenced) {
            while start < body.len() {
                let rest = &body[start..];
                let count = fit(rest, if start == 0 { 0 } else { pad });
                if count >= rest.len() || count == 0 {
                    break;
                }
                let mut cut = rest[..count]
                    .iter()
                    .rposition(|&c| c == SPACE)
                    .map_or(count, |i| i + 1);
                if start == 0 && cut <= pad {
                    cut = count;
                }
                if (0xd800..=0xdbff).contains(&rest[cut - 1]) {
                    cut -= 1;
                }
                if cut == 0 {
                    if rest.len() <= 2 {
                        break;
                    }
                    cut = 2;
                }
                display.extend_from_slice(&rest[..cut]);
                start += cut;
                display.extend([13, 10]);
                display.extend(std::iter::repeat_n(SPACE, pad));
                breaks.0.push((offset + start, display.len()));
            }
        }
        display.extend_from_slice(&line[start..]);
        offset += line.len();
    }
    breaks
}

pub(super) fn for_edit(
    hwnd: windows::Win32::Foundation::HWND,
    width: i32,
    source: &[u16],
    display: &mut Vec<u16>,
) -> Breaks {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{LPARAM, SIZE, WPARAM},
            Graphics::Gdi::{
                GetDC, GetTextExtentExPointW, GetTextExtentPoint32W, ReleaseDC, SelectObject, HFONT,
            },
            UI::WindowsAndMessaging::{SendMessageW, WM_GETFONT},
        },
    };
    // SAFETY: measure with the EDIT's live font on its UI thread. All input
    // lengths are bounded by the borrowed slices. Restore the DC before release.
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_invalid() {
            display.extend_from_slice(source);
            return Breaks::default();
        }
        let font = SendMessageW(hwnd, WM_GETFONT, WPARAM(0), LPARAM(0));
        let previous = SelectObject(dc, HFONT(font.0 as *mut _));
        let mut space = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &[SPACE], &mut space);
        let breaks = reflow(source, display, |line, pad| {
            let mut fit = 0;
            let mut size = SIZE::default();
            let available = width - space.cx * pad as i32 - 2;
            if available <= 0 {
                return 0;
            }
            // Bound the work even on very long unbroken lines.
            if GetTextExtentExPointW(
                dc,
                PCWSTR(line.as_ptr()),
                line.len().min(2048) as i32,
                available,
                Some(&mut fit),
                None,
                &mut size,
            )
            .as_bool()
            {
                fit.max(0) as usize
            } else {
                line.len()
            }
        });
        SelectObject(dc, previous);
        ReleaseDC(hwnd, dc);
        breaks
    }
}

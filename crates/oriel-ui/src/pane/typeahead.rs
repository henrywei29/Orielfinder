//! Inject clock and prefix comparison; never infer characters from virtual keys.
#[derive(Default)]
pub struct TypeAhead {
    buffer: String,
    last: Option<u64>,
}
impl TypeAhead {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn buffer(&self) -> &str {
        &self.buffer
    }
    pub fn input(&mut self, c: char, now: u64, equal: impl Fn(&[u16], &[u16]) -> bool) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_sub(last) >= 800)
        {
            self.clear();
        }
        if c.is_control() || (c == ' ' && self.buffer.is_empty()) {
            return false;
        }
        let one = self.buffer.chars().count() == 1;
        let units: Vec<_> = self.buffer.encode_utf16().collect();
        let mut temp = [0u16; 2];
        if !(one && equal(&units, c.encode_utf16(&mut temp))) {
            self.buffer.push(c);
        }
        self.last = Some(now);
        true
    }
    pub fn find<'a>(
        &self,
        view: &[u32],
        focus: Option<u32>,
        name: impl Fn(u32) -> &'a [u16],
        equal: impl Fn(&[u16], &[u16]) -> bool,
    ) -> Option<u32> {
        if view.is_empty() || self.buffer.is_empty() {
            return None;
        }
        let prefix: Vec<_> = self.buffer.encode_utf16().collect();
        // A single (or repeated) character advances past the focused row; an
        // extended buffer keeps the focused row when it still matches (Explorer).
        let advance = usize::from(self.buffer.chars().count() == 1);
        let start = focus
            .and_then(|id| view.iter().position(|&row| row == id))
            .map_or(0, |i| (i + advance) % view.len());
        (0..view.len())
            .map(|i| view[(start + i) % view.len()])
            .find(|&id| {
                name(id)
                    .get(..prefix.len())
                    .is_some_and(|head| equal(head, &prefix))
            })
    }
}
#[derive(Default)]
pub struct Utf16Input {
    high: Option<u16>,
}
impl Utf16Input {
    pub fn feed(&mut self, unit: u16) -> Option<char> {
        if (0xd800..=0xdbff).contains(&unit) {
            self.high = Some(unit);
            return None;
        }
        let high = self.high.take();
        if (0xdc00..=0xdfff).contains(&unit) {
            return high.and_then(|high| {
                char::from_u32(
                    0x10000 + ((u32::from(high) - 0xd800) << 10) + u32::from(unit) - 0xdc00,
                )
            });
        }
        char::from_u32(u32::from(unit))
    }
}

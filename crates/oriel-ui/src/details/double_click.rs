//! Native client messages are presses; this policy alone decides double-clicks.
#[derive(Clone, Copy)]
pub struct ClickConfig {
    pub time_ms: u32,
    pub width: i32,
    pub height: i32,
}
#[derive(Default)]
pub struct DoubleClick {
    last: Option<(u32, u32, [i32; 2])>,
}
impl DoubleClick {
    pub fn press(
        &mut self,
        row: Option<u32>,
        time: u32,
        point: [i32; 2],
        config: ClickConfig,
    ) -> bool {
        let Some(row) = row else {
            self.last = None;
            return false;
        };
        if let Some((old, stamp, p)) = self.last {
            if old == row
                && time.wrapping_sub(stamp) <= config.time_ms
                && point[0].abs_diff(p[0]) <= config.width.max(0) as u32 / 2
                && point[1].abs_diff(p[1]) <= config.height.max(0) as u32 / 2
            {
                self.last = None;
                return true;
            }
        }
        self.last = Some((row, time, point));
        false
    }
}

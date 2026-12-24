//! Physical-pixel geometry shared by painting and borrow-free NC hit testing.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}
pub struct CaptionGeometry {
    pub caption: Rect,
    pub buttons: [Rect; 3],
    pub width: i32,
    pub height: i32,
    pub border: i32,
    pub corner: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Outside,
    Client,
    Caption,
    Minimize,
    Maximize,
    Close,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}
pub fn caption_geometry(width: i32, height: i32, dpi: u32, left_px: i32) -> CaptionGeometry {
    caption_geometry_with(width, height, dpi, left_px, false)
}
pub fn caption_geometry_with(
    width: i32,
    height: i32,
    dpi: u32,
    left_px: i32,
    fullscreen: bool,
) -> CaptionGeometry {
    let width = width.max(0);
    let height = height.max(0);
    let scale =
        |dip: i64| ((dip * i64::from(dpi.max(96)) + 48) / 96).min(i64::from(i32::MAX)) as i32;
    let title = scale(40).min(height);
    let button = scale(46).min(width / 3);
    let buttons = if fullscreen {
        [Rect::new(width, 0, width, 0); 3]
    } else {
        std::array::from_fn(|i| {
            let right = width - (2 - i as i32) * button;
            Rect::new(right - button, 0, right, title)
        })
    };
    CaptionGeometry {
        caption: Rect::new(left_px.clamp(0, width), 0, width, title),
        buttons,
        width,
        height,
        border: if fullscreen { 0 } else { scale(5) },
        corner: if fullscreen { 0 } else { scale(8) },
    }
}
pub fn hit_test(g: &CaptionGeometry, x: i32, y: i32, maximized: bool, client: &[Rect]) -> Hit {
    if !Rect::new(0, 0, g.width, g.height).contains(x, y) {
        return Hit::Outside;
    }
    let button = g.buttons.iter().position(|r| r.contains(x, y));
    if !maximized {
        if y < g.border {
            if x < g.corner {
                return Hit::TopLeft;
            }
            if x >= g.width - g.corner {
                return Hit::TopRight;
            }
            if button.is_none() {
                return Hit::Top;
            }
        }
        if y >= g.height - g.border {
            if x < g.corner {
                return Hit::BottomLeft;
            }
            if x >= g.width - g.corner {
                return Hit::BottomRight;
            }
            return Hit::Bottom;
        }
        // Caption buttons own their full width, as in the M0 hit-test recipe.
        if button.is_none() {
            if x < g.border {
                return Hit::Left;
            }
            if x >= g.width - g.border {
                return Hit::Right;
            }
        }
    }
    if let Some(i) = button {
        return [Hit::Minimize, Hit::Maximize, Hit::Close][i];
    }
    if g.caption.contains(x, y) {
        if client.iter().any(|r| r.contains(x, y)) {
            Hit::Client
        } else {
            Hit::Caption
        }
    } else {
        Hit::Client
    }
}

//! Native app popup menus (M4.5, prd decision 9): a `context_menu` model becomes an
//! HMENU (access keys, submenus, radio checks, 16 px Segoe Fluent glyph bitmaps per
//! DPI in 32-bpp premultiplied DIBs, cached; ShellNew items with the extension's
//! system icon) tracked with `TrackPopupMenuEx(TPM_RETURNCMD)` on the UI thread
//! **outside** the App borrow. `WM_ENTERIDLE` (first one) = menu visible (perf
//! `context_menu_app`); `WM_INITMENUPOPUP` of the 新建 submenu starts a background
//! ShellNew rescan; ShellNew results that arrive while the menu is open replace the
//! "正在加载…" item.
use super::*;
use crate::pane::{
    context_menu::{self as cm, Check, Cmd, Node, SubKind},
    menus::Popup,
};
use oriel_shell::IconBitmap;
use std::{collections::HashMap, time::Instant};

const MSGF_MENU: usize = 2;
#[cfg(not(feature = "release"))]
pub(super) const TIMER_TEST_PICK: usize = 57;

struct Active {
    commands: Vec<Cmd>,
    labels: Vec<String>,
    new_menu: Option<HMENU>,
    /// The 新建 submenu still shows "正在加载…".
    new_loading: bool,
    lang: oriel_core::language::Lang,
    started: Instant,
    shown: Option<Duration>,
    connect: bool,
    #[cfg(not(feature = "release"))]
    pick: Option<String>,
    #[cfg(not(feature = "release"))]
    test_connect: Option<(bool, u32)>,
    picked: Option<Cmd>,
}
thread_local! {
    static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
    /// Glyph / icon bitmaps by (key, px, ink RGB), including dark-menu glyphs.
    static BITMAPS: RefCell<HashMap<(String, i32, u32), HBITMAP>> = RefCell::new(HashMap::new());
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A top-down 32-bpp DIB section and its pixels.
fn dib(px: i32) -> Option<(HBITMAP, *mut u8)> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: px,
            biHeight: -px,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: screen-compatible DIB without a section handle; `bits` receives the
    // pixel pointer owned by the bitmap.
    let bitmap =
        unsafe { CreateDIBSection(HDC::default(), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .ok()?;
    if bits.is_null() {
        // SAFETY: the bitmap was just created and is not selected anywhere.
        unsafe {
            let _ = DeleteObject(bitmap);
        }
        return None;
    }
    Some((bitmap, bits.cast()))
}

/// The glyph in the menu text colour, antialiased coverage → premultiplied alpha.
fn glyph_bitmap(glyph: u16, px: i32) -> Option<HBITMAP> {
    let p = crate::theme::palette();
    let ink = if p.is_dark && !p.is_high_contrast && oriel_shell::dark_mode::is_active() {
        p.on_accent.rgb
    } else {
        // SAFETY: read-only system menu text colour, converted from COLORREF.
        crate::theme::colorref_to_rgb(unsafe { GetSysColor(COLOR_MENUTEXT) })
    };
    let key = (format!("g{glyph:04x}"), px, ink);
    if let Some(b) = BITMAPS.with(|m| m.borrow().get(&key).copied()) {
        return Some(b);
    }
    let (bitmap, bits) = dib(px)?;
    let len = (px * px * 4) as usize;
    // SAFETY: GDI drawing into our own memory DC / DIB; every object selected is
    // restored and deleted; `bits` is the DIB's own px*px*4 buffer.
    unsafe {
        let dc = CreateCompatibleDC(HDC::default());
        let old = SelectObject(dc, bitmap);
        std::ptr::write_bytes(bits, 0, len);
        let mut font = HFONT::default();
        for face in [w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")] {
            font = CreateFontW(
                -px,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                ANTIALIASED_QUALITY.0 as u32,
                DEFAULT_PITCH.0 as u32,
                face,
            );
            let previous = SelectObject(dc, font);
            let mut name = [0u16; 64];
            let n = GetTextFaceW(dc, Some(&mut name)) as usize;
            let wanted: Vec<u16> = face.as_wide().to_vec();
            if name.get(..n.saturating_sub(1)) == Some(wanted.as_slice()) || n == 0 {
                break;
            }
            SelectObject(dc, previous);
            let _ = DeleteObject(font);
            font = HFONT::default();
        }
        if font.is_invalid() {
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap);
            return None;
        }
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(crate::theme::viewer::WHITE));
        let mut text = [glyph];
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: px,
            bottom: px,
        };
        DrawTextW(
            dc,
            &mut text,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = GdiFlush();
        // White-on-black coverage → the menu text colour with that alpha (premultiplied).
        let (r, g, b) = ((ink >> 16) & 255, (ink >> 8) & 255, ink & 255);
        let pixels = std::slice::from_raw_parts_mut(bits, len);
        for p in pixels.as_chunks_mut::<4>().0 {
            let a = u32::from(p[0].max(p[1]).max(p[2]));
            p[0] = (b * a / 255) as u8;
            p[1] = (g * a / 255) as u8;
            p[2] = (r * a / 255) as u8;
            p[3] = a as u8;
        }
        let font_obj = SelectObject(dc, old);
        let _ = font_obj;
        let _ = DeleteObject(font);
        let _ = DeleteDC(dc);
    }
    BITMAPS.with(|m| m.borrow_mut().insert(key, bitmap));
    Some(bitmap)
}

/// A ShellNew icon (premultiplied BGRA from the scan, scaled to `px` by sampling).
fn icon_bitmap(ext: &str, icon: &IconBitmap, px: i32) -> Option<HBITMAP> {
    let key = (format!("e{}", ext.to_lowercase()), px, 0);
    if let Some(b) = BITMAPS.with(|m| m.borrow().get(&key).copied()) {
        return Some(b);
    }
    let (bitmap, bits) = dib(px)?;
    let (w, h, stride) = (
        icon.width as usize,
        icon.height as usize,
        icon.stride as usize,
    );
    if w == 0 || h == 0 || icon.pixels.len() < stride * h {
        return None;
    }
    let n = px as usize;
    // SAFETY: the DIB's own n*n*4 buffer, written before the bitmap is used.
    let out = unsafe { std::slice::from_raw_parts_mut(bits, n * n * 4) };
    for y in 0..n {
        for x in 0..n {
            let (sx, sy) = (x * w / n, y * h / n);
            let s = sy * stride + sx * 4;
            out[(y * n + x) * 4..(y * n + x) * 4 + 4].copy_from_slice(&icon.pixels[s..s + 4]);
        }
    }
    BITMAPS.with(|m| m.borrow_mut().insert(key, bitmap));
    Some(bitmap)
}

fn tag_bitmap(color: oriel_core::tags::FolderTagColor, px: i32) -> Option<HBITMAP> {
    let key = (
        format!("tag-{}", color.as_str()),
        px,
        crate::theme::badges::tag(color),
    );
    if let Some(b) = BITMAPS.with(|m| m.borrow().get(&key).copied()) {
        return Some(b);
    }
    let (bitmap, bits) = dib(px)?;
    let n = px as usize;
    // SAFETY: dib allocated a writable top-down 32-bit surface of px * px pixels.
    let pixels = unsafe { std::slice::from_raw_parts_mut(bits, n * n * 4) };
    let [b, g, r, _] = crate::theme::badges::tag(color).to_le_bytes();
    for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % n) as f32 + 0.5 - px as f32 * 0.5;
        let y = (i / n) as f32 + 0.5 - px as f32 * 0.5;
        let a = (px as f32 * 0.36 + 0.5 - x.hypot(y)).clamp(0., 1.);
        pixel.copy_from_slice(&[
            (b as f32 * a) as u8,
            (g as f32 * a) as u8,
            (r as f32 * a) as u8,
            (255. * a) as u8,
        ]);
    }
    BITMAPS.with(|m| m.borrow_mut().insert(key, bitmap));
    Some(bitmap)
}

struct Builder<'a> {
    commands: Vec<Cmd>,
    labels: Vec<String>,
    new_menu: Option<HMENU>,
    new_loading: bool,
    lang: oriel_core::language::Lang,
    px: i32,
    icons: &'a [(String, IconBitmap)],
}
impl Builder<'_> {
    fn icon(&self, glyph: Option<u16>, ext: Option<&str>) -> HBITMAP {
        if let Some(ext) = ext {
            if let Some((_, icon)) = self.icons.iter().find(|(e, _)| e.eq_ignore_ascii_case(ext)) {
                if let Some(b) = icon_bitmap(ext, icon, self.px) {
                    return b;
                }
            }
        }
        glyph
            .and_then(|g| glyph_bitmap(g, self.px))
            .unwrap_or_default()
    }
    fn append(&mut self, menu: HMENU, node: &Node, access_key: Option<char>) {
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            ..Default::default()
        };
        // Each arm's text must live until InsertMenuItemW copies it.
        let mut text: Vec<u16>;
        match node {
            Node::Separator => {
                info.fMask = MIIM_FTYPE;
                info.fType = MFT_SEPARATOR;
            }
            Node::Loading(label) => {
                text = wide(&cm::menu_text(label, access_key, None, self.lang));
                info.fMask = MIIM_STRING | MIIM_STATE | MIIM_ID;
                info.fState = MFS_DISABLED;
                info.wID = 0;
                info.dwTypeData = PWSTR(text.as_mut_ptr());
            }
            Node::Item {
                cmd,
                label,
                key: _,
                shortcut,
                glyph,
                icon,
                enabled,
                check,
            } => {
                self.commands.push(cmd.clone());
                // Dev picks match the label, or `newfile:.ext` for ShellNew items.
                self.labels.push(match icon {
                    Some(ext) => format!("{label}|newfile:{ext}"),
                    None => label.clone(),
                });
                let binding = shortcut.and_then(|id| super::hub::bindings().first_text(id));
                text = wide(&cm::menu_text(
                    label,
                    access_key,
                    binding.as_deref(),
                    self.lang,
                ));
                let bitmap = match cmd {
                    Cmd::ColorTag(c) if *c != oriel_core::tags::FolderTagColor::None => {
                        tag_bitmap(*c, self.px).unwrap_or_default()
                    }
                    _ => self.icon(*glyph, icon.as_deref()),
                };
                info.fMask = MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_FTYPE;
                info.fType = if *check == Check::Radio {
                    MFT_RADIOCHECK
                } else {
                    MFT_STRING
                };
                info.fState = MENU_ITEM_STATE(
                    if *enabled { 0 } else { MFS_DISABLED.0 }
                        | if *check == Check::Radio {
                            MFS_CHECKED.0
                        } else {
                            0
                        },
                );
                info.wID = self.commands.len() as u32;
                info.dwTypeData = PWSTR(text.as_mut_ptr());
                if !bitmap.is_invalid() && *check == Check::None {
                    info.fMask |= MIIM_BITMAP;
                    info.hbmpItem = bitmap;
                }
            }
            Node::Sub {
                kind,
                label,
                key: _,
                glyph,
                children,
            } => {
                let sub = self.build(children);
                if *kind == SubKind::New && !children.is_empty() {
                    self.new_menu = Some(sub);
                    self.new_loading = children.iter().any(|c| matches!(c, Node::Loading(_)));
                }
                text = wide(&cm::menu_text(label, access_key, None, self.lang));
                info.fMask = MIIM_STRING | MIIM_SUBMENU;
                if children.is_empty() {
                    info.fMask |= MIIM_STATE;
                    info.fState = MFS_DISABLED;
                }
                info.hSubMenu = sub;
                info.dwTypeData = PWSTR(text.as_mut_ptr());
                let bitmap = self.icon(*glyph, None);
                if !bitmap.is_invalid() {
                    info.fMask |= MIIM_BITMAP;
                    info.hbmpItem = bitmap;
                }
            }
        }
        // SAFETY: live menu; the item text is copied by the call.
        unsafe {
            let count = GetMenuItemCount(menu).max(0) as u32;
            let _ = InsertMenuItemW(menu, count, true, &info);
        }
    }
    fn build(&mut self, nodes: &[Node]) -> HMENU {
        // SAFETY: a plain popup menu; destroyed with its root after tracking.
        let menu = unsafe { CreatePopupMenu() }.unwrap_or_default();
        if !menu.is_invalid() {
            for (node, key) in nodes.iter().zip(cm::menu_keys(nodes)) {
                self.append(menu, node, key);
            }
        }
        menu
    }
}

fn menu_px(hwnd: HWND) -> i32 {
    // SAFETY: DPI query of our own window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    (16 * dpi as i32 + 48) / 96
}

fn has_connect(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Item { cmd, .. } => *cmd == Cmd::ConnectServer,
        Node::Sub { children, .. } => has_connect(children),
        _ => false,
    })
}

pub(super) fn preparing_connect() -> bool {
    ACTIVE.with(|a| {
        a.borrow()
            .as_ref()
            .is_some_and(|a| a.connect && a.shown.is_some())
    })
}

/// Shows the app menu and returns the chosen command (None = closed) and when it
/// became visible (since the trigger). Must run outside the App borrow.
pub(super) fn track(
    hwnd: HWND,
    popup: &Popup,
    started: Instant,
) -> (Option<Cmd>, Option<Duration>) {
    track_with(hwnd, popup, started, |root, point| {
        // SAFETY: our window owns the menu loop; no App borrow is held while it pumps.
        unsafe {
            TrackPopupMenuEx(
                root,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_TOPALIGN).0,
                point[0],
                point[1],
                hwnd,
                None,
            )
        }
        .0 as usize
    })
}

pub(super) fn track_with(
    hwnd: HWND,
    popup: &Popup,
    started: Instant,
    run: impl FnOnce(HMENU, [i32; 2]) -> usize,
) -> (Option<Cmd>, Option<Duration>) {
    let p = crate::theme::palette();
    oriel_shell::dark_mode::apply_window(hwnd, p.is_dark && !p.is_high_contrast);
    let mut builder = Builder {
        commands: vec![],
        labels: vec![],
        new_menu: None,
        new_loading: false,
        lang: popup.lang,
        px: menu_px(hwnd),
        icons: &popup.icons,
    };
    let connect = has_connect(&popup.nodes);
    #[cfg(not(feature = "release"))]
    let test_connect = connect.then(|| remote::TEST_MENU.take()).flatten();
    let root = builder.build(&popup.nodes);
    if root.is_invalid() {
        if connect {
            stop_connect(hwnd, None);
        }
        return (None, None);
    }
    if builder.new_menu.is_none() && popup.nodes.iter().any(|n| matches!(n, Node::Loading(_))) {
        builder.new_menu = Some(root);
        builder.new_loading = true;
    }
    #[cfg(not(feature = "release"))]
    let pick = with_app(|a| a.win.services.menus.test_pick.take()).flatten();
    ACTIVE.with(|a| {
        *a.borrow_mut() = Some(Active {
            commands: builder.commands,
            labels: builder.labels,
            new_menu: builder.new_menu,
            new_loading: builder.new_loading,
            lang: popup.lang,
            started,
            shown: None,
            connect,
            #[cfg(not(feature = "release"))]
            pick,
            #[cfg(not(feature = "release"))]
            test_connect,
            picked: None,
        })
    });
    let id = run(root, platform::client_to_screen(hwnd, popup.point));
    let active = ACTIVE.with(|a| a.borrow_mut().take());
    // SAFETY: destroys the root and every submenu it holds; bitmaps stay cached.
    unsafe {
        let _ = DestroyMenu(root);
    }
    let cmd = active.as_ref().and_then(|a| {
        if id > 0 {
            a.commands.get(id - 1).cloned()
        } else {
            a.picked.clone()
        }
    });
    if connect {
        stop_connect(hwnd, cmd.as_ref());
    }
    (cmd, active.and_then(|a| a.shown))
}

fn stop_connect(hwnd: HWND, cmd: Option<&Cmd>) {
    platform::kill_timer(hwnd, remote::TIMER_CONNECT);
    #[cfg(not(feature = "release"))]
    platform::kill_timer(hwnd, TIMER_TEST_PICK);
    if cmd != Some(&Cmd::ConnectServer) {
        dialogs::discard_connect();
    }
}

/// Only the first `WM_ENTERIDLE` marks the menu visible and starts timers.
pub(super) fn idle(hwnd: HWND, wp: WPARAM) {
    if wp.0 != MSGF_MENU {
        return;
    }
    let end = ACTIVE.with(|a| {
        let mut a = a.borrow_mut();
        let Some(active) = a.as_mut() else {
            return false;
        };
        if active.shown.is_some() {
            return false;
        }
        active.shown = Some(active.started.elapsed());
        if active.connect {
            platform::set_timer(hwnd, remote::TIMER_CONNECT, 25);
        }
        #[cfg(not(feature = "release"))]
        if let Some((_, ms)) = active.test_connect {
            return platform::set_timer(hwnd, TIMER_TEST_PICK, ms) == 0;
        }
        #[cfg(not(feature = "release"))]
        if let Some(pick) = active.pick.take() {
            let want = pick.to_lowercase();
            let found = active
                .commands
                .iter()
                .zip(&active.labels)
                .find(|(c, l)| {
                    format!("{c:?}").to_lowercase() == want
                        || l.to_lowercase().split('|').any(|x| x == want)
                })
                .map(|(c, _)| c.clone());
            active.picked = found;
            return true;
        }
        false
    });
    if end {
        close();
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn test_pick_pending() -> bool {
    ACTIVE.with(|a| {
        a.borrow()
            .as_ref()
            .is_some_and(|a| a.test_connect.is_some())
    })
}

#[cfg(not(feature = "release"))]
pub(super) fn test_pick(hwnd: HWND) {
    platform::kill_timer(hwnd, TIMER_TEST_PICK);
    let end = ACTIVE.with(|a| {
        let mut a = a.borrow_mut();
        let Some(active) = a.as_mut() else {
            return false;
        };
        let Some((connect, _)) = active.test_connect.take() else {
            return false;
        };
        active.picked = connect.then_some(Cmd::ConnectServer);
        true
    });
    if end {
        close();
    }
}
/// `WM_INITMENUPOPUP`: true when it is the 新建 submenu (start a rescan).
pub(super) fn is_new_menu(wp: WPARAM) -> bool {
    ACTIVE.with(|a| {
        a.borrow()
            .as_ref()
            .and_then(|a| a.new_menu)
            .is_some_and(|m| m.0 as usize == wp.0)
    })
}
/// ShellNew entries arrived while the menu is open: replace "正在加载…".
pub(super) fn update_new(hwnd: HWND, entries: &[cm::NewEntry], icons: &[(String, IconBitmap)]) {
    let target = ACTIVE.with(|a| {
        let a = a.borrow();
        let a = a.as_ref()?;
        (a.new_loading)
            .then_some(a.new_menu)
            .flatten()
            .map(|m| (m, a.lang, a.commands.len()))
    });
    let Some((menu, lang, base)) = target else {
        return;
    };
    let nodes = cm::new_submenu_entries(entries);
    let mut builder = Builder {
        commands: vec![],
        labels: vec![],
        new_menu: None,
        new_loading: false,
        lang,
        px: menu_px(hwnd),
        icons,
    };
    // SAFETY: the open menu's own submenu on this thread; "正在加载…" is its last item.
    unsafe {
        let count = GetMenuItemCount(menu);
        if count > 0 {
            let _ = DeleteMenu(menu, (count - 1) as u32, MF_BYPOSITION);
        }
    }
    // Ids continue after the existing commands.
    builder.commands = vec![Cmd::Refresh; base];
    // Reserve F for the New Folder entry already present in this submenu.
    let keys = cm::access_keys(
        std::iter::once(("", Some('F'))).chain(nodes.iter().map(|node| match node {
            Node::Item { label, key, .. } => (label.as_str(), *key),
            _ => ("", None),
        })),
    );
    for (node, key) in nodes.iter().zip(keys.into_iter().skip(1)) {
        builder.append(menu, node, key);
    }
    ACTIVE.with(|a| {
        if let Some(a) = a.borrow_mut().as_mut() {
            a.commands.extend(builder.commands.drain(base..));
            a.labels.extend(builder.labels);
            a.new_loading = false;
        }
    });
}
/// Ends the open app menu (Dev hook; `EndMenu`, never input).
pub(super) fn close() {
    // SAFETY: ends this thread's active menu, if any.
    unsafe {
        let _ = EndMenu();
    }
}
pub(super) fn is_open() -> bool {
    ACTIVE.with(|a| a.borrow().is_some())
}

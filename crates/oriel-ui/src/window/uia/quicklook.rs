//! Included under Quick Look; only reads its existing in-memory preview state.
use super::*;
use crate::window::uia::{
    self,
    auxiliary::{self, Action as UiaAction, SurfaceState, WindowSnapshot},
    chrome::{ElementInfo, Surface},
};
use windows::Win32::UI::Accessibility::*;

pub(in crate::window) fn accessibility_access<R>(
    hwnd: HWND,
    f: impl FnOnce(&mut dyn SurfaceState) -> Result<R>,
) -> Result<R> {
    crate::window::APP.with(|slot| {
        let mut slot = slot
            .try_borrow_mut()
            .map_err(|_| Error::from_hresult(uia::BUSY))?;
        let w = slot
            .as_deref_mut()
            .and_then(|a| a.win.quick_look.as_deref_mut())
            .filter(|w| w.hwnd == hwnd && !w.closing)
            .ok_or_else(|| Error::from_hresult(uia::UNAVAILABLE))?;
        f(w)
    })
}
pub(in crate::window) fn accessibility_ready(hwnd: HWND) -> bool {
    crate::window::APP.with(|slot| {
        slot.try_borrow().ok().is_some_and(|a| {
            a.as_deref()
                .and_then(|a| a.win.quick_look.as_deref())
                .is_some_and(|w| w.hwnd == hwnd && !w.closing && w.theme_painted_generation != 0)
        })
    })
}
fn button_id(button: paint::Button) -> u32 {
    match button {
        paint::Button::Reader(control) => pdf_control_id(control),
        paint::Button::Close => 1,
        paint::Button::Previous => 2,
        paint::Button::Next => 3,
        paint::Button::Action(a) => 10 + a as u32,
        paint::Button::RetryOffice => 30,
        paint::Button::Reveal => 31,
    }
}
fn pdf_controls() -> [(pdf::Control, oriel_core::catalogue::Key); 9] {
    use oriel_core::catalogue::Key as K;
    use pdf::Control::*;
    [
        (Thumbs, K::Uia_PageThumbnails),
        (Previous, K::Uia_PreviousPage),
        (Page, K::Uia_Page),
        (Next, K::Uia_NextPage),
        (Out, K::Uia_ZoomOut),
        (Percent, K::Uia_FitPage),
        (In, K::Uia_ZoomIn),
        (Fit, K::Uia_FitPage),
        (Actual, K::Uia_ActualSize),
    ]
}
pub(super) fn reader_key(control: pdf::Control) -> Option<oriel_core::catalogue::Key> {
    pdf_controls()
        .into_iter()
        .find(|(c, _)| *c == control && *c != pdf::Control::Page)
        .map(|(_, key)| key)
}
fn pdf_control_id(control: pdf::Control) -> u32 {
    if control == pdf::Control::Page {
        32
    } else {
        100 + control as u32
    }
}
fn pdf_pages(
    epoch: u32,
    generation: u64,
    strings: &crate::strings::Strings,
    total: usize,
    rects: impl IntoIterator<Item = (usize, [f32; 4])>,
) -> Vec<ElementInfo> {
    rects
        .into_iter()
        .map(|(page, rect)| {
            ElementInfo::new(
                Surface::QuickLook,
                4 + page as u32,
                0,
                UIA_ImageControlTypeId,
                strings.fmt(oriel_core::catalogue::Key::Uia_Page, &[&(page + 1), &total]),
                rect,
            )
            .parent(Surface::QuickLook, 3, 0)
            .scoped(PaneId(epoch), generation)
        })
        .collect()
}
impl SurfaceState for Window {
    fn accessibility_page(&self) -> u32 {
        self.no
    }
    fn accessibility_snapshot(&self, epoch: u32) -> WindowSnapshot {
        use oriel_core::catalogue::Key as K;
        let size = self.size();
        let make = |i, sub, ty, name: String, rect| {
            ElementInfo::new(Surface::QuickLook, i, sub, ty, name, rect)
                .scoped(PaneId(epoch), self.generation)
        };
        let content = self.content();
        let mut elements = vec![make(
            1,
            0,
            UIA_ToolBarControlTypeId,
            self.strings.t(K::Uia_CommandBar).into(),
            self.toolbar_rect(),
        )];
        let ty = match self.state.result.as_ref().map(|r| &r.payload) {
            Some(Payload::Image(_)) => UIA_ImageControlTypeId,
            Some(Payload::Neutral | Payload::Blank) => UIA_TextControlTypeId,
            Some(Payload::Media(_)) => UIA_GroupControlTypeId,
            Some(
                Payload::Text(_)
                | Payload::Markdown(_)
                | Payload::Csv(..)
                | Payload::Archive(_)
                | Payload::Hex(_)
                | Payload::Font(_),
            ) => UIA_DocumentControlTypeId,
            _ if self.state.pdf.is_some() => UIA_DocumentControlTypeId,
            _ => UIA_GroupControlTypeId,
        };
        let mut body = make(3, 0, ty, self.name().into_owned(), content);
        if let Some(result) = &self.state.result {
            body.help = result.values.join("\n");
            if let Payload::Image(image) = &result.payload {
                body.help = self.strings.fmt(
                    K::Uia_ImageDimensions,
                    &[&image.original[0], &image.original[1]],
                );
            }
            if matches!(result.payload, Payload::Neutral | Payload::Blank) {
                body.name = self.strings.preview_type(result.kind()).into();
            }
        } else {
            body.name = self.strings.preview_empty().into();
        }
        if let Some(status) = self.state.office {
            let notice = match status {
                office::Status::Preparing(stage) => self.strings.office_progress(stage),
                office::Status::Failed(format, reason) => {
                    self.strings.office_failure(reason.text(format)).into()
                }
            };
            elements.push(make(0, 1, UIA_TextControlTypeId, notice, content));
        }
        elements.push(body);
        if let Some(player) = &self.state.player {
            if let Some((rect, playing)) = player.accessibility_control(content) {
                let mut e = make(
                    2,
                    33,
                    UIA_ButtonControlTypeId,
                    self.strings
                        .t(if playing {
                            K::Progress_Pause
                        } else {
                            K::Uia_Play
                        })
                        .into(),
                    rect,
                )
                .parent(Surface::QuickLook, 3, 0);
                e.invoke = true;
                e.toggle = Some(playing);
                elements.push(e);
            }
            if let Some((rect, percent)) = player.accessibility_position(content) {
                let mut e = make(
                    2,
                    34,
                    UIA_SliderControlTypeId,
                    self.strings.t(K::Uia_PlaybackPosition).into(),
                    rect,
                )
                .parent(Surface::QuickLook, 3, 0);
                e.range = Some(percent);
                elements.push(e);
            }
        }
        if let Some(reader) = &self.state.pdf {
            #[cfg(not(feature = "release"))]
            record(
                &self.diag,
                "uia_quicklook_snapshot",
                &[
                    ("generation", &self.generation.to_string()),
                    ("pages", &reader.pages().to_string()),
                    ("visible_pages", &reader.page_rects().len().to_string()),
                    (
                        "page_control",
                        &self
                            .dock()
                            .and_then(|d| d.rect_of(pdf::Control::Page))
                            .is_some()
                            .to_string(),
                    ),
                    ("error", &reader.accessibility_diagnostic()),
                ],
            );
            if let Some(error) = reader.accessibility_error(self.strings) {
                elements.push(
                    make(0, 2, UIA_TextControlTypeId, error.into(), content).parent(
                        Surface::QuickLook,
                        3,
                        0,
                    ),
                );
            }
            elements.extend(pdf_pages(
                epoch,
                self.generation,
                self.strings,
                reader.pages(),
                reader.page_rects(),
            ));
        }
        // UIA hit testing walks the snapshot backwards. The arrows and card
        // actions are now inside the preview, so place them above its content.
        for button in self.buttons() {
            if button == paint::Button::Close
                || matches!(button, paint::Button::Previous | paint::Button::Next)
                    && !self.selection.siblings.show_buttons()
            {
                continue;
            }
            let name = match button {
                paint::Button::Action(a) => a.tip(self.strings),
                paint::Button::Previous => {
                    self.strings.t(oriel_core::catalogue::Key::Uia_PreviousItem)
                }
                paint::Button::Next => self.strings.t(oriel_core::catalogue::Key::Uia_NextItem),
                paint::Button::RetryOffice => self.strings.retry,
                paint::Button::Reveal => self.strings.ink_reveal(),
                paint::Button::Close | paint::Button::Reader(_) => unreachable!(),
            };
            let mut e = make(
                2,
                button_id(button),
                UIA_ButtonControlTypeId,
                name.into(),
                self.button_rect(button),
            )
            .parent(Surface::QuickLook, 1, 0);
            e.invoke = true;
            e.enabled = self.enabled(button);
            let vk = match button {
                paint::Button::Previous => Some(37),
                paint::Button::Next => Some(39),
                paint::Button::Action(actions::Act::Rotate) => Some(82),
                _ => None,
            };
            if let Some(vk) = vk {
                e.accel = crate::command::KeyChord {
                    vk,
                    ctrl: false,
                    alt: false,
                    shift: false,
                }
                .to_string();
            }
            elements.push(e);
        }
        if let Some(dock) = self.dock() {
            for (control, key) in pdf_controls() {
                let Some(rect) = dock.rect_of(control) else {
                    continue;
                };
                let mut e = make(
                    2,
                    pdf_control_id(control),
                    UIA_ButtonControlTypeId,
                    self.strings.t(key).into(),
                    rect,
                )
                .parent(Surface::QuickLook, 1, 0);
                if let Some(reader) = &self.state.pdf {
                    if control == pdf::Control::Page {
                        e.name = self
                            .strings
                            .fmt(key, &[&(reader.page() + 1), &reader.pages()]);
                        e.value = Some((reader.page() + 1).to_string());
                    }
                    if control == pdf::Control::Thumbs {
                        e.toggle = Some(reader.thumbs_open());
                    }
                }
                e.invoke = true;
                elements.push(e);
                if let (pdf::Control::Out, Some(rect)) = (control, dock.slider) {
                    let mut slider = make(
                        2,
                        35,
                        UIA_SliderControlTypeId,
                        oriel_preview::pdf::percent(dock.zoom),
                        rect,
                    )
                    .parent(Surface::QuickLook, 1, 0);
                    slider.range = Some(f64::from(dock.zoom * 100.));
                    slider.range_read_only = false;
                    slider.range_min = 0.1;
                    slider.range_small = 0.1;
                    slider.range_large = 10.;
                    slider.range_max = f64::from(dock.max_zoom() * 100.);
                    elements.push(slider);
                }
            }
        }
        WindowSnapshot {
            name: self.name().into_owned(),
            rect: [0., 0., size[0], size[1]],
            elements,
        }
    }
    fn accessibility_action(&mut self, _: u32, _: u32, _: UiaAction) -> Result<()> {
        Err(windows::Win32::Foundation::E_INVALIDARG.into())
    }
}
pub(in crate::window) fn accessibility_action(
    hwnd: HWND,
    index: u32,
    sub: u32,
    action: UiaAction,
) -> Result<()> {
    if let (2, 35, UiaAction::Range(percent)) = (index, sub, &action) {
        let applied = native::window(hwnd, |w| {
            let max = w.dock().filter(|d| d.slider.is_some())?.max_zoom();
            if !(0.1..=f64::from(max * 100.)).contains(percent) {
                return None;
            }
            w.set_reader_zoom(*percent as f32 / 100.);
            Some(())
        })
        .flatten();
        applied.ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG))?;
        auxiliary::changed(hwnd);
        return Ok(());
    }
    if !matches!(action, UiaAction::Invoke | UiaAction::Select) {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    if index != 2 {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    if sub == 33 {
        native::window(hwnd, |w| {
            let playing = w
                .state
                .player
                .as_ref()
                .and_then(|p| p.accessibility_control(w.content()))
                .is_some_and(|(_, playing)| playing);
            w.media_action(if playing { Action::Pause } else { Action::Play });
        });
    } else if sub == 32 {
        let point = native::window(hwnd, |w| {
            w.dock()
                .and_then(|d| d.rect_of(pdf::Control::Page))
                .map(|r| [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5])
        })
        .flatten()
        .ok_or_else(|| Error::from_hresult(uia::UNAVAILABLE))?;
        pdf_reader::try_start_edit(hwnd, point);
    } else if let Some(control) = pdf_controls()
        .into_iter()
        .map(|(c, _)| c)
        .find(|c| pdf_control_id(*c) == sub)
    {
        native::window(hwnd, |w| {
            if w.dock().is_some_and(|d| d.rect_of(control).is_some()) {
                w.reader_control(control);
            }
        });
    } else {
        let button = native::window(hwnd, |w| {
            w.buttons()
                .into_iter()
                .find(|b| button_id(*b) == sub && w.enabled(*b))
        })
        .flatten()
        .ok_or_else(|| Error::from_hresult(uia::UNAVAILABLE))?;
        match button {
            paint::Button::Previous | paint::Button::Next => {
                with_app(|a| {
                    a.quick_look_command(if button == paint::Button::Previous {
                        Key::Left
                    } else {
                        Key::Right
                    })
                });
            }
            paint::Button::Action(act) => {
                with_app(|a| a.quick_look_act(act));
            }
            paint::Button::RetryOffice => {
                with_app(App::reload_quick_look);
            }
            paint::Button::Reveal => {
                with_app(App::quick_look_reveal_export);
            }
            paint::Button::Reader(_) => unreachable!(),
            paint::Button::Close => close(),
        }
    }
    auxiliary::changed(hwnd);
    Ok(())
}

#[cfg(test)]
mod uia_tests {
    use super::*;
    #[test]
    fn uia_pdf_snapshot_rejects_parent_cache_path_and_accepts_canonical_profile() {
        let dir = oriel_core::test_root::TestDir::new("m915-codex", "pdf-profile");
        // Keep an explicit ParentDir for the rejection case after moving the fixture.
        let root = dir.path().join("..").join(dir.path().file_name().unwrap());
        let source = root.join("source.pdf");
        std::fs::write(&source, b"%PDF-1.4\n").unwrap();
        let cache = |root: &std::path::Path| {
            oriel_core::identity::CURRENT.preview_cache_root(root, None, true)
        };
        let Err(oriel_shell::pdf::snapshot::SnapshotError::Io(error)) =
            oriel_shell::pdf::snapshot::Snapshot::create(&cache(&root), &source)
        else {
            panic!("the unnormalized desktop fixture must reproduce the cache refusal");
        };
        assert!(error.to_string().contains("invalid cache path"));
        let profile = root.canonicalize().unwrap();
        let snapshot = oriel_shell::pdf::snapshot::Snapshot::create(&cache(&profile), &source)
            .expect("canonical profile must allow the production snapshot path");
        assert_eq!(snapshot.len(), 9);
    }
    #[test]
    fn uia_quicklook_pdf_realized_pages_and_drawn_controls_have_names_and_actions() {
        let strings = &crate::strings::EN;
        assert!(pdf_pages(1, 1, strings, 2, []).is_empty());
        let pages = pdf_pages(
            1,
            1,
            strings,
            2,
            [(0, [10., 20., 210., 220.]), (1, [10., 230., 210., 430.])],
        );
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].control_type, UIA_ImageControlTypeId.0);
        assert_eq!(pages[0].name, "Page 1 of 2");
        assert_eq!(pages[1].name, "Page 2 of 2");
        let mut ids = std::collections::HashSet::new();
        for (control, key) in pdf_controls() {
            assert!(ids.insert(pdf_control_id(control)));
            assert!(!strings.t(key).is_empty());
            assert!(pdf_control_id(control) == 32 || pdf_control_id(control) >= 100);
        }
        assert_eq!(ids.len(), 9);
    }
}

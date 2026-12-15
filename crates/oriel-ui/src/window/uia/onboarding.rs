//! Included as a child of onboarding: projection may inspect its own holder,
//! while COM, dispatch and event ownership remain in the existing UIA module.
use super::*;
use crate::window::uia::{
    self,
    auxiliary::{Action as UiaAction, SurfaceState, WindowSnapshot},
    chrome::{ElementInfo, Surface},
};
use windows::Win32::UI::Accessibility::*;

pub(in crate::window) fn accessibility_access<R>(
    hwnd: HWND,
    f: impl FnOnce(&mut dyn SurfaceState) -> Result<R>,
) -> Result<R> {
    STATE.with(|slot| {
        let mut slot = slot
            .try_borrow_mut()
            .map_err(|_| Error::from_hresult(uia::BUSY))?;
        let s = slot
            .as_mut()
            .filter(|s| s.hwnd == hwnd && !s.closing)
            .ok_or_else(|| Error::from_hresult(uia::UNAVAILABLE))?;
        f(s)
    })
}
pub(in crate::window) fn accessibility_busy() -> bool {
    STATE.with(|s| s.try_borrow_mut().is_err())
}
pub(in crate::window) fn accessibility_ready(hwnd: HWND) -> bool {
    STATE.with(|s| {
        s.try_borrow().ok().is_some_and(|s| {
            s.as_ref()
                .is_some_and(|s| s.hwnd == hwnd && s.painted && !s.closing)
        })
    })
}
fn target(index: u32) -> Option<Target> {
    match index {
        10..=15 => Some(Target::Dot((index - 10) as usize)),
        20 => Some(Target::Next),
        21 => Some(Target::Done),
        22 => Some(Target::LegacyImport),
        30..=32 => Some(Target::Theme((index - 30) as usize)),
        40 => Some(Target::DefaultFM),
        _ => None,
    }
}
fn index(target: Target) -> u32 {
    match target {
        Target::Dot(i) => 10 + i as u32,
        Target::Next => 20,
        Target::Done => 21,
        Target::LegacyImport => 22,
        Target::Theme(i) => 30 + i as u32,
        Target::DefaultFM => 40,
    }
}
impl SurfaceState for State {
    fn accessibility_page(&self) -> u32 {
        self.nav.page as u32
    }
    fn accessibility_snapshot(&self, epoch: u32) -> WindowSnapshot {
        use oriel_core::catalogue::Key as K;
        let strings = language::strings();
        let make = |i, ty, name: String, rect| {
            ElementInfo::new(Surface::Onboarding, i, 0, ty, name, rect)
                .scoped(crate::workspace::PaneId(epoch), 0)
        };
        let title = strings.t(pages::TITLES[self.nav.page]);
        let mut pane = make(
            1,
            UIA_PaneControlTypeId,
            title.into(),
            [0., 0., self.width, self.height],
        );
        let body = [
            Some(K::Onboarding_WelcomeSubtitle),
            Some(K::Onboarding_MillerBody),
            Some(K::Onboarding_TabsBody),
            Some(K::Onboarding_ShelfBody),
            Some(K::Onboarding_ThemeBody),
            None,
        ][self.nav.page];
        pane.help = body.map(|k| strings.t(k)).unwrap_or_default().into();
        let mut dots = make(
            2,
            UIA_ListControlTypeId,
            strings.t(K::Settings_OnboardingTitle).into(),
            [0., self.viewport(), self.width, self.height],
        );
        dots.selection = true;
        dots.selection_required = true;
        let mut elements = vec![pane, dots];
        if self.nav.page == 4 {
            let mut group = make(
                3,
                UIA_GroupControlTypeId,
                title.into(),
                [0., 0., self.width, self.viewport()],
            )
            .parent(Surface::Onboarding, 1, 0);
            group.selection = true;
            group.selection_required = true;
            elements.push(group);
        }
        for w in self.widgets() {
            let id = index(w.target);
            let dot = matches!(w.target, Target::Dot(_));
            let theme = matches!(w.target, Target::Theme(_));
            let ty = if dot {
                UIA_ListItemControlTypeId
            } else if theme {
                UIA_RadioButtonControlTypeId
            } else if w.target == Target::DefaultFM {
                UIA_CheckBoxControlTypeId
            } else {
                UIA_ButtonControlTypeId
            };
            let name = w.control.data().name;
            let in_bar = self.bar.widgets.iter().any(|b| b.target == w.target);
            let mut rect = w.rect;
            let shift = if in_bar {
                self.bar.origin
            } else {
                self.pages[self.nav.page].origin - self.scroll[self.nav.page]
            };
            rect[1] += shift;
            rect[3] += shift;
            rect[1] = rect[1].max(0.);
            rect[3] = rect[3].min(if in_bar { self.height } else { self.viewport() });
            if rect[3] <= rect[1] {
                rect = [0.; 4];
            }
            let mut e = make(id, ty, name, rect).parent(
                Surface::Onboarding,
                if dot {
                    2
                } else if theme {
                    3
                } else {
                    1
                },
                0,
            );
            e.enabled = w.control.enabled;
            e.focusable = e.enabled;
            e.focused = self.focus == Some(w.target);
            e.invoke = true;
            e.help = if w.target == Target::LegacyImport {
                strings.t(K::Onboarding_LegacyHint).into()
            } else {
                w.control.tooltip_text().into()
            };
            if let Target::Dot(page) = w.target {
                e.selected = Some(self.nav.page == page);
            }
            if let Target::Theme(i) = w.target {
                e.selected = Some(
                    self.settings.string_value("Theme").unwrap_or("system")
                        == ["system", "light", "dark"][i],
                );
            }
            if w.target == Target::DefaultFM {
                e.toggle = Some(self.default_fm);
            }
            elements.push(e);
        }
        WindowSnapshot {
            name: strings.t(K::Settings_OnboardingTitle).into(),
            rect: [0., 0., self.width, self.height],
            elements,
        }
    }
    fn accessibility_action(&mut self, index: u32, _: u32, action: UiaAction) -> Result<()> {
        let target = target(index)
            .ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG))?;
        self.keyboard = true;
        self.focus = Some(target);
        self.dirty = true;
        if !matches!(action, UiaAction::Focus) && !self.activate(target) {
            return Err(uia::UNAVAILABLE.into());
        }
        invalidate(self.hwnd);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_onboarding_widget_identity_round_trips_all_existing_targets() {
        for t in (0..PAGES)
            .map(Target::Dot)
            .chain((0..3).map(Target::Theme))
            .chain([
                Target::Next,
                Target::Done,
                Target::LegacyImport,
                Target::DefaultFM,
            ])
        {
            assert_eq!(target(index(t)), Some(t));
        }
        assert_eq!(target(999), None);
    }
}

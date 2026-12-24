//! UI-thread projection of the control library; no COM, HWND calls or I/O here.
use super::*;
use uia::{
    auxiliary::{self, Action, WindowSnapshot},
    chrome::{ElementInfo, Surface},
};
use windows::{
    core::{Error, Result as UiaResult},
    Win32::{Foundation::E_INVALIDARG, UI::Accessibility::*},
};

pub(in crate::window) fn accessibility_access<R>(
    hwnd: HWND,
    no: u32,
    f: impl FnOnce(&mut State) -> UiaResult<R>,
) -> UiaResult<R> {
    STATE.with(|slot| {
        let mut slot = slot
            .try_borrow_mut()
            .map_err(|_| Error::from_hresult(uia::BUSY))?;
        let state = slot
            .as_mut()
            .filter(|s| s.hwnd == hwnd && s.no == no && !s.closing)
            .ok_or_else(|| Error::from_hresult(uia::UNAVAILABLE))?;
        f(state)
    })
}
pub(in crate::window) fn accessibility_busy() -> bool {
    STATE.with(|s| s.try_borrow_mut().is_err())
}
fn clipped(rect: [f32; 4], viewport: [f32; 4]) -> [f32; 4] {
    let r = [
        rect[0].max(viewport[0]),
        rect[1].max(viewport[1]),
        rect[2].min(viewport[2]),
        rect[3].min(viewport[3]),
    ];
    if r[0] < r[2] && r[1] < r[3] {
        r
    } else {
        [0.; 4]
    }
}
fn control_elements(
    c: &Control,
    index: usize,
    epoch: u32,
    rect: [f32; 4],
    viewport: [f32; 4],
    focused: bool,
    text_bounds: ([f32; 4], [f32; 4]),
) -> Vec<ElementInfo> {
    let data = c.data();
    if matches!(
        c.kind,
        Kind::TextBox(_) | Kind::Swatch(_) | Kind::Info { closed: true, .. }
    ) {
        return Vec::new();
    }
    let generation = auxiliary::identity(&c.id);
    let make = |sub, ty, name: String, r| {
        ElementInfo::new(Surface::Settings, index as u32 + 4, sub, ty, name, r)
            .parent(Surface::Settings, index as u32 + 4, 0)
            .scoped(crate::workspace::PaneId(epoch), generation)
    };
    let ty = match &c.kind {
        Kind::Toggle(_) => UIA_CheckBoxControlTypeId,
        Kind::Combo(_) => UIA_ComboBoxControlTypeId,
        Kind::Slider(_) | Kind::Hue(_) => UIA_SliderControlTypeId,
        Kind::ColorBox(_) => UIA_CustomControlTypeId,
        Kind::Radio(_) | Kind::Group => UIA_GroupControlTypeId,
        Kind::Button(_) | Kind::Info { closable: true, .. } => UIA_ButtonControlTypeId,
        Kind::Hyperlink => UIA_HyperlinkControlTypeId,
        _ => UIA_TextControlTypeId,
    };
    let mut root = make(
        0,
        ty,
        data.name,
        clipped(controls::control_box_rect(c, rect), viewport),
    );
    root = root.parent(Surface::Settings, 3, 0);
    root.set_parent_generation(0);
    root.enabled = data.enabled;
    root.focusable = c.focusable();
    root.focused = focused;
    root.help = c.tooltip_text().into();
    root.invoke = matches!(
        c.kind,
        Kind::Button(_) | Kind::Hyperlink | Kind::Info { closable: true, .. }
    );
    match &c.kind {
        Kind::Toggle(value) => root.toggle = Some(*value),
        Kind::Slider(slider) => {
            root.range = Some(slider.value);
            root.range_min = slider.min;
            root.range_max = slider.max;
            root.range_small = slider.step;
            root.range_large = slider.large;
            root.range_read_only = false;
        }
        Kind::ColorBox(hsv) => {
            root.value = Some(controls::color::format_hex(hsv.rgb()));
            root.value_read_only = false;
        }
        Kind::Hue(hsv) => {
            root.range = Some(hsv.h);
            root.range_max = 360.;
            root.range_small = 1.;
            root.range_large = 10.;
            root.range_read_only = false;
            root.value = Some(controls::color::format_hex(hsv.rgb()));
            root.value_read_only = false;
        }
        Kind::Combo(combo) => {
            root.expanded = Some(combo.open);
            root.selection = true;
            root.selection_required = true;
            root.value = Some(data.value);
            root.focused = focused && !combo.open;
        }
        Kind::Radio(_) => {
            root.selection = true;
            root.selection_required = true;
            root.focusable = false;
            root.focused = false;
        }
        _ => {}
    }
    let mut out = vec![root];
    if let Kind::Radio(radio) = &c.kind {
        for (i, label) in radio.items.iter().enumerate() {
            let mut e = make(
                i as u32 + 1,
                UIA_RadioButtonControlTypeId,
                label.clone(),
                clipped(radio.rect(i, rect), viewport),
            );
            e.selected = Some(radio.selected == i);
            e.focusable = true;
            e.focused = focused && radio.selected == i;
            e.enabled = c.enabled;
            e.invoke = true;
            out.push(e);
        }
    }
    if let Kind::Combo(combo) = &c.kind {
        if combo.open {
            let popup = combo.popup(
                controls::control_box_rect(c, rect),
                [viewport[2], viewport[3]],
            );
            for (i, label) in combo.items.iter().enumerate() {
                let y = popup[1] + i as f32 * combo.row_height - combo.scroll.offset;
                let mut e = make(
                    i as u32 + 1,
                    UIA_ListItemControlTypeId,
                    label.clone(),
                    clipped([popup[0], y, popup[2], y + combo.row_height], popup),
                );
                e.selected = Some(combo.selected == i);
                e.focusable = true;
                e.focused = focused && combo.highlight == i;
                e.enabled = c.enabled;
                e.invoke = true;
                out.push(e);
            }
        }
    }
    let image_combo =
        matches!(&c.kind, Kind::Combo(c) if c.row_height > controls::Combo::ROW_HEIGHT);
    let (label_origin, description_y) = c.card_text_positions(rect, text_bounds.0, text_bounds.1);
    let ink = |x: f32, y: f32, bounds: [f32; 4]| {
        let right = if c.focusable()
            && !c.stacked_action(rect[2] - rect[0])
            && !matches!(c.kind, Kind::ColorBox(_) | Kind::Hue(_) | Kind::Radio(_))
            && !image_combo
        {
            controls::control_box_rect(c, rect)[0] - 12.
        } else {
            rect[2] - 16.
        };
        clipped(
            [
                x + bounds[0],
                y + bounds[1],
                (x + bounds[2]).min(right),
                y + bounds[3],
            ],
            viewport,
        )
    };
    if !c.description.is_empty() {
        let mut e = make(
            65534,
            UIA_TextControlTypeId,
            c.description.clone(),
            ink(label_origin[0], description_y, text_bounds.1),
        );
        e = e.parent(Surface::Settings, 3, 0);
        e.set_parent_generation(0);
        out.push(e);
    }
    if let Some(label) = &c.row_label {
        let mut e = make(
            65535,
            UIA_TextControlTypeId,
            label.clone(),
            ink(label_origin[0], label_origin[1], text_bounds.0),
        );
        e = e.parent(Surface::Settings, 3, 0);
        e.set_parent_generation(0);
        out.push(e);
    }
    out
}
impl State {
    fn accessibility_special(&self, epoch: u32, elements: &mut Vec<ElementInfo>) {
        if self.navigation.page == Page::Shortcuts {
            if let Some(view) = &self.shortcuts {
                elements.extend(view.uia_elements(
                    epoch,
                    self.active,
                    match self.focus {
                        Focus::Shortcut(i) => Some(i),
                        _ => None,
                    },
                ));
            }
        } else if self.navigation.page == Page::OpenSource {
            elements.extend(self.opensource_uia(epoch));
        }
    }
    fn accessibility_special_action(
        &mut self,
        index: u32,
        sub: u32,
        action: Action,
    ) -> UiaResult<()> {
        if index == 131072 {
            return self.opensource_uia_action(sub);
        }
        let i = (index - 65536) as usize;
        self.focus = Focus::Shortcut(i);
        self.keyboard = true;
        self.dirty = true;
        if !matches!(action, Action::Focus) {
            self.shortcuts_action(i);
        }
        Ok(())
    }
    pub(in crate::window) fn accessibility_page(&self) -> u32 {
        self.navigation.page as u32
    }
    pub(in crate::window) fn accessibility_snapshot(&self, epoch: u32) -> WindowSnapshot {
        let strings = language::strings();
        let caption = CAPTION_HEIGHT.get();
        let mut nav = ElementInfo::new(
            Surface::Settings,
            1,
            0,
            UIA_TabControlTypeId,
            self.title,
            [0., caption, self.nav_width(), self.height],
        );
        nav.selection = true;
        nav.selection_required = true;
        let mut elements = vec![nav];
        let mut y = caption + 12.;
        for (index, row) in NAV_ROWS.iter().enumerate() {
            match *row {
                NavRow::Page(page) => {
                    let data = row.data(strings.t(page.title()), self.navigation.page);
                    let mut e = ElementInfo::new(
                        Surface::Settings,
                        1,
                        page as u32 + 1,
                        UIA_TabItemControlTypeId,
                        data.name,
                        self.nav_rect(page),
                    )
                    .parent(Surface::Settings, 1, 0);
                    e.selected = Some(page == self.navigation.page);
                    e.focusable = true;
                    e.invoke = true;
                    e.focused =
                        self.active && self.focus == Focus::Nav && page == self.navigation.page;
                    elements.push(e);
                }
                NavRow::Header(key) => elements.push(
                    ElementInfo::new(
                        Surface::Settings,
                        2,
                        index as u32 + 1,
                        UIA_HeaderControlTypeId,
                        row.data(strings.t(key), self.navigation.page).name,
                        [8., y, self.nav_width() - 8., y + row.height(self.level)],
                    )
                    .parent(Surface::Settings, 1, 0),
                ),
                NavRow::Separator => {}
            }
            y += row.height(self.level);
        }
        let viewport = [
            self.nav_width() + 20.,
            caption + 80.,
            self.width - 24.,
            self.height,
        ];
        let pane = ElementInfo::new(
            Surface::Settings,
            3,
            0,
            UIA_PaneControlTypeId,
            strings.t(self.navigation.page.title()),
            [self.nav_width(), caption, self.width, self.height],
        )
        .scoped(crate::workspace::PaneId(epoch), 0);
        elements.push(pane);
        for (index, c) in self.page().controls.iter().enumerate() {
            if !c.visible
                || !self
                    .page()
                    .layout
                    .slots
                    .get(index)
                    .is_some_and(|s| s.visible)
            {
                continue;
            }
            elements.extend(control_elements(
                c,
                index,
                epoch,
                self.card_rect(index),
                viewport,
                self.active && self.focus == Focus::Control(index),
                self.page()
                    .text
                    .get(index)
                    .map(|text| (text.name.bounds(), text.description.bounds()))
                    .unwrap_or_default(),
            ));
        }
        self.accessibility_special(epoch, &mut elements);
        WindowSnapshot {
            name: self.title.into(),
            rect: [0., 0., self.width, self.height],
            elements,
        }
    }
    pub(in crate::window) fn accessibility_action(
        &mut self,
        index: u32,
        sub: u32,
        action: Action,
    ) -> UiaResult<()> {
        if index == 1 {
            let page = sub
                .checked_sub(1)
                .and_then(|i| Page::from_index(i as usize))
                .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
            self.visit(page);
            self.focus = Focus::Nav;
            self.keyboard = true;
            self.dirty = true;
            return Ok(());
        }
        if index >= 65536 {
            return self.accessibility_special_action(index, sub, action);
        }
        let i = index
            .checked_sub(4)
            .map(|i| i as usize)
            .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        if !self.page().controls.get(i).is_some_and(Control::focusable) {
            return Err(E_INVALIDARG.into());
        }
        self.focus = Focus::Control(i);
        self.keyboard = true;
        self.reveal_control(i);
        self.edit_sync = true;
        self.dirty = true;
        if matches!(action, Action::Focus) {
            if sub > 0 {
                if let Kind::Combo(combo) = &mut self.page_mut().controls[i].kind {
                    let child = (sub - 1) as usize;
                    if child >= combo.items.len() {
                        return Err(E_INVALIDARG.into());
                    }
                    combo.highlight = child;
                    combo.scroll.reveal(
                        child as f32 * combo.row_height,
                        (child + 1) as f32 * combo.row_height,
                    );
                }
            }
            return Ok(());
        }
        let start = Instant::now();
        let changed = match action {
            Action::Range(value) => {
                if let Kind::Hue(mut hsv) = self.page().controls[i].kind {
                    hsv.h = value.clamp(0., 360.);
                    self.write_picker(i, hsv, start);
                    return Ok(());
                }
                self.page_mut().controls[i].set_value(&Value::from(value))
            }
            Action::Value(value) => {
                let (Kind::ColorBox(mut hsv) | Kind::Hue(mut hsv)) = self.page().controls[i].kind
                else {
                    return Err(E_INVALIDARG.into());
                };
                let rgb = controls::color::parse_hex(&value)
                    .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
                hsv.sync_rgb(rgb);
                self.write_picker(i, hsv, start);
                return Ok(());
            }
            Action::Expand(expand) => {
                let Kind::Combo(combo) = &self.page().controls[i].kind else {
                    return Err(E_INVALIDARG.into());
                };
                if combo.open != expand {
                    self.page_mut().controls[i].key(Key::AltDown, now_ms());
                }
                false
            }
            Action::Select | Action::Invoke if sub > 0 => {
                let child = (sub - 1) as usize;
                match &mut self.page_mut().controls[i].kind {
                    Kind::Combo(combo) => {
                        if child >= combo.items.len() || !combo.open {
                            return Err(E_INVALIDARG.into());
                        }
                        combo.highlight = child;
                        combo.key(Key::Enter, now_ms())
                    }
                    Kind::Radio(radio) => {
                        if child >= radio.items.len() {
                            return Err(E_INVALIDARG.into());
                        }
                        let value = radio
                            .values()
                            .get(child)
                            .cloned()
                            .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
                        self.page_mut().controls[i].set_value(&Value::String(value))
                    }
                    _ => return Err(E_INVALIDARG.into()),
                }
            }
            Action::Invoke | Action::Select => {
                self.page_mut().controls[i].key(Key::Space, now_ms())
            }
            Action::Focus => false,
        };
        if changed {
            self.changed(i, start);
        }
        self.sync_scroll_timer();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TEXT_BOUNDS: ([f32; 4], [f32; 4]) = ([0., 0., 120., 20.], [0., 0., 180., 16.]);
    #[test]
    fn recommended_uia_centers_only_unstacked_icon_card_text() {
        let mut c = Control::new(
            "card",
            "Action",
            Kind::Button(controls::ButtonStyle::Normal),
        );
        c.row_label = Some("Name".into());
        c.description = "Note".into();
        for (glyph, width, top) in [
            (None, 500., 16.),
            (Some(1), 359., 16.),
            (Some(1), 360., 40.),
        ] {
            c.glyph = glyph;
            let rect = [0., 0., width, 120.];
            let elements = control_elements(&c, 0, 1, rect, rect, false, TEXT_BOUNDS);
            let name = elements.iter().find(|e| e.name == "Name").unwrap();
            let note = elements.iter().find(|e| e.name == "Note").unwrap();
            assert_eq!(name.rect[1], top);
            assert_eq!(note.rect[1], top + 24.);
        }
    }

    #[test]
    fn uia_settings_description_does_not_cover_the_control_hit_target() {
        let rect = [0., 0., 500., 82.];
        let mut toggle = Control::new("toggle", "Toggle", Kind::Toggle(true));
        toggle.description = "Description".into();
        let elements = control_elements(&toggle, 0, 1, rect, rect, true, TEXT_BOUNDS);
        let r = elements[0].rect;
        let center = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
        let text = elements.iter().find(|e| e.name == "Description").unwrap();
        let r = text.rect;
        assert!(center[0] < r[0] || center[0] >= r[2] || center[1] < r[1] || center[1] >= r[3]);
    }
    #[test]
    fn imp014_takeover_toggle_exposes_name_description_state_and_availability() {
        let mut model = advanced_page::Model::new(
            oriel_core::paths::AppPaths::from_local_app_data(r"D:\fixture"),
        );
        model.filedlg_loaded = true;
        let mut controls = advanced_page::build(&model);
        model.decorate_takeover(&mut controls, CURRENT, false);
        let toggle = controls
            .iter()
            .find(|c| c.id == "advanced.explorerTakeover")
            .unwrap();
        let rect = [0., 0., 500., 200.];
        let elements = control_elements(toggle, 0, 1, rect, rect, false, TEXT_BOUNDS);
        let root = &elements[0];
        assert_eq!(root.name, toggle.name);
        assert_eq!(root.help, toggle.description);
        assert_eq!(root.toggle, Some(false));
        assert_eq!(root.enabled, !CURRENT.allows_default_associations);
    }
    #[test]
    fn uia_settings_control_projection_uses_real_toggle_range_combo_and_radio_state() {
        let rect = [0., 0., 500., 200.];
        let toggle = Control::new("toggle", "Toggle", Kind::Toggle(true));
        assert_eq!(
            control_elements(&toggle, 0, 1, rect, rect, true, TEXT_BOUNDS)[0].toggle,
            Some(true)
        );
        let slider = Control::new(
            "slider",
            "Slider",
            Kind::Slider(controls::Slider::new(1., 12., 0.5, 2., 4.)),
        );
        let e = control_elements(&slider, 1, 1, rect, rect, true, TEXT_BOUNDS).remove(0);
        assert_eq!(
            (
                e.range_min,
                e.range_max,
                e.range_small,
                e.range_large,
                e.range_read_only
            ),
            (1., 12., 0.5, 2., false)
        );
        let mut combo = Control::new(
            "combo",
            "Combo",
            Kind::Combo(controls::Combo::new(
                vec!["First".into(), "Second".into()],
                1,
            )),
        );
        assert_eq!(
            control_elements(&combo, 2, 1, rect, rect, true, TEXT_BOUNDS).len(),
            1
        );
        combo.key(Key::Enter, 0);
        let e = control_elements(&combo, 2, 1, rect, rect, true, TEXT_BOUNDS);
        assert_eq!(e.len(), 3);
        assert_eq!(e[2].selected, Some(true));
        assert!(e[2].focused);
        let radio = Control::new(
            "radio",
            "Radio",
            Kind::Radio(controls::Radio::new(vec!["A".into(), "B".into()], 0)),
        );
        let e = control_elements(&radio, 3, 1, rect, rect, true, TEXT_BOUNDS);
        assert!(e[0].selection);
        assert_eq!(e[1].selected, Some(true));
        assert_eq!(e[2].selected, Some(false));
    }
    #[test]
    fn uia_settings_holder_busy_and_absent_are_distinct() {
        STATE.with(|state| {
            assert_eq!(
                accessibility_access(HWND::default(), 0, |_| Ok(()))
                    .unwrap_err()
                    .code(),
                uia::UNAVAILABLE
            );
            let _borrow = state.borrow_mut();
            assert_eq!(
                accessibility_access(HWND::default(), 0, |_| Ok(()))
                    .unwrap_err()
                    .code(),
                uia::BUSY
            );
        });
    }
}

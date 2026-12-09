//! About is local-only. Blue product preview shares the Appearance worker cache.
use super::*;
use crate::controls::ButtonStyle;
use oriel_core::{build_info, product_icon::ProductIconId};

#[derive(Default)]
pub(super) struct Model {
    pub icon: Option<controls::ControlImage>,
    requested: bool,
    busy: bool,
    status: Option<TextKey>,
}
pub(in crate::window) enum Update {
    Icon {
        image: Option<controls::ControlImage>,
        ms: f64,
    },
    Onboarding {
        failed: bool,
    },
}
pub(super) fn build(model: &Model) -> Vec<Control> {
    let s = language::strings();
    let mut product = Control::new("about.product", CURRENT.display_name, Kind::Text);
    product.description = oriel_core::catalogue::format_pattern(
        s.t(TextKey::Settings_AboutVersion),
        &[&build_info::version(
            build_info::VERSION,
            build_info::HASH,
            CURRENT,
        )],
    );
    let button = |id, key| Control::new(id, s.t(key), Kind::Button(ButtonStyle::Normal));
    let action = |id, title, description, caption| {
        let mut c = button(id, caption);
        c.row_label = Some(s.t(title).into());
        c.description = s.t(description).into();
        c
    };
    let mut disabled = Control::toggle(
        "about.onboardingDisabled",
        s.t(TextKey::Settings_OnboardingDisabled),
        s.t(TextKey::Settings_OnboardingDisabledNote),
        "OnboardingDisabled",
        false,
    );
    disabled.enabled = !model.busy;
    let mut replay = button("about.replay", TextKey::Settings_OnboardingReplay);
    replay.row_label = Some(s.t(TextKey::Settings_OnboardingTitle).into());
    let mut controls = vec![
        product,
        action(
            "about.copyVersion",
            TextKey::Settings_VersionInformation,
            TextKey::Settings_VersionInformationNote,
            TextKey::Copy,
        ),
        disabled,
        replay,
        action(
            "about.licenses",
            TextKey::Settings_LicensesTitle,
            TextKey::Settings_LicensesNote,
            TextKey::Settings_OpenFolder,
        ),
        action(
            "about.data",
            TextKey::Settings_AdvancedData,
            TextKey::Settings_AboutDataNote,
            TextKey::Settings_OpenFolder,
        ),
    ];
    if let Some(status) = model.status {
        controls.push(Control::new("about.status", s.t(status), Kind::Text));
    }
    controls
}
pub(super) fn draw_product(
    frame: &oriel_render::Frame<'_>,
    r: [f32; 4],
    text: &ControlText,
    model: &Model,
    p: crate::theme::Palette,
) {
    frame.rounded_fill(r, 10., p.card);
    frame.rounded_outline(r, 10., 1., p.border_subtle);
    let y = (r[1] + r[3] - 64.) * 0.5;
    if let Some(image) = &model.icon {
        frame.bitmap_high_quality(
            icon_rect([r[0] + 16., y], frame.dpi_scale()),
            [image.size[0], image.size[1], image.stride],
            &image.pixels,
        );
    }
    frame.text_layout(
        &text.name,
        [r[0] + 96., r[1] + 14., r[2] - 16., r[3]],
        p.text_primary.rgb,
        1.,
    );
    frame.text_layout(
        &text.description,
        [r[0] + 96., r[1] + 43., r[2] - 16., r[3]],
        p.text_secondary.rgb,
        1.,
    );
}
fn icon_rect(origin: [f32; 2], scale: f32) -> [f32; 4] {
    let left = (origin[0] * scale).round();
    let top = (origin[1] * scale).round();
    let side = (64. * scale).round();
    [
        left / scale,
        top / scale,
        (left + side) / scale,
        (top + side) / scale,
    ]
}
impl State {
    pub(super) fn visit_about(&mut self) {
        if self.about.requested {
            return;
        }
        self.about.requested = true;
        let no = self.no;
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-about-icon".into())
            .spawn(move || {
                let start = Instant::now();
                let image = appearance_page::product_preview(ProductIconId::Blue);
                hub::settings_message(Message::About {
                    no,
                    update: Update::Icon {
                        image,
                        ms: start.elapsed().as_secs_f64() * 1000.,
                    },
                });
            })
        {
            error(&self.diag, &format!("About icon: {e}"));
        }
    }
    pub(super) fn about_result(&mut self, update: Update) {
        match update {
            Update::Icon { image, ms } => {
                self.about.icon = image;
                record(&self.diag, "about_icon", &[("ms", &format!("{ms:.3}"))]);
                self.dirty = true;
            }
            Update::Onboarding { failed } => {
                self.about.busy = false;
                if failed {
                    self.about.status = Some(TextKey::Settings_AdvancedActionFailed);
                }
                self.settings = self.store.snapshot();
                self.refresh_about();
            }
        }
    }
    fn refresh_about(&mut self) {
        if let Some(page) = self.pages[Page::About as usize].as_mut() {
            page.controls = build(&self.about);
            self.binding.load(&mut page.controls, &self.settings);
            page.text.clear();
            if self.navigation.page == Page::About {
                self.layout_scroll();
            }
            self.dirty = true;
        }
    }
    pub(super) fn about_action(&mut self, id: &str, value: Value) -> bool {
        match id {
            "about.replay" => {
                if let Some((_, owner)) = hub::settings_owner() {
                    hub::open_onboarding(
                        HWND(owner as _),
                        super::super::onboarding::Reason::Replay,
                        Instant::now(),
                    );
                }
            }
            "about.copyVersion" => {
                let text = format!(
                    "{} {} · {}",
                    CURRENT.display_name,
                    build_info::version(build_info::VERSION, build_info::HASH, CURRENT),
                    os_build()
                );
                self.about.status = Some(
                    if oriel_shell::clipboard::set_text(self.hwnd.0 as isize, &text).is_ok() {
                        TextKey::Settings_VersionCopied
                    } else {
                        TextKey::Settings_AdvancedActionFailed
                    },
                );
                self.refresh_about();
            }
            "about.licenses" | "about.data" => {
                let path = if id == "about.data" {
                    Some(self.advanced.paths.data.clone())
                } else {
                    std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(|p| p.join("Licenses")))
                };
                if let (Some(path), Some((owner, _))) = (path, hub::settings_owner()) {
                    crash_notice::open_folder(
                        owner,
                        path,
                        if id == "about.data" {
                            "data"
                        } else {
                            "licenses"
                        },
                    );
                }
            }
            "about.onboardingDisabled" => {
                let Some(disabled) = value.as_bool() else {
                    return true;
                };
                if self.about.busy {
                    return true;
                }
                self.about.busy = true;
                let no = self.no;
                let store = self.store.clone();
                if let Err(e) = std::thread::Builder::new()
                    .name("oriel-onboarding-setting".into())
                    .spawn(move || {
                        let failed = store.set_onboarding_disabled(disabled).is_err();
                        hub::settings_message(Message::About {
                            no,
                            update: Update::Onboarding { failed },
                        });
                    })
                {
                    self.about.busy = false;
                    self.about.status = Some(TextKey::Settings_AdvancedActionFailed);
                    error(&self.diag, &format!("onboarding setting: {e}"));
                }
                self.refresh_about();
            }
            _ => return false,
        }
        true
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn about_state(&self) -> Value {
        oriel_core::json::json!({"version":build_info::VERSION,"hash":build_info::HASH,"dev":build_info::is_dev(CURRENT),"onboarding_disabled":self.settings.get_bool("OnboardingDisabled").unwrap_or(false),"onboarding_completed":self.settings.get_bool("OnboardingCompleted").unwrap_or(false),"icon_ready":self.about.icon.is_some()})
    }
}
fn os_build() -> String {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    // SAFETY: ntdll is loaded by Windows. The documented RtlGetVersion signature
    // receives a correctly sized local struct; no new DLL or static import.
    unsafe {
        use windows::{
            core::{s, w},
            Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        };
        let result = GetModuleHandleW(w!("ntdll.dll"))
            .ok()
            .and_then(|module| GetProcAddress(module, s!("RtlGetVersion")));
        if let Some(proc) = result {
            let rtl: unsafe extern "system" fn(*mut Version) -> i32 = std::mem::transmute(proc);
            let mut v = Version {
                size: std::mem::size_of::<Version>() as u32,
                major: 0,
                minor: 0,
                build: 0,
                platform: 0,
                csd: [0; 128],
            };
            if rtl(&mut v) >= 0 {
                return format!("Windows {}.{}.{}", v.major, v.minor, v.build);
            }
        }
    }
    format!(
        "Windows ({})",
        language::strings().t(TextKey::Settings_UnknownBuild)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn product_artwork_is_snapped_to_device_pixels_at_current_dpi() {
        for scale in [1., 1.25, 1.5, 2., 3., 4.] {
            let r = icon_rect([12.3, 15.7], scale);
            for v in r {
                assert!((v * scale - (v * scale).round()).abs() < 0.001);
            }
            assert!(((r[2] - r[0]) * scale - (64. * scale).round()).abs() < 0.001);
        }
    }
    #[test]
    fn about_uses_identity_and_replay_is_available_without_a_coming_later_note() {
        let c = build(&Model::default());
        assert_eq!(c[0].name, CURRENT.display_name);
        assert!(c[0].description.contains(build_info::VERSION));
        assert!(c[0].description.contains(build_info::HASH));
        let replay = c.iter().find(|c| c.id == "about.replay").unwrap();
        assert!(replay.enabled);
        assert!(replay.description.is_empty());
        for id in ["about.copyVersion", "about.licenses", "about.data"] {
            let row = c.iter().find(|c| c.id == id).unwrap();
            assert_ne!(row.row_label.as_deref(), Some(row.name.as_str()));
            assert!(!row.description.is_empty());
        }
    }
}

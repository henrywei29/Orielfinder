//! About page: product identity, onboarding controls, local folders, and in-app updates.
use super::*;
use crate::controls::{ButtonStyle, Card, CardRow};
use oriel_core::{build_info, catalogue::format_pattern, product_icon::ProductIconId};

pub(super) struct Model {
    pub icon: Option<controls::ControlImage>,
    requested: bool,
    busy: bool,
    status: Option<TextKey>,
    pub update: updater::Status,
}
impl Default for Model {
    fn default() -> Self {
        Self {
            icon: None,
            requested: false,
            busy: false,
            status: None,
            update: updater::Status::Unchecked,
        }
    }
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

fn update_status_text(status: &updater::Status, s: &crate::strings::Strings) -> String {
    use updater::Status;
    match status {
        Status::Unchecked => s.t(TextKey::Settings_UpdateStatusUnchecked).into(),
        Status::DevUnconfigured => s.t(TextKey::Settings_UpdateStatusDevUnconfigured).into(),
        Status::Checking => s.t(TextKey::Settings_UpdateStatusChecking).into(),
        Status::UpToDate { current } => {
            format_pattern(s.t(TextKey::Settings_UpdateStatusUpToDate), &[current])
        }
        Status::Available {
            manifest,
            release_page_only,
            ..
        } => {
            let ver = manifest.version.to_string();
            let key = if *release_page_only {
                TextKey::Settings_UpdateStatusReleasePageOnly
            } else {
                TextKey::Settings_UpdateStatusAvailable
            };
            format_pattern(s.t(key), &[&ver])
        }
        Status::Downloading {
            manifest,
            downloaded,
            total,
            ..
        } => {
            let ver = manifest.version.to_string();
            let pct = downloaded.saturating_mul(100) / (*total).max(1);
            format_pattern(
                s.t(TextKey::Settings_UpdateStatusDownloading),
                &[&ver, &pct],
            )
        }
        Status::Verifying { manifest, .. } => {
            let ver = manifest.version.to_string();
            format_pattern(s.t(TextKey::Settings_UpdateStatusVerifying), &[&ver])
        }
        Status::Downloaded { manifest, .. } => {
            let ver = manifest.version.to_string();
            format_pattern(s.t(TextKey::Settings_UpdateStatusDownloaded), &[&ver])
        }
        Status::ConfirmingInstall { to_version, .. } => {
            format_pattern(s.t(TextKey::Settings_UpdateStatusDownloaded), &[to_version])
        }
        Status::Launching { version } => {
            format_pattern(s.t(TextKey::Settings_UpdateStatusLaunching), &[version])
        }
        Status::CheckFailed { reason, .. } => format_pattern(
            s.t(TextKey::Settings_UpdateStatusCheckFailed),
            &[&reason.localized_text(s)],
        ),
        Status::DownloadFailed { reason, .. } => format_pattern(
            s.t(TextKey::Settings_UpdateStatusDownloadFailed),
            &[&reason.localized_text(s)],
        ),
        Status::VerifyFailed { reason, .. } => format_pattern(
            s.t(TextKey::Settings_UpdateStatusVerifyFailed),
            &[&reason.localized_text(s)],
        ),
        Status::PendingIncomplete { pending, .. } => format_pattern(
            s.t(TextKey::Settings_UpdateStatusPendingIncomplete),
            &[&pending.to, &pending.log],
        ),
    }
}

fn update_badge(status: &updater::Status) -> String {
    use updater::Status;
    match status {
        Status::Available { manifest, .. }
        | Status::Downloading { manifest, .. }
        | Status::Verifying { manifest, .. }
        | Status::Downloaded { manifest, .. } => manifest.version.to_string(),
        Status::ConfirmingInstall { to_version, .. } => to_version.clone(),
        Status::PendingIncomplete { pending, .. } => pending.to.clone(),
        _ => String::new(),
    }
}

fn update_notes(status: &updater::Status, lang_code: &str) -> Option<String> {
    use updater::Status;
    let manifest = match status {
        Status::Available { manifest, .. }
        | Status::Downloading { manifest, .. }
        | Status::Verifying { manifest, .. }
        | Status::Downloaded { manifest, .. }
        | Status::DownloadFailed { manifest, .. }
        | Status::VerifyFailed { manifest, .. } => Some(manifest),
        Status::ConfirmingInstall { manifest, .. } => manifest.as_ref(),
        _ => None,
    }?;
    let text = manifest.notes_for(lang_code).trim();
    (!text.is_empty()).then(|| text.to_owned())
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
    let accent = |id, key| Control::new(id, s.t(key), Kind::Button(ButtonStyle::Accent));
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

    let mut update_header = Control::new(
        "about.update",
        s.t(TextKey::Settings_UpdateTitle),
        Kind::Group,
    );
    update_header.description = update_status_text(&model.update, s);
    update_header.tooltip = update_header.description.clone();
    update_header.badge = update_badge(&model.update);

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
        update_header,
    ];

    if let Some(notes) = update_notes(&model.update, s.lang().code()) {
        let mut note_ctrl = Control::new("about.update.notes", &notes, Kind::Text);
        note_ctrl.tooltip = notes;
        controls.push(note_ctrl);
    }

    if let updater::Status::ConfirmingInstall { to_version, .. } = &model.update {
        let prompt = format_pattern(
            s.t(TextKey::Settings_UpdateConfirmPrompt),
            &[&CURRENT.display_name, to_version],
        );
        controls.push(Control::new(
            "about.update.confirmPrompt",
            &prompt,
            Kind::Info {
                warning: true,
                closable: false,
                closed: false,
            },
        ));
    }

    match &model.update {
        updater::Status::Unchecked | updater::Status::UpToDate { .. } => {
            controls.push(button("about.update.check", TextKey::Settings_UpdateCheck));
        }
        updater::Status::DevUnconfigured => {
            let mut check = button("about.update.check", TextKey::Settings_UpdateCheck);
            check.enabled = false;
            controls.push(check);
        }
        updater::Status::Checking | updater::Status::Downloading { .. } => {
            controls.push(button(
                "about.update.cancel",
                TextKey::Settings_UpdateCancel,
            ));
        }
        updater::Status::Available {
            can_install,
            release_page_only,
            ..
        } => {
            if !release_page_only {
                if *can_install {
                    controls.push(accent(
                        "about.update.downloadInstall",
                        TextKey::Settings_UpdateDownloadInstall,
                    ));
                } else {
                    controls.push(accent(
                        "about.update.download",
                        TextKey::Settings_UpdateDownload,
                    ));
                }
            }
            controls.push(button("about.update.check", TextKey::Settings_UpdateCheck));
        }
        updater::Status::Downloaded { can_install, .. } => {
            if *can_install {
                controls.push(accent(
                    "about.update.downloadInstall",
                    TextKey::Settings_UpdateDownloadInstall,
                ));
            }
            controls.push(button(
                "about.update.openFolder",
                TextKey::Settings_UpdateOpenFolder,
            ));
            if !can_install {
                controls.push(button("about.update.check", TextKey::Settings_UpdateCheck));
            }
        }
        updater::Status::ConfirmingInstall { .. } => {
            controls.push(accent(
                "about.update.confirm",
                TextKey::Settings_UpdateConfirmInstall,
            ));
            controls.push(button(
                "about.update.cancelConfirm",
                TextKey::Settings_UpdateCancel,
            ));
        }
        updater::Status::CheckFailed { .. } => {
            controls.push(accent("about.update.retry", TextKey::Settings_UpdateRetry));
        }
        updater::Status::DownloadFailed { .. } | updater::Status::VerifyFailed { .. } => {
            controls.push(accent("about.update.retry", TextKey::Settings_UpdateRetry));
            controls.push(button("about.update.check", TextKey::Settings_UpdateCheck));
        }
        updater::Status::PendingIncomplete { .. } => {
            controls.push(accent("about.update.retry", TextKey::Settings_UpdateRetry));
            controls.push(button(
                "about.update.openFolder",
                TextKey::Settings_UpdateOpenFolder,
            ));
            controls.push(button("about.update.check", TextKey::Settings_UpdateCheck));
        }
        updater::Status::Verifying { .. } | updater::Status::Launching { .. } => {}
    }

    controls.push(Control::toggle(
        "about.update.autoCheck",
        s.t(TextKey::Settings_UpdateAutoCheck),
        s.t(TextKey::Settings_UpdateAutoCheckNote),
        "UpdateAutoCheck",
        true,
    ));

    if let Some(status) = model.status {
        controls.push(Control::new("about.status", s.t(status), Kind::Text));
    }
    controls
}

pub(super) fn cards(controls: &[Control]) -> Vec<Card> {
    let index = |id: &str| controls.iter().position(|c| c.id == id);
    let Some(header) = index("about.update") else {
        return Vec::new();
    };
    let mut card = Card::new(header);
    if let Some(notes) = index("about.update.notes") {
        card = card.row(CardRow::new(vec![notes]));
    }
    if let Some(prompt) = index("about.update.confirmPrompt") {
        card = card.row(CardRow::new(vec![prompt]));
    }
    let button_ids = [
        "about.update.confirm",
        "about.update.cancelConfirm",
        "about.update.downloadInstall",
        "about.update.download",
        "about.update.retry",
        "about.update.cancel",
        "about.update.openFolder",
        "about.update.check",
    ];
    let buttons: Vec<usize> = button_ids.into_iter().filter_map(index).collect();
    if !buttons.is_empty() {
        card = card.row(CardRow::buttons(buttons));
    }
    if let Some(auto) = index("about.update.autoCheck") {
        card = card.row(CardRow::new(vec![auto]));
    }
    vec![card]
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
        self.about.update = updater::snapshot();
        self.refresh_about();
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
    pub(super) fn about_updater_changed(&mut self) {
        self.about.update = updater::snapshot();
        self.refresh_about();
        self.dirty = true;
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
            "about.update.check" => {
                updater::check_manual();
            }
            "about.update.downloadInstall" | "about.update.download" => {
                updater::start_download_or_install();
            }
            "about.update.cancel" => {
                updater::cancel_active();
            }
            "about.update.retry" => {
                updater::retry();
            }
            "about.update.confirm" => {
                updater::confirm_install();
            }
            "about.update.cancelConfirm" => {
                updater::cancel_confirm();
            }
            "about.update.openFolder" => {
                if let Some((owner, _)) = hub::settings_owner() {
                    crash_notice::open_folder(owner, self.advanced.paths.updates(), "updates");
                }
            }
            _ => return false,
        }
        true
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn about_state(&self) -> Value {
        oriel_core::json::json!({
            "version": build_info::VERSION,
            "hash": build_info::HASH,
            "dev": build_info::is_dev(CURRENT),
            "onboarding_disabled": self.settings.get_bool("OnboardingDisabled").unwrap_or(false),
            "onboarding_completed": self.settings.get_bool("OnboardingCompleted").unwrap_or(false),
            "icon_ready": self.about.icon.is_some(),
            "update_auto_check": self.settings.get_bool("UpdateAutoCheck").unwrap_or(true),
            "update": updater::state_json(),
        })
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
        assert!(c.iter().any(|c| c.id == "about.update"));
        assert!(c.iter().any(|c| c.id == "about.update.autoCheck"));
        assert_eq!(cards(&c).len(), 1);
    }
    #[test]
    fn update_section_renders_expected_buttons_for_each_policy_branch() {
        use oriel_shell::update::{manifest::parse_manifest, policy::UrlPolicy};
        let manifest = parse_manifest(
            br#"{"schema":1,"version":"2.0.1","released":"2027-01-10","notes":{"en":"Fixes"},"installer":{"url":"http://127.0.0.1:8080/a.exe","size":10,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#,
            UrlPolicy::DevLoopback,
        )
        .unwrap();

        // Release with empty signers -> release-page-only notice, no install or download button.
        let m = Model {
            update: updater::Status::Available {
                manifest: manifest.clone(),
                can_install: false,
                release_page_only: true,
            },
            ..Default::default()
        };
        let c = build(&m);
        assert!(!c.iter().any(|x| x.id == "about.update.downloadInstall"));
        assert!(!c.iter().any(|x| x.id == "about.update.download"));
        assert!(c.iter().any(|x| x.id == "about.update.notes"));

        // Installed copy with valid signer policy -> Download and install button.
        let m = Model {
            update: updater::Status::Available {
                manifest: manifest.clone(),
                can_install: true,
                release_page_only: false,
            },
            ..Default::default()
        };
        let c = build(&m);
        assert!(c.iter().any(|x| x.id == "about.update.downloadInstall"));
        assert!(!c.iter().any(|x| x.id == "about.update.download"));

        // Non-installed copy -> Download button only.
        let m = Model {
            update: updater::Status::Available {
                manifest,
                can_install: false,
                release_page_only: false,
            },
            ..Default::default()
        };
        let c = build(&m);
        assert!(c.iter().any(|x| x.id == "about.update.download"));
        assert!(!c.iter().any(|x| x.id == "about.update.downloadInstall"));

        // Inline confirmation shows warning prompt and Confirm/Cancel buttons.
        let m = Model {
            update: updater::Status::ConfirmingInstall {
                to_version: "2.0.1".into(),
                size: 10,
                sha256: "0".repeat(64),
                path: std::path::PathBuf::from(r"D:\codex\m10-4\setup.exe"),
                manifest: None,
            },
            ..Default::default()
        };
        let c = build(&m);
        assert!(c.iter().any(|x| x.id == "about.update.confirmPrompt"));
        assert!(c.iter().any(|x| x.id == "about.update.confirm"));
        assert!(c.iter().any(|x| x.id == "about.update.cancelConfirm"));
    }
}

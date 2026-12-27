//! Which link opens which page of Windows Settings.
//!
//! The catalog of Windows names the pages and, on some versions, all links that lead to
//! a page, but not which of them opens the page itself. The links come from the catalog of
//! Windows 11 and from the list of `ms-settings:` links that Microsoft documents.

/// The page as the catalog names it, without `SettingsPage`, and its link. Sorted by page.
const LINKS: &[(&str, &str)] = &[
    ("A9", "recall"),
    ("AIComponents", "aicomponents"),
    ("About", "about"),
    ("AccountsEmailApp", "emailandaccounts"),
    ("AccountsPicture", "yourinfo"),
    ("AccountsSync", "sync"),
    ("AccountsUsers", "otherusers"),
    ("Activate", "activation"),
    ("AdvancedApps", "advanced-apps"),
    ("AdvancedSystemSettings", "developers"),
    ("AppActions", "appactions"),
    ("AppBrowserProtection", "apps-appbrowserprotection"),
    ("AppUpdates", "appupdate"),
    ("AppsDefaults", "defaultapps"),
    ("AppsForWebsites", "appsforwebsites"),
    ("AppsNotifications", "notifications"),
    ("Audio", "sound"),
    ("Background", "personalization-background"),
    ("Background2", "personalization-background"),
    ("C2D", "clicktodo"),
    ("Clipboard", "clipboard"),
    ("CloudPC", "privacy-cloudpc"),
    ("Colors", "personalization-colors"),
    ("Colors2", "personalization-colors"),
    ("Continuum", "project"),
    ("DeviceEncryption", "deviceencryption"),
    ("Devices", "bluetooth"),
    ("DevicesCameras", "camera"),
    ("DevicesDL", "personalization-lighting"),
    ("DevicesKeyboard", "devices-keyboard"),
    ("DevicesMobileDevices", "mobile-devices"),
    ("DevicesPen", "pen"),
    ("DevicesPrinters", "printers"),
    ("DevicesTouch", "devices-touch"),
    ("DevicesTouchpad", "devices-touchpad"),
    ("EaseOfAccessAudio", "easeofaccess-audio"),
    (
        "EaseOfAccessClosedCaptioning",
        "easeofaccess-closedcaptioning",
    ),
    ("EaseOfAccessColorFilter", "easeofaccess-colorfilter"),
    ("EaseOfAccessEyeGaze", "easeofaccess-eyecontrol"),
    ("EaseOfAccessHearingAids", "easeofaccess-hearingaids"),
    ("EaseOfAccessHighContrast", "easeofaccess-highcontrast"),
    ("EaseOfAccessKeyboard", "easeofaccess-keyboard"),
    ("EaseOfAccessMagnifier", "easeofaccess-magnifier"),
    ("EaseOfAccessMouse", "easeofaccess-mouse"),
    ("EaseOfAccessMousePointer", "easeofaccess-mousepointer"),
    ("EaseOfAccessNarrator", "easeofaccess-narrator"),
    ("EaseOfAccessNarratorNS", "easeofaccess-narrator"),
    ("EaseOfAccessReadingAssist", "easeofaccess-readingassist"),
    ("EaseOfAccessScreenTint", "easeofaccess-screentint"),
    (
        "EaseOfAccessSpeechRecognition",
        "easeofaccess-speechrecognition",
    ),
    ("EaseOfAccessTextCursor", "easeofaccess-cursor"),
    ("EaseOfAccessTextSize", "easeofaccess-display"),
    ("EaseOfAccessVisualEffects", "easeofaccess-visualeffects"),
    ("FindMyDevice", "findmydevice"),
    ("Flights", "windowsinsider"),
    ("Focus", "quiethours"),
    ("Fonts", "fonts"),
    ("GameBar", "gaming-gamebar"),
    ("GameDVR", "gaming-gamedvr"),
    ("GameMode", "gaming-gamemode"),
    ("GamingPosture", "gaming-fullscreen"),
    ("InstalledApps", "appsfeatures"),
    ("LockScreen", "lockscreen"),
    ("LockScreenOld", "lockscreen"),
    ("Maps", "maps"),
    ("MultiTasking", "multitasking"),
    ("NetworkAirplaneMode", "network-airplanemode"),
    ("NetworkDialup", "network-dialup"),
    ("NetworkDirectAccess", "network-directaccess"),
    ("NetworkEthernet", "network-ethernet"),
    ("NetworkManageAdapterOptions", "network-advancedsettings"),
    ("NetworkMobileBroadband", "network-cellular"),
    ("NetworkMobileHotspot", "network-mobilehotspot"),
    ("NetworkProxy", "network-proxy"),
    ("NetworkVPN", "network-vpn"),
    ("NetworkWiFi", "network-wifi"),
    ("OptionalFeatures", "optionalfeatures"),
    ("OtherUsers", "otherusers"),
    ("PCSystemAutoPlay", "autoplay"),
    ("PCSystemBluetooth", "bluetooth"),
    ("PCSystemDeviceSettings", "mousetouchpad"),
    ("PCSystemDevices", "connecteddevices"),
    ("PCSystemDisplay", "display"),
    ("PCSystemDisplayRemote", "display"),
    ("PasskeysManagement", "savedpasskeys"),
    ("PersonalizationTextInput", "personalization-textinput"),
    ("PersonalizeCopilot", "personalization-copilot"),
    ("PowerAndBattery", "powersleep"),
    ("PrivacyAccountInfo", "privacy-accountinfo"),
    ("PrivacyActivityHistory", "privacy-activityhistory"),
    ("PrivacyAppDiagnostics", "privacy-appdiagnostics"),
    (
        "PrivacyAppRequestedDownloads",
        "privacy-automaticfiledownloads",
    ),
    ("PrivacyBackgroundApps", "privacy-backgroundapps"),
    (
        "PrivacyBroadFileSystemAccess",
        "privacy-broadfilesystemaccess",
    ),
    ("PrivacyCalendar", "privacy-calendar"),
    ("PrivacyCallHistory", "privacy-callhistory"),
    ("PrivacyContacts", "privacy-contacts"),
    ("PrivacyCustomPeripherals", "privacy-customdevices"),
    ("PrivacyDocuments", "privacy-documents"),
    ("PrivacyDownloadsFolder", "privacy-downloadsfolder"),
    ("PrivacyEmail", "privacy-email"),
    (
        "PrivacyForegroundTextAccess",
        "privacy-foregroundtextaccess",
    ),
    ("PrivacyGaze", "privacy-eyetracker"),
    ("PrivacyGeneral", "privacy-general"),
    (
        "PrivacyGraphicsCaptureProgrammatic",
        "privacy-graphicscaptureprogrammatic",
    ),
    (
        "PrivacyGraphicsCaptureWithoutBorder",
        "privacy-graphicscapturewithoutborder",
    ),
    ("PrivacyHumanPresence", "privacy-presencesensing"),
    ("PrivacyLocation", "privacy-location"),
    ("PrivacyMessaging", "privacy-messaging"),
    ("PrivacyMicrophone", "privacy-microphone"),
    ("PrivacyMotionData", "privacy-motion"),
    ("PrivacyMusicLibrary", "privacy-musiclibrary"),
    ("PrivacyNotifications", "privacy-notifications"),
    ("PrivacyPasskeys", "privacy-passkeys"),
    ("PrivacyPersonalization", "privacy-speechtyping"),
    ("PrivacyPhoneCall", "privacy-phonecalls"),
    ("PrivacyPictures", "privacy-pictures"),
    ("PrivacyRadios", "privacy-radios"),
    ("PrivacySIUFSettings", "privacy-feedback"),
    ("PrivacySpeech", "privacy-speech"),
    ("PrivacySystemAIModels", "privacy-systemaimodels"),
    ("PrivacyTasks", "privacy-tasks"),
    ("PrivacyVideos", "privacy-videos"),
    ("PrivacyVoiceActivation", "privacy-voiceactivation"),
    ("PrivacyWebcam", "privacy-webcam"),
    ("RadialController", "wheel"),
    ("RationalizedSearchSettings", "search"),
    ("RemoteDesktop", "remotedesktop"),
    ("RestoreMusUpdate", "windowsupdate"),
    ("RestoreOneBackup", "sync"),
    ("RestoreRestore", "recovery"),
    ("Resume", "system-resume"),
    ("SearchIndex", "search"),
    ("SearchPermissionsAndHistory", "search-permissions"),
    ("SecurityBaselineCheck", "security-baseline"),
    ("SecurityDeviceProtection", "security-deviceprotection"),
    ("SecurityVirusThreat", "security-virusandthreatprotection"),
    ("SharedExperiences", "crossdevice"),
    ("SignInOptions", "signinoptions"),
    ("Speech", "speech"),
    ("Start", "personalization-start"),
    ("Start2", "personalization-start"),
    ("Startup", "startupapps"),
    ("StorageSenseStorageOverview", "storagesense"),
    ("SystemComponents", "systemcomponents"),
    ("Taskbar", "taskbar"),
    ("Themes", "themes"),
    ("TimeRegionDateTime", "dateandtime"),
    ("TimeRegionKeyboard", "typing"),
    ("TimeRegionLanguage", "regionlanguage"),
    ("TimeRegionSpelling", "typing"),
    ("Troubleshoot", "troubleshoot"),
    ("Usb", "usb"),
    ("UserIntent", "deviceusage"),
    ("Video", "videoplayback"),
    ("WindowsDefender", "windowsdefender"),
    ("WorkAccess", "workplace"),
    ("YourFamilyGroup", "family-group"),
];

pub(super) fn link_of(page: &str) -> Option<&'static str> {
    let page = page.strip_prefix("SettingsPage")?;
    let index = LINKS.binary_search_by_key(&page, |(name, _)| name).ok()?;
    Some(LINKS[index].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_can_be_found() {
        assert!(LINKS.is_sorted_by_key(|(page, _)| page));
        assert_eq!(link_of("SettingsPageNetworkWiFi"), Some("network-wifi"));
        assert_eq!(link_of("SettingsPagePowerAndBattery"), Some("powersleep"));
        assert_eq!(link_of("SettingsPageOfTheFuture"), None);
        assert_eq!(link_of("NetworkWiFi"), None);
    }

    #[test]
    fn links_are_only_names() {
        for (page, link) in LINKS {
            let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            assert!(link.chars().all(is_plain), "{page}: {link}");
        }
    }
}

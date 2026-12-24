use oriel_core::settings::Settings;
use std::path::Path;

#[test]
fn miller_autofit_width_survives_settings_round_trip() {
    let mut settings = Settings::default();
    settings.set_string("MillerColumnWidthsJson", r#"{"C:\\old":127,"C:\\bad":119}"#);
    let mut widths = settings.miller_widths();
    assert_eq!(widths.get(Path::new(r"c:\OLD\")), Some(127.0));
    assert_eq!(widths.get(Path::new(r"C:\bad")), None);
    widths.set(Path::new(r"C:\new"), 120.0);
    settings.set_miller_widths(&widths);
    assert_eq!(
        settings.miller_widths().get(Path::new(r"c:\NEW")),
        Some(120.0)
    );
}

use oriel_core::{
    autostart::{describe, run_command, Facts, State},
    cli::Cli,
    identity::{effective_app_user_model_id, self_launch_args, CURRENT, DEV, RELEASE},
    launch::{Launch, Probe},
};
use std::path::Path;

fn parse(raw: &str) -> Result<Cli, String> {
    Cli::parse_command_line(&raw.encode_utf16().collect::<Vec<_>>(), &|_| None)
}

#[test]
fn scoped_aumid_is_valid_and_identity_names_are_distinct() {
    assert_ne!(DEV.app_user_model_id, RELEASE.app_user_model_id);
    assert_ne!(DEV.run_value_name, RELEASE.run_value_name);
    assert_eq!(effective_app_user_model_id(None), CURRENT.app_user_model_id);
    let scope = "demo59b";
    let expected = if cfg!(feature = "release") {
        "OrielFolder"
    } else {
        "OrielFolder.Dev.scope-demo59b"
    };
    assert_eq!(effective_app_user_model_id(Some(scope)), expected);
    assert_eq!(
        effective_app_user_model_id(Some("bad scope")),
        CURRENT.app_user_model_id
    );
    let max_scope = "a".repeat(32);
    let id = effective_app_user_model_id(Some(&max_scope));
    assert!(id.len() <= 128 && !id.contains(' '));
}

#[test]
fn startup_is_a_flag_without_a_launch_target() {
    let cli = parse("app.exe --startup").unwrap();
    assert!(cli.startup);
    assert_eq!(cli.launch, Launch::None);
    assert!(cli.folder.is_none());
}

#[test]
fn dev_overrides_are_validated_and_not_probed_as_targets() {
    let result = Cli::parse_tokens(
        [
            "--dev-scope",
            "demo59b",
            "--dev-localappdata",
            r"D:\isolated profile",
        ]
        .into_iter()
        .map(Into::into)
        .collect(),
        None,
        &mut |path| panic!("override probed as launch target: {path}"),
        &|_| None,
    );
    let raw =
        r#"app.exe --dev-scope demo59b --dev-localappdata "D:\isolated profile" --new-window"#;
    #[cfg(not(feature = "release"))]
    {
        let cli = result.unwrap();
        assert_eq!(cli.dev_scope.as_deref(), Some("demo59b"));
        assert_eq!(
            cli.dev_localappdata.as_deref(),
            Some(Path::new(r"D:\isolated profile"))
        );
        assert_eq!(cli.launch, Launch::None);
        assert_eq!(parse(raw).unwrap().launch, Launch::NewWindow);
    }
    #[cfg(feature = "release")]
    {
        assert!(result.is_err());
        assert!(parse(raw).is_err());
        assert!(parse(r"app.exe --dev-localappdata D:\isolated").is_err());
    }
    for input in [
        "app.exe --dev-scope",
        r#"app.exe --dev-scope "with space""#,
        "app.exe --dev-localappdata relative",
        r"app.exe --dev-localappdata D:relative",
        r#"app.exe --dev-localappdata D:\bad"quote"#,
    ] {
        assert!(parse(input).is_err(), "{input}");
    }
}

#[test]
fn dev_autostart_cli_only_accepts_the_dev_actions() {
    for value in ["on", "task", "off", "state"] {
        assert_eq!(
            parse(&format!("app.exe --dev-autostart {value}")).is_ok(),
            !cfg!(feature = "release")
        );
    }
    assert!(parse("app.exe --dev-autostart").is_err());
    assert!(parse("app.exe --dev-autostart toggle").is_err());
}

#[test]
fn run_command_and_scoped_arguments_use_the_raw_launch_quoting() {
    let base = Path::new(r"D:\isolated profile");
    let expected = if cfg!(feature = "release") {
        ""
    } else {
        r#" --dev-scope test59 --dev-localappdata "D:\isolated profile""#
    };
    assert_eq!(
        self_launch_args(Some("test59"), Some(base)).unwrap(),
        expected
    );
    assert_eq!(self_launch_args(None, Some(base)).unwrap(), "");
    assert_eq!(
        run_command(
            Path::new(r"D:\Program Files\Oriel\OrielFolderDev.exe"),
            expected
        )
        .unwrap(),
        format!(r#""D:\Program Files\Oriel\OrielFolderDev.exe" --startup{expected}"#)
    );
    assert!(run_command(Path::new(r#"D:\bad"exe"#), "").is_err());
    #[cfg(not(feature = "release"))]
    assert!(self_launch_args(Some("test59"), Some(Path::new(r#"D:\bad"dir"#))).is_err());

    let raw = format!(r#"app.exe{expected} "D:\a folder\""#);
    let units = raw.encode_utf16().collect::<Vec<_>>();
    let args = oriel_core::launch::tokenize(&units)
        .into_iter()
        .skip(1)
        .map(|t| t.text.into())
        .collect();
    let cli = Cli::parse_tokens(
        args,
        Some(&units),
        &mut |path| {
            assert_eq!(path, r"D:\a folder\");
            Probe::Dir
        },
        &|_| None,
    )
    .unwrap();
    assert_eq!(cli.launch, Launch::Folder(r"D:\a folder\".into()));
}

#[test]
fn autostart_state_precedence_and_descriptors() {
    use State::*;
    let facts = Facts {
        exe_available: true,
        ..Facts::default()
    };
    let on = Facts {
        run_present: true,
        ..facts
    };
    let user = Facts {
        user_disabled: true,
        ..on
    };
    let forced = Facts {
        policy_enabled: true,
        ..user
    };
    let blocked = Facts {
        policy_disabled: true,
        ..forced
    };
    for (facts, state, on, changeable) in [
        (facts, Disabled, false, true),
        (on, Enabled, true, true),
        (user, DisabledByUser, false, false),
        (forced, EnabledByPolicy, true, false),
        (blocked, DisabledByPolicy, false, false),
        (
            Facts {
                exe_available: false,
                ..blocked
            },
            Unavailable,
            false,
            false,
        ),
    ] {
        assert_eq!(describe(Ok(facts)), state);
        assert_eq!((state.on(), state.changeable()), (on, changeable));
    }
    assert_eq!(
        describe(Err(std::io::Error::other("read failed"))),
        Unavailable
    );
}

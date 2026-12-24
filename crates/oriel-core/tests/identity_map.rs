use oriel_core::identity::{DEV, RELEASE};
use std::{collections::BTreeMap, fs, path::Path};

// Read the literal hashtables without executing PowerShell.
fn fields(row: &str) -> BTreeMap<&str, &str> {
    row.split(';')
        .map(|entry| {
            let (key, value) = entry.split_once('=').unwrap();
            let value = value
                .trim()
                .strip_prefix('\'')
                .unwrap()
                .strip_suffix('\'')
                .unwrap();
            (key.trim(), value)
        })
        .collect()
}

#[test]
fn build_identity_map_matches_both_identities() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/build-support/identity-map.ps1");
    let script = fs::read_to_string(path).unwrap();
    let x86 = fields(
        script
            .split_once("proxy32 = @{")
            .unwrap()
            .1
            .split_once('}')
            .unwrap()
            .0,
    );
    assert_eq!(x86["Dev"], DEV.filedlg_proxy32_dll_name);
    assert_eq!(x86["Release"], RELEASE.filedlg_proxy32_dll_name);
    assert_eq!(
        x86["Cargo"],
        format!(
            "i686-pc-windows-msvc/release/{}",
            oriel_core::identity::CARGO_FILEDLG_PROXY_DLL
        )
    );
    let bins: Vec<_> = script
        .lines()
        .filter_map(|line| line.trim().strip_prefix("@{")?.strip_suffix('}'))
        .map(fields)
        .collect();
    for (name, identity) in [("Dev", DEV), ("Release", RELEASE)] {
        let proxy = fields(
            script
                .split_once("proxy = @{")
                .unwrap()
                .1
                .split_once('}')
                .unwrap()
                .0,
        );
        assert_eq!(
            proxy["Cargo"],
            oriel_core::identity::CARGO_FILEDLG_PROXY_DLL
        );
        assert_eq!(proxy[name], identity.filedlg_proxy_dll_name);
        let mappings: Vec<_> = bins.iter().map(|row| (row["Cargo"], row[name])).collect();
        assert_eq!(mappings, identity.exe_mapping(), "{name}");
        let (_, block) = script.split_once(&format!("{name} = @{{")).unwrap();
        let actual = fields(block.split_once('}').unwrap().0);
        assert_eq!(
            actual,
            BTreeMap::from([
                ("display_name", identity.display_name),
                ("app_user_model_id", identity.app_user_model_id),
                ("run_value_name", identity.run_value_name),
                ("mutex_name", identity.mutex_name),
                ("hub_class", identity.hub_class),
                ("exit_for_update", identity.exit_for_update),
                ("archive_staging_prefix", identity.archive_staging_prefix),
                ("archive_open_dir", identity.archive_open_dir),
                ("archive_preview_dir", identity.archive_preview_dir),
                ("data_dir_name", identity.data_dir_name),
                ("product_id", identity.product_id),
            ]),
            "{name}"
        );
    }
}

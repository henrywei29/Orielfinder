//! Shared by the four Windows binary build scripts, without build dependencies.
use std::{env, fs, path::PathBuf, process::Command};

fn sdk_rc() -> Option<PathBuf> {
    let query = Command::new("reg.exe")
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Windows Kits\Installed Roots",
            "/v",
            "KitsRoot10",
        ])
        .output()
        .ok()?;
    if !query.status.success() {
        return None;
    }
    let output = String::from_utf8_lossy(&query.stdout);
    let root = output.lines().find_map(|line| {
        line.trim_start()
            .strip_prefix("KitsRoot10")?
            .trim_start()
            .strip_prefix("REG_SZ")
            .map(str::trim)
    })?;
    fs::read_dir(PathBuf::from(root).join("bin"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let version = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let rc = entry.path().join("x64/rc.exe");
            rc.is_file().then_some((version, rc))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, rc)| rc)
}

pub fn embed() {
    println!("cargo:rerun-if-changed=../../tools/build-support/win_resource.rs");
    println!("cargo:rerun-if-env-changed=RC");
    let release = env::var_os("CARGO_FEATURE_RELEASE").is_some();
    let (product, stem) = if release {
        ("OrielFolder", "OrielFolder")
    } else {
        ("OrielFolder Dev", "OrielFolderDev")
    };
    let (suffix, description) = match env!("CARGO_PKG_NAME") {
        "oriel-app" => ("", ""),
        "oriel-thumbhost" => (".Thumbs", " Thumbnail Host"),
        "oriel-browserhost" => (".BrowserHost", " Browser Host"),
        "oriel-pdfhost" => (".PdfHost", " PDF Host"),
        "oriel-officehost" => (".OfficeHost", " Office Host"),
        other => panic!("No Windows resource identity for {other}"),
    };
    let filename = format!("{stem}{suffix}.exe");
    let major = env!("CARGO_PKG_VERSION_MAJOR");
    let minor = env!("CARGO_PKG_VERSION_MINOR");
    let patch = env!("CARGO_PKG_VERSION_PATCH");
    let version = format!("{major}.{minor}.{patch}");
    let product_suffix = if release { ".0" } else { "" };
    let mut source = format!(
        r#"#pragma code_page(65001)
1 VERSIONINFO
 FILEVERSION {major},{minor},{patch},0
 PRODUCTVERSION {major},{minor},{patch},0
 FILEOS 0x40004
 FILETYPE 1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "OrielFolder"
            VALUE "LegalCopyright", "© 2026 OrielFolder"
            VALUE "ProductName", "{product}"
            VALUE "FileDescription", "{product}{description}"
            VALUE "InternalName", "{filename}"
            VALUE "OriginalFilename", "{filename}"
            VALUE "FileVersion", "{version}.0"
            VALUE "ProductVersion", "{version}{product_suffix}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    if suffix.is_empty() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.ancestors().nth(2).expect("workspace root");
        let icon = root.join("assets/product-icons/blue.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        let path = icon.to_string_lossy().replace('\\', "/");
        source.push_str(&format!("1 ICON \"{path}\"\n"));
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let rc = out.join("version.rc");
    let res = out.join("version.res");
    fs::write(&rc, source).expect("write Windows resource script");
    let compiler = env::var_os("RC")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(sdk_rc)
        .unwrap_or_else(|| "rc.exe".into());
    let status = Command::new(compiler)
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg(&rc)
        .status()
        .expect("Cannot run rc.exe. Set RC, install the Windows 10/11 SDK, or add rc.exe to PATH");
    assert!(
        status.success(),
        "rc.exe failed for {}: {status}",
        rc.display()
    );
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

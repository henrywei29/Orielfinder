use oriel_core::{
    json::{self, Value},
    third_party::Manifest,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::PathBuf,
    process::Command,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn checked_in_assets_and_vendor_files_keep_their_original_bytes() {
    let mut paths = Vec::new();
    let mut expected = Vec::new();
    for dir in ["assets", "vendor/pdfium-8138", "vendor/otterzip"] {
        let sums = fs::read_to_string(root().join(dir).join("SHA256SUMS")).unwrap();
        assert!(!sums.is_empty(), "{dir}/SHA256SUMS is empty");
        for line in sums.lines() {
            let (hash, file) = line.split_once(" *").expect("SHA256SUMS entry");
            paths.push(format!("{dir}/{file}"));
            expected.push(hash.to_owned());
        }
    }

    // Use the same Get-FileHash as tools/gen-third-party.ps1, in one process.
    // Pass filenames as data, never PowerShell source. Keep one result per file.
    let output = Command::new("powershell.exe")
        .current_dir(root())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
            foreach ($path in (ConvertFrom-Json $env:ORIEL_SUM_PATHS)) {
                try { (Get-FileHash -LiteralPath $path -Algorithm SHA256 -ErrorAction Stop).Hash }
                catch { 'unreadable' }
            }
        "#,
        ])
        .env("ORIEL_SUM_PATHS", json::to_string(&paths).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let hashes = String::from_utf8(output.stdout).unwrap();
    assert_eq!(hashes.lines().count(), paths.len());
    let mismatches: Vec<_> = paths
        .iter()
        .zip(expected)
        .zip(hashes.lines())
        .filter_map(|((path, hash), actual)| (!hash.eq_ignore_ascii_case(actual)).then_some(path))
        .collect();
    assert!(mismatches.is_empty(), "SHA256SUMS mismatch: {mismatches:?}");

    let repo = match Command::new("git")
        .current_dir(root())
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        result => result.unwrap(),
    };
    if !repo.status.success() && !root().join(".git").exists()
        || repo.stdout.trim_ascii() == b"false"
    {
        return;
    }
    assert!(
        repo.status.success(),
        "{}",
        String::from_utf8_lossy(&repo.stderr)
    );
    paths.extend(
        [
            "assets/SHA256SUMS",
            "vendor/pdfium-8138/SHA256SUMS",
            "vendor/otterzip/SHA256SUMS",
        ]
        .map(String::from),
    );
    let attrs = Command::new("git")
        .current_dir(root())
        .args(["check-attr", "text", "--"])
        .args(&paths)
        .output()
        .unwrap();
    assert!(
        attrs.status.success(),
        "{}",
        String::from_utf8_lossy(&attrs.stderr)
    );
    let attrs = String::from_utf8(attrs.stdout).unwrap();
    let wrong: Vec<_> = attrs
        .lines()
        .filter(|line| !line.ends_with(": text: unset"))
        .collect();
    assert!(
        wrong.is_empty() && attrs.lines().count() == paths.len(),
        "assets/** and vendor/** require -text: 这些文件按字节校验，不能转换换行。{wrong:?}"
    );
}

#[test]
fn parser_rejects_empty_duplicate_and_escaping_entries() {
    let valid = r#"{"format":1,"entries":[{"component":"a","version":"1","license":"MIT","category":"crate","texts":["texts/MIT.txt"],"homepage":"","repository":""}]}"#;
    let parsed = Manifest::parse(valid).unwrap();
    assert_eq!(parsed.entries.len(), 1);
    assert_eq!(parsed.crates(), 1);
    for path in [
        "../LICENSE",
        "D:/secret",
        "texts/../../LICENSE",
        "texts\\MIT.txt",
    ] {
        assert!(Manifest::parse(&valid.replace("texts/MIT.txt", path)).is_err());
    }
    assert!(Manifest::parse(&valid.replace("\"MIT\"", "\"\"")).is_err());
    let mut duplicate: Value = json::from_str(valid).unwrap();
    let entry = duplicate["entries"][0].clone();
    duplicate["entries"].as_array_mut().unwrap().push(entry);
    assert!(Manifest::parse(&duplicate.to_string()).is_err());
}

#[test]
fn checked_in_inventory_exactly_covers_shipped_normal_dependency_closure_offline() {
    let root = root();
    let manifest = Manifest::load(&root.join("assets/licenses")).unwrap();
    let output = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--offline",
            "--filter-platform",
            "x86_64-pc-windows-msvc",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = json::from_slice(&output.stdout).unwrap();
    let packages: BTreeMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["id"].as_str().unwrap(), p))
        .collect();
    let nodes: BTreeMap<_, _> = metadata["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();
    let workspace: BTreeSet<_> = metadata["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let mut queue: VecDeque<_> = packages
        .iter()
        .filter(|(_, p)| {
            [
                "oriel-app",
                "oriel-thumbhost",
                "oriel-pdfhost",
                "oriel-officehost",
            ]
            .contains(&p["name"].as_str().unwrap())
        })
        .map(|(id, _)| *id)
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        for dep in nodes[id]["deps"].as_array().unwrap() {
            let target = dep["pkg"].as_str().unwrap();
            let normal = dep["dep_kinds"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k["kind"].is_null());
            let macro_only = packages[target]["targets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| {
                    t["kind"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|k| k == "proc-macro")
                });
            if normal && !macro_only {
                queue.push_back(target);
            }
        }
    }
    let expected: BTreeMap<_, _> = seen
        .into_iter()
        .filter(|id| !workspace.contains(id))
        .map(|id| {
            let p = packages[id];
            (
                (p["name"].as_str().unwrap(), p["version"].as_str().unwrap()),
                p["license"].as_str().unwrap().replace('/', " OR "),
            )
        })
        .collect();
    let actual: BTreeMap<_, _> = manifest
        .entries
        .iter()
        .filter(|e| e.category == "crate")
        .map(|e| {
            (
                (e.component.as_str(), e.version.as_str()),
                e.license.clone(),
            )
        })
        .collect();
    assert_eq!(
        actual, expected,
        "Regenerate and review tools/gen-third-party.ps1 output"
    );
    assert!(manifest.crates() >= 150);
    for component in [
        "PDFium",
        "OtterZip",
        "UnRAR",
        "Inter",
        "Geist",
        "NotoSansSC",
        "Pretendard",
        "Remix Icon",
        "Phosphor Icons",
        "Tabler Icons",
        "pinyin-data",
    ] {
        assert!(
            manifest
                .entries
                .iter()
                .any(|e| e.component == component && e.category != "crate"),
            "{component}"
        );
    }
    let sums = fs::read_to_string(root.join("assets/SHA256SUMS")).unwrap();
    assert!(sums
        .lines()
        .any(|line| line.ends_with(" *licenses/third-party.json")));
    for entry in &manifest.entries {
        assert!(!entry.license.is_empty());
        for path in &entry.texts {
            assert!(root.join("assets/licenses").join(path).is_file(), "{path}");
            assert!(
                sums.lines()
                    .any(|line| line.ends_with(&format!(" *licenses/{path}"))),
                "{path}"
            );
        }
    }
    let index = manifest
        .entries
        .iter()
        .position(|e| e.component == "PDFium")
        .unwrap();
    assert!(!manifest
        .text(&root.join("assets/licenses"), index)
        .unwrap()
        .is_empty());

    // A present but incorrectly assigned text would pass the path checks above.
    // Require exact bundled notices under their actual component as well.
    let exact = |component: &str, source: PathBuf| {
        let bytes = fs::read(&source).unwrap();
        let entry = manifest
            .entries
            .iter()
            .find(|e| e.component == component)
            .unwrap();
        assert!(
            entry
                .texts
                .iter()
                .any(|p| fs::read(root.join("assets/licenses").join(p)).unwrap() == bytes),
            "{component}: {}",
            source.display()
        );
    };
    exact("PDFium", root.join("vendor/pdfium-8138/LICENSE"));
    for file in fs::read_dir(root.join("vendor/pdfium-8138/licenses")).unwrap() {
        exact("PDFium", file.unwrap().path());
    }
    exact("OtterZip", root.join("vendor/otterzip/VERSION.txt"));
    exact("OtterZip", root.join("vendor/otterzip/README.md"));
    exact("UnRAR", root.join("vendor/otterzip/UNRAR-LICENSE.txt"));
    for font in ["Inter", "Geist", "NotoSansSC", "Pretendard"] {
        exact(font, root.join(format!("assets/fonts/{font}-LICENSE.txt")));
    }
    for (name, folder) in [
        ("Remix Icon", "remix"),
        ("Phosphor Icons", "phosphor"),
        ("Tabler Icons", "tabler"),
    ] {
        exact(
            name,
            root.join(format!("assets/iconpacks/{folder}/LICENSE.txt")),
        );
    }
    let pinyin = packages.values().find(|p| p["name"] == "pinyin").unwrap();
    exact(
        "pinyin-data",
        PathBuf::from(pinyin["manifest_path"].as_str().unwrap())
            .parent()
            .unwrap()
            .join("LICENSE"),
    );
}

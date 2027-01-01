//! Called by the settings worker only. The host never registers itself.
use super::*;
use oriel_core::{build_info::is_dev, identity::Identity};
use std::path::PathBuf;
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
        System::Registry::*,
    },
};

// The previous bundle used the application version in the manifest and in
// its idle-reload check. Keep the reload version increasing across that upgrade.
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), ".1");
const SOURCE: &str = include_str!("../../../browser-extension/manifest.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    Edge,
    Chrome,
}

impl Browser {
    fn key(self, root: &str) -> io::Result<HSTRING> {
        if root.is_empty() || root.contains('\0') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let path = match self {
            Self::Edge => r"Microsoft\Edge",
            Self::Chrome => r"Google\Chrome",
        };
        Ok(HSTRING::from(format!(
            r"{root}\{path}\NativeMessagingHosts\{}",
            CURRENT.browser_host
        )))
    }
}

fn description(paths: &AppPaths) -> PathBuf {
    paths.data.join("browser-host.json")
}

fn manifest(exe: &Path) -> Value {
    json!({"name":CURRENT.browser_host,"description":"OrielFolder","path":exe,"type":"stdio","allowed_origins":[origin()]})
}

fn extension_manifest(dev: bool) -> io::Result<Vec<u8>> {
    let mut manifest: Value = serde_json::from_str(SOURCE)?;
    if dev {
        manifest["name"] = json!("OrielFolder Dev");
        manifest["permissions"]
            .as_array_mut()
            .ok_or(io::ErrorKind::InvalidData)?
            .push(json!("management"));
    } else {
        manifest["key"] = json!(include_str!("../../../browser-extension/release.pub").trim());
    }
    Ok(serde_json::to_vec(&manifest)?)
}

fn shared_files(mut file: impl FnMut(&str, &[u8]) -> io::Result<()>) -> io::Result<()> {
    macro_rules! assets {
        ($($file:literal),+) => { $(
            file($file,include_bytes!(concat!("../../../browser-extension/",$file)))?;
        )+ };
    }
    assets!(
        "worker.js",
        "logic.mjs",
        "takeover.mjs",
        "bubble.mjs",
        "forms.mjs",
        "arrivals.mjs",
        "sites.mjs",
        "popup.css",
        "popup.js"
    );
    macro_rules! locales {
        ($($lang:literal),+) => { $(
            file(concat!("_locales/", $lang, "/messages.json"),include_bytes!(concat!("../../../browser-extension/_locales/",$lang,"/messages.json")))?;
        )+ };
    }
    locales!("en", "de", "es", "fr", "ja", "ko", "pl", "pt_BR", "zh_CN", "zh_TW");
    Ok(())
}

fn bundle_dev_icons(mut file: impl FnMut(&str, &[u8]) -> io::Result<()>) -> io::Result<()> {
    macro_rules! icon {
        ($name:literal) => {
            file(
                $name,
                include_bytes!(concat!("../../../browser-extension/dev-icons/", $name)),
            )
        };
    }
    icon!("16.png")?;
    icon!("32.png")?;
    icon!("48.png")?;
    icon!("128.png")
}

fn bundle_release_icons(mut file: impl FnMut(&str, &[u8]) -> io::Result<()>) -> io::Result<()> {
    // The product ICO already contains native-size PNG frames.
    let ico = include_bytes!("../../../assets/product-icons/blue.ico");
    for entry in ico[6..]
        .as_chunks::<16>()
        .0
        .iter()
        .take(u16::from_le_bytes([ico[4], ico[5]]) as usize)
    {
        if matches!(entry[0], 16 | 32 | 48 | 128) {
            let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let start = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            file(&format!("{}.png", entry[0]), &ico[start..start + size])?;
        }
    }
    Ok(())
}

fn bundled_files(
    identity: &Identity,
    mut file: impl FnMut(&str, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let dev = is_dev(identity);
    file("manifest.json", &extension_manifest(dev)?)?;
    let config = format!(
        "export const hostName = '{}', version = '{VERSION}';\n",
        identity.browser_host
    );
    file("config.js", config.as_bytes())?;
    shared_files(&mut file)?;

    const POPUP: &str = include_str!("../../../browser-extension/popup.html");
    if dev {
        file(
            "turn.mjs",
            include_bytes!("../../../browser-extension/dev-turn.mjs"),
        )?;
        file(
            "dev.mjs",
            include_bytes!("../../../browser-extension/dev.mjs"),
        )?;
        let popup = format!("{POPUP}<script type=\"module\" src=\"dev.mjs\"></script>\n");
        file("popup.html", popup.as_bytes())?;
        bundle_dev_icons(file)
    } else {
        file(
            "turn.mjs",
            include_bytes!("../../../browser-extension/turn.mjs"),
        )?;
        file("popup.html", POPUP.as_bytes())?;
        bundle_release_icons(file)
    }
}

fn matches_bundle(dir: &Path) -> bool {
    bundled_files(CURRENT, |relative, expected| {
        let path = dir.join(relative);
        if fs::metadata(&path)?.len() != expected.len() as u64 || fs::read(path)? != expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    })
    .is_ok()
}

fn install_files(paths: &AppPaths, exe: &Path) -> io::Result<PathBuf> {
    if !exe.is_absolute() || !exe.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let live = paths.data.join("browser-extension");
    let staged = paths.data.join("browser-extension.new");
    let backup = paths.data.join("browser-extension.old");
    if backup.try_exists()? && !live.try_exists()? {
        fs::rename(&backup, &live)?
    }
    for scratch in [&staged, &backup] {
        if scratch.try_exists()? {
            fs::remove_dir_all(scratch)?
        }
    }
    fs::create_dir(&staged)?;
    bundled_files(CURRENT, |relative, bytes| {
        let path = staged.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)
    })?;
    let tmp = stage_description(paths, exe)?;
    let previous = live.try_exists()?;
    if previous {
        fs::rename(&live, &backup)?
    }
    if let Err(error) = fs::rename(&staged, &live) {
        if previous {
            fs::rename(&backup, &live)?
        }
        return Err(error);
    }
    if let Err(error) = fs::rename(tmp, description(paths)) {
        fs::rename(&live, &staged)?;
        if previous {
            fs::rename(&backup, &live)?;
        }
        return Err(error);
    }
    if previous {
        let _ = fs::remove_dir_all(backup);
    }
    Ok(live)
}

fn stage_description(paths: &AppPaths, exe: &Path) -> io::Result<PathBuf> {
    let tmp = paths.data.join("browser-host.new");
    fs::write(&tmp, serde_json::to_vec(&manifest(exe))?)?;
    Ok(tmp)
}

/// Only App Paths, never PATH or a command line from a file association.
pub fn browser_path(browser: Browser) -> Option<PathBuf> {
    let name = match browser {
        Browser::Edge => "msedge.exe",
        Browser::Chrome => "chrome.exe",
    };
    let key = HSTRING::from(format!(
        r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}"
    ));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|hive| registry_path(hive, &key).ok().flatten())
        .map(|p| PathBuf::from(p.to_string_lossy().trim_matches('"')))
        .find(|p| {
            p.is_absolute()
                && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name))
                && p.is_file()
        })
}

fn registration(key: &HSTRING) -> io::Result<Option<PathBuf>> {
    registry_path(HKEY_CURRENT_USER, key)
}

fn registry_path(hive: HKEY, key: &HSTRING) -> io::Result<Option<PathBuf>> {
    let mut buf = vec![0u16; 32768];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: predefined hive, terminated key and writable UTF-16 buffer of len bytes.
    let code = unsafe {
        RegGetValueW(
            hive,
            key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    code.ok().map_err(io::Error::other)?;
    let text = String::from_utf16(&buf[..(len as usize / 2).saturating_sub(1)])
        .map_err(io::Error::other)?;
    Ok(Some(text.into()))
}

pub fn registered(paths: &AppPaths, root: &str, browser: Browser) -> io::Result<bool> {
    Ok(owns(paths, registration(&browser.key(root)?)?.as_deref()))
}

fn owns(paths: &AppPaths, registered: Option<&Path>) -> bool {
    registered == Some(description(paths).as_path())
}

/// root is relative to HKCU, e.g. Software. Pass the installed sibling executable.
pub fn prepare(paths: &AppPaths, root: &str, browser: Browser, exe: &Path) -> io::Result<PathBuf> {
    let _guard = writer(paths)?;
    let key = browser.key(root)?;
    let file = description(paths);
    if registration(&key)?.is_some_and(|other| other != file) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let live = install_files(paths, exe)?;
    let value = HSTRING::from(file.as_os_str());
    // SAFETY: terminated path including NUL, one identity-specific default value.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            PCWSTR::null(),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() as u32 + 1) * 2,
        )
    }
    .ok()
    .map_err(io::Error::other)?;
    Ok(live)
}

pub fn update(paths: &AppPaths, exe: &Path) -> io::Result<()> {
    if !description(paths).try_exists()? {
        return Ok(());
    }
    let _guard = writer(paths)?;
    let current = disk_version(paths);
    let numbers = |s: &str| {
        s.split('.')
            .filter_map(|n| n.parse::<u16>().ok())
            .collect::<Vec<_>>()
    };
    let version = numbers(&current).cmp(&numbers(VERSION));
    if version.is_lt()
        || (version.is_eq() && !matches_bundle(&paths.data.join("browser-extension")))
    {
        install_files(paths, exe)?;
    } else if exe.is_file() && read(&description(paths)) != manifest(exe) {
        fs::rename(stage_description(paths, exe)?, description(paths))?;
    }
    Ok(())
}

fn empty_key(subkeys: u32, values: u32) -> bool {
    subkeys == 0 && values == 0
}

fn remove_empty_key(key: &HSTRING) -> io::Result<()> {
    let mut handle = HKEY::default();
    let (mut subkeys, mut values) = (0, 0);
    // SAFETY: inspect only the verified host key. Close the handle even on query failure.
    unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, key, 0, KEY_READ, &mut handle)
            .ok()
            .map_err(io::Error::other)?;
        let result = RegQueryInfoKeyW(
            handle,
            windows::core::PWSTR::null(),
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        );
        let _ = RegCloseKey(handle);
        result.ok().map_err(io::Error::other)?;
        if empty_key(subkeys, values) {
            RegDeleteKeyW(HKEY_CURRENT_USER, key)
                .ok()
                .map_err(io::Error::other)?;
        }
    }
    Ok(())
}

pub fn remove(paths: &AppPaths, root: &str, browser: Browser) -> io::Result<()> {
    let _guard = writer(paths)?;
    let key = browser.key(root)?;
    if registered(paths, root, browser)? {
        // SAFETY: delete only the previously compared default value. Preserve sibling values.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, PCWSTR::null()) }
            .ok()
            .map_err(io::Error::other)?;
        remove_empty_key(&key)?;
    }
    // If the browser or another app changed the key, still forget our stale hello.
    let other = match browser {
        Browser::Edge => Browser::Chrome,
        Browser::Chrome => Browser::Edge,
    };
    forget_browser(paths, browser, registered(paths, root, other)?)
}

fn forget_browser(paths: &AppPaths, browser: Browser, keep_files: bool) -> io::Result<()> {
    let mut links = read(&paths.browser_link());
    if let Some(map) = links.as_object_mut() {
        map.remove(match browser {
            Browser::Edge => "edge",
            Browser::Chrome => "chrome",
        });
    }
    paths.save_browser_link(&serde_json::to_vec(&links)?)?;
    if !keep_files {
        for name in [
            "browser-extension",
            "browser-extension.old",
            "browser-extension.new",
        ] {
            let dir = paths.data.join(name);
            if dir.try_exists()? {
                fs::remove_dir_all(dir)?;
            }
        }
        if description(paths).try_exists()? {
            fs::remove_file(description(paths))?
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::identity::{DEV, RELEASE};
    use std::collections::BTreeMap;

    fn bundle(identity: &Identity) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        bundled_files(identity, |name, bytes| {
            assert!(files.insert(name.to_owned(), bytes.to_vec()).is_none());
            Ok(())
        })
        .unwrap();
        files
    }

    #[test]
    fn only_dev_bundles_the_release_switch() {
        let dev = bundle(&DEV);
        let release = bundle(&RELEASE);
        assert_eq!(dev.len(), 28);
        assert_eq!(release.len(), 27);
        assert_eq!(
            dev["dev.mjs"],
            include_bytes!("../../../browser-extension/dev.mjs").as_slice()
        );
        assert!(!release.contains_key("dev.mjs"));
        assert!(!dev.contains_key("dev-turn.mjs"));
        assert!(!release.contains_key("dev-turn.mjs"));
        assert_eq!(
            dev["turn.mjs"],
            fs::read("../../browser-extension/dev-turn.mjs").unwrap()
        );

        let popup = include_str!("../../../browser-extension/popup.html");
        assert_eq!(release["popup.html"], popup.as_bytes());
        assert_eq!(
            dev["popup.html"],
            format!("{popup}<script type=\"module\" src=\"dev.mjs\"></script>\n").as_bytes()
        );
        for (name, bytes) in &release {
            let content = String::from_utf8_lossy(bytes);
            for dev_only in [
                "management",
                RELEASE.extension_id,
                "dev.mjs",
                "dev-turn.mjs",
            ] {
                assert!(!content.contains(dev_only), "{name} contains {dev_only}");
            }
            if matches!(name.as_str(), "config.js" | "manifest.json") || name.ends_with(".png") {
                continue;
            }
            let source = fs::read(Path::new("../../browser-extension").join(name)).unwrap();
            assert!(bytes == &source, "{name}");
            if !matches!(name.as_str(), "popup.html" | "turn.mjs") {
                assert!(dev[name] == source, "{name}");
            }
        }
        check_manifests(&dev["manifest.json"], &release["manifest.json"]);
        check_config(&dev, &DEV);
        check_config(&release, &RELEASE);
        check_icons(&dev, &release);
    }

    fn check_manifests(dev: &[u8], release: &[u8]) {
        let mut original: Value = serde_json::from_str(SOURCE).unwrap();
        assert_eq!(original["version"], "1.3.5");
        assert_eq!(original["name"], "__MSG_title__");
        let permissions = original["permissions"].as_array().unwrap();
        assert!(!permissions.contains(&json!("management")));
        let dev: Value = serde_json::from_slice(dev).unwrap();
        assert_eq!(dev["name"], "OrielFolder Dev");
        assert_eq!(dev["version"], original["version"]);
        assert!(dev["key"] == original["key"]);
        let mut expected = permissions.clone();
        expected.push(json!("management"));
        assert_eq!(dev["permissions"], Value::Array(expected));

        original["key"] = json!(include_str!("../../../browser-extension/release.pub").trim());
        assert!(release == serde_json::to_vec(&original).unwrap());
    }

    fn check_config(files: &BTreeMap<String, Vec<u8>>, identity: &Identity) {
        let config = format!(
            "export const hostName = '{}', version = '{VERSION}';\n",
            identity.browser_host
        );
        assert_eq!(files["config.js"], config.as_bytes());
    }

    fn check_icons(dev: &BTreeMap<String, Vec<u8>>, release: &BTreeMap<String, Vec<u8>>) {
        let ico = fs::read("../../assets/product-icons/blue.ico").unwrap();
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let (entries, _) = ico[6..6 + count * 16].as_chunks::<16>();
        for size in [16, 32, 48, 128] {
            let name = format!("{size}.png");
            let source =
                fs::read(Path::new("../../browser-extension/dev-icons").join(&name)).unwrap();
            assert!(dev[&name] == source, "Dev {name} differs from dev-icons");

            let entry = entries.iter().find(|e| e[..2] == [size, size]).unwrap();
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let start = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            assert!(
                release[&name] == ico[start..start + len],
                "Release {name} differs from blue.ico"
            );
            for png in [&dev[&name], &release[&name]] {
                assert!(png.starts_with(b"\x89PNG"));
                assert_eq!([png[19], png[23]], [size, size]);
            }
        }
    }

    #[test]
    fn installed_worker_has_all_its_relative_imports() {
        let dir = oriel_core::test_root::TestDir::new("browser", "worker-imports");
        let paths = AppPaths::from_local_app_data(dir.path());
        fs::create_dir_all(&paths.data).unwrap();
        let live = install_files(&paths, &std::env::current_exe().unwrap()).unwrap();
        let mut modules = vec![live.join("worker.js")];
        let mut visited = std::collections::HashSet::new();
        while let Some(path) = modules.pop() {
            let path = path.canonicalize().unwrap_or_else(|error| {
                panic!("missing installed module {}: {error}", path.display())
            });
            if !visited.insert(path.clone()) {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            for line in source
                .lines()
                .filter_map(|line| line.trim_start().strip_prefix("import "))
            {
                let import = line.split(['\'', '"']).nth(1).expect("module specifier");
                if import.starts_with("./") || import.starts_with("../") {
                    modules.push(path.parent().unwrap().join(import));
                }
            }
        }
    }

    #[test]
    fn same_version_changes_and_moved_host_are_repaired() {
        let dir = oriel_core::test_root::TestDir::new("browser", "repair");
        let paths = AppPaths::from_local_app_data(dir.path());
        let exe = std::env::current_exe().unwrap();
        fs::create_dir_all(&paths.data).unwrap();
        let live = install_files(&paths, &exe).unwrap();
        let worker = live.join("worker.js");
        let expected = fs::read(&worker).unwrap();
        fs::write(&worker, b"obsolete").unwrap();
        update(&paths, &exe).unwrap();
        assert!(fs::read(&worker).unwrap() == expected);
        fs::write(description(&paths), b"{}").unwrap();
        update(&paths, &exe).unwrap();
        assert_eq!(read(&description(&paths)), manifest(&exe));
    }

    #[test]
    fn incomplete_preparation_preserves_the_live_directory() {
        let dir = oriel_core::test_root::TestDir::new("browser", "incomplete");
        let paths = AppPaths::from_local_app_data(dir.path());
        fs::create_dir_all(&paths.data).unwrap();
        let exe = std::env::current_exe().unwrap();
        let live = install_files(&paths, &exe).unwrap();
        let worker = live.join("worker.js");
        fs::write(&worker, b"older worker").unwrap();
        fs::create_dir(paths.data.join("browser-host.new")).unwrap();
        assert!(install_files(&paths, &exe).is_err());
        assert_eq!(fs::read(worker).unwrap(), b"older worker");
        assert_eq!(read(&description(&paths)), manifest(&exe));
    }

    #[test]
    fn m10test_installer_restricts_cleanup_and_defers_setup() {
        let script = include_str!("../../../tools/installer/OrielFolder.iss");
        assert!(script.contains(r#"#define BrowserRoot "Software\OrielFolderDevTest\m10-2""#));
        assert!(script.contains(r#"#define BrowserHost "com.orielfolder.downloads_dev""#));
        assert!(script.contains(
            r#"Name: "browserextension"; Description: "{cm:BrowserTask}"; Flags: unchecked"#
        ));
        assert_eq!(script.matches(".BrowserTask=").count(), 10);
        let setup = script
            .split_once("procedure RecordBrowserSetup;")
            .unwrap()
            .1
            .split_once("procedure CurStepChanged")
            .unwrap()
            .0;
        assert!(setup.contains("if WizardSilent or not WizardIsTaskSelected('browserextension')"));
        assert!(setup.contains("SaveStringToFile(Pending, '', False)"));
        assert!(!setup.contains("RegWrite"));
        let cleanup = script
            .split_once("procedure RemoveBrowserRegistration(")
            .unwrap()
            .1
            .split_once("procedure CleanupArchive")
            .unwrap()
            .0;
        assert!(
            cleanup.find("CompareText(Value, Manifest) <> 0").unwrap()
                < cleanup.find("RegDeleteValue(HKCU, Key, '')").unwrap()
        );
        assert!(cleanup.contains("RegDeleteKeyIfEmpty"));
        assert!(!cleanup.contains("RegDeleteKeyIncludingSubkeys"));
        for browser in [Browser::Edge, Browser::Chrome] {
            let key = browser
                .key(r"Software\OrielFolderDevTest\m10-2")
                .unwrap()
                .to_string_lossy();
            assert!(key.ends_with(CURRENT.browser_host));
            assert!(key.contains(r"\NativeMessagingHosts\"));
        }
        assert!(script.contains("CompareText(Name, '{#BrowserExe}')"));
        assert!(script.contains(r"RemoveEntry(Root + '\browser-extension', True)"));
    }

    #[test]
    fn remove_keeps_shared_files_until_the_last_browser() {
        let dir = oriel_core::test_root::TestDir::new("browser", "removal");
        let paths = AppPaths::from_local_app_data(dir.path());
        let _guard = writer(&paths).unwrap();
        let live = install_files(&paths, &std::env::current_exe().unwrap()).unwrap();
        for name in ["edge", "chrome"] {
            update_link(&paths, name, Some(VERSION), None).unwrap();
        }
        forget_browser(&paths, Browser::Edge, true).unwrap();
        assert!(live.exists());
        assert!(status(&paths, "edge").seen.is_none());
        assert!(status(&paths, "chrome").seen.is_some());
        forget_browser(&paths, Browser::Chrome, false).unwrap();
        assert!(!live.exists());
        assert!(!description(&paths).exists());
    }

    #[test]
    fn remove_preserves_every_nonempty_key() {
        let paths = AppPaths::from_local_app_data("m10test");
        assert!(owns(&paths, Some(&description(&paths))));
        assert!(!owns(&paths, None));
        assert!(!owns(&paths, Some(Path::new("other/browser-host.json"))));
        assert!(empty_key(0, 0));
        assert!(!empty_key(0, 1));
        assert!(!empty_key(1, 0));
    }

    #[test]
    fn prepared_contents_and_failed_swap_keep_previous_version() {
        let dir = oriel_core::test_root::TestDir::new("browser", "install");
        let paths = AppPaths::from_local_app_data(dir.path());
        let exe = std::env::current_exe().unwrap();
        update(&paths, &exe).unwrap();
        assert!(!paths.data.exists());
        let _guard = writer(&paths).unwrap();
        let live = install_files(&paths, &exe).unwrap();
        assert_eq!(
            read(&description(&paths))["allowed_origins"],
            json!([origin()])
        );
        assert_eq!(disk_version(&paths), VERSION);
        assert_eq!(read(&live.join("manifest.json"))["version"], "1.3.5");
        assert!(live.join("arrivals.mjs").is_file());
        assert_eq!(fs::read_dir(live.join("_locales")).unwrap().count(), 10);
        for size in [16, 32, 48, 128] {
            assert!(fs::read(live.join(format!("{size}.png")))
                .unwrap()
                .starts_with(b"\x89PNG"));
        }
        assert!(Browser::Edge
            .key("Test")
            .unwrap()
            .to_string_lossy()
            .starts_with(r"Test\Microsoft\Edge\"));
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(live.join("worker.js"))
            .unwrap();
        assert!(install_files(&paths, &exe).is_err());
        drop(lock);
        assert!(live.join("worker.js").is_file());
        install_files(&paths, &exe).unwrap();
    }
}

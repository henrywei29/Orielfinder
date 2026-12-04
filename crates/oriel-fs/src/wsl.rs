//! Worker-only WSL roots. Reading Lxss never starts wsl.exe or a distro process.
use crate::{
    network::{emit, folder_list, network_error, Event},
    CancellationToken, FolderListing, FsError, LoadOptions,
};
use oriel_core::location::{LocationKind, VirtualLocation};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS},
        System::Registry::*,
    },
};

pub const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
pub struct Provider {
    pub registry_path: String,
}
impl Default for Provider {
    fn default() -> Self {
        Self {
            registry_path: LXSS.into(),
        }
    }
}
impl Provider {
    fn list_with(
        &self,
        location: &VirtualLocation,
        cancel: &CancellationToken,
        exists: Exists,
    ) -> Result<Option<FolderListing>, FsError> {
        let start = Instant::now();
        let names = distributions(&self.registry_path).and_then(|names| {
            reachable(location, names, cancel, Duration::from_millis(500), exists)
        });
        let result = if cancel.is_cancelled() {
            Ok(None)
        } else {
            names.and_then(|names| {
                if names.is_empty() {
                    Err(network_error())
                } else {
                    Ok(Some(folder_list(names, start.elapsed())))
                }
            })
        };
        emit(Event {
            kind: "network_wsl",
            status: if result.is_ok() { "ok" } else { "failed" },
            count: result
                .as_ref()
                .ok()
                .and_then(|r| r.as_ref())
                .map_or(0, |r| r.entries.len()),
            ms: start.elapsed().as_secs_f64() * 1000.,
        });
        result
    }
}
impl crate::route::Provider for Provider {
    fn list(
        &self,
        location: &VirtualLocation,
        _: LoadOptions,
        cancel: &CancellationToken,
        _: u64,
    ) -> Result<Option<FolderListing>, FsError> {
        self.list_with(
            location,
            cancel,
            Arc::new(|p| VirtualLocation::from_path(p).is_none() && p.is_dir()),
        )
    }
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: uniquely owned read-only registry handle.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
pub fn distributions(root: &str) -> Result<Vec<String>, FsError> {
    let mut key = HKEY::default();
    // SAFETY: valid terminated key name, read-only access and initialized output.
    let code = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(root),
            0,
            KEY_READ,
            &mut key,
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(vec![]);
    }
    if code.0 != 0 {
        return Err(network_error());
    }
    let key = Key(key);
    let mut result = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: registry subkey names fit 255 UTF-16 code units.
        let code = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                PWSTR(name.as_mut_ptr()),
                &mut len,
                None,
                PWSTR::null(),
                None,
                None,
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            break;
        }
        if code.0 != 0 {
            return Err(network_error());
        }
        let child = HSTRING::from(String::from_utf16_lossy(&name[..len as usize]));
        let mut value = [0u16; 32768];
        let mut size = (value.len() * 2) as u32;
        // SAFETY: read-only REG_SZ query into a correctly sized writable buffer.
        let code = unsafe {
            RegGetValueW(
                key.0,
                &child,
                &HSTRING::from("DistributionName"),
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if code.0 != 0 {
            continue;
        }
        let name = String::from_utf16_lossy(
            &value[..value.iter().position(|&c| c == 0).unwrap_or(value.len())],
        );
        if !name.is_empty()
            && !name.contains(['\\', '/'])
            && !matches!(name.as_str(), "." | "..")
            && !name.chars().any(char::is_control)
        {
            result.push(name);
        }
    }
    result.sort_by_key(|n| n.to_lowercase());
    result.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    Ok(result)
}
type Exists = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
fn reachable(
    location: &VirtualLocation,
    names: Vec<String>,
    cancel: &CancellationToken,
    timeout: Duration,
    exists: Exists,
) -> Result<Vec<String>, FsError> {
    if location.kind() != LocationKind::Wsl {
        return Err(network_error());
    }
    let deadline = Instant::now() + timeout;
    let count = names.len();
    let (tx, rx) = mpsc::channel();
    for name in names {
        let path = PathBuf::from(location.child(&name).ok_or_else(network_error)?);
        let tx = tx.clone();
        let exists = exists.clone();
        let _ = std::thread::Builder::new()
            .name("wsl-exists".into())
            .spawn(move || {
                let alive = exists(&path);
                let _ = tx.send((name, alive));
            });
    }
    drop(tx);
    let mut result = Vec::new();
    for _ in 0..count {
        if cancel.is_cancelled() {
            break;
        }
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((name, true)) => result.push(name),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    result.sort_by_key(|n| n.to_lowercase());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_registry_distributions_are_sorted_and_cleaned() {
        use windows::{core::PCWSTR, Win32::Foundation::WIN32_ERROR};
        let root = format!(
            r"Software\OrielFolderDevTest\m87-{}-{}\Lxss",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        struct Fixture(String);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let parent = self.0.trim_end_matches(r"\Lxss");
                // SAFETY: only this test's unique HKCU subtree, never real Lxss.
                let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(parent)) };
                assert_eq!(code, WIN32_ERROR(0), "private registry fixture cleanup");
            }
        }
        let mut fixture = None;
        for (index, name) in ["zeta", "Ubuntu", "alpha"].into_iter().enumerate() {
            let mut key = HKEY::default();
            // SAFETY: unique explicitly approved test root and writable output.
            let code = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(format!("{root}\\{index}")),
                    0,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    None,
                    &mut key,
                    None,
                )
            };
            assert_eq!(
                code.0, 0,
                "sandbox denied private test registry creation (no production key touched)"
            );
            if fixture.is_none() {
                fixture = Some(Fixture(root.clone()));
            }
            let key = Key(key);
            let bytes: Vec<u8> = name
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            // SAFETY: terminated REG_SZ bytes written only inside the test's key.
            unsafe {
                RegSetValueExW(
                    key.0,
                    &HSTRING::from("DistributionName"),
                    0,
                    REG_SZ,
                    Some(&bytes),
                )
            }
            .ok()
            .unwrap();
        }
        let names = distributions(&root).unwrap();
        assert_eq!(names, ["alpha", "Ubuntu", "zeta"]);
        let listing = Provider {
            registry_path: root.clone(),
        }
        .list_with(
            &VirtualLocation::parse(r"\\wsl$").unwrap(),
            &CancellationToken::default(),
            Arc::new(|p| p.to_string_lossy().starts_with(r"\\wsl$\")),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|e| e.name_string())
                .collect::<Vec<_>>(),
            ["alpha", "Ubuntu", "zeta"]
        );
        let location = VirtualLocation::parse(r"\\wsl$").unwrap();
        let names = reachable(
            &location,
            names,
            &CancellationToken::default(),
            Duration::from_millis(200),
            Arc::new(|p| p.to_string_lossy().starts_with(r"\\wsl$\")),
        )
        .unwrap();
        assert_eq!(names, ["alpha", "Ubuntu", "zeta"]);
        drop(fixture);
        assert!(distributions(&root).unwrap().is_empty());
    }
    #[test]
    fn roots_keep_the_users_prefix_and_filter_unreachable_names() {
        for prefix in [r"\\wsl$", r"\\wsl.localhost"] {
            let root = VirtualLocation::parse(prefix).unwrap();
            let expected = format!(r"{prefix}\Ubuntu");
            let names = reachable(
                &root,
                vec!["zeta".into(), "Ubuntu".into(), "gone".into()],
                &CancellationToken::default(),
                Duration::from_millis(100),
                Arc::new(move |p| {
                    assert!(p.to_string_lossy().starts_with(prefix));
                    p != Path::new(&format!(r"{prefix}\gone"))
                }),
            )
            .unwrap();
            assert_eq!(names, ["Ubuntu", "zeta"]);
            assert_eq!(root.child(&names[0]).unwrap(), expected);
        }
    }
    #[test]
    fn existence_timeout_abandons_worker() {
        let start = Instant::now();
        let result = reachable(
            &VirtualLocation::parse(r"\\wsl$").unwrap(),
            vec!["hung".into()],
            &CancellationToken::default(),
            Duration::from_millis(20),
            Arc::new(|_| {
                std::thread::sleep(Duration::from_millis(150));
                true
            }),
        )
        .unwrap();
        assert!(result.is_empty());
        assert!(start.elapsed() < Duration::from_millis(120));
    }
    #[test]
    fn real_no_distro_path_is_a_network_error() {
        if distributions(LXSS).unwrap().is_empty() {
            assert_eq!(
                crate::route::Provider::list(
                    &Provider::default(),
                    &VirtualLocation::parse(r"\\wsl.localhost").unwrap(),
                    LoadOptions::default(),
                    &CancellationToken::default(),
                    1
                )
                .unwrap_err()
                .kind,
                crate::ErrorKind::NetworkPathNotFound
            );
        }
    }
}

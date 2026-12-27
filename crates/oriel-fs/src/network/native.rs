//! Thin worker-only NetAPI / MPR wrappers. All returned pointers are copied before
//! their owning buffer or enumeration handle is released.
use super::*;
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, HANDLE},
        NetworkManagement::{NetManagement::NetApiBufferFree, WNet::*},
        Storage::FileSystem::{GetDriveTypeW, NetShareEnum, SHARE_INFO_1},
    },
};
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn copied(pointer: PWSTR) -> String {
    if pointer.is_null() {
        return String::new();
    }
    // SAFETY: callers pass optional, terminated strings owned by a live NetAPI
    // or MPR result buffer; null is handled before constructing a slice.
    unsafe { pointer.to_string() }.unwrap_or_default()
}
pub(super) fn shares(server: &str) -> Shares {
    let server = wide(server);
    let mut resume = 0;
    let mut result = Vec::new();
    loop {
        let (mut buffer, mut count, mut total) = (std::ptr::null_mut(), 0, 0);
        // SAFETY: terminated server and initialized outputs; level 1 fixes the
        // element layout. NetAPI owns the buffer until NetApiBufferFree below.
        let code = unsafe {
            NetShareEnum(
                PCWSTR(server.as_ptr()),
                1,
                &mut buffer,
                u32::MAX,
                &mut count,
                &mut total,
                Some(&mut resume),
            )
        };
        if !buffer.is_null() {
            if code == 0 || code == ERROR_MORE_DATA.0 {
                // SAFETY: successful NetShareEnum returns count level-1 records;
                // embedded names remain valid until this buffer is freed.
                for row in unsafe {
                    std::slice::from_raw_parts(buffer.cast::<SHARE_INFO_1>(), count as usize)
                } {
                    let name = copied(row.shi1_netname);
                    if disk_share(&name, row.shi1_type.0) {
                        result.push(name);
                    }
                }
            }
            // SAFETY: exactly the allocation returned by this NetShareEnum call.
            let _ = unsafe { NetApiBufferFree(Some(buffer.cast())) };
        }
        if code == 0 {
            break;
        }
        if code != ERROR_MORE_DATA.0 {
            return Err(FsError {
                kind: ErrorKind::NetworkPathNotFound,
                raw_code: code,
            });
        }
    }
    result.sort_by_key(|s| s.to_lowercase());
    result.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    Ok(result)
}

struct Enumeration(HANDLE);
impl Drop for Enumeration {
    fn drop(&mut self) {
        // SAFETY: exclusively owned successful WNetOpenEnumW handle.
        let _ = unsafe { WNetCloseEnum(self.0) };
    }
}
#[derive(Default)]
struct Resource {
    remote: String,
    provider: String,
    display: u32,
    usage: u32,
}
impl Resource {
    fn raw(&self, remote: &mut [u16], provider: &mut [u16]) -> NETRESOURCEW {
        NETRESOURCEW {
            lpRemoteName: PWSTR(remote.as_mut_ptr()),
            lpProvider: PWSTR(provider.as_mut_ptr()),
            dwDisplayType: self.display,
            dwUsage: self.usage,
            ..Default::default()
        }
    }
}
pub(super) fn computers(deadline: Instant) -> Vec<Computer> {
    let mut pending = vec![None];
    let mut visited = std::collections::HashSet::new();
    let mut result = Vec::new();
    while let Some(container) = pending.pop() {
        if Instant::now() >= deadline {
            return Vec::new();
        }
        let mut remote = wide(container.as_ref().map_or("", |r: &Resource| &r.remote));
        let mut provider = wide(container.as_ref().map_or("", |r| &r.provider));
        let raw = container
            .as_ref()
            .map(|r| r.raw(&mut remote, &mut provider));
        let mut handle = HANDLE::default();
        // SAFETY: optional container strings and output handle live through the call.
        let code = unsafe {
            WNetOpenEnumW(
                RESOURCE_GLOBALNET,
                RESOURCETYPE_ANY,
                WNET_OPEN_ENUM_USAGE(0),
                raw.as_ref().map(|r| r as *const _),
                &mut handle,
            )
        };
        if code.0 != 0 {
            continue;
        }
        let handle = Enumeration(handle);
        loop {
            if Instant::now() >= deadline {
                return Vec::new();
            }
            // usize alignment also satisfies NETRESOURCEW. Exactly 16 KiB as specified.
            let mut buffer = vec![0usize; 16384 / std::mem::size_of::<usize>()];
            let (mut count, mut size) = (u32::MAX, 16384u32);
            // SAFETY: aligned writable 16 KiB buffer and live WNet enumeration handle.
            let code = unsafe {
                WNetEnumResourceW(handle.0, &mut count, buffer.as_mut_ptr().cast(), &mut size)
            };
            if code == ERROR_NO_MORE_ITEMS || code.0 != 0 {
                break;
            }
            if count as usize > 16384 / std::mem::size_of::<NETRESOURCEW>() {
                break;
            }
            // SAFETY: WNet filled count valid records in this successful buffer.
            for row in unsafe {
                std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize)
            } {
                let remote = copied(row.lpRemoteName);
                if remote.is_empty() {
                    continue;
                }
                let provider = copied(row.lpProvider);
                if row.dwDisplayType == 2
                    && VirtualLocation::parse(&remote)
                        .is_some_and(|l| l.kind() == LocationKind::Server)
                    && !result
                        .iter()
                        .any(|r: &Computer| r.path.eq_ignore_ascii_case(&remote))
                {
                    result.push(Computer {
                        name: remote.trim_start_matches('\\').into(),
                        path: remote.clone(),
                    });
                }
                if row.dwUsage & RESOURCEUSAGE_CONTAINER.0 != 0
                    && visited.insert((remote.to_lowercase(), provider.to_lowercase()))
                {
                    pending.push(Some(Resource {
                        remote,
                        provider,
                        display: row.dwDisplayType,
                        usage: row.dwUsage,
                    }));
                }
            }
        }
    }
    result.sort_by_key(|c| c.name.to_lowercase());
    result
}

/// May wait for the network provider. Use only on the location's own worker.
pub fn mapped_folder(path: &Path) -> Option<std::path::PathBuf> {
    let drive = path.ancestors().last()?;
    let text = drive.to_str()?.trim_start_matches(r"\\?\");
    let local = text.get(..2)?;
    if !local.ends_with(':') {
        return None;
    }
    let mut buffer = connection(local)?;
    let share = copied(PWSTR(buffer.as_mut_ptr()));
    Some(Path::new(&share).join(path.strip_prefix(drive).ok()?))
}

pub(super) fn mapped_server(path: &Path) -> Option<String> {
    if VirtualLocation::from_path(path).is_some() {
        return None;
    }
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.get(1) != Some(&b':') || !bytes.first()?.is_ascii_alphabetic() {
        return None;
    }
    let root = wide(&format!("{}:\\", bytes[0] as char));
    // SAFETY: terminated drive root, called only on the filesystem worker.
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != 4 {
        return None;
    }
    let mut remote = connection(&text[..2])?;
    smb_server(&mut remote)
}

fn connection(drive: &str) -> Option<Vec<u16>> {
    let local = wide(drive);
    let (mut remote, mut size) = (vec![0u16; 32768], 32768);
    // SAFETY: initialized writable output and terminated drive name.
    if unsafe {
        WNetGetConnectionW(
            PCWSTR(local.as_ptr()),
            PWSTR(remote.as_mut_ptr()),
            &mut size,
        )
    }
    .0 != 0
    {
        return None;
    }
    Some(remote)
}

fn smb_server(remote: &mut [u16]) -> Option<String> {
    let resource = NETRESOURCEW {
        lpRemoteName: PWSTR(remote.as_mut_ptr()),
        ..Default::default()
    };
    let mut info = vec![0usize; 16384 / std::mem::size_of::<usize>()];
    let mut info_size = 16384;
    let mut system = PWSTR::null();
    // SAFETY: aligned initialized output; returned strings are read before its buffer drops.
    if unsafe {
        WNetGetResourceInformationW(
            &resource,
            info.as_mut_ptr().cast(),
            &mut info_size,
            &mut system,
        )
    }
    .0 != 0
    {
        return None;
    }
    // SAFETY: successful API filled at least one NETRESOURCEW in the output buffer.
    let info = unsafe { &*info.as_ptr().cast::<NETRESOURCEW>() };
    let provider = copied(info.lpProvider);
    if provider.is_empty() {
        return None;
    }
    let mut smb = [0u16; 512];
    let mut smb_size = smb.len() as u32;
    // SAFETY: WNNC_NET_LANMAN = 0x00020000, writable provider-name output.
    if unsafe { WNetGetProviderNameW(0x0002_0000, PWSTR(smb.as_mut_ptr()), &mut smb_size) }.0 != 0 {
        return None;
    }
    let smb =
        String::from_utf16_lossy(&smb[..smb.iter().position(|&c| c == 0).unwrap_or(smb.len())]);
    if !probe_mapped_provider(Some(&provider), &smb) {
        return None;
    }
    let remote = String::from_utf16_lossy(
        &remote[..remote.iter().position(|&c| c == 0).unwrap_or(remote.len())],
    );
    unc_server(Path::new(&remote))
}
/// Worker-only mapped-drive disconnect. The caller supplies an actual drive
/// letter, never an arbitrary UNC server or virtual-root identity.
pub fn disconnect_drive(path: &Path) -> std::io::Result<()> {
    if VirtualLocation::from_path(path).is_some() {
        return Err(std::io::Error::other("virtual location"));
    }
    crate::route::write_gate(path).map_err(|_| std::io::Error::other("read-only location"))?;
    let text = path.to_string_lossy();
    let bytes = text.trim_end_matches('\\').as_bytes();
    if bytes.len() != 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return Err(std::io::Error::other("not a mapped drive"));
    }
    let local = wide(&text[..2]);
    // SAFETY: terminated local drive name, no credential input, worker only.
    unsafe { WNetCancelConnection2W(PCWSTR(local.as_ptr()), NET_CONNECT_FLAGS(0), true) }
        .ok()
        .map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_mpr_strings_are_checked_before_conversion() {
        assert!(copied(PWSTR::null()).is_empty());
        let mut value = wide("server");
        assert_eq!(copied(PWSTR(value.as_mut_ptr())), "server");
    }
}

//! Resolve a volume to its disk, then read the complete chain before deciding anything.

use super::journal;
use std::{
    ffi::OsString,
    fs::OpenOptions,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::Path,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        System::Ioctl::GUID_DEVINTERFACE_DISK,
    },
};

pub(super) fn removal_policies(root: &Path) -> Option<Vec<u32>> {
    let mut node = disk_node(root)?;
    let mut policies = Vec::new();
    // A disappearing or inconsistent tree must not leave us with a partial answer.
    for _ in 0..64 {
        policies.push(removal_policy(node)?);
        let mut parent = 0;
        // SAFETY: parent is writable for the duration of the synchronous call.
        match unsafe { CM_Get_Parent(&mut parent, node, 0) } {
            CR_SUCCESS => node = parent,
            CR_NO_SUCH_DEVNODE => return Some(policies),
            _ => return None,
        }
    }
    None
}

fn disk_node(root: &Path) -> Option<u32> {
    let volume = journal::device_number(&journal::device(root)?)?;
    let interfaces = disk_interfaces()?;
    for path in interfaces.split_inclusive(|&unit| unit == 0) {
        let name = path.strip_suffix(&[0])?;
        if name.is_empty() {
            break;
        }
        // An unrelated disk can disappear between enumeration and opening its interface.
        let disk = OpenOptions::new()
            .access_mode(0)
            .share_mode(7)
            .open(OsString::from_wide(name))
            .ok()
            .and_then(|file| journal::device_number(&file));
        let Some(disk) = disk else { continue };
        // The volume and the physical disk need not have the same partition number.
        if disk.DeviceType == volume.DeviceType && disk.DeviceNumber == volume.DeviceNumber {
            return interface_node(path);
        }
    }
    None
}

fn disk_interfaces() -> Option<Vec<u16>> {
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    // A newly attached disk can make the size stale between these two calls.
    for _ in 0..3 {
        let mut length = 0;
        // SAFETY: length is writable and a null device ID requests all present disks.
        let status = unsafe {
            CM_Get_Device_Interface_List_SizeW(&mut length, &GUID_DEVINTERFACE_DISK, None, flags)
        };
        if status != CR_SUCCESS || length == 0 {
            return None;
        }
        let mut paths = vec![0; length as usize];
        // SAFETY: the binding passes the capacity of this live UTF-16 buffer in code units.
        match unsafe {
            CM_Get_Device_Interface_ListW(&GUID_DEVINTERFACE_DISK, None, &mut paths, flags)
        } {
            CR_SUCCESS => return Some(paths),
            CR_BUFFER_SMALL => continue,
            _ => return None,
        }
    }
    None
}

fn interface_node(path: &[u16]) -> Option<u32> {
    let mut id = [0u16; MAX_DEVICE_ID_LEN as usize];
    let mut bytes = size_of_val(&id) as u32;
    let mut kind = DEVPROPTYPE::default();
    // SAFETY: the interface includes its trailing NUL. The aligned output has bytes capacity.
    let status = unsafe {
        CM_Get_Device_Interface_PropertyW(
            PCWSTR(path.as_ptr()),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            Some(id.as_mut_ptr().cast()),
            &mut bytes,
            0,
        )
    };
    if status != CR_SUCCESS || kind != DEVPROP_TYPE_STRING || !bytes.is_multiple_of(2) {
        return None;
    }
    let id = id.get(..bytes as usize / 2)?;
    if id.len() < 2 || id.last() != Some(&0) {
        return None;
    }
    let mut node = 0;
    // SAFETY: the returned instance ID is NUL-terminated and lives through the lookup.
    let status =
        unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
    (status == CR_SUCCESS).then_some(node)
}

fn removal_policy(node: u32) -> Option<u32> {
    let mut policy = 0u32;
    let mut bytes = size_of_val(&policy) as u32;
    let mut kind = DEVPROPTYPE::default();
    // SAFETY: the property buffer is a writable u32 with its exact byte capacity.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_RemovalPolicy,
            &mut kind,
            Some(std::ptr::addr_of_mut!(policy).cast()),
            &mut bytes,
            0,
        )
    };
    match status {
        CR_SUCCESS if kind == DEVPROP_TYPE_UINT32 && bytes == size_of_val(&policy) as u32 => {
            Some(policy)
        }
        CR_NO_SUCH_VALUE => Some(CM_REMOVAL_POLICY_EXPECT_NO_REMOVAL.0),
        _ => None,
    }
}

use super::require;
use std::{
    fs::OpenOptions,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
};
use windows::{
    core::{Result, HSTRING, PWSTR},
    Win32::{
        Foundation::{LocalFree, BOOL, HANDLE, HLOCAL},
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

const ADMINS: &str = "S-1-5-32-544";
const SYSTEM: &str = "S-1-5-18";
const USERS: &str = "S-1-5-32-545";
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

pub struct Descriptor(pub PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: each descriptor is allocated once by the Win32 security APIs below.
        unsafe {
            let _ = LocalFree(HLOCAL(self.0 .0));
        }
    }
}

impl Descriptor {
    pub fn parse(text: &str) -> Result<Self> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the system parses NUL-terminated SDDL into a LocalFree allocation.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(text),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?
        };
        Ok(Self(sd))
    }

    fn check(&self, reader: Option<&str>) -> Result<()> {
        let mut owner = PSID::default();
        let mut acl = std::ptr::null_mut();
        let mut present = BOOL::default();
        let mut defaulted = BOOL::default();
        // SAFETY: these descriptors come from the system, not raw file data.
        // All SID and ACE pointers stay inside the live descriptor.
        unsafe {
            GetSecurityDescriptorOwner(self.0, &mut owner, &mut defaulted)?;
            let owner = sid_text(owner)?;
            require(
                matches!(owner.as_str(), ADMINS | SYSTEM)
                    || (reader.is_none() && owner == TRUSTED_INSTALLER),
            )?;
            GetSecurityDescriptorDacl(self.0, &mut present, &mut acl, &mut defaulted)?;
            require(present.as_bool() && !acl.is_null())?;
            let mut grants = [false; 3];
            for index in 0..(*acl).AceCount {
                let mut ace = std::ptr::null_mut();
                GetAce(acl, index.into(), &mut ace)?;
                let header = &*ace.cast::<ACE_HEADER>();
                if reader.is_none() && u32::from(header.AceFlags) & INHERIT_ONLY_ACE.0 != 0 {
                    continue;
                }
                // Only plain ACCESS_ALLOWED_ACE (type zero) has this layout.
                require(header.AceType == 0)?;
                let allow = &*ace.cast::<ACCESS_ALLOWED_ACE>();
                let sid = sid_text(PSID(std::ptr::addr_of!(allow.SidStart).cast_mut().cast()))?;
                let read = (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0;
                if let Some(user) = reader {
                    require(header.AceFlags == 0)?;
                    let slot = match sid.as_str() {
                        ADMINS => 0,
                        SYSTEM => 1,
                        s if s == user => 2,
                        _ => return require(false),
                    };
                    require(allow.Mask == if slot == 2 { read } else { FILE_ALL_ACCESS.0 })?;
                    grants[slot] = true;
                } else if !matches!(sid.as_str(), ADMINS | SYSTEM | TRUSTED_INSTALLER) {
                    require(allow.Mask & !read == 0)?;
                }
            }
            require(reader.is_none() || grants == [true; 3])
        }
    }
}

unsafe fn sid_text(sid: PSID) -> Result<String> {
    require(!sid.0.is_null())?;
    let mut text = PWSTR::null();
    // SAFETY: caller supplies a system SID. Copy before releasing the allocation.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text)?;
        let value = text.to_string();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        Ok(value?)
    }
}

pub fn current_sid() -> Result<String> {
    let mut token = HANDLE::default();
    let mut len = 0;
    // SAFETY: owned query-only handle and aligned buffer sized by the first query.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let _token = OwnedHandle::from_raw_handle(token.0);
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        require(len as usize >= size_of::<TOKEN_USER>())?;
        let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            len,
            &mut len,
        )?;
        sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

pub fn check_task(text: &str, sid: &str) -> Result<()> {
    Descriptor::parse(text)?.check(Some(sid))
}

pub fn check_root(path: &Path) -> Result<()> {
    require(check(path, true, None)?)
}

pub fn check_path(path: &Path, dir: bool) -> Result<bool> {
    check(path, dir, Some(USERS))
}

fn safe_type(attributes: u32, directory: bool) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        && (attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == directory
}

fn check(path: &Path, directory: bool, reader: Option<&str>) -> Result<bool> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    require(safe_type(file.metadata()?.file_attributes(), directory))?;
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: query the opened object itself. The returned allocation belongs to Descriptor.
    unsafe {
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut sd),
        )
        .ok()?;
    }
    Descriptor(sd).check(reader)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_junction_wrong_owner_and_extra_writers() {
        assert!(!safe_type(
            (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY).0,
            true
        ));
        assert!(!safe_type(FILE_ATTRIBUTE_DIRECTORY.0, false));
        let valid = "O:BAG:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;BU)";
        Descriptor::parse(valid)
            .unwrap()
            .check(Some(USERS))
            .unwrap();
        for bad in [
            valid.replace("O:BA", "O:BU"),
            valid.replace("FRFX", "FA"),
            format!("{valid}(A;;FW;;;WD)"),
        ] {
            assert!(Descriptor::parse(&bad).unwrap().check(Some(USERS)).is_err());
        }
    }
}

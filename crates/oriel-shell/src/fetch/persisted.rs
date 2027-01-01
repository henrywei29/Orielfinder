use super::{file::FileId, request::strong_tag, Address, Error, Resume};
use std::{io, ops::Range};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::*,
    },
};

pub fn protect(bytes: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(bytes, true)
}

pub fn unprotect(bytes: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(bytes, false)
}

fn dpapi(bytes: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| io::ErrorKind::InvalidInput)?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input lives through the synchronous call. Current user only, no prompts.
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    }
    .map_err(|_| io::ErrorKind::PermissionDenied)?;
    if output.pbData.is_null() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: DPAPI owns cbData initialized bytes in a single LocalAlloc buffer.
    let result = unsafe {
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = data.to_vec();
        data.fill(0);
        let _ = LocalFree(HLOCAL(output.pbData.cast()));
        copy
    };
    Ok(result)
}

type Row = (
    String,
    Option<String>,
    Option<u64>,
    Option<u64>,
    bool,
    Option<String>,
    Option<String>,
    Vec<Range<u64>>,
    u64,
    [u32; 3],
    String,
);

fn address(a: &Address) -> String {
    format!("{}://{}:{}{}", a.scheme(), a.host, a.port, a.target)
}

impl Resume {
    /// The redirect endpoint and validator must never reach the journal in plaintext.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let FileId(volume, high, low) = self.id.ok_or(Error::Incomplete)?;
        let row = (
            address(self.source.as_ref().ok_or(Error::Incomplete)?),
            self.resource.as_ref().map(address),
            self.total,
            self.end,
            self.partial,
            &self.tag,
            &self.encoding,
            &self.ranges,
            self.length,
            [volume, high, low],
            &self.name,
        );
        let bytes = serde_json::to_vec(&row).map_err(|_| Error::Incomplete)?;
        Ok(protect(&bytes)?)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let (
            source,
            resource,
            total,
            end,
            partial,
            tag,
            encoding,
            ranges,
            length,
            [volume, high, low],
            name,
        ): Row = serde_json::from_slice(&unprotect(bytes)?).map_err(|_| Error::TemporaryChanged)?;
        if total.is_some_and(|n| n < length)
            || ranges.iter().any(|r| r.is_empty() || r.end > length)
            || ranges.windows(2).any(|pair| pair[0].end >= pair[1].start)
            || tag.as_deref().is_some_and(|t| !strong_tag(t))
            || super::safe_leaf(&name).as_ref() != Some(&name)
        {
            return Err(Error::TemporaryChanged);
        }
        Ok(Self {
            source: Some(Address::parse(&source)?),
            resource: resource.as_deref().map(Address::parse).transpose()?,
            total,
            end,
            partial,
            tag,
            encoding,
            ranges,
            length,
            id: Some(FileId(volume, high, low)),
            name,
        })
    }

    /// A user-supplied new endpoint must prove the version before it gets If-Range.
    pub fn replace_link(&mut self, link: &str) -> Result<(), Error> {
        if !self.can_resume() || self.missing().is_empty() {
            return Err(Error::RestartRequired);
        }
        self.source = Some(Address::parse(link)?);
        self.resource = None;
        Ok(())
    }

    pub fn downloaded(&self) -> u64 {
        self.written()
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

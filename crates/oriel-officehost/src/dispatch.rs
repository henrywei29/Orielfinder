use windows::{
    core::{IUnknown, Interface, Result, BSTR, GUID, HSTRING, PCWSTR, VARIANT},
    Win32::{
        Foundation::{DISP_E_PARAMNOTFOUND, DISP_E_TYPEMISMATCH},
        System::{
            Com::{
                IDispatch, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
                DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO,
            },
            Variant::{VT_BOOL, VT_DISPATCH, VT_ERROR, VT_I4, VT_I8, VT_UI4, VT_UI8},
        },
    },
};

pub struct Object(pub IDispatch);

impl Object {
    fn invoke(&self, member: &str, flags: DISPATCH_FLAGS, args: Vec<VARIANT>) -> Result<VARIANT> {
        let member = HSTRING::from(member);
        let name = PCWSTR(member.as_ptr());
        let iid = GUID::zeroed();
        let mut id = 0;
        const USER_DEFAULT: u32 = 0x400;
        // SAFETY: All Automation arguments, names and out slots remain live for Invoke.
        unsafe {
            self.0
                .GetIDsOfNames(&iid, &name, 1, USER_DEFAULT, &mut id)?
        };
        let mut args = args;
        args.reverse();
        let mut property_put = -3; // DISPID_PROPERTYPUT
        let put = flags == DISPATCH_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: args.as_mut_ptr(),
            rgdispidNamedArgs: if put {
                &mut property_put
            } else {
                std::ptr::null_mut()
            },
            cArgs: args.len() as u32,
            cNamedArgs: u32::from(put),
        };
        let mut result = VARIANT::new();
        let mut exception = EXCEPINFO::default();
        // SAFETY: The COM interface is used only in its owning STA. The returned
        // VARIANT owns its payload. EXCEPINFO owns its returned BSTRs explicitly.
        let status = unsafe {
            self.0.Invoke(
                id,
                &iid,
                USER_DEFAULT,
                flags,
                &params,
                Some(&mut result),
                Some(&mut exception),
                None,
            )
        };
        // SAFETY: Invoke returned caller-owned BSTRs or nulls in these initialized slots.
        unsafe {
            std::mem::ManuallyDrop::drop(&mut exception.bstrSource);
            std::mem::ManuallyDrop::drop(&mut exception.bstrDescription);
            std::mem::ManuallyDrop::drop(&mut exception.bstrHelpFile);
        }
        status.map(|()| result)
    }

    pub fn object(&self, name: &str) -> Result<Self> {
        Self::from_variant(&self.invoke(name, DISPATCH_PROPERTYGET, vec![])?)
    }

    pub fn method(&self, name: &str, args: Vec<VARIANT>) -> Result<Self> {
        Self::from_variant(&self.invoke(name, DISPATCH_METHOD, args)?)
    }

    pub fn item(&self, name: &str, args: Vec<VARIANT>) -> Result<Self> {
        Self::from_variant(&self.invoke(name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args)?)
    }

    pub fn call(&self, name: &str, args: Vec<VARIANT>) -> Result<()> {
        self.invoke(name, DISPATCH_METHOD, args).map(drop)
    }

    pub fn set(&self, name: &str, value: impl Into<VARIANT>) -> Result<()> {
        self.invoke(name, DISPATCH_PROPERTYPUT, vec![value.into()])
            .map(drop)
    }

    pub fn integer(&self, name: &str) -> Result<i64> {
        let value = self.invoke(name, DISPATCH_PROPERTYGET, vec![])?;
        // SAFETY: Each union member is read only after checking its initialized discriminator.
        unsafe {
            let raw = &value.as_raw().Anonymous.Anonymous;
            match raw.vt {
                x if x == VT_I4.0 => Ok(i64::from(raw.Anonymous.lVal)),
                x if x == VT_UI4.0 => Ok(i64::from(raw.Anonymous.ulVal)),
                x if x == VT_I8.0 => Ok(raw.Anonymous.llVal),
                x if x == VT_UI8.0 => {
                    i64::try_from(raw.Anonymous.ullVal).map_err(|_| DISP_E_TYPEMISMATCH.into())
                }
                _ => Err(DISP_E_TYPEMISMATCH.into()),
            }
        }
    }

    pub fn boolean(&self, name: &str) -> Result<bool> {
        let value = self.invoke(name, DISPATCH_PROPERTYGET, vec![])?;
        // SAFETY: Read boolVal only after checking the VARIANT's discriminator.
        unsafe {
            let raw = &value.as_raw().Anonymous.Anonymous;
            if raw.vt != VT_BOOL.0 {
                return Err(DISP_E_TYPEMISMATCH.into());
            }
            Ok(raw.Anonymous.boolVal != 0)
        }
    }

    fn from_variant(value: &VARIANT) -> Result<Self> {
        // SAFETY: A VT_DISPATCH VARIANT owns one reference to the pointer.
        unsafe {
            let raw = &value.as_raw().Anonymous.Anonymous;
            if raw.vt != VT_DISPATCH.0 {
                return IUnknown::try_from(value)?.cast().map(Self);
            }
            let ptr = raw.Anonymous.pdispVal;
            let borrowed = IDispatch::from_raw_borrowed(&ptr)
                .ok_or_else(|| windows::core::Error::from_hresult(DISP_E_TYPEMISMATCH))?;
            Ok(Self(borrowed.clone()))
        }
    }
}

pub fn missing() -> VARIANT {
    // SAFETY: This is the Automation sentinel for an omitted optional argument.
    unsafe {
        let mut raw = *VARIANT::new().as_raw();
        raw.Anonymous.Anonymous.vt = VT_ERROR.0;
        raw.Anonymous.Anonymous.Anonymous.scode = DISP_E_PARAMNOTFOUND.0;
        VARIANT::from_raw(raw)
    }
}

pub fn path(value: &std::path::Path) -> Result<VARIANT> {
    use std::os::windows::ffi::OsStrExt;
    BSTR::from_wide(&value.as_os_str().encode_wide().collect::<Vec<_>>()).map(Into::into)
}

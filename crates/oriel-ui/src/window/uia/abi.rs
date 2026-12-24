//! Nullable COM interface outputs in windows 0.58's generated *_Impl traits
//! are Result<Interface>, which cannot express S_OK + null. Define those four
//! ABI-identical interfaces privately, still implemented by #[implement], so
//! unsupported patterns / missing siblings / no focus return S_OK + null.
#![allow(non_snake_case)] // Windows COM ABI method names, including macro output.
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::core::{interface, IUnknown, IUnknown_Vtbl, HRESULT, VARIANT};
use windows::Win32::{
    System::Com::SAFEARRAY,
    UI::Accessibility::{
        NavigateDirection, ProviderOptions, UiaRect, UIA_PATTERN_ID, UIA_PROPERTY_ID,
    },
};

#[interface("d6dd68d1-86fd-4332-8666-9abedea2d24c")]
pub(super) unsafe trait Simple: IUnknown {
    fn ProviderOptions(&self, value: *mut ProviderOptions) -> HRESULT;
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID, value: *mut *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, value: *mut VARIANT) -> HRESULT;
    fn HostRawElementProvider(&self, value: *mut *mut c_void) -> HRESULT;
}
#[interface("f7063da8-8359-439c-9297-bbc5299a7d87")]
pub(super) unsafe trait Fragment: IUnknown {
    fn Navigate(&self, direction: NavigateDirection, value: *mut *mut c_void) -> HRESULT;
    fn GetRuntimeId(&self, value: *mut *mut SAFEARRAY) -> HRESULT;
    fn BoundingRectangle(&self, value: *mut UiaRect) -> HRESULT;
    fn GetEmbeddedFragmentRoots(&self, value: *mut *mut SAFEARRAY) -> HRESULT;
    fn SetFocus(&self) -> HRESULT;
    fn FragmentRoot(&self, value: *mut *mut c_void) -> HRESULT;
}
#[interface("620ce2a5-ab8f-40a9-86cb-de3c75599b58")]
pub(super) unsafe trait Root: IUnknown {
    fn ElementProviderFromPoint(&self, x: f64, y: f64, value: *mut *mut c_void) -> HRESULT;
    fn GetFocus(&self, value: *mut *mut c_void) -> HRESULT;
}
#[interface("e747770b-39ce-4382-ab30-d8fb3f336f24")]
pub(super) unsafe trait ItemContainer: IUnknown {
    // Native VARIANT-by-value remains owned by the COM caller. ManuallyDrop
    // preserves its ABI without freeing the caller's BSTR/interface/array.
    fn FindItemByProperty(
        &self,
        start: *mut c_void,
        id: UIA_PROPERTY_ID,
        value: ManuallyDrop<VARIANT>,
        found: *mut *mut c_void,
    ) -> HRESULT;
}

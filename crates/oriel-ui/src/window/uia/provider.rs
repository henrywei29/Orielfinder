#![allow(non_upper_case_globals)] // SDK constant names in matches.
use super::*;
use abi::*;
use node::{Kind, ViewKind};
use std::ffi::c_void;
use windows::{
    core::{implement, IUnknown, IUnknownImpl, Interface, BSTR, VARIANT},
    Win32::{
        Foundation::{BOOL, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER},
        System::{
            Com::SAFEARRAY,
            Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
            Variant::{VT_I4, VT_UNKNOWN},
        },
    },
};

/// Only contains interfaces produced by Provider below, never arbitrary COM
/// interfaces supplied by a client or the Shell.
#[derive(Clone)]
pub(super) struct AgileProvider(pub IRawElementProviderSimple);
// SAFETY: Provider is agile by windows-implement 0.58's IAgileObject QI and
// contains only Arc<WindowLink> + a plain node identity. State access explicitly hops. AddRef /
// Release use the macro's atomic refcount; final drop touches no thread-local.
unsafe impl Send for AgileProvider {}
// SAFETY: the same concrete agile provider; shared state is atomic or mutex
// protected. No generic COM object is made Sync by this wrapper.
unsafe impl Sync for AgileProvider {}

pub(super) fn get(link: &Arc<WindowLink>, node: Node) -> Result<IRawElementProviderSimple> {
    link.live_node(node)?;
    if let Some(value) = lock(&link.providers).get(&node).cloned() {
        return Ok(value.0);
    }
    let simple: Simple = Provider {
        link: link.clone(),
        node,
    }
    .into();
    let provider: IRawElementProviderSimple = simple.cast()?;
    let (answer, retired) = {
        let mut cache = lock(&link.providers);
        link.live()?;
        // Bound a long client walk/scroll independently of the folder's size.
        // Active COM clients keep their own references to an evicted object.
        let retired = if cache.len() >= 2048 {
            cache
                .keys()
                .find(|n| **n != Node::ROOT)
                .copied()
                .and_then(|n| cache.remove(&n))
        } else {
            None
        };
        (
            cache
                .entry(node)
                .or_insert_with(|| AgileProvider(provider.clone()))
                .0
                .clone(),
            retired,
        )
    };
    drop(retired);
    Ok(answer)
}

#[implement(
    Simple,
    Fragment,
    Root,
    ItemContainer,
    ISelectionProvider,
    ISelectionItemProvider,
    IScrollItemProvider,
    IVirtualizedItemProvider,
    IInvokeProvider,
    IGridProvider,
    ITableProvider,
    IGridItemProvider,
    ITableItemProvider,
    IExpandCollapseProvider,
    IToggleProvider,
    IValueProvider,
    IRangeValueProvider
)]
struct Provider {
    link: Arc<WindowLink>,
    node: Node,
}

impl Provider_Impl {
    fn start_node(&self, start: *mut c_void) -> Result<Option<Node>> {
        if start.is_null() {
            return Ok(None);
        }
        // SAFETY: COM supplies a borrowed IRawElementProviderSimple pointer for
        // this callback. No ownership is taken and it lives through the call.
        let incoming = unsafe { IRawElementProviderSimple::from_raw_borrowed(&start) }
            .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        let own: IRawElementProviderSimple = self.to_interface::<Simple>().cast()?;
        // Reject foreign/proxied vtables without invoking arbitrary client COM.
        // The remaining dynamic cast calls only our macro's own QueryInterface.
        if !std::ptr::eq(incoming.vtable(), own.vtable()) {
            return Err(E_INVALIDARG.into());
        }
        let provider = incoming.cast_object_ref::<Provider>()?;
        if !Arc::ptr_eq(&provider.link, &self.link) {
            return Err(E_INVALIDARG.into());
        }
        self.link.live_node(provider.node)?;
        Ok(Some(provider.node))
    }
    fn read(&self) -> Result<model::Data> {
        let id = self.node;
        read_data(&self.link, id)
    }
    fn action(&self, action: model::Action) -> Result<()> {
        let id = self.node;
        dispatch_action(&self.link, id, action)
    }
    fn grid(&self) -> Node {
        Node {
            kind: Kind::View(self.node.view),
            ..self.node
        }
    }
    fn headers(&self, column: Option<u32>) -> Result<*mut SAFEARRAY> {
        let node = self.node;
        let nodes = on_ui(&self.link, move |app| {
            let (_, count) = model::dimensions(app, node)?;
            Ok((0..count as u32)
                .filter(|c| column.is_none_or(|want| want == *c))
                .map(|c| Node {
                    kind: Kind::HeaderItem(c),
                    ..node
                })
                .collect::<Vec<_>>())
        })?;
        provider_array(&self.link, &nodes)
    }
}

fn control_type(node: Node) -> i32 {
    match node.kind {
        Kind::Root => UIA_WindowControlTypeId.0,
        Kind::Pane => UIA_PaneControlTypeId.0,
        Kind::View(ViewKind::Details) => UIA_DataGridControlTypeId.0,
        Kind::View(_) => UIA_ListControlTypeId.0,
        Kind::Header => UIA_HeaderControlTypeId.0,
        Kind::HeaderItem(_) => UIA_HeaderItemControlTypeId.0,
        Kind::Group { .. } => UIA_GroupControlTypeId.0,
        Kind::Row { .. } if node.view == ViewKind::Details => UIA_DataItemControlTypeId.0,
        Kind::Row { tree: true, .. } => UIA_TreeItemControlTypeId.0,
        Kind::Row { .. } => UIA_ListItemControlTypeId.0,
        Kind::Cell { .. } => UIA_TextControlTypeId.0,
        Kind::Chrome { .. } => UIA_CustomControlTypeId.0,
    }
}

fn provider_array(link: &Arc<WindowLink>, nodes: &[Node]) -> Result<*mut SAFEARRAY> {
    let providers: Vec<IUnknown> = nodes
        .iter()
        .map(|node| get(link, *node).and_then(|p| p.cast()))
        .collect::<Result<_>>()?;
    // SAFETY: a one-dimensional array of COM interface pointers. SafeArray owns
    // its AddRef for each inserted provider; local references are dropped later.
    let array = unsafe { SafeArrayCreateVector(VT_UNKNOWN, 0, providers.len() as u32) };
    if array.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    for (i, provider) in providers.iter().enumerate() {
        // SAFETY: live VT_UNKNOWN array and in-bounds index. VT_UNKNOWN takes
        // the interface pointer itself (not pointer-to-pointer) and AddRefs it.
        if let Err(e) = unsafe { SafeArrayPutElement(array, &(i as i32), provider.as_raw()) } {
            // SAFETY: this function still owns the array; destroys held refs.
            let _ = unsafe { SafeArrayDestroy(array) };
            return Err(e);
        }
    }
    Ok(array)
}

/// Writes COM's nullable interface output; checks and initializes the out
/// pointer even on an error. All callers pass the raw COM callback parameter.
fn interface_out<T: Interface>(out: *mut *mut c_void, value: Result<Option<T>>) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: non-null COM output parameter is writable for one interface
    // pointer. into_raw transfers one owned reference to the COM caller.
    unsafe {
        out.write(std::ptr::null_mut());
    }
    match value {
        Ok(value) => {
            // SAFETY: same checked output parameter; None is the required null.
            unsafe {
                out.write(value.map_or(std::ptr::null_mut(), Interface::into_raw));
            }
            HRESULT(0)
        }
        Err(e) => e.code(),
    }
}
fn value_out<T>(out: *mut T, value: Result<T>) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    match value {
        Ok(value) => {
            // SAFETY: non-null, correctly typed COM output, owned value is
            // transferred to the caller without reading uninitialized memory.
            unsafe {
                out.write(value);
            }
            HRESULT(0)
        }
        Err(e) => e.code(),
    }
}
fn runtime_array(values: &[i32]) -> Result<*mut SAFEARRAY> {
    // SAFETY: allocating a one-dimensional VT_I4 array of checked small length.
    let array = unsafe { SafeArrayCreateVector(VT_I4, 0, values.len() as u32) };
    if array.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    for (i, value) in values.iter().enumerate() {
        // SAFETY: allocated VT_I4 array; index is in bounds, source is live i32.
        if let Err(e) =
            unsafe { SafeArrayPutElement(array, &(i as i32), (value as *const i32).cast()) }
        {
            // SAFETY: this function still owns the allocated array on failure.
            let _ = unsafe { SafeArrayDestroy(array) };
            return Err(e);
        }
    }
    Ok(array)
}

impl Simple_Impl for Provider_Impl {
    unsafe fn ProviderOptions(&self, out: *mut ProviderOptions) -> HRESULT {
        value_out(
            out,
            self.link
                .live_node(self.node)
                .map(|_| ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading),
        )
    }
    unsafe fn GetPatternProvider(&self, id: UIA_PATTERN_ID, out: *mut *mut c_void) -> HRESULT {
        let value = self.link.live_node(self.node).and_then(|_| {
            if matches!(self.node.kind, Kind::Chrome { .. }) {
                let node = self.node;
                let e = read_element(&self.link, node)?;
                return Ok(match id {
                    UIA_InvokePatternId if e.invoke => {
                        Some(self.to_interface::<IInvokeProvider>().cast()?)
                    }
                    UIA_SelectionPatternId if e.selection => {
                        Some(self.to_interface::<ISelectionProvider>().cast()?)
                    }
                    UIA_SelectionItemPatternId if e.selected.is_some() => {
                        Some(self.to_interface::<ISelectionItemProvider>().cast()?)
                    }
                    UIA_TogglePatternId if e.toggle.is_some() => {
                        Some(self.to_interface::<IToggleProvider>().cast()?)
                    }
                    UIA_ExpandCollapsePatternId if e.expanded.is_some() => {
                        Some(self.to_interface::<IExpandCollapseProvider>().cast()?)
                    }
                    UIA_ValuePatternId if e.value.is_some() => {
                        Some(self.to_interface::<IValueProvider>().cast()?)
                    }
                    UIA_RangeValuePatternId if e.range.is_some() => {
                        Some(self.to_interface::<IRangeValueProvider>().cast()?)
                    }
                    _ => None,
                });
            }
            let row = matches!(self.node.kind, Kind::Row { .. });
            let cell = matches!(self.node.kind, Kind::Cell { .. });
            let view = matches!(self.node.kind, Kind::View(_));
            let details = self.node.view == ViewKind::Details;
            let pattern = match id {
                UIA_SelectionPatternId if view => {
                    Some(self.to_interface::<ISelectionProvider>().cast()?)
                }
                UIA_ItemContainerPatternId if view => {
                    Some(self.to_interface::<ItemContainer>().cast()?)
                }
                UIA_SelectionItemPatternId if row => {
                    Some(self.to_interface::<ISelectionItemProvider>().cast()?)
                }
                UIA_ScrollItemPatternId if row => {
                    Some(self.to_interface::<IScrollItemProvider>().cast()?)
                }
                UIA_VirtualizedItemPatternId if row => {
                    Some(self.to_interface::<IVirtualizedItemProvider>().cast()?)
                }
                UIA_InvokePatternId if row => Some(self.to_interface::<IInvokeProvider>().cast()?),
                UIA_GridPatternId if view && details => {
                    Some(self.to_interface::<IGridProvider>().cast()?)
                }
                UIA_TablePatternId if view && details => {
                    Some(self.to_interface::<ITableProvider>().cast()?)
                }
                UIA_GridItemPatternId if (row || cell) && details => {
                    Some(self.to_interface::<IGridItemProvider>().cast()?)
                }
                UIA_TableItemPatternId if (row || cell) && details => {
                    Some(self.to_interface::<ITableItemProvider>().cast()?)
                }
                UIA_ExpandCollapsePatternId
                    if matches!(
                        self.node.kind,
                        Kind::Row { tree: true, .. } | Kind::Group { .. }
                    ) =>
                {
                    Some(self.to_interface::<IExpandCollapseProvider>().cast()?)
                }
                _ => None,
            };
            Ok(pattern)
        });
        interface_out::<IUnknown>(out, value)
    }
    unsafe fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, out: *mut VARIANT) -> HRESULT {
        if matches!(self.node.kind, Kind::Chrome { .. }) {
            if id == UIA_ControlTypePropertyId {
                let value = self
                    .link
                    .live_node(self.node)
                    .and_then(|_| {
                        lock(&self.link.chrome_nodes)
                            .get(&self.node)
                            .copied()
                            .ok_or_else(|| Error::from_hresult(UNAVAILABLE))
                    })
                    .map(VARIANT::from);
                return value_out(out, value);
            }
            let node = self.node;
            let value = read_element(&self.link, node).map(|e| match id {
                UIA_ControlTypePropertyId => VARIANT::from(e.control_type),
                UIA_IsEnabledPropertyId => VARIANT::from(e.enabled),
                UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => {
                    VARIANT::from(true)
                }
                UIA_IsKeyboardFocusablePropertyId => VARIANT::from(e.focusable),
                UIA_WindowIsModalPropertyId => VARIANT::from(
                    e.modal
                        || matches!(
                            node.kind,
                            Kind::Chrome {
                                surface: chrome::Surface::Palette
                                    | chrome::Surface::Help
                                    | chrome::Surface::Dialog,
                                ..
                            }
                        ),
                ),
                UIA_NamePropertyId => VARIANT::from(e.name.as_str()),
                UIA_HelpTextPropertyId => VARIANT::from(e.help.as_str()),
                UIA_AcceleratorKeyPropertyId => VARIANT::from(e.accel.as_str()),
                UIA_ValueValuePropertyId => VARIANT::from(e.value.as_deref().unwrap_or_default()),
                UIA_ValueIsReadOnlyPropertyId => VARIANT::from(e.value_read_only),
                UIA_RangeValueIsReadOnlyPropertyId => VARIANT::from(e.range_read_only),
                UIA_RangeValueValuePropertyId => VARIANT::from(e.range.unwrap_or(0.)),
                UIA_RangeValueMinimumPropertyId => VARIANT::from(e.range_min),
                UIA_RangeValueMaximumPropertyId => VARIANT::from(e.range_max),
                UIA_RangeValueSmallChangePropertyId => VARIANT::from(e.range_small),
                UIA_RangeValueLargeChangePropertyId => VARIANT::from(e.range_large),
                UIA_HasKeyboardFocusPropertyId => VARIANT::from(e.focused),
                UIA_IsOffscreenPropertyId => {
                    VARIANT::from(e.rect[0] >= e.rect[2] || e.rect[1] >= e.rect[3])
                }
                UIA_SelectionItemIsSelectedPropertyId => VARIANT::from(e.selected.unwrap_or(false)),
                UIA_ToggleToggleStatePropertyId => {
                    VARIANT::from(i32::from(e.toggle.unwrap_or(false)))
                }
                UIA_ExpandCollapseExpandCollapseStatePropertyId => {
                    VARIANT::from(e.expanded.map_or(ExpandCollapseState_LeafNode.0, |v| {
                        if v {
                            ExpandCollapseState_Expanded.0
                        } else {
                            ExpandCollapseState_Collapsed.0
                        }
                    }))
                }
                _ => VARIANT::default(),
            });
            return value_out(out, value);
        }
        let value = self.link.live_node(self.node).and_then(|_| match id {
            UIA_ControlTypePropertyId => Ok(VARIANT::from(control_type(self.node))),
            // UIA supplies the OS-localized default for a standard ControlType.
            UIA_LocalizedControlTypePropertyId => Ok(VARIANT::default()),
            UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId
            | UIA_IsEnabledPropertyId => Ok(VARIANT::from(true)),
            UIA_IsKeyboardFocusablePropertyId => {
                Ok(VARIANT::from(matches!(self.node.kind, Kind::Row { .. })))
            }
            UIA_ExpandCollapseExpandCollapseStatePropertyId
                if matches!(self.node.kind, Kind::Group { .. }) =>
            {
                Ok(VARIANT::from(self.ExpandCollapseState()?.0))
            }
            UIA_NamePropertyId
            | UIA_ItemStatusPropertyId
            | UIA_HelpTextPropertyId
            | UIA_HasKeyboardFocusPropertyId
            | UIA_IsOffscreenPropertyId
            | UIA_SelectionItemIsSelectedPropertyId => {
                let d = self.read()?;
                Ok(match id {
                    UIA_NamePropertyId => VARIANT::from(d.name.as_str()),
                    UIA_ItemStatusPropertyId => VARIANT::from(d.status.as_str()),
                    UIA_HelpTextPropertyId => VARIANT::from(d.help.as_str()),
                    UIA_HasKeyboardFocusPropertyId => VARIANT::from(d.focus),
                    UIA_IsOffscreenPropertyId => VARIANT::from(d.offscreen),
                    _ => VARIANT::from(d.selected),
                })
            }
            _ => Ok(VARIANT::default()),
        });
        value_out(out, value)
    }
    unsafe fn HostRawElementProvider(&self, out: *mut *mut c_void) -> HRESULT {
        let value = self.link.live_node(self.node).and_then(|_| {
            if self.node != Node::ROOT {
                return Ok(None);
            }
            // SAFETY: the link is live and this is the root for its main HWND;
            // this required hop-free host query reads no APP or thread-local.
            unsafe { UiaHostProviderFromHwnd(self.link.hwnd()).map(Some) }
        });
        interface_out(out, value)
    }
}
impl Fragment_Impl for Provider_Impl {
    unsafe fn Navigate(&self, direction: NavigateDirection, out: *mut *mut c_void) -> HRESULT {
        let node = self.node;
        let answer = navigate(&self.link, node, direction.0).and_then(|node| {
            node.map(|n| get(&self.link, n).and_then(|p| p.cast()))
                .transpose()
        });
        interface_out::<IRawElementProviderFragment>(out, answer)
    }
    unsafe fn GetRuntimeId(&self, out: *mut *mut SAFEARRAY) -> HRESULT {
        value_out(
            out,
            self.link
                .live_node(self.node)
                .and_then(|_| runtime_array(&self.node.runtime_id(self.link.window))),
        )
    }
    unsafe fn BoundingRectangle(&self, out: *mut UiaRect) -> HRESULT {
        value_out(
            out,
            self.read().map(|d| UiaRect {
                left: d.rect[0],
                top: d.rect[1],
                width: (d.rect[2] - d.rect[0]).max(0.0),
                height: (d.rect[3] - d.rect[1]).max(0.0),
            }),
        )
    }
    unsafe fn GetEmbeddedFragmentRoots(&self, out: *mut *mut SAFEARRAY) -> HRESULT {
        value_out(
            out,
            self.link.live_node(self.node).map(|_| std::ptr::null_mut()),
        )
    }
    unsafe fn SetFocus(&self) -> HRESULT {
        self.action(model::Action::Focus)
            .map_or_else(|e| e.code(), |_| HRESULT(0))
    }
    unsafe fn FragmentRoot(&self, out: *mut *mut c_void) -> HRESULT {
        interface_out::<IRawElementProviderFragmentRoot>(
            out,
            self.link
                .live_node(self.node)
                .and_then(|_| get(&self.link, Node::ROOT))
                .and_then(|p| p.cast())
                .map(Some),
        )
    }
}
impl Root_Impl for Provider_Impl {
    unsafe fn ElementProviderFromPoint(&self, x: f64, y: f64, out: *mut *mut c_void) -> HRESULT {
        let value = if self.link.owner == Owner::Main {
            on_ui(&self.link, move |app| model::hit(app, x, y))
        } else {
            let hwnd = self.link.hwnd;
            auxiliary::read(&self.link, move |s| Ok(s.hit(HWND(hwnd as *mut _), x, y)))
        }
        .and_then(|n| {
            n.map(|n| get(&self.link, n).and_then(|p| p.cast()))
                .transpose()
        });
        interface_out::<IRawElementProviderFragment>(out, value)
    }
    unsafe fn GetFocus(&self, out: *mut *mut c_void) -> HRESULT {
        let value = if self.link.owner == Owner::Main {
            on_ui(&self.link, model::focus)
        } else {
            auxiliary::read(&self.link, |s| Ok(s.focus()))
        }
        .and_then(|n| {
            n.map(|n| get(&self.link, n).and_then(|p| p.cast()))
                .transpose()
        });
        interface_out::<IRawElementProviderFragment>(out, value)
    }
}

impl ItemContainer_Impl for Provider_Impl {
    unsafe fn FindItemByProperty(
        &self,
        start: *mut c_void,
        id: UIA_PROPERTY_ID,
        value: std::mem::ManuallyDrop<VARIANT>,
        out: *mut *mut c_void,
    ) -> HRESULT {
        let answer = (|| {
            let start = self.start_node(start)?;
            let search = if id.0 == 0 {
                model::Search::Any
            } else if id == UIA_NamePropertyId {
                model::Search::Name(BSTR::try_from(&*value)?.to_string())
            } else if id == UIA_SelectionItemIsSelectedPropertyId {
                model::Search::Selected(bool::try_from(&*value)?)
            } else {
                return Err(E_INVALIDARG.into());
            };
            let node = self.node;
            on_ui(&self.link, move |app| model::find(app, node, start, search))?
                .map(|n| get(&self.link, n))
                .transpose()
        })();
        interface_out(out, answer)
    }
}
impl ISelectionProvider_Impl for Provider_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let node = self.node;
        let ids = selected(&self.link, node)?;
        provider_array(&self.link, &ids)
    }
    fn CanSelectMultiple(&self) -> Result<BOOL> {
        if matches!(self.node.kind, Kind::Chrome { .. }) {
            let node = self.node;
            return read_element(&self.link, node).map(|e| e.selection_multiple.into());
        }
        self.link
            .live_node(self.node)
            .map(|_| (!matches!(self.node.kind, Kind::Chrome { .. })).into())
    }
    fn IsSelectionRequired(&self) -> Result<BOOL> {
        if matches!(self.node.kind, Kind::Chrome { .. }) {
            let node = self.node;
            return read_element(&self.link, node).map(|e| e.selection_required.into());
        }
        self.link.live_node(self.node).map(|_| false.into())
    }
}
impl ISelectionItemProvider_Impl for Provider_Impl {
    fn Select(&self) -> Result<()> {
        self.action(model::Action::Select)
    }
    fn AddToSelection(&self) -> Result<()> {
        self.action(model::Action::Add)
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        self.action(model::Action::Remove)
    }
    fn IsSelected(&self) -> Result<BOOL> {
        self.read().map(|d| d.selected.into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        self.read()?;
        if matches!(self.node.kind, Kind::Chrome { .. }) {
            let node = self.node;
            let container = selection_owner(&self.link, node)?;
            return get(&self.link, container);
        }
        get(&self.link, self.grid())
    }
}
impl IToggleProvider_Impl for Provider_Impl {
    fn Toggle(&self) -> Result<()> {
        let node = self.node;
        let e = read_element(&self.link, node)?;
        if e.toggle.is_none() {
            return Err(E_INVALIDARG.into());
        }
        if !e.enabled {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        super::defer_invoke(&self.link, node)
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        let node = self.node;
        read_element(&self.link, node).map(|e| {
            if e.toggle == Some(true) {
                ToggleState_On
            } else {
                ToggleState_Off
            }
        })
    }
}
impl IValueProvider_Impl for Provider_Impl {
    fn SetValue(&self, value: &windows::core::PCWSTR) -> Result<()> {
        let e = read_element(&self.link, self.node)?;
        if e.value_read_only {
            return Err(HRESULT(UIA_E_NOTSUPPORTED as i32).into());
        }
        if value.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: UIA supplies a valid NUL-terminated UTF-16 input for the callback.
        // Copy before the owner-thread hop; no borrowed client pointer is queued.
        let text = unsafe { value.to_string() }?;
        auxiliary::act(&self.link, self.node, auxiliary::Action::Value(text))
    }
    fn Value(&self) -> Result<BSTR> {
        let node = self.node;
        read_element(&self.link, node).and_then(|e| {
            e.value
                .map(|v| BSTR::from(v.as_str()))
                .ok_or_else(|| Error::from_hresult(E_INVALIDARG))
        })
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        read_element(&self.link, self.node).map(|e| e.value_read_only.into())
    }
}
impl IRangeValueProvider_Impl for Provider_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        let e = read_element(&self.link, self.node)?;
        if e.range_read_only {
            return Err(HRESULT(UIA_E_NOTSUPPORTED as i32).into());
        }
        if !value.is_finite() {
            return Err(E_INVALIDARG.into());
        }
        auxiliary::act(&self.link, self.node, auxiliary::Action::Range(value))
    }
    fn Value(&self) -> Result<f64> {
        let node = self.node;
        read_element(&self.link, node)
            .and_then(|e| e.range.ok_or_else(|| Error::from_hresult(E_INVALIDARG)))
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        read_element(&self.link, self.node).map(|e| e.range_read_only.into())
    }
    fn Minimum(&self) -> Result<f64> {
        read_element(&self.link, self.node).map(|e| e.range_min)
    }
    fn Maximum(&self) -> Result<f64> {
        read_element(&self.link, self.node).map(|e| e.range_max)
    }
    fn SmallChange(&self) -> Result<f64> {
        read_element(&self.link, self.node).map(|e| e.range_small)
    }
    fn LargeChange(&self) -> Result<f64> {
        read_element(&self.link, self.node).map(|e| e.range_large)
    }
}
impl IScrollItemProvider_Impl for Provider_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        self.action(model::Action::Realize)
    }
}
impl IVirtualizedItemProvider_Impl for Provider_Impl {
    fn Realize(&self) -> Result<()> {
        self.action(model::Action::Realize)
    }
}
impl IInvokeProvider_Impl for Provider_Impl {
    fn Invoke(&self) -> Result<()> {
        if matches!(self.node.kind, Kind::Chrome { .. }) {
            let node = self.node;
            let e = read_element(&self.link, node)?;
            if !e.enabled {
                return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
            }
        }
        self.read()?;
        super::defer_invoke(&self.link, self.node)
    }
}
impl IGridProvider_Impl for Provider_Impl {
    fn GetItem(&self, row: i32, column: i32) -> Result<IRawElementProviderSimple> {
        let node = self.node;
        let id = on_ui(&self.link, move |app| {
            model::grid_item(app, node, row, column)
        })?;
        get(&self.link, id)
    }
    fn RowCount(&self) -> Result<i32> {
        let node = self.node;
        on_ui(&self.link, move |app| {
            model::dimensions(app, node).map(|v| v.0)
        })
    }
    fn ColumnCount(&self) -> Result<i32> {
        let node = self.node;
        on_ui(&self.link, move |app| {
            model::dimensions(app, node).map(|v| v.1)
        })
    }
}
impl ITableProvider_Impl for Provider_Impl {
    fn GetRowHeaders(&self) -> Result<*mut SAFEARRAY> {
        self.read()?;
        provider_array(&self.link, &[])
    }
    fn GetColumnHeaders(&self) -> Result<*mut SAFEARRAY> {
        self.headers(None)
    }
    fn RowOrColumnMajor(&self) -> Result<RowOrColumnMajor> {
        self.link
            .live_node(self.node)
            .map(|_| RowOrColumnMajor_RowMajor)
    }
}

impl IGridItemProvider_Impl for Provider_Impl {
    fn Row(&self) -> Result<i32> {
        self.read().map(|d| d.row)
    }
    fn Column(&self) -> Result<i32> {
        self.read().map(|d| d.column.max(0))
    }
    fn RowSpan(&self) -> Result<i32> {
        self.read().map(|_| 1)
    }
    fn ColumnSpan(&self) -> Result<i32> {
        self.read()?;
        if matches!(self.node.kind, Kind::Row { .. }) {
            let node = self.node;
            on_ui(&self.link, move |app| {
                model::dimensions(app, node).map(|(_, columns)| columns)
            })
        } else {
            Ok(1)
        }
    }
    fn ContainingGrid(&self) -> Result<IRawElementProviderSimple> {
        self.read()?;
        get(&self.link, self.grid())
    }
}
impl ITableItemProvider_Impl for Provider_Impl {
    fn GetRowHeaderItems(&self) -> Result<*mut SAFEARRAY> {
        self.read()?;
        provider_array(&self.link, &[])
    }
    fn GetColumnHeaderItems(&self) -> Result<*mut SAFEARRAY> {
        self.read()?;
        self.headers(match self.node.kind {
            Kind::Cell { column, .. } => Some(column),
            _ => None,
        })
    }
}
impl IExpandCollapseProvider_Impl for Provider_Impl {
    fn Expand(&self) -> Result<()> {
        super::defer_expand(&self.link, self.node, true)
    }
    fn Collapse(&self) -> Result<()> {
        super::defer_expand(&self.link, self.node, false)
    }
    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        self.read().map(|d| match d.expanded {
            None => ExpandCollapseState_LeafNode,
            Some(true) => ExpandCollapseState_Expanded,
            Some(false) => ExpandCollapseState_Collapsed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_details_file_is_data_item_without_expand_pattern() {
        let link = WindowLink::new(HWND::default(), 1);
        let container = Node {
            pane: crate::workspace::PaneId(1),
            generation: 1,
            view: ViewKind::Details,
            kind: Kind::View(ViewKind::Details),
            ..Node::ROOT
        };
        lock(&link.scopes).insert((container.pane, 0), (ViewKind::Details, 1));
        for folder in [false, true] {
            let node = container.row(u32::from(folder), folder);
            assert_eq!(control_type(node), UIA_DataItemControlTypeId.0);
            let p = get(&link, node).unwrap();
            for id in [
                UIA_InvokePatternId,
                UIA_SelectionItemPatternId,
                UIA_ScrollItemPatternId,
                UIA_VirtualizedItemPatternId,
            ] {
                // SAFETY: owned local provider; these fixed patterns do not hop or call UIA.
                assert!(unsafe { p.GetPatternProvider(id) }.is_ok());
            }
            let mut ptr = std::ptr::null_mut();
            // SAFETY: local provider and writable output; verify the nullable ABI for a file.
            let hr = unsafe {
                (p.vtable().GetPatternProvider)(p.as_raw(), UIA_ExpandCollapsePatternId, &mut ptr)
            };
            assert!(hr.is_ok());
            assert_eq!(!ptr.is_null(), folder);
            if !ptr.is_null() {
                // SAFETY: successful callback transferred one IUnknown reference to this test.
                drop(unsafe { IUnknown::from_raw(ptr) });
            }
        }
        lock(&link.providers).clear();
    }
    #[test]
    fn uia_chrome_provider_rejects_retained_nodes_after_surface_removal() {
        let link = WindowLink::new(HWND::default(), 1);
        let node = Node::chrome(chrome::Surface::Tabs, 1, 0);
        lock(&link.chrome_nodes).insert(node, UIA_TabItemControlTypeId.0);
        let retained = get(&link, node).unwrap();
        // SAFETY: fixed identity/type query on our agile provider, with no APP
        // installed. It must be answered from plain WindowLink metadata.
        let ty = unsafe { retained.GetPropertyValue(UIA_ControlTypePropertyId) }.unwrap();
        assert_eq!(i32::try_from(&ty).unwrap(), UIA_TabItemControlTypeId.0);
        lock(&link.chrome_nodes).remove(&node);
        // SAFETY: our retained agile provider; deliberately retired plain identity.
        assert_eq!(
            unsafe { retained.ProviderOptions() }.unwrap_err().code(),
            UNAVAILABLE
        );
        assert_eq!(get(&link, node).unwrap_err().code(), UNAVAILABLE);
        assert_eq!(link.hops.load(Ordering::Relaxed), 0);
        lock(&link.providers).clear();
    }
    #[test]
    fn uia_nullable_interfaces_match_sdk_abi_and_return_real_null() {
        assert_eq!(Simple::IID, IRawElementProviderSimple::IID);
        assert_eq!(Fragment::IID, IRawElementProviderFragment::IID);
        assert_eq!(Root::IID, IRawElementProviderFragmentRoot::IID);
        assert_eq!(ItemContainer::IID, IItemContainerProvider::IID);
        assert_eq!(
            std::mem::size_of::<Simple_Vtbl>(),
            std::mem::size_of::<IRawElementProviderSimple_Vtbl>()
        );
        assert_eq!(
            std::mem::size_of::<Fragment_Vtbl>(),
            std::mem::size_of::<IRawElementProviderFragment_Vtbl>()
        );
        assert_eq!(
            std::mem::size_of::<Root_Vtbl>(),
            std::mem::size_of::<IRawElementProviderFragmentRoot_Vtbl>()
        );
        assert_eq!(
            std::mem::size_of::<ItemContainer_Vtbl>(),
            std::mem::size_of::<IItemContainerProvider_Vtbl>()
        );
        let link = WindowLink::new(HWND::default(), 1);
        let root = get(&link, Node::ROOT).unwrap();
        let mut pointer = std::ptr::dangling_mut::<c_void>();
        // SAFETY: raw SDK vtable of our own live provider. Output points to a
        // writable pointer slot, initialized non-null to verify explicit clear.
        let code = unsafe {
            (root.vtable().GetPatternProvider)(root.as_raw(), UIA_InvokePatternId, &mut pointer)
        };
        assert_eq!(code, HRESULT(0));
        assert!(pointer.is_null());
        // SAFETY: same owned provider; intentionally null COM out parameter.
        let code = unsafe {
            (root.vtable().GetPatternProvider)(
                root.as_raw(),
                UIA_InvokePatternId,
                std::ptr::null_mut(),
            )
        };
        assert_eq!(code, E_POINTER);
        let container: IItemContainerProvider = root.cast().unwrap();
        let borrowed = VARIANT::from("caller owns this BSTR");
        for _ in 0..32 {
            // SAFETY: same owned provider, intentionally unsupported property.
            // The ABI passes VARIANT by value but must not free caller storage.
            let result =
                unsafe { container.FindItemByProperty(None, UIA_PROPERTY_ID(-1), &borrowed) };
            assert_eq!(result.unwrap_err().code(), E_INVALIDARG);
            assert_eq!(
                BSTR::try_from(&borrowed).unwrap().to_string(),
                "caller owns this BSTR"
            );
        }
        lock(&link.providers).clear();
    }
    #[test]
    fn uia_provider_cache_is_bounded_reuses_identity_and_rejects_dead_or_stale_nodes() {
        let link = WindowLink::new(HWND::default(), 1);
        let first = get(&link, Node::ROOT).unwrap();
        let second = get(&link, Node::ROOT).unwrap();
        assert_eq!(
            first.cast::<IUnknown>().unwrap(),
            second.cast::<IUnknown>().unwrap()
        );
        let container = Node {
            pane: crate::workspace::PaneId(1),
            generation: 1,
            view: ViewKind::List,
            kind: Kind::View(ViewKind::List),
            ..Node::ROOT
        };
        lock(&link.scopes).insert((container.pane, 0), (ViewKind::List, 1));
        let retained = get(&link, container.row(0, false)).unwrap();
        for key in 0..3000 {
            get(&link, container.row(key, false)).unwrap();
        }
        assert_eq!(lock(&link.providers).len(), 2048);
        assert!(lock(&link.providers).contains_key(&Node::ROOT));
        assert_eq!(
            first
                .cast_object_ref::<Provider>()
                .unwrap()
                .start_node(retained.as_raw())
                .unwrap(),
            Some(container.row(0, false))
        );
        let row = get(&link, container.row(2999, false)).unwrap();
        lock(&link.scopes).insert((container.pane, 0), (ViewKind::List, 2));
        // SAFETY: live owned provider, state generation deliberately retired.
        assert_eq!(
            unsafe { row.ProviderOptions() }.unwrap_err().code(),
            UNAVAILABLE
        );
        link.dead.store(true, Ordering::Release);
        // SAFETY: a retained provider after its window is marked dead.
        assert_eq!(
            unsafe { first.ProviderOptions() }.unwrap_err().code(),
            UNAVAILABLE
        );
        assert_eq!(link.hops.load(Ordering::Relaxed), 0);
        lock(&link.providers).clear();
    }
}

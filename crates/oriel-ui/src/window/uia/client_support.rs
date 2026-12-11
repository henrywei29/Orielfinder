//! Test-only COM boundary, included by client_test.rs, never by the executable.
#![allow(dead_code)] // Shared clients use different subsets in each integration target.
use super::*;
use std::{
    sync::Condvar,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::E_POINTER, System::Com::SAFEARRAY};

#[derive(Default)]
struct Wake {
    generation: Mutex<u64>,
    changed: Condvar,
}
impl Wake {
    fn notify(&self) {
        *self.generation.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.changed.notify_all();
    }
}
#[implement(
    IUIAutomationPropertyChangedEventHandler,
    IUIAutomationStructureChangedEventHandler,
    IUIAutomationEventHandler
)]
struct Changes(Arc<Wake>);
impl IUIAutomationPropertyChangedEventHandler_Impl for Changes_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        _: Option<&IUIAutomationElement>,
        _: UIA_PROPERTY_ID,
        _: &VARIANT,
    ) -> Result<()> {
        self.0.notify();
        Ok(())
    }
}
impl IUIAutomationStructureChangedEventHandler_Impl for Changes_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _: Option<&IUIAutomationElement>,
        _: StructureChangeType,
        _: *const SAFEARRAY,
    ) -> Result<()> {
        self.0.notify();
        Ok(())
    }
}
impl IUIAutomationEventHandler_Impl for Changes_Impl {
    fn HandleAutomationEvent(
        &self,
        _: Option<&IUIAutomationElement>,
        _: UIA_EVENT_ID,
    ) -> Result<()> {
        self.0.notify();
        Ok(())
    }
}
pub struct Watch {
    automation: IUIAutomation,
    root: IUIAutomationElement,
    properties: IUIAutomationPropertyChangedEventHandler,
    structure: IUIAutomationStructureChangedEventHandler,
    event: IUIAutomationEventHandler,
    wake: Arc<Wake>,
    seen: Mutex<u64>,
}
impl Watch {
    /// Event-driven wait, with a bounded timeout so file/worker completion can
    /// also be observed even when Windows does not emit another UIA event.
    pub fn wait(&self, timeout: Duration) {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let generation = self
            .wake
            .generation
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (generation, _) = self
            .wake
            .changed
            .wait_timeout_while(generation, timeout, |v| *v == *seen)
            .unwrap_or_else(|e| e.into_inner());
        *seen = *generation;
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: owned MTA interfaces; handlers remain alive throughout removal.
        unsafe {
            let _ = self
                .automation
                .RemovePropertyChangedEventHandler(&self.root, &self.properties);
            let _ = self
                .automation
                .RemoveStructureChangedEventHandler(&self.root, &self.structure);
            let _ = self.automation.RemoveAutomationEventHandler(
                UIA_Window_WindowOpenedEventId,
                &self.root,
                &self.event,
            );
        }
    }
}
#[derive(Clone, Copy)]
pub struct Limits {
    pub depth: usize,
    pub count: usize,
    pub timeout: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            depth: 32,
            count: 4096,
            timeout: Duration::from_secs(20),
        }
    }
}
#[derive(Clone, Debug)]
pub struct DumpNode {
    pub depth: usize,
    pub control_type: i32,
    pub name: String,
    pub automation_id: String,
    pub patterns: Vec<&'static str>,
    pub accelerator: String,
    pub access_key: String,
    pub offscreen: bool,
    pub content: bool,
}
pub struct WalkReport {
    pub nodes: Vec<DumpNode>,
    pub error: Option<String>,
}
impl Client {
    pub fn is_foreground(hwnd: isize) -> bool {
        // SAFETY: read-only foreground HWND query; never activates a window or
        // redirects input away from the coordinator's live desktop.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize == hwnd }
    }
    pub fn raw_first_child(&self, item: &Item) -> Result<Option<Item>> {
        // SAFETY: read-only RawView query on an element retained by this MTA client.
        unsafe {
            let Some(walker) = nullable(self.automation.RawViewWalker())? else {
                return Ok(None);
            };
            nullable(walker.GetFirstChildElement(&item.0)).map(|child| child.map(Item))
        }
    }
    pub fn same_element(&self, first: &Item, second: &Item) -> Result<bool> {
        // SAFETY: both retained elements belong to this MTA client; compare
        // identities without reading or activating another application.
        unsafe {
            self.automation
                .CompareElements(&first.0, &second.0)
                .map(|same| same.as_bool())
        }
    }
    pub fn focused_edit(&self, pid: u32) -> Result<Item> {
        // SAFETY: read-only focus query; verify PID/type before returning an
        // actionable item so typing cannot escape the isolated child process.
        unsafe {
            let item = Item(required(self.automation.GetFocusedElement())?);
            if item.pid()? != pid as i32 || item.0.CurrentControlType()? != UIA_EditControlTypeId {
                return Err(E_POINTER.into());
            }
            Ok(item)
        }
    }
    pub fn root(&self) -> Item {
        Item(self.root.clone())
    }
    pub fn timeouts(&self, millis: u32) -> Result<()> {
        let v2: IUIAutomation2 = self.automation.cast()?;
        // SAFETY: supported on the CUIAutomation8 client; only bounds client IPC.
        unsafe {
            v2.SetConnectionTimeout(millis)?;
            v2.SetTransactionTimeout(millis)
        }
    }
    pub fn window_by_hwnd(&self, hwnd: isize, pid: u32) -> Result<Item> {
        let mut owner = 0;
        // SAFETY: read-only HWND ownership check before attaching a UIA client.
        unsafe {
            GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut owner));
        }
        assert_eq!(owner, pid, "UIA target belongs to another process");
        // SAFETY: only the checked child HWND is attached.
        let item = Item(unsafe { required(self.automation.ElementFromHandle(HWND(hwnd as _)))? });
        assert_eq!(item.pid()?, pid as i32);
        Ok(item)
    }
    pub fn windows(&self, pid: u32) -> Result<Vec<Item>> {
        // SAFETY: enumerates only desktop children matching the isolated PID;
        // it neither traverses nor acts on unrelated application subtrees.
        unsafe {
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(pid as i32))?;
            let Some(desktop) = nullable(self.automation.GetRootElement())? else {
                return Ok(Vec::new());
            };
            let Some(all) = nullable(desktop.FindAll(TreeScope_Children, &condition))? else {
                return Ok(Vec::new());
            };
            let mut items = Vec::new();
            for i in 0..all.Length()? {
                if let Some(item) = nullable(all.GetElement(i))? {
                    items.push(Item(item));
                }
            }
            Ok(items)
        }
    }
    pub fn find(&self, root: &Item, kind: UIA_CONTROLTYPE_ID, name: Option<&str>) -> Result<Item> {
        // SAFETY: conditions are owned across this child-scoped UIA query.
        unsafe {
            let ty = self
                .automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?;
            let condition = if let Some(name) = name {
                let name = self
                    .automation
                    .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name))?;
                self.automation.CreateAndCondition(&ty, &name)?
            } else {
                ty
            };
            required(root.0.FindFirst(TreeScope_Descendants, &condition)).map(Item)
        }
    }
    pub fn find_toggle(&self, root: &Item, name: &str) -> Result<Option<Item>> {
        // SAFETY: query stays in the supplied child subtree; support is tested
        // through TogglePattern rather than assuming a particular ControlType.
        unsafe {
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name))?;
            if let Some(all) = nullable(root.0.FindAll(TreeScope_Descendants, &condition))? {
                for i in 0..all.Length()? {
                    if let Some(item) = nullable(all.GetElement(i))? {
                        if nullable(item.GetCurrentPattern(UIA_TogglePatternId))?.is_some() {
                            return Ok(Some(Item(item)));
                        }
                    }
                }
            }
            Ok(None)
        }
    }
    pub fn watch(&self, root: &Item) -> Result<Watch> {
        let wake = Arc::new(Wake::default());
        let properties: IUIAutomationPropertyChangedEventHandler = Changes(wake.clone()).into();
        let structure = properties.cast::<IUIAutomationStructureChangedEventHandler>()?;
        let event = properties.cast::<IUIAutomationEventHandler>()?;
        let watch = Watch {
            automation: self.automation.clone(),
            root: root.0.clone(),
            properties,
            structure,
            event,
            wake,
            seen: Mutex::new(0),
        };
        // SAFETY: agile callbacks only wake a condvar; no UIA state is read in
        // the callbacks. Watch owns handlers until they have been removed.
        unsafe {
            self.automation.AddPropertyChangedEventHandlerNativeArray(
                &watch.root,
                TreeScope_Subtree,
                None,
                &watch.properties,
                &[
                    UIA_NamePropertyId,
                    UIA_ToggleToggleStatePropertyId,
                    UIA_SelectionItemIsSelectedPropertyId,
                    UIA_ValueValuePropertyId,
                    UIA_RangeValueValuePropertyId,
                ],
            )?;
            self.automation.AddStructureChangedEventHandler(
                &watch.root,
                TreeScope_Subtree,
                None,
                &watch.structure,
            )?;
            self.automation.AddAutomationEventHandler(
                UIA_Window_WindowOpenedEventId,
                &watch.root,
                TreeScope_Subtree,
                None,
                &watch.event,
            )?;
        }
        Ok(watch)
    }
    pub fn snapshot(&self, root: &Item, limits: Limits) -> WalkReport {
        let mut nodes = Vec::new();
        let error = self
            .snapshot_into(root, limits, &mut nodes)
            .err()
            .map(|e| e.to_string());
        WalkReport { nodes, error }
    }
    fn snapshot_into(&self, root: &Item, limits: Limits, out: &mut Vec<DumpNode>) -> Result<()> {
        let deadline = Instant::now() + limits.timeout;
        let pid = root.pid()?;
        // SAFETY: initialized MTA client, walker is restricted to this root.
        let Some(walker) = (unsafe { nullable(self.automation.ControlViewWalker())? }) else {
            return Ok(());
        };
        let watch = self.watch(root)?;
        let mut pending = vec![(root.clone(), 0)];
        while let Some((item, depth)) = pending.pop() {
            if Instant::now() >= deadline || out.len() >= limits.count {
                return Err(windows::core::Error::new(
                    windows::core::HRESULT(UIA_E_TIMEOUT as i32),
                    "UIA walk exceeded time/count bound",
                ));
            }
            if item.pid()? != pid {
                return Err(windows::Win32::Foundation::E_ACCESSDENIED.into());
            }
            match item.dump_node(depth) {
                Ok(node) => out.push(node),
                Err(e) if e.code() == windows::Win32::Foundation::RPC_E_CALL_REJECTED => {
                    watch.wait(Duration::from_millis(20));
                    pending.push((item, depth));
                    continue;
                }
                Err(e) => return Err(e),
            }
            // SAFETY: read-only ControlViewWalker calls on retained elements.
            unsafe {
                let mut child = nullable(walker.GetFirstChildElement(&item.0))?;
                let mut children = Vec::new();
                while let Some(current) = child {
                    if depth >= limits.depth
                        || out.len() + pending.len() + children.len() >= limits.count
                        || Instant::now() >= deadline
                    {
                        return Err(windows::core::Error::new(
                            windows::core::HRESULT(UIA_E_TIMEOUT as i32),
                            "UIA walk exceeded depth/count/time bound",
                        ));
                    }
                    child = nullable(walker.GetNextSiblingElement(&current))?;
                    children.push((Item(current), depth + 1));
                }
                pending.extend(children.into_iter().rev());
            }
        }
        Ok(())
    }
}
impl Item {
    pub fn has_keyboard_focus(&self) -> Result<bool> {
        // SAFETY: read-only property query on the retained child-app element.
        unsafe {
            self.0
                .CurrentHasKeyboardFocus()
                .map(|focused| focused.as_bool())
        }
    }
    pub fn set_value(&self, value: &str) -> Result<()> {
        // SAFETY: the native EDIT's own UIA Value pattern handles this write.
        unsafe {
            required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId),
            )?
            .SetValue(&BSTR::from(value))
        }
    }
    pub fn pid(&self) -> Result<i32> {
        // SAFETY: read-only property of a retained client element.
        unsafe { self.0.CurrentProcessId() }
    }
    pub fn invoke(&self) -> Result<()> {
        // SAFETY: invokes only the element's advertised UIA action.
        unsafe {
            required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId),
            )?
            .Invoke()
        }
    }
    pub fn close(&self) -> Result<()> {
        // SAFETY: closes only the retained child window through its UIA pattern.
        unsafe {
            required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationWindowPattern>(UIA_WindowPatternId),
            )?
            .Close()
        }
    }
    pub fn toggle_state(&self) -> Result<bool> {
        // SAFETY: read-only advertised toggle state.
        unsafe {
            required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId),
            )?
            .CurrentToggleState()
            .map(|s| s == ToggleState_On)
        }
    }
    pub fn dump_node(&self, depth: usize) -> Result<DumpNode> {
        // SAFETY: read-only UIA properties/pattern queries on the retained item.
        unsafe {
            let mut patterns = Vec::new();
            for (id, name) in [
                (UIA_InvokePatternId, "Invoke"),
                (UIA_TogglePatternId, "Toggle"),
                (UIA_SelectionPatternId, "Selection"),
                (UIA_SelectionItemPatternId, "SelectionItem"),
                (UIA_ExpandCollapsePatternId, "ExpandCollapse"),
                (UIA_ValuePatternId, "Value"),
                (UIA_RangeValuePatternId, "RangeValue"),
                (UIA_GridPatternId, "Grid"),
                (UIA_TablePatternId, "Table"),
                (UIA_ScrollItemPatternId, "ScrollItem"),
                (UIA_VirtualizedItemPatternId, "VirtualizedItem"),
                (UIA_ItemContainerPatternId, "ItemContainer"),
                (UIA_WindowPatternId, "Window"),
                (UIA_TextPatternId, "Text"),
            ] {
                match nullable(self.0.GetCurrentPattern(id)) {
                    Ok(Some(_)) => patterns.push(name),
                    Ok(None) => {}
                    Err(e)
                        if e.code() == E_POINTER
                            || e.code() == windows::Win32::Foundation::E_NOINTERFACE
                            || e.code() == windows::core::HRESULT(UIA_E_NOTSUPPORTED as i32) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(DumpNode {
                depth,
                control_type: self.0.CurrentControlType()?.0,
                name: self.0.CurrentName()?.to_string(),
                automation_id: self.0.CurrentAutomationId()?.to_string(),
                patterns,
                accelerator: self.0.CurrentAcceleratorKey()?.to_string(),
                access_key: self.0.CurrentAccessKey()?.to_string(),
                offscreen: self.0.CurrentIsOffscreen()?.as_bool(),
                content: self.0.CurrentIsContentElement()?.as_bool(),
            })
        }
    }
}

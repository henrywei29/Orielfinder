//! Safe helpers compiled only by crates/oriel-app/tests/uia.rs via #[path].
//! Keeps the client's COM unsafe boundary in window/uia, out of app test logic.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use windows::{
    core::{implement, Result, VARIANT},
    Win32::{
        Foundation::HWND,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::{Accessibility::*, WindowsAndMessaging::GetWindowThreadProcessId},
    },
};

#[implement(IUIAutomationEventHandler)]
struct Events {
    received: Arc<AtomicU64>,
}
impl IUIAutomationEventHandler_Impl for Events_Impl {
    fn HandleAutomationEvent(
        &self,
        _sender: Option<&IUIAutomationElement>,
        _id: UIA_EVENT_ID,
    ) -> Result<()> {
        // UIA can deliver on any thread. No APP/TLS or element reads here.
        self.received.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: successful MTA initialization on this test thread; declared
        // after the interfaces in Client so it is dropped after those fields.
        unsafe {
            CoUninitialize();
        }
    }
}
pub struct Client {
    automation: IUIAutomation,
    root: IUIAutomationElement,
    handler: IUIAutomationEventHandler,
    events: Arc<AtomicU64>,
    _apartment: Apartment,
}
pub struct Item(IUIAutomationElement);
impl Client {
    pub fn new(hwnd: isize, pid: u32) -> Result<Self> {
        let hwnd = HWND(hwnd as *mut _);
        let mut owner = 0;
        // SAFETY: read-only pid query for the child-provided HWND only.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
        }
        assert_eq!(owner, pid, "UIA must only target the isolated child");
        // SAFETY: this test thread has no prior COM initialization; every
        // successful initialization has a matching Apartment guard below.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        let apartment = Apartment;
        // SAFETY: MTA initialized; instantiate only the standard UIA client.
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
        // SAFETY: HWND belongs to the launched pid, checked above. No desktop-
        // wide enumeration or input is used.
        let root = unsafe { automation.ElementFromHandle(hwnd)? };
        // SAFETY: initialized UIA element, read-only identity verification.
        assert_eq!(unsafe { root.CurrentProcessId()? }, pid as i32);
        let events = Arc::new(AtomicU64::new(0));
        let handler: IUIAutomationEventHandler = Events {
            received: events.clone(),
        }
        .into();
        // SAFETY: listener is restricted to this child's content subtree; the
        // handler is agile, holds only an atomic and remains owned by Client.
        unsafe {
            automation.AddAutomationEventHandler(
                UIA_SelectionItem_ElementSelectedEventId,
                &root,
                TreeScope_Subtree,
                None,
                &handler,
            )?;
        }
        Ok(Self {
            automation,
            root,
            handler,
            events,
            _apartment: apartment,
        })
    }
    pub fn item(&self, name: &str) -> Result<Item> {
        let name = VARIANT::from(name);
        // SAFETY: valid UIA client and child-scoped root. Condition value is
        // owned through the calls; search stays inside this app's subtree.
        unsafe {
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_NamePropertyId, &name)?;
            self.root
                .FindFirst(TreeScope_Descendants, &condition)
                .map(Item)
        }
    }
    pub fn events(&self) -> u64 {
        self.events.load(Ordering::Relaxed)
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: MTA still initialized and these owned interfaces remain alive
        // during Drop. Removal occurs after child-exit timing has been logged.
        let _ = unsafe {
            self.automation.RemoveAutomationEventHandler(
                UIA_SelectionItem_ElementSelectedEventId,
                &self.root,
                &self.handler,
            )
        };
    }
}
impl Item {
    pub fn name(&self) -> Result<String> {
        // SAFETY: retained COM element queried on its owning MTA thread.
        unsafe { self.0.CurrentName().map(|s| s.to_string()) }
    }
    pub fn selected(&self) -> Result<bool> {
        // SAFETY: UIA owns the queried pattern interface and returns a BOOL.
        unsafe {
            let pattern: IUIAutomationSelectionItemPattern =
                self.0.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
            pattern.CurrentIsSelected().map(|s| s.as_bool())
        }
    }
    pub fn select(&self) -> Result<()> {
        // SAFETY: valid UIA pattern; this changes only the child app's own model.
        unsafe {
            let pattern: IUIAutomationSelectionItemPattern =
                self.0.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
            pattern.Select()
        }
    }
}

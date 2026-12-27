//! Safe helpers compiled only by crates/oriel-app/tests/uia.rs via #[path].
//! Keeps the client's COM unsafe boundary in window/uia, out of app test logic.
#[path = "client_support.rs"]
mod support;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
#[allow(unused_imports)] // Different integration targets use different helpers.
pub use support::{DumpNode, Limits, WalkReport, Watch};
use windows::{
    core::{implement, Interface, Result, BSTR, VARIANT},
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
#[implement(IUIAutomationNotificationEventHandler)]
struct Notifications {
    text: Arc<Mutex<Vec<String>>>,
}
impl IUIAutomationNotificationEventHandler_Impl for Notifications_Impl {
    fn HandleNotificationEvent(
        &self,
        _: Option<&IUIAutomationElement>,
        _: NotificationKind,
        _: NotificationProcessing,
        text: &BSTR,
        activity: &BSTR,
    ) -> Result<()> {
        if activity == "OrielFolder.Toast" {
            self.text
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(text.to_string());
        }
        Ok(())
    }
}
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
    notification_handler: IUIAutomationNotificationEventHandler,
    notification_text: Arc<Mutex<Vec<String>>>,
    _apartment: Apartment,
}
#[derive(Clone)]
pub struct Item(IUIAutomationElement);
/// windows-rs maps a null COM output to Error(S_OK) on several UIA APIs.
/// Optional interface outputs must be decoded before distinguishing failures.
pub fn nullable<T>(value: Result<T>) -> Result<Option<T>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.code().is_ok() || e.code() == windows::Win32::Foundation::E_POINTER => Ok(None),
        Err(e) => Err(e),
    }
}
fn required<T>(value: Result<T>) -> Result<T> {
    nullable(value)?.ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
}
/// Windows' UIA client library fails with E_FAIL when two threads use it for the
/// first time at once, as tests in one process do. So connect one at a time.
static CONNECTING: Mutex<()> = Mutex::new(());

impl Client {
    pub fn new(hwnd: isize, pid: u32) -> Result<Self> {
        let _connecting = CONNECTING.lock().unwrap_or_else(|e| e.into_inner());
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
        let automation: IUIAutomation = unsafe {
            required(CoCreateInstance(
                &CUIAutomation8,
                None,
                CLSCTX_INPROC_SERVER,
            ))?
        };
        // SAFETY: HWND belongs to the launched pid, checked above. No desktop-
        // wide enumeration or input is used.
        let root = unsafe { required(automation.ElementFromHandle(hwnd))? };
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
        let notification_text = Arc::new(Mutex::new(Vec::new()));
        let notification_handler: IUIAutomationNotificationEventHandler = Notifications {
            text: notification_text.clone(),
        }
        .into();
        let latest: IUIAutomation5 = automation.cast()?;
        // SAFETY: listener stays within the isolated child's subtree; agile
        // handler owns only a mutex of strings and lives until Client drops.
        unsafe {
            latest.AddNotificationEventHandler(
                &root,
                TreeScope_Subtree,
                None,
                &notification_handler,
            )?;
        }
        Ok(Self {
            automation,
            root,
            handler,
            events,
            notification_handler,
            notification_text,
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
            required(self.root.FindFirst(TreeScope_Descendants, &condition)).map(Item)
        }
    }
    pub fn events(&self) -> u64 {
        self.events.load(Ordering::Relaxed)
    }
    pub fn control(&self, kind: UIA_CONTROLTYPE_ID) -> Result<Item> {
        find_control(&self.automation, &self.root, kind)
    }
    pub fn notifications(&self) -> Vec<String> {
        self.notification_text
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}
fn find_control(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    kind: UIA_CONTROLTYPE_ID,
) -> Result<Item> {
    // SAFETY: owned MTA interfaces; search is restricted to the child subtree.
    unsafe {
        let condition = automation
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?;
        required(root.FindFirst(TreeScope_Descendants, &condition)).map(Item)
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        if let Ok(latest) = self.automation.cast::<IUIAutomation5>() {
            // SAFETY: interfaces and handler are still live on this MTA thread.
            let _ = unsafe {
                latest.RemoveNotificationEventHandler(&self.root, &self.notification_handler)
            };
        }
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
    pub fn expandable_child(&self, client: &Client) -> Result<Item> {
        // SAFETY: child-scoped enumeration of retained UIA interfaces on the
        // initialized MTA; GetCurrentPattern only queries advertised providers.
        unsafe {
            let condition = client.automation.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_TreeItemControlTypeId.0),
            )?;
            if let Some(children) = nullable(self.0.FindAll(TreeScope_Descendants, &condition))? {
                for i in 0..children.Length()? {
                    if let Some(item) = nullable(children.GetElement(i))?.map(Item) {
                        if item.expanded().is_ok() {
                            return Ok(item);
                        }
                    }
                }
            }
        }
        Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            UIA_E_ELEMENTNOTAVAILABLE as i32,
        )))
    }
    pub fn control(&self, client: &Client, kind: UIA_CONTROLTYPE_ID) -> Result<Item> {
        find_control(&client.automation, &self.0, kind)
    }
    pub fn accelerator(&self) -> Result<String> {
        // SAFETY: read-only property on the retained isolated-child element.
        unsafe { self.0.CurrentAcceleratorKey().map(|s| s.to_string()) }
    }
    pub fn toggle(&self) -> Result<()> {
        // SAFETY: this invokes only the isolated child's advertised pattern.
        unsafe {
            required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId),
            )?
            .Toggle()
        }
    }
    pub fn expanded(&self) -> Result<bool> {
        // SAFETY: retained element's advertised expand pattern, read-only.
        unsafe {
            required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    ),
            )?
            .CurrentExpandCollapseState()
            .map(|v| v == ExpandCollapseState_Expanded)
        }
    }
    pub fn expand(&self, expanded: bool) -> Result<()> {
        // SAFETY: action targets only the isolated child's group/menu.
        unsafe {
            let p = required(
                self.0
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    ),
            )?;
            if expanded {
                p.Expand()
            } else {
                p.Collapse()
            }
        }
    }
    pub fn name(&self) -> Result<String> {
        // SAFETY: retained COM element queried on its owning MTA thread.
        unsafe { self.0.CurrentName().map(|s| s.to_string()) }
    }
    pub fn selected(&self) -> Result<bool> {
        // SAFETY: UIA owns the queried pattern interface and returns a BOOL.
        unsafe {
            let pattern: IUIAutomationSelectionItemPattern =
                required(self.0.GetCurrentPatternAs(UIA_SelectionItemPatternId))?;
            pattern.CurrentIsSelected().map(|s| s.as_bool())
        }
    }
    pub fn select(&self) -> Result<()> {
        // SAFETY: valid UIA pattern; this changes only the child app's own model.
        unsafe {
            let pattern: IUIAutomationSelectionItemPattern =
                required(self.0.GetCurrentPatternAs(UIA_SelectionItemPatternId))?;
            pattern.Select()
        }
    }
}

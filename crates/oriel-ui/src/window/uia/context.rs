//! HWND-local UIA state on an unchanged owner thread. The default App context
//! stays allocation-free; additional contexts are allocated only on GETOBJECT.
//! A scoped Rc is cloned before callouts, never a borrow of the context map.
use super::*;
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Context {
    pub root: Cell<bool>,
    pub destroyed: Cell<bool>,
    pub link: RefCell<Option<Arc<WindowLink>>>,
    pub chrome: chrome::ContextState,
    pub auxiliary: auxiliary::ContextState,
    pub monitor: RefCell<Option<monitor::Monitor>>,
    pub generations: RefCell<Option<node::Generations>>,
}
thread_local! {
    static DEFAULT: Context = Context::default();
    static DEFAULT_HWND: Cell<isize> = const { Cell::new(0) };
    static CURRENT: RefCell<Option<Rc<Context>>> = const { RefCell::new(None) };
    static WINDOWS: RefCell<HashMap<isize, Rc<Context>>> = RefCell::new(HashMap::new());
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ROOTS: Cell<usize> = const { Cell::new(0) };
}
pub(super) struct Local<T>(fn(&Context) -> &T);
impl<T> Local<T> {
    pub const fn new(field: fn(&Context) -> &T) -> Self {
        Self(field)
    }
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let selected = CURRENT.with(|c| c.borrow().clone());
        if let Some(c) = selected {
            f((self.0)(&c))
        } else {
            DEFAULT.with(|c| f((self.0)(c)))
        }
    }
}
impl<T: Copy> Local<Cell<T>> {
    pub fn get(&self) -> T {
        self.with(Cell::get)
    }
    pub fn set(&self, value: T) {
        self.with(|c| c.set(value));
    }
    pub fn replace(&self, value: T) -> T {
        self.with(|c| c.replace(value))
    }
}
pub(super) struct RootFlag;
impl RootFlag {
    pub fn get(&self) -> bool {
        ACTIVE.get()
    }
    pub fn set(&self, value: bool) {
        let old = Local::new(|c| &c.root).replace(value);
        ACTIVE.set(value);
        if old != value {
            ROOTS.set(if value {
                ROOTS.get() + 1
            } else {
                ROOTS.get() - 1
            });
        }
    }
    pub fn replace(&self, value: bool) -> bool {
        let old = self.get();
        self.set(value);
        old
    }
}
pub(super) fn active() -> bool {
    ACTIVE.get()
}
pub(super) fn any_root() -> bool {
    ROOTS.get() != 0
}
pub(super) fn bind_default(hwnd: HWND) {
    if DEFAULT_HWND.get() == 0 {
        DEFAULT_HWND.set(hwnd.0 as isize);
    }
}
struct Restore(Option<Rc<Context>>);
impl Drop for Restore {
    fn drop(&mut self) {
        let old = self.0.take();
        let active = old
            .as_ref()
            .map_or_else(|| DEFAULT.with(|c| c.root.get()), |c| c.root.get());
        CURRENT.with(|c| *c.borrow_mut() = old);
        ACTIVE.set(active);
    }
}
pub(super) fn in_window<R>(hwnd: HWND, create: bool, f: impl FnOnce() -> R) -> Option<R> {
    let _restore = enter_window(hwnd, create)?;
    Some(f())
}
// HWND selection is independent of the caller's closure/result type.
#[inline(never)]
fn enter_window(hwnd: HWND, create: bool) -> Option<Restore> {
    if create {
        bind_default(hwnd);
    }
    let next = if DEFAULT_HWND.get() == hwnd.0 as isize {
        None
    } else {
        Some(WINDOWS.with(|windows| {
            let mut windows = windows.borrow_mut();
            if create {
                Some(windows.entry(hwnd.0 as isize).or_default().clone())
            } else {
                windows.get(&(hwnd.0 as isize)).cloned()
            }
        })?)
    };
    let active = next
        .as_ref()
        .map_or_else(|| DEFAULT.with(|c| c.root.get()), |c| c.root.get());
    let old = CURRENT.with(|c| c.replace(next));
    ACTIVE.set(active);
    Some(Restore(old))
}
pub(super) fn in_default<R>(f: impl FnOnce() -> R) -> R {
    let old = CURRENT.with(|c| c.replace(None));
    ACTIVE.set(DEFAULT.with(|c| c.root.get()));
    let _restore = Restore(old);
    f()
}
pub(super) fn remove(hwnd: HWND) {
    WINDOWS.with(|c| {
        c.borrow_mut().remove(&(hwnd.0 as isize));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_two_hwnd_contexts_keep_other_root_live_after_one_is_dead() {
        let first = HWND(101usize as _);
        let second = HWND(202usize as _);
        let a = WindowLink::new(first, 1);
        let b = WindowLink::new(second, 2);
        let pa = provider::get(&a, Node::ROOT).unwrap();
        let pb = provider::get(&b, Node::ROOT).unwrap();
        for link in [&a, &b] {
            in_window(link.hwnd(), true, || {
                ROOT_CREATED.set(true);
                LINK.with(|c| *c.borrow_mut() = Some(link.clone()));
                chrome::invalidate();
            })
            .unwrap();
        }
        in_window(first, false, || {
            let retired = retire_current().unwrap();
            assert_eq!(retired.0.hwnd, a.hwnd);
            assert!(DESTROYED.get());
        })
        .unwrap();
        // SAFETY: local concrete providers; the fixed property reads only the
        // link's liveness and does not call UIA or access the fake HWND.
        unsafe {
            assert_eq!(
                pa.GetPropertyValue(UIA_ControlTypePropertyId)
                    .unwrap_err()
                    .code(),
                UNAVAILABLE
            );
            assert!(pb.GetPropertyValue(UIA_ControlTypePropertyId).is_ok());
        }
        assert_eq!(
            bridge::call(&a, || Ok(1), 1000).unwrap_err().code(),
            UNAVAILABLE
        );
        assert_eq!(bridge::call(&b, || Ok(2), 1000).unwrap(), 2);
        in_window(second, false, || {
            assert!(active());
            assert!(!DESTROYED.get());
            assert_eq!(LINK.with(|c| c.borrow().as_ref().unwrap().hwnd), b.hwnd);
            ROOT_CREATED.set(false);
        })
        .unwrap();
        remove(second);
        assert!(!any_root());
    }
}

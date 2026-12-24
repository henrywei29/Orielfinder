use std::sync::atomic::{AtomicU64, Ordering};

/// Allocate once per independent instance. Forwarding tests reuse the same scope.
pub fn new() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    // At most 30 ASCII bytes even at the maximum PID and serial.
    let scope = format!("test-{:x}-{serial:x}", std::process::id());
    assert!(oriel_core::identity::valid_scope(&scope));
    scope
}

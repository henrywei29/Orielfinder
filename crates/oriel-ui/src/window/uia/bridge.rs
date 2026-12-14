use super::*;
use queue::Slot;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_NORMAL};

pub(super) fn call<R: Send + 'static>(
    link: &Arc<WindowLink>,
    f: impl FnOnce() -> Result<R> + Send + 'static,
    timeout: u32,
) -> Result<R> {
    link.live()?;
    // SAFETY: this reads only the caller's OS thread identity.
    if unsafe { GetCurrentThreadId() } == link.thread {
        return context::in_window(link.hwnd(), false, f)
            .unwrap_or_else(|| Err(UNAVAILABLE.into()));
    }
    if link.raising.load(Ordering::Acquire) {
        // Never wait for the UI thread while it is inside a synchronous raise.
        // Preserve evidence if UIA asks for an app-dependent answer cross-thread.
        link.raise_hops.fetch_add(1, Ordering::Relaxed);
        return Err(BUSY.into());
    }
    let slot: Slot<std::result::Result<R, HRESULT>> = Arc::default();
    let receiver = slot.clone();
    // The queue owns the job and result even if SendMessageTimeout returns
    // before dispatch. No LPARAM points into the sender's stack.
    enqueue_and_wait(
        link,
        Box::new(move |_| {
            *lock(&receiver) = Some(f().map_err(|e| e.code()));
        }),
        timeout,
    )?;
    let result = lock(&slot).take().unwrap_or(Err(UNAVAILABLE));
    result.map_err(Error::from_hresult)
}

// Share the OS hop for every result/closure type. The queue already owns an
// erased job; only result-slot creation/extraction needs monomorphisation.
#[inline(never)]
fn enqueue_and_wait(link: &WindowLink, job: queue::Job<()>, timeout: u32) -> Result<()> {
    let enqueued = {
        let mut jobs = lock(&link.jobs);
        link.live()?;
        jobs.push(job)
    };
    if !enqueued {
        return Err(if link.dead.load(Ordering::Acquire) {
            UNAVAILABLE
        } else {
            TIMEOUT
        }
        .into());
    }
    // SAFETY: payload-free private message to this link's HWND; timeout result
    // storage is unused. SMTO_NORMAL allows incoming calls while waiting.
    let delivered = unsafe {
        SendMessageTimeoutW(
            link.hwnd(),
            WM_UIA,
            WPARAM(1),
            LPARAM(0),
            SMTO_NORMAL | SMTO_ABORTIFHUNG,
            timeout,
            None,
        )
    };
    if delivered.0 == 0 {
        link.hop_timeouts.fetch_add(1, Ordering::Relaxed);
        return Err(if link.dead.load(Ordering::Acquire) {
            UNAVAILABLE
        } else {
            TIMEOUT
        }
        .into());
    }
    Ok(())
}

pub(super) fn drain(link: &WindowLink) {
    let jobs = lock(&link.jobs).take();
    for job in jobs {
        if link.dead.load(Ordering::Acquire) {
            break;
        }
        job(&mut ());
        link.hops.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use windows::{
        core::w,
        Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*},
    };

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_UIA {
            // SAFETY: owner stores a live Arc's pointer until after DestroyWindow;
            // this callback and destruction run on that owner thread.
            let link = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowLink };
            if !link.is_null() {
                // SAFETY: lifetime and thread ownership described above.
                drain(unsafe { &*link });
            }
            return LRESULT(1);
        }
        if msg == WM_CLOSE {
            // SAFETY: test-owned message-only window and its own thread queue.
            unsafe {
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        // SAFETY: forwards unhandled native parameters unchanged.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    fn owner(
        blocked: bool,
    ) -> (
        Arc<WindowLink>,
        mpsc::Sender<()>,
        std::thread::JoinHandle<()>,
    ) {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (unblock_tx, unblock_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: module lives for the process; class has a static name and
            // wndproc. The private HWND_MESSAGE never displays an app GUI.
            let hwnd = unsafe {
                let module = GetModuleHandleW(None).unwrap();
                let class = WNDCLASSW {
                    hInstance: module.into(),
                    lpszClassName: w!("OrielUiaBridgeTest"),
                    lpfnWndProc: Some(proc),
                    ..Default::default()
                };
                RegisterClassW(&class);
                CreateWindowExW(
                    Default::default(),
                    class.lpszClassName,
                    w!(""),
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    module,
                    None,
                )
                .unwrap()
            };
            let link = WindowLink::new(hwnd, 1);
            // SAFETY: owner retains link until its message loop and HWND end.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::as_ptr(&link) as isize);
            }
            ready_tx.send(link.clone()).unwrap();
            if blocked {
                unblock_rx.recv().unwrap();
            }
            let mut msg = MSG::default();
            // SAFETY: this thread owns its queue; dispatches only received MSGs.
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            link.dead.store(true, Ordering::Release);
            lock(&link.jobs).close();
        });
        (ready_rx.recv().unwrap(), unblock_tx, thread)
    }

    #[test]
    fn uia_hop_runs_on_message_window_owner_and_returns_result() {
        let (link, _, thread) = owner(false);
        let result = call(
            &link,
            || {
                // SAFETY: reads the executing thread's ID, no state is accessed.
                Ok(unsafe { GetCurrentThreadId() })
            },
            1000,
        )
        .unwrap();
        assert_eq!(result, link.thread);
        assert_eq!(link.hops.load(Ordering::Relaxed), 1);
        // SAFETY: posts close to this test's own message-only HWND.
        unsafe {
            PostMessageW(link.hwnd(), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
        }
        thread.join().unwrap();
        assert_eq!(
            call(&link, || Ok(1u32), 1000).unwrap_err().code(),
            UNAVAILABLE
        );
    }

    #[test]
    fn uia_hop_timeout_then_late_execution_is_safe() {
        let (link, unblock, thread) = owner(true);
        let (tx, rx) = mpsc::channel();
        let result = call(
            &link,
            move || {
                tx.send(17).unwrap();
                Ok(23u32)
            },
            40,
        );
        assert_eq!(result.unwrap_err().code(), TIMEOUT);
        unblock.send(()).unwrap();
        // SAFETY: payload-free late drain and close on the test-owned HWND.
        unsafe {
            PostMessageW(link.hwnd(), WM_UIA, WPARAM(1), LPARAM(0)).unwrap();
        }
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),
            17
        );
        // SAFETY: this is the same live test-owned message-only HWND.
        unsafe {
            PostMessageW(link.hwnd(), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
        }
        thread.join().unwrap();
        assert_eq!(link.hop_timeouts.load(Ordering::Relaxed), 1);
    }
    #[test]
    fn uia_busy_app_returns_error_without_panicking_or_running_job() {
        let link = WindowLink::new(HWND::default(), 1);
        APP.with(|cell| {
            let _borrow = cell.borrow_mut();
            let result = on_ui(&link, |_| Ok(17));
            assert_eq!(result.unwrap_err().code(), BUSY);
        });
        assert_eq!(link.busy.load(Ordering::Relaxed), 1);
    }
}

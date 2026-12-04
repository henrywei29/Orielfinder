use super::*;
use oriel_shell::{
    home::HomeEvent,
    recycle::{query_totals, BinError},
};
use std::sync::Mutex;
use windows::Win32::Storage::FileSystem::GetLogicalDrives;

pub(super) const TIMER_DEVICE: usize = 26;
pub(super) const TIMER_DRIVE_POLL: usize = 27;
const POLL_MS: u32 = 5000;
type TotalsResult = (std::result::Result<BinTotals, BinError>, Duration);

#[derive(Default)]
pub(super) struct Wake {
    pub(super) children: Mutex<Vec<super::favorite_rows::Children>>,
    result: Mutex<Option<TotalsResult>>,
}

impl Wake {
    pub(super) fn post(&self, slot: &AtomicIsize, result: Option<TotalsResult>) {
        // The result lock also serializes the HWND lookup/post with closing.
        let Ok(mut mailbox) = self.result.lock() else {
            return;
        };
        let window = slot.load(Ordering::Acquire);
        if window != 0 {
            if result.is_some() {
                *mailbox = result;
            }
            let _ = platform::post(HWND(window as *mut _), WM_SIDEBAR);
        }
    }

    pub(in crate::window) fn close(&self, slot: &AtomicIsize) {
        let _guard = self.result.lock();
        slot.store(0, Ordering::Release);
    }
}

fn drive_mask() -> u32 {
    // SAFETY: no pointers, read-only OS bitmask query.
    unsafe { GetLogicalDrives() }
}

impl App {
    pub(in crate::window) fn start_sidebar_services(&mut self) {
        if !self.first_frame || self.closing || self.sidebar.wake.is_some() {
            return;
        }
        if let Err(e) = tags::start(
            self.paths.folder_tags(),
            self.hwnd,
            self.window_slot.clone(),
        ) {
            self.with_pane(|p, ctx| {
                p.toast(
                    ctx,
                    e,
                    crate::pane::toast::ToastKind::Error,
                    Some(Duration::from_secs(3)),
                )
            });
        }
        let wake = Arc::new(Wake::default());
        self.sidebar.wake = Some(wake.clone());
        if let Err(e) = favorites::start(&self.paths, &self.store) {
            self.with_pane(|p, ctx| p.toast(ctx, e, crate::pane::toast::ToastKind::Error, None));
        }
        self.poll_favorites();
        let window = self.window_slot.clone();
        self.sidebar.home = Some(HomeService::drives_only(move || wake.post(&window, None)));
        self.request_sidebar_drives(drive_mask());
        platform::set_timer(self.hwnd, TIMER_DRIVE_POLL, POLL_MS);
        self.request_sidebar_totals();
    }

    fn request_sidebar_drives(&mut self, mask: u32) {
        self.refresh_network_shortcuts();
        if let Some(home) = &self.sidebar.home {
            self.sidebar.mask = DriveMask::new(mask);
            self.sidebar.drives_requested = Some(Instant::now());
            home.request();
        }
    }

    pub(in crate::window) fn signal_sidebar_device(&mut self) {
        self.request_cloud();
        if self.sidebar.home.is_some() && !self.closing {
            let now = self
                .diag
                .try_borrow()
                .map_or(0, |d| d.clock.elapsed().as_millis() as u64);
            self.sidebar.debounce.signal(now);
            platform::set_timer(self.hwnd, TIMER_DEVICE, DEBOUNCE_MS as u32);
        }
    }

    pub(super) fn sidebar_device_timer(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_DEVICE);
        if self.sidebar.debounce.fire_timer() && !self.closing {
            self.request_sidebar_drives(drive_mask());
        }
    }

    pub(super) fn sidebar_drive_poll(&mut self) {
        if self.closing || self.sidebar.home.is_none() {
            return;
        }
        let mask = drive_mask();
        if self.sidebar.mask.changed(mask) {
            self.request_sidebar_drives(mask);
        }
    }

    pub(in crate::window) fn request_sidebar_totals(&mut self) {
        if self.closing {
            return;
        }
        if self.sidebar.bin_running {
            self.sidebar.bin_again = true;
            return;
        }
        let Some(wake) = self.sidebar.wake.clone() else {
            return;
        };
        let window = self.window_slot.clone();
        match std::thread::Builder::new()
            .name("oriel-bin-totals".into())
            .spawn(move || {
                let start = Instant::now();
                let totals = query_totals();
                wake.post(&window, Some((totals, start.elapsed())));
            }) {
            Ok(_) => self.sidebar.bin_running = true,
            Err(e) => error(&self.diag, &format!("sidebar bin totals worker: {e}")),
        }
    }

    pub(super) fn poll_sidebar_services(&mut self) {
        if self.closing {
            return;
        }
        self.poll_children();
        if let Some(home) = &self.sidebar.home {
            if let Some(HomeEvent::Drives {
                mut drives,
                complete,
                ..
            }) = home
                .take_results()
                .into_iter()
                .rev()
                .find(|event| matches!(event, HomeEvent::Drives { .. }))
            {
                drives.sort_by_key(|d| d.letter);
                let ms = self
                    .sidebar
                    .drives_requested
                    .map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
                record(
                    &self.diag,
                    "sidebar_drives",
                    &[
                        ("count", &drives.len().to_string()),
                        ("complete", if complete { "true" } else { "false" }),
                        ("ms", &format!("{ms:.3}")),
                    ],
                );
                let network: Vec<_> = drives
                    .iter()
                    .filter(|d| d.kind == oriel_shell::home::DriveKind::Network)
                    .cloned()
                    .collect();
                drives.retain(|d| d.kind != oriel_shell::home::DriveKind::Network);
                if self.sidebar.drives != drives || self.sidebar.network_roots != network {
                    if let Some(press) = &mut self.sidebar.press {
                        if let Some(SideHit::Drive(i)) = press.hit {
                            let letter = |list: &[DriveInfo]| list.get(i).map(|d| d.letter);
                            if letter(&self.sidebar.drives) != letter(&drives) {
                                press.hit = None;
                            }
                        }
                    }
                    self.sidebar.drives = drives;
                    self.sidebar.network_roots = network;
                    self.refresh_remote_sidebar();
                    self.sidebar.show.network = (self
                        .settings
                        .bool_value("SidebarShowNetwork")
                        .unwrap_or(true)
                        && !self.sidebar.network_drives.is_empty())
                    .then_some(self.sidebar.network_drives.len());
                    self.sidebar.text = None;
                    self.sidebar.scroll = keep_scroll(self.sidebar.scroll, &self.sidebar_layout());
                    self.clear_sidebar_hover();
                    changed(self, self.sidebar.visible);
                }
            }
        }
        let result = self
            .sidebar
            .wake
            .as_ref()
            .and_then(|wake| wake.result.lock().ok()?.take());
        if let Some((totals, elapsed)) = result {
            self.sidebar.bin_running = false;
            let ms = elapsed.as_secs_f64() * 1000.0;
            match totals {
                Ok(totals) => {
                    record(
                        &self.diag,
                        "sidebar_bin_totals",
                        &[
                            ("items", &totals.items.to_string()),
                            ("ms", &format!("{ms:.3}")),
                        ],
                    );
                    if self.sidebar.items().unwrap_or(0) != totals.items {
                        self.sidebar.text = None;
                        changed(self, self.sidebar.visible);
                    }
                    self.sidebar.totals = Some(totals);
                }
                Err(e) => {
                    record(
                        &self.diag,
                        "sidebar_bin_totals",
                        &[("items", "unknown"), ("ms", &format!("{ms:.3}"))],
                    );
                    error(&self.diag, &format!("sidebar bin totals: {e:?}"));
                }
            }
            if std::mem::take(&mut self.sidebar.bin_again) {
                self.request_sidebar_totals();
            }
        }
    }
}

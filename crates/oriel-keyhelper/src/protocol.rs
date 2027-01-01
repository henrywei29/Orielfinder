//! Compiled into both executables. Each class accepts one action and a heartbeat.
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Ctrl,
    WinE,
}

pub struct Channel {
    ctrl: &'static str,
    win_e: &'static str,
    pub heartbeat: u32,
}

const DEV: Channel = Channel {
    ctrl: "OrielFolderDev.DoubleCtrl.v1",
    win_e: "OrielFolderDev.WinE.v1",
    heartbeat: WM_APP + 0x620,
};
const RELEASE: Channel = Channel {
    ctrl: "OrielFolder.DoubleCtrl.v1",
    win_e: "OrielFolder.WinE.v1",
    heartbeat: WM_APP + 0x630,
};

pub const CHANNEL: Channel = if cfg!(feature = "release") {
    RELEASE
} else {
    DEV
};

impl Channel {
    pub fn class(&self, action: Action) -> &'static str {
        match action {
            Action::Ctrl => self.ctrl,
            Action::WinE => self.win_e,
        }
    }

    pub fn message(&self, action: Action) -> u32 {
        self.heartbeat
            + match action {
                Action::Ctrl => 1,
                Action::WinE => 2,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_do_not_share_windows_or_notifications() {
        for action in [Action::Ctrl, Action::WinE] {
            assert_ne!(DEV.class(action), RELEASE.class(action));
            for other in [Action::Ctrl, Action::WinE] {
                assert_ne!(DEV.message(action), RELEASE.message(other));
            }
        }
        assert_ne!(DEV.heartbeat, RELEASE.heartbeat);
        assert_ne!(DEV.class(Action::Ctrl), DEV.class(Action::WinE));
    }
}

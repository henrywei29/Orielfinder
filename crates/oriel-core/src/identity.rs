//! Compile-time application identity; Dev is the default.

#[derive(Debug)]
pub struct Identity {
    pub display_name: &'static str,
    pub exe_name: &'static str,
    pub thumbs_exe_name: &'static str,
    pub data_dir_name: &'static str,
    pub mutex_name: &'static str,
    pub window_class: &'static str,
    pub registered_messages: &'static [&'static str],
}

pub const DEV: Identity = Identity {
    display_name: "OrielFolder Dev",
    exe_name: "OrielFolderDev.exe",
    thumbs_exe_name: "OrielFolderDev.Thumbs.exe",
    data_dir_name: "OrielFolderDev",
    mutex_name: "Local\\OrielFolderDev.SingleInstance.v1",
    window_class: "OrielFolderDev.Main",
    registered_messages: &["OrielFolderDev.Listary.GetCurrentFolder.v1"],
};

pub const RELEASE: Identity = Identity {
    display_name: "OrielFolder",
    exe_name: "OrielFolder.exe",
    thumbs_exe_name: "OrielFolder.Thumbs.exe",
    data_dir_name: "OrielFolder",
    mutex_name: "Local\\OrielFolder.SingleInstance.v1",
    window_class: "OrielFolder.Main",
    registered_messages: &["OrielFolder.Listary.GetCurrentFolder.v1"],
};

#[cfg(not(feature = "release"))]
pub const CURRENT: &Identity = &DEV;
#[cfg(feature = "release")]
pub const CURRENT: &Identity = &RELEASE;

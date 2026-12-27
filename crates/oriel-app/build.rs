#[path = "../../tools/build-support/win_resource.rs"]
mod win_resource;

fn main() {
    let manifest = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"),
    )
    .join("app.manifest");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    // The native EDIT is created after first_frame. Keep its subclass DLL there too.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:comctl32.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:dbghelp.dll");
    // Drive discovery walks the device tree only after the first frame.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:cfgmgr32.dll");
    // M9.14: providers start only on the first UIA WM_GETOBJECT request.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:UIAutomationCore.dll");
    // Only used by later features (M6.8 colour dialog, M6.3 SHA-256); a static import
    // would load them (and comdlg32's comctl32) before main on every start.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:comdlg32.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:bcrypt.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:api-ms-win-core-winrt-l1-1-0.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfplat.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfreadwrite.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:propsys.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mpr.dll");
    // M8.7: share enumeration starts only on detached workers after first_frame.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:netapi32.dll");
    // M8.5: DPAPI/SChannel and sockets are first used after the first frame.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:crypt32.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:secur32.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:ws2_32.dll");
    // russh's Windows dependency chain (pageant/windows 0.62); first used by SFTP workers.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:combase.dll");
    // M10.4: updater networking and Authenticode signature checks load on demand only.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winhttp.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:wintrust.dll");
    println!("cargo:rustc-link-lib=delayimp");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
    win_resource::embed();
}

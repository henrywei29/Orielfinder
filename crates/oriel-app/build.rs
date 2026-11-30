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
    // Only used by later features (M6.8 colour dialog, M6.3 SHA-256); a static import
    // would load them (and comdlg32's comctl32) before main on every start.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:comdlg32.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:bcrypt.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:api-ms-win-core-winrt-l1-1-0.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfplat.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfreadwrite.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:propsys.dll");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mpr.dll");
    println!("cargo:rustc-link-lib=delayimp");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
}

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
    println!("cargo:rustc-link-lib=delayimp");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
}

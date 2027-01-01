fn main() {
    // Match oriel-app's delay import in the standalone queue test binary.
    println!("cargo:rustc-link-arg=/DELAYLOAD:winhttp.dll");
    println!("cargo:rustc-link-lib=delayimp");
}

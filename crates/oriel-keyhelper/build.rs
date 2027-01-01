fn main() {
    // Restrict imports before main runs, including the initial dependency load.
    println!("cargo:rustc-link-arg=/DEPENDENTLOADFLAG:0x800");
}

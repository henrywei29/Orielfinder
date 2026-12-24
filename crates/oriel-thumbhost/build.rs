#[path = "../../tools/build-support/win_resource.rs"]
mod win_resource;

fn main() {
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfplat.dll");
    println!("cargo:rustc-link-lib=delayimp");
    win_resource::embed();
}

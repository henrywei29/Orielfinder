#[path = "../../tools/build-support/win_resource.rs"]
mod win_resource;

fn main() {
    win_resource::embed();
}

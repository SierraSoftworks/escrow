//! Writes the fonts that yewi uses into `fonts/`, for the hook in `Trunk.toml` to copy.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=fonts");
    yewi_fonts::write_to("fonts").expect("the fonts should be writable to escrow-ui/fonts");
}

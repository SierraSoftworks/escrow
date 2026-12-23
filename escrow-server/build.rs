//! Makes sure there is a folder to embed the web pages from, so that the server still builds when
//! they haven't been built.

fn main() {
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../escrow-ui/dist");
    if let Err(err) = std::fs::create_dir_all(&dist) {
        println!(
            "cargo:warning=We could not create '{}': {err}",
            dist.display()
        );
    }
    println!("cargo:rerun-if-changed=../escrow-ui/dist");
}

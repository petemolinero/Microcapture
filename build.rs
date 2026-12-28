fn main() {
    // For `src/icon.rs`: the assembler reads a backslash as an escape.
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-env=ASSETS={}/assets", here.replace('\\', "/"));
    println!("cargo:rerun-if-changed=assets");
}

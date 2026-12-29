fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Rust's Darwin target links libiconv even when no conversion is used.
    // Keep libraries referenced by this binary; don't affect tests or tools.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bin=rush=-Wl,-dead_strip_dylibs");
    }
}

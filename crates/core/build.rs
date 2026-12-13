//! Soar-Rust's SVS formats numbers with the C library's `snprintf`. With
//! MSVC that function is defined inline in the C headers, so Rust code finds
//! it only in `legacy_stdio_definitions.lib`. (The Soar-Rust repository's own Windows
//! builds use the GNU toolchain, which exports it.)
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-lib=legacy_stdio_definitions");
    }
}

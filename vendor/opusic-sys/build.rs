//! The linker looks for `libopus.so`, which only the -dev package has. Give it
//! one that points to the runtime library.
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let found = [
        format!("/usr/lib/{arch}-linux-gnu"),
        "/usr/lib64".into(),
        "/usr/lib".into(),
    ]
    .iter()
    .map(|d| Path::new(d).join("libopus.so.0"))
    .find(|p| p.exists())
    .expect("libopus.so.0 not found: install the package libopus0");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let link = out.join("libopus.so");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(found, &link).unwrap();
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=dylib=opus");
}

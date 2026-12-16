//! Build script for `pstn-bridge`: compiles `csrc/msbc_shim.c` and links BlueZ `libsbc` +
//! `libspandsp` (preferring static archives on Linux so release binaries have zero extra runtime
//! `.so` dependencies).

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_static_archive_dir(name: &str) -> Option<&'static str> {
    let filename = format!("lib{name}.a");
    let dirs = [
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib",
        "/usr/local/lib",
    ];
    dirs.into_iter()
        .find(|d| Path::new(d).join(&filename).exists())
}

fn main() {
    println!("cargo:rerun-if-changed=csrc/msbc_shim.c");
    println!("cargo:rerun-if-env-changed=CC");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "linux" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let src = manifest_dir.join("csrc/msbc_shim.c");
    let obj = out_dir.join("msbc_shim.o");
    let archive = out_dir.join("libmsbc_shim.a");

    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let status = Command::new(&cc)
        .args(["-O2", "-fPIC", "-Wall", "-Wextra", "-c"])
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .status()
        .unwrap_or_else(|e| panic!("failed to spawn C compiler '{cc}': {e}"));
    if !status.success() {
        panic!("C compilation of csrc/msbc_shim.c failed with status {status}");
    }

    let ar_status = Command::new("ar")
        .args(["rcs"])
        .arg(&archive)
        .arg(&obj)
        .status()
        .expect("failed to run 'ar' to create libmsbc_shim.a");
    if !ar_status.success() {
        panic!("ar failed with status {ar_status}");
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=msbc_shim");

    if let Some(dir) = find_static_archive_dir("sbc") {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=static=sbc");
    } else {
        println!("cargo:rustc-link-lib=dylib=sbc");
    }

    if let Some(dir) = find_static_archive_dir("spandsp") {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=static=spandsp");
        println!("cargo:rustc-link-lib=dylib=m");
    } else {
        println!("cargo:rustc-link-lib=dylib=spandsp");
    }
}

//! Compiles the tests' Metal kernel where Apple's Metal compiler is (a Mac
//! with Xcode). Elsewhere the GPU test is left out (`victory_test_metallib`).
//! The kernel's source lives here, as a string, so that the repository holds
//! only file types its asset policy allows.

use std::path::PathBuf;
use std::process::Command;

/// The test kernel: every word becomes twice itself plus one, in place.
const KERNEL: &str = r#"#include <metal_stdlib>
using namespace metal;

kernel void double_plus_one(device uint *words [[buffer(0)]], uint i [[thread_position_in_grid]]) {
    words[i] = words[i] * 2 + 1;
}
"#;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(victory_test_metallib)");
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let (air, lib) = (out.join("double.air"), out.join("double.metallib"));
    let ran = |args: &[&std::ffi::OsStr]| {
        Command::new("xcrun")
            .args(args)
            .status()
            .is_ok_and(|s| s.success())
    };
    let source = out.join("double.metal");
    std::fs::write(&source, KERNEL).expect("OUT_DIR is writable");
    let kernel = source.as_os_str();
    let built = ran(&[
        "-sdk".as_ref(),
        "macosx".as_ref(),
        "metal".as_ref(),
        "-c".as_ref(),
        kernel,
        "-o".as_ref(),
        air.as_os_str(),
    ]) && ran(&[
        "-sdk".as_ref(),
        "macosx".as_ref(),
        "metallib".as_ref(),
        air.as_os_str(),
        "-o".as_ref(),
        lib.as_os_str(),
    ]);
    if built {
        println!("cargo::rustc-cfg=victory_test_metallib");
    } else {
        println!(
            "cargo::warning=no Metal compiler (xcrun metal): the GPU test of victory-metal is left out"
        );
    }
}

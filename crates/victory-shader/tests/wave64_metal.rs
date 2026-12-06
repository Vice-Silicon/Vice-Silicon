#![cfg(target_os = "macos")]

use std::{fs, path::Path, process::Command};
use victory_shader::{Container, FourCC, emit, msc::Converter};

#[test]
#[ignore = "requires Xcode and a Metal device supporting 1,024 threads per threadgroup"]
fn reference_wave64_dispatch_runs_on_metal() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/metal");
    let output = Command::new("/usr/bin/arch")
        .args(["-arm64", "/usr/bin/xcrun"])
        .arg("swift")
        .arg(fixtures.join("wave64_uniform.swift"))
        .arg(fixtures.join("wave64_uniform.metal"))
        .output()
        .expect("run the Metal Wave64 reference tests");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    print!("{}", String::from_utf8_lossy(&output.stdout));
}

fn check(
    converter: &Converter,
    fixture: &Path,
    target: &str,
    expected_threads: u32,
    expected_dimensions: Option<[u32; 3]>,
) -> Result<(), String> {
    let bytes = fs::read(fixture).map_err(|e| e.to_string())?;
    let guest_lds_bytes = emit::guest_compute_lds_bytes(&bytes).map_err(|e| e.to_string())?
        .ok_or("fixture is missing a compute program")?;
    println!("{target}: guest_lds_bytes={guest_lds_bytes}");
    let shader = emit::translate_with(
        &bytes,
        emit::Options {
            host_wave32: true,
            narrow_waves: true,
            halves_rendezvous: true,
            halves_first_meet: true,
            halves_reduce_meet: true,
            halves_wide_meet: true,
            view_marks: true,
            atomic_locks: true,
            atomic_lock_rounds: true,
            bias_as_gradients: true,
            ..emit::Options::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let container = Container::parse(&shader.dxil).map_err(|e| e.to_string())?;
    let psv = container.part(FourCC::PSV0).ok_or("missing PSV0")?;
    let read = |offset| {
        psv.data
            .get(offset..offset + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u32::from_le_bytes)
            .ok_or("short PSV0")
    };
    let dimensions = [read(40)?, read(44)?, read(48)?];
    let threads = dimensions.iter().product::<u32>();
    let layout = shader.uniform_wave64_dispatch().ok_or("missing uniform Wave64 dispatch layout")?;
    if layout.logical_group_size != dimensions
        || layout.logical_total != threads
        || layout.physical_threads_per_group != threads.next_multiple_of(64)
    {
        return Err(format!("unexpected planned Wave64 dispatch layout: {layout:?}"));
    }
    if (expected_threads != 0 && threads != expected_threads)
        || expected_dimensions.is_some_and(|expected| dimensions != expected)
        || [read(20)?, read(24)?] != [32, 32]
    {
        return Err(format!("unexpected group or wave metadata: group={dimensions:?}"));
    }

    let converted = converter.convert(&shader.dxil, "main")?;
    let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/metal/wave64_pipeline.swift");
    let mut child = Command::new("/usr/bin/arch")
        .args(["-arm64", "/usr/bin/xcrun"])
        .arg("swift")
        .arg(output)
        .arg(threads.to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    use std::io::Write;
    child.stdin.take().unwrap().write_all(&converted.metallib).map_err(|e| e.to_string())?;
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    println!("{target}: {}", String::from_utf8_lossy(&output.stdout).trim());
    Ok(())
}

#[test]
#[ignore = "requires the local 02384a60fda6f2d0 fixture and Metal Shader Converter"]
fn production_wave64_mask_join_creates_metal_pipeline() {
    let converter_path = std::env::var_os("VICTORY_MSC_DYLIB").expect("VICTORY_MSC_DYLIB");
    let converter = Converter::load(Path::new(&converter_path)).expect("load Metal Shader Converter");
    let fixture = std::env::var_os("VICTORY_WAVE64_MASK_JOIN_SHADER")
        .expect("VICTORY_WAVE64_MASK_JOIN_SHADER");
    check(&converter, Path::new(&fixture), "02384a60fda6f2d0", 0, None)
        .expect("compile the production shader with divergent mask joins");
}

#[test]
#[ignore = "requires the local café shadow shader container and Metal Shader Converter"]
fn production_wave64_shadow_preserves_logical_group() {
    let converter_path = std::env::var_os("VICTORY_MSC_DYLIB").expect("VICTORY_MSC_DYLIB");
    let converter = Converter::load(Path::new(&converter_path)).expect("load Metal Shader Converter");
    let fixture = std::env::var_os("VICTORY_CAFE_SHADOW_SHADER").expect("VICTORY_CAFE_SHADOW_SHADER");
    check(&converter, Path::new(&fixture), "7b2c3c1db2298f44", 48, Some([8, 6, 1]))
        .expect("preserve the café shadow shader's production dispatch");
}

#[test]
#[ignore = "requires the local Xbox shader containers, Metal Shader Converter and an Apple M4"]
fn production_wave64_fixtures_create_metal_pipelines() {
    let converter_path = std::env::var_os("VICTORY_MSC_DYLIB").expect("VICTORY_MSC_DYLIB");
    let converter = Converter::load(Path::new(&converter_path)).expect("load Metal Shader Converter");
    let fixtures = [
        ("VICTORY_HEAP_RELOCATION_SHADER", "heap relocation", 128),
        ("VICTORY_SKINNED_HIT_SHADER", "skinned hit detection", 1024),
    ];
    let mut failures = Vec::new();
    for (variable, target, threads) in fixtures {
        let path = std::env::var_os(variable).unwrap_or_else(|| panic!("missing {variable}"));
        if let Err(e) = check(&converter, Path::new(&path), target, threads, None) {
            failures.push(format!("{target}: {e}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

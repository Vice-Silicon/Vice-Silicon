//! Pipelines: the converter's Metal library for the shader, made with the
//! root signature, and where each root argument goes.

use super::*;

/// A compute pipeline for the DXIL `dxil` with the root signature `root`.
pub(crate) fn compute(
    gpu: &'static Gpu,
    dxil: &[u8],
    root: &root::Parsed,
    device: ID3D12Device2,
) -> windows_core::Result<Pipeline> {
    let msc = gpu.msc.ok_or_else(|| {
        stub("CreateComputePipelineState (no victorymsc)");
        windows_core::Error::from(E_FAIL)
    })?;
    let desc = root.desc();
    // SAFETY: the description and the storage it points into outlive the call.
    let converted = cache::converted(&[b"cs", dxil, &root.bytes], || unsafe {
        msc.convert(dxil, c"main", (&raw const desc).cast())
    })
    .map_err(|why| {
        tracing::warn!(%why, "victory-d3d12: a compute shader was not converted");
        eprintln!("victory-d3d12: a compute shader was not converted: {why}");
        windows_core::Error::from(E_INVALIDARG)
    })?;
    debug::dump(dxil, &converted);
    let started = std::time::Instant::now();
    let pso = match archive::on(gpu) {
        Some(msc) => archive::compute(msc, gpu, &converted.metallib),
        None => gpu
            .wm
            .compute_pipeline(gpu.device, &converted.metallib, c"main")
            .map_err(str::to_string),
    }
    .inspect(|_| submit::add_since(submit::S::PsoUs, started))
        .map_err(|why| {
            eprintln!("victory-d3d12: no Metal pipeline: {why}");
            windows_core::Error::from(E_INVALIDARG)
        })?;
    let (args, args_len) = layout(root, &[(dxil, &converted)]);
    let name = format!("cs {}", debug::digest(dxil));
    if debug::on() {
        eprintln!("victory-d3d12: pipeline {name}");
    }
    Ok(Pipeline {
        device,
        pso,
        threads: converted.threads().unwrap_or([1, 1, 1]),
        args,
        args_len,
        static_samplers: static_samplers(root),
        name,
        graphics: None,
    })
}

/// The table of `root`'s static samplers and where the argument buffer
/// points to it: (byte offset, GPU address, buffer), `None` without any.
pub(crate) fn static_samplers(root: &root::Parsed) -> Option<(u64, u64, Handle)> {
    let at = root.static_sampler_table()?;
    let Some((buffer, va)) = textures::static_sampler_table(&root.samplers) else {
        eprintln!(
            "victory-d3d12: no table for {} static samplers",
            root.samplers.len()
        );
        return None;
    };
    Some((at, va, buffer))
}

/// The root signature's argument buffer layout and length, checked against
/// what the converter reflected for `stages` (each with its DXIL): an entry
/// at an offset the root signature has no parameter for means the two
/// disagree (reported, since that argument would be written in the wrong
/// place). The pointer to the static samplers' table that the converter
/// appends is expected, and counted in the length.
pub(crate) fn layout(
    root: &root::Parsed,
    stages: &[(&[u8], &victory_metal::Converted)],
) -> (Vec<(u64, u64)>, u64) {
    let args = root.layout();
    let table = root.static_sampler_table();
    for (dxil, stage) in stages {
        for (offset, _, kind) in stage.argument_buffer() {
            if kind == "Table" && Some(offset) == table {
                continue;
            }
            if !args.iter().any(|&(o, _)| o == offset) {
                // The container's digest, to find the shader again.
                let digest: String = dxil
                    .get(4..12)
                    .unwrap_or_default()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                eprintln!(
                    "victory-d3d12: the converter put a {kind} at {offset}, where the root signature has nothing (stage {}, dxil {digest})",
                    stage.stage
                );
            }
        }
    }
    let len = args
        .iter()
        .map(|(o, s)| o + s)
        .chain(table.map(|at| at + 8))
        .max()
        .unwrap_or(0);
    (args, len.next_multiple_of(8))
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        // A graphics pipeline's `pso` is one of its variants, released with them.
        if let Some(g) = gpu().filter(|_| self.graphics.is_none()) {
            // SAFETY: our pipeline, released once.
            unsafe { (g.wm.NSObject_release)(self.pso) };
        }
    }
}

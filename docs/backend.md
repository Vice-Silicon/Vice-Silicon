# Host GPU backends

`victory-gpu` translates the console's D3D12.X onto a host GPU. Until now that host was always D3D12: on Windows directly, and on a Mac through D3DMetal. Issue #221 proposes a second host, Metal, reached from Windows code through a Wine unixlib. The point is that Apple Silicon's memory is unified, as the console's is, so Metal can put buffers over title memory itself (`newBufferWithBytesNoCopy`). That removes the host copies of title memory, the guards that track them and the copies back, which D3DMetal cannot do (#197).

The step 0 probe for that work, which needs no game files, is in issue #221.

## The traits

`crates/victory-gpu/src/backend.rs` names what the platform code asks of the host GPU, as traits. `crate::host::Host`, the D3D12 host, implements them. D3D12 stays the first implementation and the reference that tests compare against. Each step below moves code behind a trait unchanged, so nothing changes for Windows or for the Wine and D3DMetal route.

| Trait | What it covers | Status |
| --- | --- | --- |
| `HostGpu` | What the host can run (mesh shaders, waves of 32, 64-bit heap atomics), new command lists, holding submissions off, and running a submission | Done |
| `HostMemory` | Host buffers by how the CPU and the GPU share them (GPU-only, upload, readback, shared), plus in-place title buffers (`title_buffer`) and residency (`Residency`, `make_title_memory_resident`) | Done |
| `HostCommands` | Buffer copies, buffer state barriers, global shader-write barriers, and closing a list for submission | Partial (copies and barriers; draws, dispatches and bindings next) |
| `HostPipelines` | Root signature creation and compute pipeline compilation (`create_root_signature`, `create_compute_pipeline`) | Partial (root signatures and compute pipelines; graphics pipelines and Metal archive cache next) |
| `HostCompute` | Compute root signatures, pipelines, root constants/views, and compute dispatches | Partial (compute dispatches and root bindings; descriptor tables, draws, and texture copies/barriers next) |

## What comes next, in order

1. **Recording commands.** Buffer copies, buffer state barriers, global shader-write barriers, closing a list (`HostCommands`), and compute dispatches and root bindings (`HostCompute`) are now behind traits (`widened.rs` has no remaining direct `HostList::list` calls). Draws, graphics bindings, descriptor tables, and texture copies/barriers still record into `HostList::list` directly (`draw.rs`, `memory.rs`, `texture.rs`) and come next.
2. **Title memory in place (Done).** `HostMemory` now provides `title_buffer` and `make_title_memory_resident` (`OpenExistingHeapFromAddress*` where supported, `mach_vm_remap` under D3DMetal, or `None`). Physically aliased title memory (`watch::title_memory_aliased`) reuses one canonical GPU buffer (`Shadow::new_aliased_view`) or refuses partial overlaps instead of creating a second GPU buffer over the same physical page.
3. **Descriptors and root signatures**, as Metal argument buffers in the layout Apple's Metal Shader Converter expects.
4. **Pipelines.** DXIL from `victory-shader` goes through the Metal Shader Converter, and pipelines are kept in an `MTLBinaryArchive`, built ahead of time by `victory translate --cache --pipelines`.
5. **Textures** (detiling on the GPU from title memory) **and presentation.**
6. **Choosing the host** with a switch. D3D12 stays the default.

The Metal backend itself starts after step 2. It is first useful for title buffers, which is where the copies are.

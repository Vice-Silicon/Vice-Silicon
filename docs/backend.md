# Host GPU backends

`victory-gpu` translates the console's D3D12.X onto a host GPU. Until now that host was always D3D12: on Windows directly, and on a Mac through D3DMetal. Issue #221 proposes a second host, Metal, reached from Windows code through a Wine unixlib. The point is that Apple Silicon's memory is unified, as the console's is, so Metal can put buffers over title memory itself (`newBufferWithBytesNoCopy`). That removes the host copies of title memory, the guards that track them and the copies back, which D3DMetal cannot do (#197).

The step 0 probe for that work, which needs no game files, is in issue #221.

## The traits

`crates/victory-gpu/src/backend.rs` names what the platform code asks of the host GPU, as traits. `crate::host::Host`, the D3D12 host, implements them. D3D12 stays the first implementation and the reference that tests compare against. Each step below moves code behind a trait unchanged, so nothing changes for Windows or for the Wine and D3DMetal route.

| Trait | What it covers | Status |
| --- | --- | --- |
| `HostGpu` | What the host can run (mesh shaders, waves of 32, 64-bit heap atomics), new command lists, holding submissions off, and running a submission | Done |
| `HostMemory` | Host buffers by how the CPU and the GPU share them (GPU-only, upload, readback, shared), plus in-place title buffers (`title_buffer`) and residency (`Residency`, `make_title_memory_resident`) | Done |
| `HostCommands` | Buffer copies, buffer state barriers, global shader-write barriers, and closing a list for submission | Partial (copies and barriers; draws and bindings next) |
| `HostPipelines` | Root signature creation and compute, graphics, and mesh pipeline compilation (`create_root_signature`, `create_compute_pipeline`, `create_graphics_pipeline`) | Partial (root signatures and compute/graphics/mesh PSOs in `pipeline/host.rs`; Metal archive cache next) |
| `HostCompute` | Compute root signatures, pipelines, root constants/views, and compute dispatches | Partial (compute dispatches and root bindings; descriptor tables and indirect next) |
| `HostTextures` | Texture copies (`copy_texture_region`, `copy_texture_resource`) and texture state barriers (`texture_barrier`, `texture_barriers`) | Partial (texture upload/readback/alias paths; twins and compute passes next) |
| `HostGraphics` | Fixed-function rasterizer/output state, vertex/index buffer bindings, `draw_instanced`, `draw_indexed_instanced`, and `dispatch_mesh` | Done |
| `HostRenderTargets` | Output-merger render/depth target binding and render-target, depth-stencil, and unordered-access view clears | Done |
| `HostExecution` | Descriptor heap binding, indirect command execution (`execute_indirect`), and MSAA subresource resolves (`resolve_subresource`) | Done |
| `HostGraphicsBindings` | Graphics root signatures, constants, CBVs/SRVs/UAVs, and graphics/compute descriptor tables | Done |
| `HostDescriptors` | Descriptor heap allocation, descriptor increments, batched/simple descriptor copies, null samplers, and raw buffer views | Partial (heap management, copies, and raw/null views in `descriptor/host.rs`; typed views next) |
| `HostPresent` | Presenting rendered frames and optional composited overlays (`present`) | Partial (DXGI swap chain / compositor path behind trait; GPU texture detiling next) |
| `HostBackend` / `BackendKind` | Host selection switch via `VICTORY_HOST` (`d3d12` default; `metal` planned) | Partial (selection & fallback switch wired; Metal implementation next) |

## The Metal host's bridge

VIctory runs on a Mac as a Windows program, so it reaches Metal through DXMT's `winemetal` (3Shain/dxmt): a Wine builtin DLL whose exports forward through a Wine unix call to a Mach-O library that drives Metal. `tools/macos/install-winemetal.sh`, run by `setup.sh` when `VICTORY_WINEMETAL=1` is set, installs `winemetal.dll` and `winemetal.so` from DXMT's v0.80 release (MIT, pinned by SHA-256) into the Wine that setup builds, and nothing else of DXMT. `crates/victory-metal` loads the DLL at run time and mirrors the v0.80 header's structs, so a build or a host without it is unaffected.

`tools/macos/test-wine.sh -p victory-metal` checks the bridge without game files: Metal wraps 64 KiB of `VirtualAlloc` memory with no copy, a compute dispatch rewrites it, the CPU reads the result at the same address, and the GPU then reads what the CPU wrote, with no copy or flush either way.

## What comes next, in order

1. **Recording commands.** Buffer copies, buffer state barriers, global shader-write barriers, closing a list (`HostCommands`), compute dispatches and root bindings (`HostCompute` in `draw.rs`, `widened.rs`), texture copies and texture state barriers (`HostTextures` in `texture.rs`, `bindless.rs`, `list.rs`, `resource.rs`), fixed-function graphics state, vertex/index bindings, draws, and mesh dispatches (`HostGraphics` in `draw.rs`), output-merger target binding and view clears (`HostRenderTargets` in `draw.rs`, `list.rs`), descriptor heap binding, indirect execution, and subresource resolves (`HostExecution` in `draw.rs`, `list.rs`), and graphics root bindings / descriptor tables (`HostGraphicsBindings` in `draw.rs`) are now behind traits (`draw.rs::State` and `widened.rs` have no remaining direct `HostList::list` calls). Remaining raw `ID3D12GraphicsCommandList` helpers (`memory.rs`, `list.rs`, `composite.rs`, `ambient.rs`, `twin.rs`, `indirect.rs`) can move as needed.
2. **Title memory in place (Done).** `HostMemory` now provides `title_buffer` and `make_title_memory_resident` (`OpenExistingHeapFromAddress*` where supported, `mach_vm_remap` under D3DMetal, or `None`). Physically aliased title memory (`watch::title_memory_aliased`) reuses one canonical GPU buffer (`Shadow::new_aliased_view`) or refuses partial overlaps instead of creating a second GPU buffer over the same physical page.
3. **Descriptors and root signatures**, as Metal argument buffers in the layout Apple's Metal Shader Converter expects.
4. **Pipelines.** DXIL from `victory-shader` goes through the Metal Shader Converter, and pipelines are kept in an `MTLBinaryArchive`, built ahead of time by `victory translate --cache --pipelines`.
5. **Textures** (detiling on the GPU from title memory) **and presentation.** (`HostPresent` covers frame presentation; GPU texture detiling comes next.)
6. **Choosing the host** with a switch (`HostBackend` / `VICTORY_HOST`). D3D12 stays the default.

The Metal backend itself starts after step 2. It is first useful for title buffers, which is where the copies are.

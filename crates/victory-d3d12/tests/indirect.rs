//! ExecuteIndirect of dispatches on our D3D12, whose groups the GPU reads
//! from the records (and with a count buffer, how many records run): from
//! records and counts the CPU wrote, and from ones a dispatch before wrote
//! in the same list. A few groups of one thread each, every one adding one
//! to a counter: nothing that could fault or hang the GPU. Skipped where
//! winemetal is not installed. Run with the Metal route's Wine:
//! `tools/macos/test-wine.sh -p victory-d3d12 --test indirect`.

#![cfg(windows)]

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, s};

/// Our device, or `None` where Metal is not reachable.
fn device() -> Option<ID3D12Device> {
    let mut out = std::ptr::null_mut();
    // SAFETY: our own D3D12CreateDevice with a valid out-pointer.
    let hr = unsafe {
        victory_d3d12::D3D12CreateDevice(
            std::ptr::null_mut(),
            D3D_FEATURE_LEVEL_12_0,
            &ID3D12Device::IID,
            &mut out,
        )
    };
    // SAFETY: on success `out` is an ID3D12Device we own.
    (hr.is_ok() && !out.is_null()).then(|| unsafe { ID3D12Device::from_raw(out) })
}

/// A default-heap buffer of `len` bytes that shaders may write.
fn buffer(device: &ID3D12Device, len: u64) -> ID3D12Resource {
    let mut r: Option<ID3D12Resource> = None;
    // SAFETY: plain D3D12 calls with descriptions that outlive them.
    unsafe {
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: len,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut r,
            )
            .expect("a buffer");
    }
    r.expect("a buffer")
}

/// The buffer's first `n` words (our buffers are shared memory, mappable).
fn words(r: &ID3D12Resource, n: usize) -> Vec<u32> {
    let mut p = std::ptr::null_mut();
    // SAFETY: a mapped buffer of at least `n` words.
    unsafe {
        r.Map(0, None, Some(&mut p)).expect("mapped");
        std::slice::from_raw_parts(p.cast::<u32>(), n).to_vec()
    }
}

fn fill(r: &ID3D12Resource, values: &[u32]) {
    let mut p = std::ptr::null_mut();
    // SAFETY: a mapped buffer of at least `values.len()` words.
    unsafe {
        r.Map(0, None, Some(&mut p)).expect("mapped");
        std::ptr::copy_nonoverlapping(values.as_ptr(), p.cast::<u32>(), values.len());
    }
}

/// `source`'s `main` compiled for `cs_5_1`, as VIctory compiles its passes.
fn compile(source: &str) -> ID3DBlob {
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: the source and names live through the call.
    let made = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("indirect"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = made {
        let text = errors.map(|b| {
            // SAFETY: the blob's own bytes.
            unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    b.GetBufferPointer().cast::<u8>(),
                    b.GetBufferSize(),
                ))
                .into_owned()
            }
        });
        panic!("{e}: {text:?}");
    }
    code.expect("bytecode")
}

fn root_uav(register: u32) -> D3D12_ROOT_PARAMETER1 {
    D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: register,
                RegisterSpace: 0,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_NONE,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }
}

/// A compute pipeline of `source` with a root signature of `params`.
fn pipeline(
    device: &ID3D12Device,
    source: &str,
    params: &[D3D12_ROOT_PARAMETER1],
) -> (ID3D12RootSignature, ID3D12PipelineState) {
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                NumStaticSamplers: 0,
                pStaticSamplers: std::ptr::null(),
                Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
            },
        },
    };
    let code = compile(source);
    // SAFETY: plain D3D12 calls; the descriptions and blobs outlive them.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        victory_d3d12::D3D12SerializeVersionedRootSignature(&desc, &mut blob, std::ptr::null_mut())
            .ok()
            .expect("a root signature");
        let blob = blob.expect("a root signature");
        let root: ID3D12RootSignature = device
            .CreateRootSignature(
                0,
                std::slice::from_raw_parts(
                    blob.GetBufferPointer().cast::<u8>(),
                    blob.GetBufferSize(),
                ),
            )
            .expect("a root signature");
        let pso: ID3D12PipelineState = device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.GetBufferPointer(),
                    BytecodeLength: code.GetBufferSize(),
                },
                ..Default::default()
            })
            .expect("a compute pipeline");
        (root, pso)
    }
}

/// Records what `record` puts in a fresh compute list after binding
/// `root` and `pso`, runs it and waits for it.
fn run(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    pso: &ID3D12PipelineState,
    record: impl FnOnce(&ID3D12GraphicsCommandList),
) {
    // SAFETY: plain D3D12 calls on objects that outlive them.
    unsafe {
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
                ..Default::default()
            })
            .expect("a queue");
        let allocator: ID3D12CommandAllocator = device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)
            .expect("an allocator");
        let list: ID3D12GraphicsCommandList = device
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COMPUTE, &allocator, None)
            .expect("a list");
        list.SetComputeRootSignature(root);
        list.SetPipelineState(pso);
        record(&list);
        list.Close().expect("closed");
        queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
        let fence: ID3D12Fence = device
            .CreateFence(0, D3D12_FENCE_FLAG_NONE)
            .expect("a fence");
        queue.Signal(&fence, 1).expect("signalled");
        // No event: waits until the work is done.
        fence
            .SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default())
            .expect("waited");
        assert_eq!(fence.GetCompletedValue(), 1, "the work is done");
    }
}

const COUNTER: &str = r#"
RWStructuredBuffer<uint> marks : register(u0);
[numthreads(1, 1, 1)]
void main() {
    InterlockedAdd(marks[0], 1);
}
"#;

/// Writes `record` (three words) at the start of the buffer at u1.
const WRITER: &str = r#"
RWByteAddressBuffer target : register(u1);
[numthreads(1, 1, 1)]
void main() {
    target.Store3(0, uint3(3, 1, 1));
    target.Store(12, 1);
}
"#;

fn signature(device: &ID3D12Device) -> ID3D12CommandSignature {
    let argument = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
        ..Default::default()
    };
    let mut s: Option<ID3D12CommandSignature> = None;
    // SAFETY: a plain D3D12 call; the description outlives it.
    unsafe {
        device
            .CreateCommandSignature(
                &D3D12_COMMAND_SIGNATURE_DESC {
                    ByteStride: 12,
                    NumArgumentDescs: 1,
                    pArgumentDescs: &argument,
                    NodeMask: 0,
                },
                None::<&ID3D12RootSignature>,
                &mut s,
            )
            .expect("a command signature");
    }
    s.expect("a command signature")
}

/// The groups that ran of `max` records of two groups each, under the
/// count `count` (none: every record).
fn counted(count: Option<u32>) -> Option<u32> {
    let device = device()?;
    let (root, pso) = pipeline(&device, COUNTER, &[root_uav(0), root_uav(1)]);
    let (marks, args, counts) = (
        buffer(&device, 256),
        buffer(&device, 256),
        buffer(&device, 256),
    );
    fill(&marks, &[0]);
    fill(&args, &[2, 1, 1, 2, 1, 1, 2, 1, 1, 2, 1, 1]);
    fill(&counts, &[count.unwrap_or(0)]);
    let sig = signature(&device);
    run(&device, &root, &pso, |l| {
        // SAFETY: an open list; buffers that outlive the run.
        unsafe {
            l.SetComputeRootUnorderedAccessView(0, marks.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(1, args.GetGPUVirtualAddress());
            l.ExecuteIndirect(&sig, 4, &args, 0, count.map(|_| &counts), 0);
        }
    });
    Some(words(&marks, 1)[0])
}

#[test]
fn every_record_runs_without_a_count() {
    if let Some(ran) = counted(None) {
        assert_eq!(ran, 8);
    }
}

#[test]
fn a_count_stops_the_records() {
    let Some(ran) = counted(Some(3)) else { return };
    assert_eq!(ran, 6);
    assert_eq!(counted(Some(0)), Some(0));
    assert_eq!(
        counted(Some(9)),
        Some(8),
        "a count past the records changes nothing"
    );
}

/// A dispatch writes a record of three groups and a count of one; the
/// ExecuteIndirect after it, in the same list, runs what it wrote.
#[test]
fn records_and_counts_written_before_are_read() {
    let Some(device) = device() else { return };
    let (root, counter) = pipeline(&device, COUNTER, &[root_uav(0), root_uav(1)]);
    let (_, writer) = pipeline(&device, WRITER, &[root_uav(0), root_uav(1)]);
    let (marks, args) = (buffer(&device, 256), buffer(&device, 256));
    fill(&marks, &[0]);
    fill(&args, &[9, 9, 9, 0]);
    let sig = signature(&device);
    for count in [false, true] {
        fill(&marks, &[0]);
        fill(&args, &[9, 9, 9, 0]);
        run(&device, &root, &writer, |l| {
            // SAFETY: an open list; buffers that outlive the run.
            unsafe {
                l.SetComputeRootUnorderedAccessView(0, marks.GetGPUVirtualAddress());
                l.SetComputeRootUnorderedAccessView(1, args.GetGPUVirtualAddress());
                l.Dispatch(1, 1, 1);
                let barrier = D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                    ..Default::default()
                };
                l.ResourceBarrier(&[barrier]);
                l.SetPipelineState(&counter);
                // The count, one, follows the record in the same buffer.
                l.ExecuteIndirect(&sig, 1, &args, 0, count.then_some(&args), 12);
            }
        });
        assert_eq!(words(&marks, 1)[0], 3, "count buffer {count}");
    }
}

/// Not a check: a frame of GTA's world in dispatches, timed. 30
/// submissions, each waited for (as VIctory waits for each), of 145
/// dispatches and 32 indirect ones (every other one counted), one group of
/// one thread each: about the 4,400 and 970 a world frame has. Prints the
/// frame's wall time; with `VICTORY_D3D12_SYNC=1` it runs the old way.
#[test]
#[ignore = "a benchmark: run with --ignored --nocapture"]
fn a_frame_of_dispatches() {
    let Some(device) = device() else { return };
    let (root, pso) = pipeline(&device, COUNTER, &[root_uav(0), root_uav(1)]);
    let (marks, args) = (buffer(&device, 256), buffer(&device, 256));
    fill(&marks, &[0]);
    fill(&args, &[1, 1, 1, 1]);
    let sig = signature(&device);
    let frames: u32 = std::env::var("VICTORY_BENCH_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let started = std::time::Instant::now();
    for _ in 0..frames {
        for _ in 0..30 {
            run(&device, &root, &pso, |l| {
                // SAFETY: an open list; buffers that outlive the run.
                unsafe {
                    l.SetComputeRootUnorderedAccessView(0, marks.GetGPUVirtualAddress());
                    l.SetComputeRootUnorderedAccessView(1, args.GetGPUVirtualAddress());
                    for i in 0..145 {
                        l.Dispatch(1, 1, 1);
                        if i % 9 == 0 {
                            let counted = (i % 18 == 0).then_some(&args);
                            l.ExecuteIndirect(&sig, 1, &args, 0, counted, 12);
                        }
                    }
                }
            });
        }
    }
    let ms = started.elapsed().as_secs_f64() * 1e3 / f64::from(frames);
    let groups = words(&marks, 1)[0];
    println!("a frame of dispatches: {ms:.1} ms ({groups} groups ran in {frames} frames)");
    assert_eq!(groups, frames * 30 * (145 + 17));
}

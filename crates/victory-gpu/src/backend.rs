//! What the platform code asks of the host GPU, as traits, so that more than
//! one graphics API can sit under it (VIctory-macOS #221).
//!
//! The console's D3D12.X runs on host D3D12, and [`crate::host::Host`] is
//! that host: one device, its direct queue and the memory it makes. These
//! traits name the parts of it the rest of the crate uses, in terms any host
//! GPU can provide. D3D12 is their first implementation and, for now, the
//! only one: its code moved behind them unchanged. A Metal host, reached from
//! Windows code through a Wine unixlib and able to put buffers over title
//! memory itself (Apple Silicon's memory is unified), is meant to be the
//! second.
//!
//! What is behind the traits so far:
//!
//! - [`HostGpu`]: what the host GPU can run, command lists, and submission.
//! - [`HostMemory`]: host buffers, by how the CPU and the GPU share them, plus
//!   in-place title buffers and residency.
//! - [`HostCommands`]: buffer copies, buffer state barriers, global
//!   shader-write barriers, and closing a list for submission.
//! - [`HostPipelines`]: host root signature and compute pipeline creation
//!   (`docs/backend.md`, step 4).
//! - [`HostCompute`]: compute root signatures, pipelines, root arguments, and
//!   dispatches.
//!
//! Not yet: draws, graphics bindings, descriptor table bindings, texture copies
//! and barriers (`HostList::list` is still a D3D12 command list), descriptor
//! heaps and views, graphics pipelines and archives, textures, and presentation.
//! `docs/backend.md` lists the order they are meant to follow in.

/// The host GPU: what it can run, its command lists, and its submissions.
pub(crate) trait HostGpu: Send + Sync {
    /// A host command list, recorded on one thread and then run by one
    /// submission at a time.
    type List;
    /// Why the host could not make a list.
    type Error;
    /// Submissions held off for as long as it lives ([`HostGpu::quiet`]).
    type Quiet<'a>
    where
        Self: 'a;

    /// Whether the host runs translated mesh shaders, and what it lacks if
    /// not.
    fn mesh_support(&self) -> crate::host::MeshSupport;

    /// Whether the host's waves have at most 32 lanes, so that wave64
    /// compute programs are translated for waves of 32.
    fn wave32(&self) -> bool;

    /// Whether the host runs 64-bit atomics on typed resources that shaders
    /// reach through the descriptor heap.
    fn heap_atomics64(&self) -> bool;

    /// A new list, open for recording.
    fn new_list(&self) -> Result<Self::List, Self::Error>;

    /// Holds submissions off until the result is dropped, where the host
    /// needs that while a view heap is made and filled. `None` where it does
    /// not, or where this thread holds them off already.
    fn quiet(&self) -> Option<Self::Quiet<'_>>;

    /// Runs closed lists, in order, as one submission, and waits for them.
    fn execute(&self, runs: &[&Self::List]);
}

/// A host buffer placed directly over title memory (zero-copy).
///
/// On D3D12 this is either an `OpenExistingHeapFromAddress*` placed buffer
/// (where the host supports it) or a `mach_vm_remap`-aliased write-back L0
/// buffer under D3DMetal (#207). On Metal it is a `newBufferWithBytesNoCopy`
/// buffer kept resident by `residency`.
pub(crate) struct TitleBuffer<B, R> {
    /// The host buffer backing `[address, address + len)`.
    pub buffer: B,
    /// CPU address of byte 0 of the title range (the mapped host buffer view
    /// under `mach_vm_remap`, or `address as *mut u8` for in-place heaps and
    /// Metal no-copy buffers).
    pub cpu: *mut u8,
    /// Byte offset inside `buffer` where byte 0 of the title range starts.
    pub offset: u64,
    /// Host GPU virtual address of byte 0 of the title range.
    pub gpu: u64,
    /// Keeps the underlying heap or residency-set membership alive for as
    /// long as this buffer lives. Declared after `buffer` so `buffer` drops
    /// first.
    pub residency: R,
}

/// Host buffers, by how the CPU and the GPU share them. Each mapped buffer
/// comes with the CPU address of its first byte, valid while the buffer
/// lives.
pub(crate) trait HostMemory: Send + Sync {
    /// A host buffer.
    type Buffer;
    /// Keeps an in-place [`TitleBuffer`] backing alive and resident.
    type Residency: Send + Sync;

    /// A buffer only the GPU reads and writes, ready to be copied into.
    fn default_buffer(&self, size: u64) -> Option<Self::Buffer>;

    /// A buffer the CPU writes and the GPU reads.
    fn upload_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)>;

    /// A buffer the GPU copies into and the CPU reads.
    fn readback_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)>;

    /// A buffer in memory that the CPU reads and writes quickly and that
    /// shaders read and write too: for host copies of title memory.
    fn shared_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)>;

    /// A zero-copy host buffer over `[address, address + len)` of title
    /// memory, or `None` when the host does not support in-place title memory
    /// or refuses this range.
    ///
    /// When `preserve_contents` is true, existing bytes in `[address, address + len)`
    /// must survive (needed when the host remaps pages rather than wrapping
    /// existing physical pages in place).
    ///
    /// # Safety
    /// `[address, address + len)` must be committed, page-aligned, owned by
    /// the caller, and stay mapped while the returned buffer lives.
    unsafe fn title_buffer(
        &self,
        address: usize,
        len: usize,
        preserve_contents: bool,
    ) -> Option<TitleBuffer<Self::Buffer, Self::Residency>>;

    /// Ensures every live in-place title buffer is resident on the host GPU
    /// before a submission runs (commits a Metal residency set; a no-op on
    /// D3D12 where heaps stay resident while held by [`Self::Residency`]).
    fn make_title_memory_resident(&self) {}
}

#[cfg(test)]
mod tests {
    use super::{HostMemory, TitleBuffer};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct MockBuffer(Arc<Mutex<Vec<&'static str>>>);

    impl Drop for MockBuffer {
        fn drop(&mut self) {
            self.0.lock().unwrap().push("buffer");
        }
    }

    struct MockResidency {
        live: Arc<AtomicUsize>,
        drops: Arc<Mutex<Vec<&'static str>>>,
    }

    impl Drop for MockResidency {
        fn drop(&mut self) {
            self.live.fetch_sub(1, Ordering::Relaxed);
            self.drops.lock().unwrap().push("residency");
        }
    }

    struct MockHost {
        live: Arc<AtomicUsize>,
        commits: AtomicUsize,
        drops: Arc<Mutex<Vec<&'static str>>>,
    }

    impl HostMemory for MockHost {
        type Buffer = MockBuffer;
        type Residency = MockResidency;

        fn default_buffer(&self, _size: u64) -> Option<Self::Buffer> {
            None
        }

        fn upload_buffer(&self, _size: u64) -> Option<(Self::Buffer, *mut u8)> {
            None
        }

        fn readback_buffer(&self, _size: u64) -> Option<(Self::Buffer, *mut u8)> {
            None
        }

        fn shared_buffer(&self, _size: u64) -> Option<(Self::Buffer, *mut u8)> {
            None
        }

        unsafe fn title_buffer(
            &self,
            address: usize,
            len: usize,
            _preserve_contents: bool,
        ) -> Option<TitleBuffer<Self::Buffer, Self::Residency>> {
            if address == 0 || len == 0 {
                return None;
            }
            self.live.fetch_add(1, Ordering::Relaxed);
            Some(TitleBuffer {
                buffer: MockBuffer(self.drops.clone()),
                cpu: address as *mut u8,
                offset: 0,
                gpu: 0x1000_0000 + address as u64,
                residency: MockResidency {
                    live: self.live.clone(),
                    drops: self.drops.clone(),
                },
            })
        }

        fn make_title_memory_resident(&self) {
            self.commits.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn title_buffer_drops_buffer_before_residency_and_tracks_commits() {
        let host = MockHost {
            live: Arc::new(AtomicUsize::new(0)),
            commits: AtomicUsize::new(0),
            drops: Arc::new(Mutex::new(Vec::new())),
        };
        let mut backing = [0u8; 64];
        let tb = unsafe {
            // SAFETY: valid test stack buffer.
            host.title_buffer(backing.as_mut_ptr() as usize, backing.len(), true)
        }
        .expect("title_buffer");
        assert_eq!(host.live.load(Ordering::Relaxed), 1);
        host.make_title_memory_resident();
        assert_eq!(host.commits.load(Ordering::Relaxed), 1);
        drop(tb);
        assert_eq!(host.live.load(Ordering::Relaxed), 0);
        assert_eq!(*host.drops.lock().unwrap(), vec!["buffer", "residency"]);
    }
}

/// How the GPU uses a host buffer on either side of a barrier.
///
/// D3D12 turns these into resource-state transitions; a Metal host has no
/// per-buffer layout states and only needs execution and memory ordering
/// where a write precedes a later read or write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BufferState {
    /// Default / shared state between submissions and CPU refreshes.
    Common,
    /// Unordered shader writes (and read-modify-write).
    UnorderedAccess,
    /// Shader reads from any stage.
    ShaderRead,
    /// Source of a GPU copy.
    CopySource,
    /// Destination of a GPU copy.
    CopyDest,
    /// Argument buffer read by an indirect draw or dispatch.
    IndirectArgument,
}

/// Copy and barrier commands recorded into a host command list.
///
/// The first slice of command recording moved behind a trait
/// (`docs/backend.md`, step 1): buffer copies, buffer state transitions,
/// global shader-write barriers, and closing the list for submission.
/// Draws, dispatches and bindings stay on `HostList::list` until the next
/// step.
#[allow(dead_code)]
pub(crate) trait HostCommands {
    /// A host buffer, matching [`HostMemory::Buffer`].
    type Buffer;

    /// Copies `bytes` from `src` at `src_offset` into `dst` at `dst_offset`.
    fn copy_buffer(
        &self,
        dst: &Self::Buffer,
        dst_offset: u64,
        src: &Self::Buffer,
        src_offset: u64,
        bytes: u64,
    );

    /// Copies the whole `src` buffer into `dst`.
    fn copy_whole_buffer(&self, dst: &Self::Buffer, src: &Self::Buffer);

    /// Orders every shader write recorded earlier on this list before any
    /// shader read or write recorded after it.
    fn uav_barrier(&self);

    /// Moves a buffer from `before` to `after`.
    fn buffer_barrier(
        &self,
        buffer: &Self::Buffer,
        before: BufferState,
        after: BufferState,
    ) {
        self.buffer_barriers(&[(buffer, before, after)], false);
    }

    /// Batches buffer transitions (and, when `with_uav` is true, a global
    /// shader-write barrier) into one host barrier call.
    fn buffer_barriers(
        &self,
        transitions: &[(&Self::Buffer, BufferState, BufferState)],
        with_uav: bool,
    );

    /// Closes the list so [`HostGpu::execute`] can run it.
    fn close(&self);
}

/// Root signature and compiled pipeline creation (`docs/backend.md`, step 4).
#[allow(dead_code)]
pub(crate) trait HostPipelines: Send + Sync {
    /// A host root signature (`ID3D12RootSignature` under D3D12).
    type RootSignature;
    /// A compiled pipeline state object (`ID3D12PipelineState` under D3D12).
    type PipelineState;
    /// Why root signature or pipeline creation failed.
    type PipelineError;

    /// Creates a root signature from serialized root signature bytes (or an
    /// embedded DXBC/DXIL container).
    fn create_root_signature(
        &self,
        blob: &[u8],
    ) -> Result<Self::RootSignature, Self::PipelineError>;

    /// Compiles/creates a compute pipeline state from `root` and DXIL/DXBC
    /// shader `bytecode`.
    fn create_compute_pipeline(
        &self,
        root: &Self::RootSignature,
        bytecode: &[u8],
    ) -> Result<Self::PipelineState, Self::PipelineError>;
}

/// Compute pipeline, root argument, and dispatch commands recorded into a
/// host command list (`docs/backend.md`, step 1).
#[allow(dead_code)]
pub(crate) trait HostCompute {
    /// A host root signature.
    type RootSignature;
    /// A host pipeline state.
    type PipelineState;

    /// Binds the compute root signature.
    fn set_compute_root_signature(&self, root: &Self::RootSignature);

    /// Binds a pipeline state.
    fn set_pipeline_state(&self, pipeline: &Self::PipelineState);

    /// Sets `words` as consecutive 32-bit compute root constants starting at
    /// `offset` dwords in root parameter `slot`.
    fn set_compute_constants(&self, slot: u32, words: &[u32], offset: u32);

    /// Sets a single 32-bit compute root constant at `offset` dwords in `slot`.
    fn set_compute_constant(&self, slot: u32, value: u32, offset: u32) {
        self.set_compute_constants(slot, &[value], offset);
    }

    /// Sets a compute root constant buffer view by host GPU virtual address.
    fn set_compute_cbv(&self, slot: u32, gpu_address: u64);

    /// Sets a compute root shader resource view by host GPU virtual address.
    fn set_compute_srv(&self, slot: u32, gpu_address: u64);

    /// Sets a compute root unordered access view by host GPU virtual address.
    fn set_compute_uav(&self, slot: u32, gpu_address: u64);

    /// Dispatches `x` by `y` by `z` compute thread groups.
    fn dispatch(&self, x: u32, y: u32, z: u32);
}

#[cfg(test)]
mod command_tests {
    use super::{BufferState, HostCommands, HostCompute};
    use std::cell::RefCell;

    #[derive(Debug, PartialEq, Eq)]
    enum Op {
        CopyBuffer {
            dst: u32,
            dst_offset: u64,
            src: u32,
            src_offset: u64,
            bytes: u64,
        },
        CopyWhole {
            dst: u32,
            src: u32,
        },
        UavBarrier,
        BufferBarriers {
            transitions: Vec<(u32, BufferState, BufferState)>,
            with_uav: bool,
        },
        Close,
    }

    #[derive(Default)]
    struct RecordingList {
        ops: RefCell<Vec<Op>>,
    }

    impl HostCommands for RecordingList {
        type Buffer = u32;

        fn copy_buffer(
            &self,
            dst: &u32,
            dst_offset: u64,
            src: &u32,
            src_offset: u64,
            bytes: u64,
        ) {
            self.ops.borrow_mut().push(Op::CopyBuffer {
                dst: *dst,
                dst_offset,
                src: *src,
                src_offset,
                bytes,
            });
        }

        fn copy_whole_buffer(&self, dst: &u32, src: &u32) {
            self.ops.borrow_mut().push(Op::CopyWhole {
                dst: *dst,
                src: *src,
            });
        }

        fn uav_barrier(&self) {
            self.ops.borrow_mut().push(Op::UavBarrier);
        }

        fn buffer_barriers(
            &self,
            transitions: &[(&u32, BufferState, BufferState)],
            with_uav: bool,
        ) {
            self.ops.borrow_mut().push(Op::BufferBarriers {
                transitions: transitions.iter().map(|&(b, from, to)| (*b, from, to)).collect(),
                with_uav,
            });
        }

        fn close(&self) {
            self.ops.borrow_mut().push(Op::Close);
        }
    }

    #[test]
    fn host_commands_records_copies_barriers_and_close() {
        let list = RecordingList::default();
        list.copy_buffer(&2, 16, &1, 8, 64);
        list.buffer_barrier(&2, BufferState::CopyDest, BufferState::CopySource);
        list.uav_barrier();
        list.copy_whole_buffer(&3, &2);
        list.buffer_barriers(
            &[
                (&2, BufferState::CopySource, BufferState::Common),
                (&3, BufferState::CopyDest, BufferState::IndirectArgument),
            ],
            true,
        );
        list.close();

        assert_eq!(
            &*list.ops.borrow(),
            &[
                Op::CopyBuffer {
                    dst: 2,
                    dst_offset: 16,
                    src: 1,
                    src_offset: 8,
                    bytes: 64,
                },
                Op::BufferBarriers {
                    transitions: vec![(2, BufferState::CopyDest, BufferState::CopySource)],
                    with_uav: false,
                },
                Op::UavBarrier,
                Op::CopyWhole { dst: 3, src: 2 },
                Op::BufferBarriers {
                    transitions: vec![
                        (2, BufferState::CopySource, BufferState::Common),
                        (3, BufferState::CopyDest, BufferState::IndirectArgument),
                    ],
                    with_uav: true,
                },
                Op::Close,
            ]
        );
    }

    #[derive(Debug, PartialEq, Eq)]
    enum ComputeOp {
        RootSig(u32),
        Pso(u32),
        Constants { slot: u32, words: Vec<u32>, offset: u32 },
        Cbv { slot: u32, gpu: u64 },
        Srv { slot: u32, gpu: u64 },
        Uav { slot: u32, gpu: u64 },
        Dispatch(u32, u32, u32),
    }

    #[derive(Default)]
    struct RecordingCompute {
        ops: RefCell<Vec<ComputeOp>>,
    }

    impl HostCompute for RecordingCompute {
        type RootSignature = u32;
        type PipelineState = u32;

        fn set_compute_root_signature(&self, root: &u32) {
            self.ops.borrow_mut().push(ComputeOp::RootSig(*root));
        }

        fn set_pipeline_state(&self, pipeline: &u32) {
            self.ops.borrow_mut().push(ComputeOp::Pso(*pipeline));
        }

        fn set_compute_constants(&self, slot: u32, words: &[u32], offset: u32) {
            self.ops.borrow_mut().push(ComputeOp::Constants {
                slot,
                words: words.to_vec(),
                offset,
            });
        }

        fn set_compute_cbv(&self, slot: u32, gpu_address: u64) {
            self.ops.borrow_mut().push(ComputeOp::Cbv {
                slot,
                gpu: gpu_address,
            });
        }

        fn set_compute_srv(&self, slot: u32, gpu_address: u64) {
            self.ops.borrow_mut().push(ComputeOp::Srv {
                slot,
                gpu: gpu_address,
            });
        }

        fn set_compute_uav(&self, slot: u32, gpu_address: u64) {
            self.ops.borrow_mut().push(ComputeOp::Uav {
                slot,
                gpu: gpu_address,
            });
        }

        fn dispatch(&self, x: u32, y: u32, z: u32) {
            self.ops.borrow_mut().push(ComputeOp::Dispatch(x, y, z));
        }
    }

    #[test]
    fn host_compute_records_bindings_and_dispatch() {
        let list = RecordingCompute::default();
        list.set_compute_root_signature(&7);
        list.set_pipeline_state(&11);
        list.set_compute_constants(0, &[1, 2], 0);
        list.set_compute_constant(0, 64, 2);
        list.set_compute_cbv(1, 0x1000);
        list.set_compute_srv(2, 0x2000);
        list.set_compute_uav(3, 0x3000);
        list.dispatch(4, 2, 1);

        assert_eq!(
            &*list.ops.borrow(),
            &[
                ComputeOp::RootSig(7),
                ComputeOp::Pso(11),
                ComputeOp::Constants {
                    slot: 0,
                    words: vec![1, 2],
                    offset: 0,
                },
                ComputeOp::Constants {
                    slot: 0,
                    words: vec![64],
                    offset: 2,
                },
                ComputeOp::Cbv { slot: 1, gpu: 0x1000 },
                ComputeOp::Srv { slot: 2, gpu: 0x2000 },
                ComputeOp::Uav { slot: 3, gpu: 0x3000 },
                ComputeOp::Dispatch(4, 2, 1),
            ]
        );
    }
}

#[cfg(test)]
mod pipeline_tests {
    use super::HostPipelines;
    use std::sync::Mutex;

    #[derive(Debug, PartialEq, Eq)]
    enum Op {
        CreateRootSignature(Vec<u8>),
        CreateComputePipeline { root: usize, bytecode: Vec<u8> },
    }

    #[derive(Default)]
    struct MockHost {
        ops: Mutex<Vec<Op>>,
    }

    impl HostPipelines for MockHost {
        type RootSignature = usize;
        type PipelineState = usize;
        type PipelineError = ();

        fn create_root_signature(&self, blob: &[u8]) -> Result<usize, ()> {
            self.ops
                .lock()
                .unwrap()
                .push(Op::CreateRootSignature(blob.to_vec()));
            Ok(blob.len())
        }

        fn create_compute_pipeline(&self, root: &usize, bytecode: &[u8]) -> Result<usize, ()> {
            self.ops.lock().unwrap().push(Op::CreateComputePipeline {
                root: *root,
                bytecode: bytecode.to_vec(),
            });
            Ok(*root + bytecode.len())
        }
    }

    #[test]
    fn host_pipelines_records_root_and_compute_creation() {
        let host = MockHost::default();
        let root = host.create_root_signature(&[1, 2, 3, 4]).unwrap();
        let pso = host.create_compute_pipeline(&root, &[9, 8, 7]).unwrap();

        assert_eq!(root, 4);
        assert_eq!(pso, 7);
        assert_eq!(
            &*host.ops.lock().unwrap(),
            &[
                Op::CreateRootSignature(vec![1, 2, 3, 4]),
                Op::CreateComputePipeline {
                    root: 4,
                    bytecode: vec![9, 8, 7],
                },
            ]
        );
    }
}

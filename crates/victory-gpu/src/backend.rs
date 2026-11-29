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
//! - [`HostMemory`]: host buffers, by how the CPU and the GPU share them.
//! - [`HostCommands`]: buffer copies, buffer state barriers, global
//!   shader-write barriers, and closing a list for submission.
//!
//! Not yet: draws, dispatches, bindings, texture copies and barriers
//! (`HostList::list` is still a D3D12 command list), descriptor heaps and
//! views, root signatures and pipelines, textures, and presentation.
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

/// Host buffers, by how the CPU and the GPU share them. Each mapped buffer
/// comes with the CPU address of its first byte, valid while the buffer
/// lives.
pub(crate) trait HostMemory: Send + Sync {
    /// A host buffer.
    type Buffer;

    /// A buffer only the GPU reads and writes, ready to be copied into.
    fn default_buffer(&self, size: u64) -> Option<Self::Buffer>;

    /// A buffer the CPU writes and the GPU reads.
    fn upload_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)>;

    /// A buffer the GPU copies into and the CPU reads.
    fn readback_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)>;

    /// A buffer in memory that the CPU reads and writes quickly and that
    /// shaders read and write too: for host copies of title memory.
    fn shared_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)>;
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

#[cfg(test)]
mod tests {
    use super::{BufferState, HostCommands};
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
}

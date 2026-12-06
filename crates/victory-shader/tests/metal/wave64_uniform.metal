#include <metal_stdlib>
using namespace metal;

struct WaveState {
    uint pc;
    uint iterations;
};

enum Block : uint { entry, short_path, long_path, done };

inline uint2 exchange(uint value, uint wave, uint half_id, uint lane,
                      threadgroup uint (*scratch)[2]) {
    if (lane == 0) {
        scratch[wave][half_id] = value;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    const uint2 result = uint2(scratch[wave][0], scratch[wave][1]);
    threadgroup_barrier(mem_flags::mem_threadgroup);
    return result;
}

inline bool wave64_exec_is_zero(bool active, uint wave, uint half_id, uint lane,
                                threadgroup uint (*scratch)[2]) {
    const uint2 mask = exchange(uint(ulong(simd_ballot(active))), wave, half_id, lane, scratch);
    return (mask.x | mask.y) == 0;
}

inline uint wave64_first(uint value, bool active, uint wave, uint half_id, uint lane,
                         threadgroup uint (*scratch)[2]) {
    const uint mask = uint(ulong(simd_ballot(active)));
    const ushort first = mask == 0 ? 0 : ushort(ctz(mask));
    const uint selected = simd_shuffle(value, first);
    const uint2 votes = exchange(mask, wave, half_id, lane, scratch);
    const uint2 values = exchange(selected, wave, half_id, lane, scratch);
    return votes.x != 0 ? values.x : values.y;
}

inline bool group_has_work(bool active, uint tid, uint lane,
                           threadgroup atomic_uint &vote) {
    if (tid == 0) {
        atomic_store_explicit(&vote, 0u, memory_order_relaxed);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    const bool half_active = simd_any(active);
    if (lane == 0 && half_active) {
        atomic_fetch_or_explicit(&vote, 1u, memory_order_relaxed);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    const bool active_group = atomic_load_explicit(&vote, memory_order_relaxed) != 0;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    return active_group;
}

kernel void wave64_uniform(device uint4 *results [[buffer(0)]],
                           constant uint3 &logical_size [[buffer(1)]],
                           constant uint3 &test_group [[buffer(2)]],
                           device uint *first_reads [[buffer(3)]],
                           uint3 guest_group [[threadgroup_position_in_grid]],
                           uint tid [[thread_index_in_threadgroup]],
                           uint lane [[thread_index_in_simdgroup]]) {
    if (any(guest_group != test_group)) {
        return;
    }
    threadgroup WaveState waves[16];
    threadgroup uint scratch[16][2];
    threadgroup atomic_uint vote;
    const uint wave = tid >> 6;
    const uint half_id = (tid >> 5) & 1;
    const uint logical_total = logical_size.x * logical_size.y * logical_size.z;
    const bool valid_lane = tid < logical_total;
    const uint3 local = uint3(tid % logical_size.x,
                              tid / logical_size.x % logical_size.y,
                              tid / (logical_size.x * logical_size.y));
    const uint3 global = guest_group * logical_size + local;
    bool guest_exec = valid_lane;
    const bool saved_exec = guest_exec || !valid_lane;
    guest_exec = (guest_exec || !valid_lane) && valid_lane;
    guest_exec = saved_exec && valid_lane;
    if ((tid & 63) == 0) {
        waves[wave] = {entry, 0};
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);

    uint target = done;
    uint first_lane = 0;
    uint2 joined_mask = uint2(0);
    while (true) {
        const uint pc = waves[wave].pc;
        const uint iteration = waves[wave].iterations;
        const bool loop_exec = valid_lane && pc != done;
        if (!group_has_work(loop_exec, tid, lane, vote)) {
            break;
        }

        // Snapshot the guest block before any pair publishes its next PC.
        const bool branch_exec = valid_lane && guest_exec && pc == entry && tid < 16;
        const bool empty = wave64_exec_is_zero(branch_exec, wave, half_id, lane, scratch);
        const uint next_target = empty ? long_path : short_path;
        if (pc == entry) {
            target = next_target;
            // The two predecessors assign different words to the same guest
            // register pair. Sparse upper-half lanes expose stale low words.
            joined_mask = empty ? uint2(0, 0xff00) : uint2(0xffff, 0);
        }
        if (pc == short_path || pc == long_path) {
            const uint word = half_id == 0 ? joined_mask.x : joined_mask.y;
            const bool arm_active = ((word >> lane) & 1u) != 0;
            guest_exec = valid_lane && guest_exec && (logical_total == 48 || arm_active);
        }

        const bool block_exec = valid_lane && guest_exec && (pc == short_path || pc == long_path);
        const uint selected = wave64_first(tid, block_exec, wave, half_id, lane, scratch);
        if (block_exec) {
            first_lane = selected;
            first_reads[tid * 4 + iteration] = selected;
        }
        if ((tid & 63) == 0) {
            if (pc == entry) {
                waves[wave].pc = next_target;
            } else if (pc != done && ++waves[wave].iterations == (pc == short_path ? 1u : 4u)) {
                waves[wave].pc = done;
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (logical_total != 48 || guest_exec) {
        results[tid] = logical_total == 48
            ? uint4(global, 1)
            : uint4(target, waves[wave].iterations, first_lane, uint(guest_exec));
    }
}

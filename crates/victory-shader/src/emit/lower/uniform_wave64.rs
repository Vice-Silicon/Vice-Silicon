use super::*;
use crate::emit::UniformWave64Dispatch;

pub(super) struct UniformWave64 {
    pub(super) valid_lane: V,
    pub(super) guest_tid: [V; 3],
    pub(super) guest_global_id: [V; 3],
    pub(super) registers: Vec<V>,
    guest_exec: V,
    wave_pc: V,
    ballot: V,
    group_vote: V,
    linear_tid: V,
    lane32: V,
    half_slot: V,
    wave_id: V,
}

pub(super) struct DispatchLoop {
    header: usize,
    pub(super) exit: usize,
}

/// Maps each incoming SSA name to its backing guest register. SSA names
/// defined by instructions in the block stay in the instruction emitter.
pub(super) struct RegisterBridge {
    slots: Map<Reg, usize>,
    entry_inputs: Vec<(Reg, Value)>,
    inputs: Vec<Vec<(Reg, Value)>>,
    outputs: Vec<Vec<(Reg, Value)>>,
}

impl RegisterBridge {
    pub(super) fn new(l: &Lower<'_>) -> Self {
        let mut slots = Map::default();
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        let mut entry_inputs = Vec::new();
        let mut entry_seen = Set::default();
        for block in &l.x.p.blocks {
            let mut local = Set::default();
            let mut loaded = Set::default();
            let mut live_in = Vec::new();
            let mut last_write = Map::default();
            for phi in &block.phis {
                if !Self::is_data_register(l, phi.reg, phi.value) {
                    continue;
                }
                let next = slots.len();
                slots.entry(phi.reg).or_insert(next);
                loaded.insert(phi.value);
                live_in.push((phi.reg, phi.value));
                for &arg in &phi.args {
                    if !l.def_block.contains_key(&arg)
                        && !l.phi_at.contains_key(&arg)
                        && entry_seen.insert((phi.reg, arg))
                    {
                        entry_inputs.push((phi.reg, arg));
                    }
                }
            }
            for inst in &block.insts {
                for &(reg, value) in &inst.reads {
                    if Self::is_data_register(l, reg, value)
                        && !local.contains(&value)
                        && loaded.insert(value)
                    {
                        let next = slots.len();
                        slots.entry(reg).or_insert(next);
                        live_in.push((reg, value));
                    }
                }
                for &(reg, value) in &inst.writes {
                    local.insert(value);
                    if Self::is_data_register(l, reg, value) {
                        let next = slots.len();
                        slots.entry(reg).or_insert(next);
                        last_write.insert(reg, value);
                    } else {
                        last_write.remove(&reg);
                    }
                }
            }
            inputs.push(live_in);
            let mut live_out: Vec<_> = last_write.into_iter().collect();
            live_out.sort_by_key(|(reg, _)| slots[reg]);
            outputs.push(live_out);
        }
        Self {
            slots,
            entry_inputs,
            inputs,
            outputs,
        }
    }

    fn is_data_register(l: &Lower<'_>, reg: Reg, value: Value) -> bool {
        matches!(reg, Reg::S(_) | Reg::V(_) | Reg::Scc)
            && !matches!(reg, Reg::S(code) if code == EXEC || code == EXEC + 1)
            && !l.x.st.masks.contains_key(&value)
            && !l.x.st.highs.contains_key(&value)
            && !l.x.st.scc_votes.contains_key(&value)
    }

    pub(super) fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub(super) fn seed_entry_inputs(
        &self,
        l: &mut Lower<'_>,
        state: &UniformWave64,
    ) -> Result<(), Why> {
        let mut seeded = Set::default();
        for &(reg, value) in &self.entry_inputs {
            if !seeded.insert(reg) {
                return Err("multiple incoming entry values for a uniform Wave64 register");
            }
            let value = match l.get(value)? {
                Val::I32(value) => value,
                Val::Bit(bit) => l.s.m.cast(l.cur, Cast::ZExt, bit, l.s.t.i32),
                Val::Missing(why) => return Err(why),
            };
            l.s.m.store(l.cur, state.registers[self.slots[&reg]], value);
        }
        Ok(())
    }

    pub(super) fn load_inputs(&self, l: &mut Lower<'_>, state: &UniformWave64, block: usize) {
        for &(reg, value) in &self.inputs[block] {
            // Entry values, including system registers and descriptors, are
            // supplied by the entry prologue and resource lowering.
            if !l.def_block.contains_key(&value) && !l.phi_at.contains_key(&value) {
                continue;
            }
            if matches!(l.vals.get(&value), Some(Val::Missing(_))) {
                continue;
            }
            let stored = l.s.m.load(l.cur, state.registers[self.slots[&reg]]);
            let val = if reg == Reg::Scc {
                let zero = l.s.m.i32(0);
                Val::Bit(l.s.m.cmp(l.cur, pred::NE, stored, zero))
            } else {
                Val::I32(stored)
            };
            l.vals.insert(value, val);
        }
    }

    pub(super) fn write_outputs(
        &self,
        l: &mut Lower<'_>,
        state: &UniformWave64,
        block: usize,
        wave_active: V,
    ) -> Result<(), Why> {
        for &(reg, value) in &self.outputs[block] {
            // Opaque descriptor words are consumed by resource lowering.
            // Keep the Missing marker so a numeric use still fails.
            if matches!(l.vals.get(&value), Some(Val::Missing(_))) {
                continue;
            }
            let value = match l.get(value)? {
                Val::I32(value) => value,
                Val::Bit(bit) => l.s.m.cast(l.cur, Cast::ZExt, bit, l.s.t.i32),
                Val::Missing(why) => return Err(why),
            };
            // VGPR values already include the instruction's EXEC merge.
            // Preserve that merged value even if a later instruction clears EXEC.
            state.store_register(l, self.slots[&reg], wave_active, value);
        }
        Ok(())
    }
}

impl UniformWave64 {
    pub(super) fn scratch_dwords(dispatch: UniformWave64Dispatch) -> u32 {
        3 * (dispatch.physical_threads_per_group / 64) + 1
    }

    pub(super) fn new(
        l: &mut Lower<'_>,
        dispatch: UniformWave64Dispatch,
        register_count: usize,
        entry_pc: u32,
        exit_pc: u32,
    ) -> Self {
        let entry = l.s.entry;
        let extract_id = |l: &mut Lower<'_>, name, opcode, c| {
            let Val::I32(id) = l.compute_id(name, opcode, c) else {
                unreachable!()
            };
            id
        };
        // The physical group is emitted as [physical_threads_per_group, 1, 1].
        let linear_tid = extract_id(l, "threadIdInGroup.i32", 95, 0);
        let m = &mut l.s.m;
        let total = m.i32(dispatch.logical_total);
        let valid_lane = m.cmp(entry, pred::IULT, linear_tid, total);
        let zero = m.i32(0);
        let low_five = m.i32(31);
        let five = m.i32(5);
        let six = m.i32(6);
        let lane32 = m.bin(entry, Bin::And, linear_tid, low_five);
        let half_slot = m.bin(entry, Bin::LShr, linear_tid, five);
        let wave_id = m.bin(entry, Bin::LShr, linear_tid, six);

        let mut stride = 1;
        let guest_tid = dispatch.logical_group_size.map(|dimension| {
            let divisor = m.i32(stride);
            let extent = m.i32(dimension);
            let coordinate = m.bin(entry, Bin::UDiv, linear_tid, divisor);
            stride *= dimension;
            m.bin(entry, Bin::URem, coordinate, extent)
        });
        let guest_global_id = std::array::from_fn(|c| {
            let group = extract_id(l, "groupId.i32", 94, c as u8);
            let extent = l.s.m.i32(dispatch.logical_group_size[c]);
            let base = l.s.m.bin(entry, Bin::Mul, group, extent);
            l.s.m.bin(entry, Bin::Add, base, guest_tid[c])
        });

        let m = &mut l.s.m;
        let registers = (0..register_count)
            .map(|_| {
                let slot = m.local_slot(l.s.t.i32);
                m.store(entry, slot, zero);
                slot
            })
            .collect();
        // The emitter's load/store alignment is four bytes.
        let guest_exec = m.local_slot(l.s.t.i32);
        let one = m.i32(1);
        let exec = m.select(entry, valid_lane, one, zero);
        m.store(entry, guest_exec, exec);

        let waves = dispatch.physical_threads_per_group / 64;
        let words = m.array(Self::scratch_dwords(dispatch), l.s.t.i32);
        // Ballot pairs first, then one persistent PC per wave and the
        // workgroup loop vote. Ballot operations share the same pairs.
        let ballot = m.global("uniform_wave64_scratch", words, 3);
        let vote_index = m.i32(3 * waves);
        let group_vote = m.element(entry, ballot, vote_index);
        let pc_base = m.i32(2 * waves);
        let pc_index = m.bin(entry, Bin::Add, pc_base, wave_id);
        let wave_pc = m.element(entry, ballot, pc_index);
        let wave_base = m.bin(entry, Bin::Shl, wave_id, six);
        let has_lanes = m.cmp(entry, pred::IULT, wave_base, total);
        let entry_pc = m.i32(entry_pc);
        let exit_pc = m.i32(exit_pc);
        let pc = m.select(entry, has_lanes, entry_pc, exit_pc);
        let mask = m.i32(63);
        let lane64 = m.bin(entry, Bin::And, linear_tid, mask);
        let leader = m.cmp(entry, pred::EQ, lane64, zero);
        l.cur = entry;
        Self::write_if(l, leader, wave_pc, pc, None);
        Self::barrier(l);
        Self {
            valid_lane,
            guest_tid,
            guest_global_id,
            registers,
            guest_exec,
            wave_pc,
            ballot,
            group_vote,
            linear_tid,
            lane32,
            half_slot,
            wave_id,
        }
    }

    pub(super) fn exec(&self, l: &mut Lower<'_>) -> V {
        let stored = l.s.m.load(l.cur, self.guest_exec);
        let zero = l.s.m.i32(0);
        l.s.m.cmp(l.cur, pred::NE, stored, zero)
    }

    pub(super) fn restore_exec(&self, l: &mut Lower<'_>, wave_active: V, value: V) {
        let valid = l.s.m.bin(l.cur, Bin::And, value, self.valid_lane);
        let old = self.exec(l);
        let exec = l.s.m.select(l.cur, wave_active, valid, old);
        let one = l.s.m.i32(1);
        let zero = l.s.m.i32(0);
        let stored = l.s.m.select(l.cur, exec, one, zero);
        l.s.m.store(l.cur, self.guest_exec, stored);
    }

    /// Restore a guest two-dword EXEC mask without suppressing a scalar
    /// restore when the current EXEC is empty.
    pub(super) fn restore_exec_words(&self, l: &mut Lower<'_>, wave_active: V, lo: V, hi: V) {
        let one = l.s.m.i32(1);
        let zero = l.s.m.i32(0);
        let half = l.s.m.bin(l.cur, Bin::And, self.half_slot, one);
        let upper = l.s.m.cmp(l.cur, pred::NE, half, zero);
        let word = l.s.m.select(l.cur, upper, hi, lo);
        let bit = l.s.m.bin(l.cur, Bin::LShr, word, self.lane32);
        let bit = l.s.m.bin(l.cur, Bin::And, bit, one);
        let enabled = l.s.m.cmp(l.cur, pred::NE, bit, zero);
        self.restore_exec(l, wave_active, enabled);
    }

    pub(super) fn block_masks(&self, l: &mut Lower<'_>, pc: u32) -> (V, V) {
        let wave_active = self.pc_matches(l, pc, pred::EQ);
        let exec = self.exec(l);
        let lane_active = l.s.m.bin(l.cur, Bin::And, wave_active, exec);
        (wave_active, lane_active)
    }

    pub(super) fn store_register(
        &self,
        l: &mut Lower<'_>,
        register: usize,
        predicate: V,
        value: V,
    ) {
        let slot = self.registers[register];
        let previous = l.s.m.load(l.cur, slot);
        let value = l.s.m.select(l.cur, predicate, value, previous);
        l.s.m.store(l.cur, slot, value);
    }

    pub(super) fn mask_words(&self, l: &mut Lower<'_>, slot: usize) -> (V, V) {
        (l.s.m.load(l.cur, self.registers[slot]), l.s.m.load(l.cur, self.registers[slot + 1]))
    }

    /// The current physical lane's bit of a stored guest Wave64 mask.
    pub(super) fn mask_lane(&self, l: &mut Lower<'_>, lo: V, hi: V) -> V {
        let bit = l.s.m.i32(32);
        let zero = l.s.m.i32(0);
        let half = l.s.m.bin(l.cur, Bin::And, self.linear_tid, bit);
        let high = l.s.m.cmp(l.cur, pred::NE, half, zero);
        let word = l.s.m.select(l.cur, high, hi, lo);
        let bit = l.s.m.bin(l.cur, Bin::LShr, word, self.lane32);
        let one = l.s.m.i32(1);
        let bit = l.s.m.bin(l.cur, Bin::And, bit, one);
        let set = l.s.m.cmp(l.cur, pred::NE, bit, zero);
        l.s.m.bin(l.cur, Bin::And, set, self.valid_lane)
    }

    pub(super) fn begin_dispatch(&self, l: &mut Lower<'_>, exit_pc: u32) -> DispatchLoop {
        let header = l.s.m.new_block();
        let body = l.s.m.new_block();
        let exit = l.s.m.new_block();
        l.s.m.terminate(l.cur, Term::Br(header));
        l.cur = header;
        let work = self.group_has_work(l, exit_pc);
        l.s.m.terminate(l.cur, Term::CondBr(work, body, exit));
        l.cur = body;
        DispatchLoop { header, exit }
    }

    pub(super) fn finish_dispatch(l: &mut Lower<'_>, dispatch: DispatchLoop) {
        l.s.m.terminate(l.cur, Term::Br(dispatch.header));
        l.cur = dispatch.exit;
    }

    pub(super) fn update_pc(&self, l: &mut Lower<'_>, wave_active: V, next_pc: V) {
        let mask = l.s.m.i32(63);
        let zero = l.s.m.i32(0);
        let lane64 = l.s.m.bin(l.cur, Bin::And, self.linear_tid, mask);
        let leader = l.s.m.cmp(l.cur, pred::EQ, lane64, zero);
        let publish = l.s.m.bin(l.cur, Bin::And, wave_active, leader);
        // All halves must finish reading the old PC before the leader updates it.
        Self::barrier(l);
        Self::write_if(l, publish, self.wave_pc, next_pc, None);
        Self::barrier(l);
    }

    /// Materialize the guest EXEC value in both halves of each virtual wave.
    /// All physical threads must call this in the same order.
    pub(super) fn exec_words(&self, l: &mut Lower<'_>) -> (V, V) {
        let exec = self.exec(l);
        self.ballot_words(l, exec)
    }

    pub(super) fn ballot_words(&self, l: &mut Lower<'_>, active: V) -> (V, V) {
        let ballot = Self::ballot(l, active);
        let slot = l.s.m.element(l.cur, self.ballot, self.half_slot);
        let leader = self.half_leader(l);
        Self::write_if(l, leader, slot, ballot, None);
        Self::barrier(l);
        let one = l.s.m.i32(1);
        let low = l.s.m.bin(l.cur, Bin::Shl, self.wave_id, one);
        let high = l.s.m.bin(l.cur, Bin::Or, low, one);
        let lo_ptr = l.s.m.element(l.cur, self.ballot, low);
        let hi_ptr = l.s.m.element(l.cur, self.ballot, high);
        let lo = l.s.m.load(l.cur, lo_ptr);
        let hi = l.s.m.load(l.cur, hi_ptr);
        Self::barrier(l);
        (lo, hi)
    }

    pub(super) fn exec_is_zero(&self, l: &mut Lower<'_>) -> V {
        let (lo, hi) = self.exec_words(l);
        let both = l.s.m.bin(l.cur, Bin::Or, lo, hi);
        let zero = l.s.m.i32(0);
        l.s.m.cmp(l.cur, pred::EQ, both, zero)
    }

    pub(super) fn group_has_work(&self, l: &mut Lower<'_>, exit_pc: u32) -> V {
        let active = self.pc_matches(l, exit_pc, pred::NE);
        self.group_any(l, active)
    }

    /// Park waves at the barrier block until every live wave reaches it.
    pub(super) fn barrier_ready(&self, l: &mut Lower<'_>, pc: u32, exit_pc: u32) -> V {
        let running = self.pc_matches(l, exit_pc, pred::NE);
        let elsewhere = self.pc_matches(l, pc, pred::NE);
        let outstanding = l.s.m.bin(l.cur, Bin::And, running, elsewhere);
        let any = self.group_any(l, outstanding);
        let yes = l.s.m.bool(true);
        l.s.m.bin(l.cur, Bin::Xor, any, yes)
    }

    fn group_any(&self, l: &mut Lower<'_>, active: V) -> V {
        let zero = l.s.m.i32(0);
        let first = l.s.m.cmp(l.cur, pred::EQ, self.linear_tid, zero);
        Self::write_if(l, first, self.group_vote, zero, Some(Rmw::Xchg));
        Self::barrier(l);
        let ballot = Self::ballot(l, active);
        let any = l.s.m.cmp(l.cur, pred::NE, ballot, zero);
        let leader = self.half_leader(l);
        let publish = l.s.m.bin(l.cur, Bin::And, any, leader);
        let one = l.s.m.i32(1);
        Self::write_if(l, publish, self.group_vote, one, Some(Rmw::Or));
        Self::barrier(l);
        let result = l.s.m.atomic(l.cur, Rmw::Or, self.group_vote, zero);
        Self::barrier(l);
        l.s.m.cmp(l.cur, pred::NE, result, zero)
    }

    fn pc_matches(&self, l: &mut Lower<'_>, pc: u32, predicate: u8) -> V {
        let current = l.s.m.load(l.cur, self.wave_pc);
        let pc = l.s.m.i32(pc);
        l.s.m.cmp(l.cur, predicate, current, pc)
    }

    fn half_leader(&self, l: &mut Lower<'_>) -> V {
        let zero = l.s.m.i32(0);
        l.s.m.cmp(l.cur, pred::EQ, self.lane32, zero)
    }

    fn ballot(l: &mut Lower<'_>, active: V) -> V {
        let i32t = l.s.t.i32;
        let payload = l.s.m.named_struct("dx.types.fouri32", vec![i32t; 4]);
        l.s.flags |= flags::WAVE_OPS;
        let vote = l.s.op(
            l.cur,
            "waveActiveBallot",
            Attr::NoUnwind,
            payload,
            116,
            &[active],
        );
        l.s.m.extract(l.cur, vote, 0)
    }

    fn barrier(l: &mut Lower<'_>) {
        let mode = l.s.m.i32(1 | 8);
        l.s.op(l.cur, "barrier", Attr::NoDuplicate, l.s.t.void, 80, &[mode]);
    }

    fn write_if(l: &mut Lower<'_>, condition: V, pointer: V, value: V, atomic: Option<Rmw>) {
        let write = l.s.m.new_block();
        let next = l.s.m.new_block();
        l.s.m.terminate(l.cur, Term::CondBr(condition, write, next));
        if let Some(op) = atomic {
            l.s.m.atomic(write, op, pointer, value);
        } else {
            l.s.m.store(write, pointer, value);
        }
        l.s.m.terminate(write, Term::Br(next));
        l.cur = next;
    }
}

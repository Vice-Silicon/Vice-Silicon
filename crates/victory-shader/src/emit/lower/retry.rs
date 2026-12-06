//! The lowering's entry: a program in the per-lane form, and a single
//! console wave64 spanning two 32-lane host waves that form refuses at a
//! cross-half gate again with whole-wave control flow. Where that refuses too, its
//! refusal names the per-lane one alongside.
//!
//! A resource waterfall (`resource::Waterfall`) translates in whole-wave
//! halves as in the per-lane form: its first-lane reads and compares are
//! each lane's own, so one pass serves every lane of both halves, each with
//! its own descriptor, and EXEC, every lane's own less itself, is empty
//! after it in both halves alike: the loop's exit, a vote over the console
//! wave, is taken by the whole group on the same pass.

use super::*;

#[cfg(any(test, all(windows, feature = "host")))]
pub(crate) fn lower(parts: &Parts) -> Result<Lowered, ShaderError> {
    lower_pruned(parts, None, false, false)
}

#[cfg(any(test, all(windows, feature = "host")))]
pub(crate) fn lower_pruned(
    parts: &Parts,
    keep: Option<&KeptOutputs>,
    per_vertex_center: bool,
    literal_halves: bool,
) -> Result<Lowered, ShaderError> {
    lower_limited(parts, keep, per_vertex_center, literal_halves, false)
}

/// [`lower_pruned`]; `limits`: a dispatch counted in threads may end in a
/// part of a group, whose other lanes the console does not start. A
/// compute program that can leave them at the start does
/// ([`Lower::leave_past_the_count`]; never in literal halves). One that
/// cannot (they would miss its group barriers and its exchanges between
/// 32-lane halves) keeps them, outside EXEC from the entry on, as the
/// console has them in its last wave
/// ([`crate::structure::structure_limited`]). Where that form is refused
/// too, the program is as without `limits`: its last group runs whole.
pub(crate) fn lower_limited(
    parts: &Parts,
    keep: Option<&KeptOutputs>,
    per_vertex_center: bool,
    literal_halves: bool,
    limits: bool,
) -> Result<Lowered, ShaderError> {
    let first = lower_limited_as_structured(parts, keep, per_vertex_center, literal_halves, limits);
    let counted = |l: &Lowered| {
        l.user_data
            .iter()
            .any(|u| u.root == RootType::Other(super::super::USER_DISPATCH_THREADS_X))
    };
    let one_row = matches!(
        &parts.native.io,
        StageIo::Cs(cs) if cs.threads[0] > 1 && cs.threads[1..] == [1, 1]
    );
    if !limits || !one_row || parts.st.limited || first.as_ref().is_ok_and(counted) {
        return first;
    }
    let limited = crate::structure::structure_limited(parts.p).and_then(|st| {
        let native = parts.native;
        let res = crate::resource::track(parts.p, &native.layout, native.stage, Some(&st))?;
        let parts = Parts {
            st: &st,
            res: &res,
            ..parts.clone()
        };
        lower_limited_as_structured(&parts, keep, per_vertex_center, false, limits)
    });
    match limited {
        Ok(limited) if counted(&limited) => Ok(limited),
        _ => first,
    }
}

/// [`lower_limited`] with the lanes as `parts.st` has them.
fn lower_limited_as_structured(
    parts: &Parts,
    keep: Option<&KeptOutputs>,
    per_vertex_center: bool,
    literal_halves: bool,
    limits: bool,
) -> Result<Lowered, ShaderError> {
    // Retry cross-half refusals with whole-wave control flow. Multi-wave
    // groups still have to pass Lower's workgroup convergence check.
    let original = lower_with_structure(parts, keep, per_vertex_center, limits);
    if !literal_halves
        || !parts.host_wave32
        || !parts.native.wave64
        || !matches!(&parts.native.io, StageIo::Cs(cs) if (33..=1024).contains(&cs.threads.iter().product::<u32>()))
        || !matches!(
            &original,
            Err(ShaderError::Unsupported {
                what: halves::MASK_ACROSS
                    | LANE_MASK
                    | MASK_CYCLE
                    | MASK_ELSEWHERE
                    | halves::LDS_ACROSS
                    | halves::REDUCTION_ACROSS
                    | halves::FIRST_ACROSS
                    | halves::READ_ACROSS
                    | halves::WRITE_ACROSS,
                ..
            })
        )
    {
        return original;
    }
    match (lower_literal(parts, keep, per_vertex_center), original) {
        // Both refused: the whole-wave refusal names the per-lane one too,
        // which it would otherwise hide.
        (
            Err(ShaderError::Unsupported { offset, what }),
            Err(ShaderError::Unsupported {
                offset: at,
                what: why,
            }),
        ) => Err(ShaderError::Unsupported {
            offset,
            what: interned(format!(
                "{what} (in whole-wave halves; per lane, at {at:#x}: {why})"
            )),
        }),
        (literal, _) => literal,
    }
}

/// `text` as a `&'static str` ([`ShaderError::Unsupported`] holds one),
/// made once per distinct text: one per pair of refusals of a program.
fn interned(text: String) -> &'static str {
    static SEEN: std::sync::Mutex<std::collections::BTreeSet<&'static str>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&s) = seen.get(text.as_str()) {
        return s;
    }
    let s: &'static str = Box::leak(text.into_boxed_str());
    seen.insert(s);
    s
}

/// The whole-wave translation of a wave64 compute group occupying two
/// host waves. A partial upper wave keeps its original thread count.
pub(crate) fn lower_literal(
    parts: &Parts,
    keep: Option<&KeptOutputs>,
    per_vertex_center: bool,
) -> Result<Lowered, ShaderError> {
    let native = parts.native;
    // Register-relative move bounds and resource paths must use the same
    // control flow as lowering. The per-lane move bounds do not apply here.
    let p = crate::ir::build(&native.patched_code(), true, native.vgprs)?;
    let st = crate::structure::split_literal(&p)?;
    let res = crate::resource::track(&p, &native.layout, native.stage, Some(&st))?;
    let io = crate::io::raise(&p, native)?;
    let literal = Parts {
        p: &p,
        st: &st,
        res: &res,
        io: &io,
        ..parts.clone()
    };
    let lowered = lower_with_structure(
        &literal,
        keep,
        per_vertex_center,
        // A group in literal halves takes one path: its lanes never leave
        // past a count of threads (`Lower::can_leave_past_a_count`).
        false,
    );
    if !matches!(&lowered, Err(ShaderError::Unsupported {
        what: "literal wave64 halves without uniform group control flow",
        ..
    })) {
        return lowered;
    }

    let bad = HashMap::new();
    let plan = Set::default();
    let found = std::cell::RefCell::new(Set::default());
    match Lower::new(&literal, &bad, keep, per_vertex_center, &plan, &found).run_uniform_wave64() {
        Ok(shader) => Ok(shader),
        Err(Stop::Fail(error)) => Err(error),
        Err(Stop::Retry(..)) => lowered,
    }
}

fn lower_with_structure(
    parts: &Parts,
    keep: Option<&KeptOutputs>,
    per_vertex_center: bool,
    limits: bool,
) -> Result<Lowered, ShaderError> {
    let mut bad = HashMap::new();
    // Divergent sites where the halves meet (`lower::meet`): a pass that
    // finds new ones goes again with them laid out.
    let mut plan: Set<MeetSite> = Set::default();
    loop {
        let found = std::cell::RefCell::new(Set::default());
        let r = Lower::new(parts, &bad, keep, per_vertex_center, &plan, &found).run(limits);
        let found = found.into_inner();
        if !found.is_empty() {
            plan.extend(found);
            continue;
        }
        match r {
            Ok(l) => return Ok(l),
            Err(Stop::Retry(v, why)) => {
                if bad.insert(v, why).is_some() {
                    return Err(ShaderError::Unsupported {
                        offset: 0,
                        what: "a phi that does not settle",
                    });
                }
            }
            Err(Stop::Fail(e)) => return Err(e),
        }
    }
}

//! Production body lowering for the run/make-one path: a checked body is kept (D119 R4),
//! projected, drop-elaborated, verified and handed to `blaze_body_build` (never the walk).

use blaze_build::coroutine_state::{LaidState, StateName};
use blaze_build::{Adts, BuildError, Built, BuiltCoroutine, Subst};
use blaze_own::Alloc;
use blaze_typeck::{Checked, ItemKey, PTys};

use crate::front2::body_drop::FlowDropFacts;
use crate::front2::drop_with::map_body_build_error;
use crate::front2::tables::task::{keep_frontend_body, keep_frontend_closure_body};
use crate::seam::FrontEnd;

fn keep_failed() -> BuildError {
    BuildError::Malformed { what: "the one lowering refused a construct for the kept body" }
}

fn elaborate_kept<'a, P: FrontEnd>(
    program: &P,
    fn_index: usize,
    kept: &blaze_body::Kept<'_, Alloc<'a>>,
    done: &Checked<'_>,
    alloc: Alloc<'a>,
) -> Result<blaze_body::Body<Alloc<'a>>, BuildError> {
    let function = program.function(fn_index);
    let verified = kept.verified();
    let proj = blaze_body_flow::project(verified, alloc).map_err(|_| BuildError::Malformed {
        what: "blaze-body-flow refused a kept body",
    })?;
    let drop_frame = blaze_mem::Frame::new(blaze_mem::tag::Tag::Infer).map_err(|_| BuildError::Malformed {
        what: "could not create the body drop frame",
    })?;
    let df = FlowDropFacts::build(
        program,
        fn_index,
        verified,
        kept.tys(),
        &proj,
        function.body.map_or(&[], |(b, _)| b.params.as_slice()),
        done.local_region_owners.as_slice(),
        alloc,
        &drop_frame,
    )
    .map_err(|_| BuildError::Malformed { what: "drop facts refused a kept body" })?;
    blaze_body_drops::elaborate(verified, &df, alloc).map_err(|_| BuildError::Malformed {
        what: "drop elaboration refused a kept body",
    })
}

/// Builds fn `fn_index`'s own body from the checked record through the one lowering and
/// `blaze_body_build`.
pub(crate) fn build_fn_body<'a, P: FrontEnd, A: core::alloc::Allocator + Copy>(
    program: &P,
    fn_index: usize,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    subst: &mut Subst<'_, '_>,
    adts: &dyn Adts,
    alloc: Alloc<'a>,
    out_alloc: A,
) -> Result<Built<A>, BuildError> {
    let owner = program.function(fn_index).key;
    let bytes = keep_frontend_body(program, fn_index, done, checked, alloc).map_err(|_| keep_failed())?;
    let kept = blaze_body::kept::open(&bytes, alloc).map_err(|_| keep_failed())?;
    let tys = kept.tys();
    let elab = elaborate_kept(program, fn_index, &kept, done, alloc)?;
    let verified = blaze_body::verify(&elab).map_err(|_| BuildError::Malformed {
        what: "elaborated kept body failed verify",
    })?;
    blaze_body_build::build(verified, tys, owner, subst, adts, out_alloc).map_err(|e| map_body_build_error(owner, e))
}

/// Builds closure `ordinal` of fn `fn_index`'s body from the checked record.
pub(crate) fn build_closure_body<'a, P: FrontEnd, A: core::alloc::Allocator + Copy>(
    program: &P,
    fn_index: usize,
    ordinal: u32,
    owner: ItemKey,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    subst: &mut Subst<'_, '_>,
    adts: &dyn Adts,
    alloc: Alloc<'a>,
    out_alloc: A,
) -> Result<Built<A>, BuildError> {
    let bytes = keep_frontend_closure_body(program, fn_index, ordinal, done, checked, alloc).map_err(|_| keep_failed())?;
    let kept = blaze_body::kept::open(&bytes, alloc).map_err(|_| keep_failed())?;
    let tys = kept.tys();
    let elab = elaborate_kept(program, fn_index, &kept, done, alloc)?;
    let verified = blaze_body::verify(&elab).map_err(|_| BuildError::Malformed {
        what: "elaborated closure body failed verify",
    })?;
    blaze_body_build::build_closure_body(verified, tys, owner, subst, adts, out_alloc).map_err(|e| map_body_build_error(owner, e))
}

fn role_of(role: blaze_flow_lower::identity::Role) -> blaze_body::Role {
    use blaze_flow_lower::identity::Role;
    match role {
        Role::Value => blaze_body::Role::Value,
        Role::Borrow => blaze_body::Role::Borrow,
        Role::Awaitee => blaze_body::Role::Awaitee,
        Role::Pin => blaze_body::Role::Pin,
        Role::Result => blaze_body::Role::Result,
    }
}

fn local_of_identity(v: blaze_body::Verified<'_>, id: blaze_flow_lower::identity::Identity) -> Option<blaze_body::Local> {
    use blaze_body::LocalKind;
    use blaze_flow_lower::identity::Identity;
    let want = match id {
        Identity::Return => LocalKind::Return,
        Identity::Arg(i) => LocalKind::Arg(i),
        Identity::Binding(p) => LocalKind::Binding(p),
        Identity::Temp(e, role) => LocalKind::Temp(e, role_of(role)),
    };
    (0..v.locals()).find(|&i| v.local(blaze_body::Local(i)).kind == want).map(blaze_body::Local)
}

fn coroutine_locals(v: blaze_body::Verified<'_>, rows: &[StateName]) -> Vec<(blaze_body::Local, u32)> {
    let mut out: Vec<(blaze_body::Local, u32)> = Vec::new();
    for row in rows {
        let Some(local) = local_of_identity(v, row.identity) else { continue };
        if matches!(v.local(local).kind, blaze_body::LocalKind::Arg(_) | blaze_body::LocalKind::Return) {
            continue;
        }
        out.push((local, row.offset));
        if let Some(flag_off) = row.flag {
            if let Some(flag_local) = (0..v.locals())
                .map(blaze_body::Local)
                .find(|&l| matches!(v.local(l).kind, blaze_body::LocalKind::DropFlag(of) if of == local))
            {
                out.push((flag_local, flag_off));
            }
        }
    }
    out
}

/// Lowers and elaborates coroutine `ordinal` of fn `fn_index`'s body, builds it into `laid`
/// with the recipe's saved locals mapped to the body's locals (values and drop flags), and
/// returns its three functions.
pub(crate) fn build_coroutine_body<'a, P: FrontEnd, A: core::alloc::Allocator + Copy>(
    program: &P,
    fn_index: usize,
    ordinal: u32,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    laid: LaidState,
    rows: &[StateName],
    subst: &mut Subst<'_, '_>,
    adts: &dyn Adts,
    alloc: Alloc<'a>,
    out_alloc: A,
) -> Result<BuiltCoroutine<A>, BuildError> {
    let function = program.function(fn_index);
    let Some((body, _)) = function.body else { return Err(keep_failed()) };
    let view = body.view(program.body_types(fn_index));
    let block = blaze_build::coroutines_in(&view)
        .find(|(o, _)| *o == ordinal)
        .map(|(_, e)| e)
        .ok_or_else(|| BuildError::Malformed { what: "a coroutine body's async block not found" })?;
    let facts = crate::front2::tables::task::FrontEndKeepFacts {
        program,
        fn_index,
        owner: function.key,
        done,
        checked,
        alloc,
    };
    let lowered = blaze_body_lower::lower_coroutine(&view, done, &facts, block, alloc).map_err(|_| keep_failed())?;
    let verified = blaze_body::verify(&lowered).map_err(|_| BuildError::Malformed {
        what: "lowered coroutine body failed verify",
    })?;
    let proj = blaze_body_flow::project(verified, alloc).map_err(|_| BuildError::Malformed {
        what: "blaze-body-flow refused a coroutine body",
    })?;
    let drop_frame = blaze_mem::Frame::new(blaze_mem::tag::Tag::Infer).map_err(|_| BuildError::Malformed {
        what: "could not create the coroutine drop frame",
    })?;
    let df = FlowDropFacts::build(
        program,
        fn_index,
        verified,
        done.types.view(),
        &proj,
        function.body.map_or(&[], |(b, _)| b.params.as_slice()),
        done.local_region_owners.as_slice(),
        alloc,
        &drop_frame,
    )
    .map_err(|_| BuildError::Malformed { what: "drop facts refused a coroutine body" })?;
    let elab = blaze_body_drops::elaborate(verified, &df, alloc).map_err(|_| BuildError::Malformed {
        what: "drop elaboration refused a coroutine body",
    })?;
    let elab_verified = blaze_body::verify(&elab).map_err(|_| BuildError::Malformed {
        what: "elaborated coroutine body failed verify",
    })?;
    let pairs = coroutine_locals(elab_verified, rows);
    let plan = blaze_body_build::CoroutinePlan { laid, locals: pairs.as_slice() };
    blaze_body_build::build_coroutine(elab_verified, done.types.view(), function.key, ordinal, subst, adts, Some(plan), out_alloc)
        .map_err(|e| map_body_build_error(function.key, e))
}

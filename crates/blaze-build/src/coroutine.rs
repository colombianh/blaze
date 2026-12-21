//! Coroutines, the builder's side (docs/plan/design/coroutines.md, "The builder's two emit
//! points"; decision D73): a child module of walk.rs, the sibling of closure.rs.
//!
//! The Reference, "Async blocks": "An async block is a variant of a block expression which
//! evaluates to a future." "The future type that rustc generates is roughly equivalent to an
//! enum with one variant per await point, where each variant stores the data needed to resume
//! from its corresponding point." Here that type is the STATE the LIR pass lays out
//! (`blaze_lir::coroutine::StateLayout`): the upvars first (closure.rs's environment tuple),
//! then what the pass keeps across a suspend, then the tag.
//!
//! IDENTITY, as a closure's (typeck.md, "A closure's identity"): the owner item whose body
//! holds the `async` block, the block's ORDINAL among that body's async blocks in expression
//! order ([`coroutines_in`]), and the owner's generic arguments. The checker spells it
//! `PNode::Coroutine { owner, ordinal, args }` (blaze-typeck coroutine_id.rs) for a future of
//! another body, and that node is the ONE ground form (coroutine-identity-1): [`identity`] is
//! the one place the builder makes it, [`coroutine_of`] the one that reads it, and `ground`
//! maps its arguments as a closure's. Its output, upvars and state are facts of the identity
//! (`LayoutFacts::coroutine`, `coroutine_state`), never parts of the type. In its OWN body the
//! checker still names a block by its expression, `PNode::Future(expression, output,
//! interior)`, which no key and no ground type may hold: the walk turns it into the identity
//! ([`own_block`]), and anywhere else it is refused by name (instance.rs `ground`), never guessed.
//!
//! FACTS of that identity, as a closure's: [`CoroutineFacts`] (the upvars' tuple and the
//! output, in the owner's generic parameters: `LayoutFacts::coroutine`), and one fact a closure
//! has no like of, [`StateShape`]: the state's size, alignment and tag, which the pass decides
//! from the BUILT body of one instance (`LayoutFacts::coroutine_state`, at the owner's ground
//! arguments). So a coroutine's body is built and split before any body that holds its state by
//! value is laid out; a state not made yet is `Missing`, which caches nothing, and the build is
//! asked again once the record exists (as an enum's explicit discriminant is).

use blaze_lir::Ty;
use blaze_lir::coroutine::StateLayout;
use blaze_own::Alloc;
use blaze_typeck::{BodyView, CaptureKind, Checked, EnvField, Expr, ExprId, ItemKey, List, Mutbl, PNode, PTy, PTys, PortableTys};

use crate::{BuildError, FnTrait};

use blaze_own::Vec;

/// The async blocks of `body` with their ORDINALS: a block's position among its owner body's
/// `async` blocks in expression order (closure.rs `closures_in` is its sibling); the
/// expression id never leaves one body's walk. The checker names a hidden coroutine by the
/// SAME rule (`blaze_typeck::coroutine_id::async_ordinal`, `PNode::Coroutine`); this loop is
/// kept, and tests/coroutine_id_agree.rs asserts the two agree.
pub fn coroutines_in<'b>(body: &'b BodyView<'_>) -> impl Iterator<Item = (u32, ExprId)> + 'b {
    // An `ExprId` is a `u32`, so every index of `exprs` fits one.
    let mut async_n = 0u32;
    let mut closure_n = 0u32;
    body.exprs.iter().enumerate().filter_map(move |(i, x)| match x {
        Expr::AsyncBlock { .. } => {
            let o = async_n;
            async_n += 1;
            Some((o, ExprId(i as u32)))
        }
        Expr::Closure { is_async, .. } => {
            let o = closure_n;
            closure_n += 1;
            is_async.then_some((blaze_typeck::coroutine_id::CLOSURE_BASE + o, ExprId(i as u32)))
        }
        _ => None,
    })
}

/// A coroutine's identity, read from its ground type: what names its state, its `Future::poll`
/// instance and its drop across bodies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CoroutineOf {
    /// The owner fn item whose body the `async` block is written in.
    pub owner: ItemKey,
    /// The owner's instance: its ground generic arguments.
    pub owner_args: List,
    /// Its position among the owner body's async blocks ([`coroutines_in`]).
    pub ordinal: u32,
}

/// The ground type of coroutine `ordinal` of `owner` at `owner_args`, interned in `out`:
/// `PNode::Coroutine`, the checker's own identity node (the module doc). The one constructor:
/// the walk makes its own body's blocks with it. Its output is a fact of the identity
/// (`LayoutFacts::coroutine`), not a part of the type.
pub fn identity(out: &mut PortableTys<'_>, owner: ItemKey, ordinal: u32, owner_args: List) -> Result<PTy, BuildError> {
    out.intern(PNode::Coroutine { owner, ordinal, args: owner_args }).map_err(|_| BuildError::Malformed { what: "the ground table is full" })
}

/// Ground type `ty` as a coroutine, or `None`: another type. (A future still named by its
/// expression never reaches a ground table: `ground` refuses it.)
pub fn coroutine_of(ground: PTys<'_>, ty: PTy) -> Option<CoroutineOf> {
    match ground.node(ty).ok()? {
        PNode::Coroutine { owner, ordinal, args } => Some(CoroutineOf { owner, owner_args: args, ordinal }),
        _ => None,
    }
}

/// A coroutine's facts, of its owner's generic parameters (`Param(i)`) in `types`: the answer
/// of `LayoutFacts::coroutine`.
#[derive(Clone, Copy)]
pub struct CoroutineFacts<'a> {
    pub types: PTys<'a>,
    /// Its UPVARS: a tuple with one field per capture in the checker's order, as a closure's
    /// environment is (closure.rs): `&T` for `ByRef`, `&mut T` for `ByMutRef`, `T` for
    /// `ByValue`. The first bytes of the state.
    pub env: PTy,
    /// Its output (`Future::Output`).
    pub output: PTy,
}

/// The state of one coroutine INSTANCE, as the pass laid it out: the answer of
/// `LayoutFacts::coroutine_state`, kept by whoever ran `blaze_lir::coroutine::split` on the
/// built body. Machine-independent: sizes of the target, no address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StateShape {
    pub size: u32,
    /// The log2 of its alignment.
    pub align: u8,
    /// Where the tag is; a state never polled holds 0 there
    /// (`blaze_lir::coroutine::UNRESUMED`).
    pub tag_offset: u32,
    /// The tag's type: `i8`, `i16` or `i32`.
    pub tag_ty: Ty,
}

impl StateShape {
    /// The shape of the layout the pass returned.
    pub fn of<A: core::alloc::Allocator>(layout: &StateLayout<A>) -> StateShape {
        StateShape { size: layout.size, align: layout.align, tag_offset: layout.tag_offset, tag_ty: layout.tag_ty }
    }
}

/// The facts of coroutine `ordinal` of `body`, whose record is `checked`, written into `out`
/// (the seam's own table; `generics` the owner's parameter count, parents first): its upvars'
/// tuple and its output, `(env, output)`. The answer of `LayoutFacts::coroutine`; it holds no
/// expression id of the body.
///
/// The upvars are the rows of `Checked::captures` whose first column is the block (the table a
/// closure's captures are in). The Reference, "Async blocks": "Async blocks capture variables
/// from their environment using the same capture modes as closures."
pub fn coroutine_facts(
    body: &BodyView<'_>,
    checked: &Checked<'_>,
    ordinal: u32,
    generics: u32,
    out: &mut PortableTys<'_>,
    scratch: Alloc<'_>,
) -> Result<(PTy, PTy), BuildError> {
    let full = |_| BuildError::Malformed { what: "a coroutine's facts table is full" };
    let e = coroutines_in(body).find(|c| c.0 == ordinal).map(|c| c.1).ok_or(BuildError::Malformed { what: "a coroutine ordinal past its owner body's async blocks" })?;
    let mut params: Vec<PTy, Alloc<'_>> = Vec::with_capacity_in(generics as usize, scratch);
    for i in 0..generics {
        params.push(out.intern(PNode::Param(i)).map_err(full)?);
    }
    let from = checked.types.view();
    if matches!(body.exprs.get(e.ix()), Some(Expr::Closure { is_async: true, .. })) {
        let row = checked
            .closures
            .column::<0>()
            .iter()
            .position(|&c| c == e)
            .ok_or(BuildError::Malformed { what: "an async closure without a closure row" })?;
        let sig = *checked
            .closures
            .column::<2>()
            .get(row)
            .ok_or(BuildError::Malformed { what: "an async closure without a signature" })?;
        let Ok(PNode::FnPtr(sig_l, _)) = from.node(sig) else {
            return Err(BuildError::Malformed { what: "an async closure whose signature is not a fn pointer" });
        };
        let all = from.list(sig_l).map_err(|_| BuildError::Malformed { what: "an async closure signature list past the table" })?;
        let (&ret, inputs) = all.split_last().ok_or(BuildError::Malformed { what: "an async closure signature with no output" })?;
        let out_ty = match from.node(ret) {
            Ok(PNode::Future(_, out, _)) => out,
            _ => ret,
        };
        let output = crate::copy_written(from, out_ty, &params, body, out, scratch)?;
        let cap_env = crate::layout::environment(body, checked, e, &params, out, scratch)?;
        let env = if inputs.is_empty() {
            cap_env
        } else {
            let Ok(PNode::Tuple(cap_list)) = out.view().node(cap_env) else {
                return Err(BuildError::Malformed { what: "a closure environment that is not a tuple" });
            };
            let cap_elems = out.view().list(cap_list).map_err(|_| BuildError::Malformed { what: "a capture list past the table" })?;
            let mut fields: Vec<PTy, Alloc<'_>> = Vec::with_capacity_in(cap_elems.len() + inputs.len(), scratch);
            fields.extend_from_slice(cap_elems);
            for &inp in inputs {
                fields.push(crate::copy_written(from, inp, &params, body, out, scratch)?);
            }
            let list = out.intern_list(&fields).map_err(full)?;
            out.intern(PNode::Tuple(list)).map_err(full)?
        };
        return Ok((env, output));
    }
    let t = *checked.expr_ty.get(e.ix()).ok_or(BuildError::Malformed { what: "an async block without a type" })?;
    let Ok(PNode::Future(_, output, _)) = from.node(t) else {
        return Err(BuildError::Malformed { what: "an async block whose type is not a future" });
    };
    // As written (`copy_written`): an output or an upvar of `impl Trait`, projection or
    // another block's future type is settled where an instance grounds it.
    let output = crate::copy_written(from, output, &params, body, out, scratch)?;
    let env = crate::layout::environment(body, checked, e, &params, out, scratch)?;
    Ok((env, output))
}

// THE EMIT POINTS (coroutines.md, "The builder's two emit points").
//
// Three functions per coroutine instance, as a closure has its body and its entries:
// - RESUME, instance `(AsyncItems::resume, [coroutine])`: the body, split by the pass into
//   its `poll` form; parameters `(result: ptr, state: ptr, cx: ptr)`. The pass needs the state
//   pointer as an entry parameter (`blaze_lir::coroutine::Shape::state_param`).
// - the ENTRY, instance `(Future::poll, [coroutine])`: `poll(self: Pin<&mut Self>, cx)` as
//   every `Future::poll` crosses. It adapts the public receiver and result to RESUME.
// - DROP, instance `(drop_in_place, [coroutine])`: the pass's `drop`, taking the state pointer.
// The state is made where the `async` block is evaluated (`coroutine_value`), which for an
// `async fn` is its fn's whole body (the Reference, "Async functions": "roughly equivalent to
// a function that returns an async block").

/// Machine step status returned in result 0 when a `.do` body suspends at a point (`Ask`).
/// Result 1 carries the suspend point ordinal (`u32` zero-extended to `i64`).
pub const DO_STATUS_ASK: u64 = 0;
/// Machine step status returned in result 0 when a `.do` body completes (`Done`).
pub const DO_STATUS_DONE: u64 = 1;

/// Why a `.do` machine body failed to build or lower to the zero-`Pin` Machine ABI.
#[derive(Debug)]
pub enum DoMachineError {
    /// Building the body to pre-split LIR failed.
    Build(BuildError),
    /// The zero-`Pin` machine splitter (`blaze_lir::coroutine_machine::split_machine`) refused
    /// the built body.
    Machine(blaze_lir::coroutine_machine::MachineError),
}

impl From<BuildError> for DoMachineError {
    fn from(error: BuildError) -> Self {
        DoMachineError::Build(error)
    }
}

impl From<blaze_lir::coroutine_machine::MachineError> for DoMachineError {
    fn from(error: blaze_lir::coroutine_machine::MachineError) -> Self {
        DoMachineError::Machine(error)
    }
}

impl core::fmt::Display for DoMachineError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DoMachineError::Build(error) => core::fmt::Display::fmt(error, f),
            DoMachineError::Machine(error) => core::fmt::Display::fmt(error, f),
        }
    }
}

impl core::error::Error for DoMachineError {}

/// Returns `true` if `body` contains at least one postfix `.do` suspension expression
/// (`Expr::Do`).
pub fn has_do_exprs(body: &BodyView<'_>) -> bool {
    body.exprs.iter().any(|e| matches!(e, Expr::Do(_)))
}

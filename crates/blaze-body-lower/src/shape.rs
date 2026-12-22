//! Generic-shape answers and `read_shape` (shared rehome from blaze-flow-lower).

use blaze_own::Vec;
use blaze_typeck::regions::{Arity, NotKnown, Region, Unknown, region_arity};
use blaze_typeck::{ItemKey, List, PNode, PTy, PTys};
use core::alloc::Allocator;

/// One node of a head's OUTPUT type, in [`read_shape`]'s walk order (pre-order, children left
/// to right): what the destination's type must hold at the same place for the projections of
/// the output to be found in it ([`Lower::proj_counts`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Skel {
    /// A reference: one child, the referent.
    Ref,
    /// A raw pointer, slice, array or pattern type: one child.
    Under,
    /// A tuple of this many elements.
    Tuple(u32),
    /// A structural record of this schema and field count.
    Record(blaze_typeck::RecordSchema, u32),
    /// A structural union of this many members.
    Union(u32),
    /// A fn pointer of this many inputs and output (its list's length): they are the children.
    FnPtr(u32),
    /// The ADT `k`: its type arguments are the children.
    Adt(ItemKey),
    /// A type parameter (its argument's subtree), a trait object, a scalar: no child walked.
    Skip,
    /// A projection or an opaque type ([`Mark::Proj`], the same order): its subtree is what
    /// the type check normalized it to at the call (an opaque type: itself, one position).
    Proj,
}

/// One origin position of a head's written type, in the lowering's order (a reference, then
/// its referent; an ADT's lifetime, then its arguments left to right; a tuple's elements left
/// to right), or a generic parameter, which stands for all of its argument's positions there.
///
/// The marks consume the head's region column (D148: [`SigLife::regions`], laid by the head
/// lowering in `blaze_typeck::regions` pre-order) slot for slot: each node's own slots are
/// counted by the ONE counter, `region_arity`, through the same [`Arity`] facts the column was
/// laid by, so a mark and its regions cannot disagree by construction; where they do (a fact
/// answered differently), the call is refused [`Misfit::RegionCount`], never lined up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    /// The next region of the signature's lifetime part ([`SigLife::regions`]).
    Own,
    /// The head's generic parameter `i` (`PNode::Param(i)`): the call's `i`th type argument.
    Param(u32),
    /// A projection `<A0 as Tr<'r.., A1..>>::Name<'g..>` (`opaque` `None`) or an opaque type
    /// `impl Trait` (`opaque` its key): the next `regions` regions of the lifetime part are its
    /// own (the trait reference's and a generic associated type's lifetime arguments, an
    /// opaque's captured lifetimes) and then those written inside its arguments, all given by
    /// the column. `Shape::joins[lo..hi]` are the head's parameters its arguments name. By
    /// E0207 (and, for an opaque, by what it captures) every lifetime of the type it stands
    /// for at a call is `'static` or one of these inputs (the module doc, "PROJECTIONS",
    /// "OPEN PROJECTIONS"); a projection stands for the destination's positions where the
    /// type check normalized it, an opaque for its one position.
    Proj { lo: u32, hi: u32, regions: u32, opaque: Option<ItemKey> },
    /// A trait object `dyn Tr<..> + 'r`: its one position (the next region, the object
    /// bound), then `regions - 1` regions written inside its bounds' arguments and the head's
    /// parameters `Shape::joins[lo..hi]` named there. The caller's type holds one position for
    /// the object (lib.rs `npos`), so each inner region and each joined argument's position is
    /// that position at a call, both ways: a superset of the exact relation, never a missed one.
    Object { lo: u32, hi: u32, regions: u32 },
}

/// A head's generic shape: per input then the output, its [`Mark`]s.
#[derive(Clone, Copy, Debug)]
pub struct Shape<'s> {
    pub marks: &'s [Mark],
    /// Per input, where its marks end in `marks`; the output's are the rest.
    pub ends: &'s [u32],
    /// The parameters each projection mark names, sorted and once each per mark.
    pub joins: &'s [u32],
    /// The output's nodes ([`Skel`]): empty when the output holds no projection.
    pub skel: &'s [Skel],
}

/// The owned form [`read_shape`] fills.
pub struct ShapeBuf<A: Allocator + Copy> {
    pub marks: Vec<Mark, A>,
    pub ends: Vec<u32, A>,
    pub joins: Vec<u32, A>,
    pub skel: Vec<Skel, A>,
}

impl<A: Allocator + Copy> ShapeBuf<A> {
    pub fn new_in(alloc: A) -> ShapeBuf<A> {
        ShapeBuf { marks: Vec::new_in(alloc), ends: Vec::new_in(alloc), joins: Vec::new_in(alloc), skel: Vec::new_in(alloc) }
    }

    pub fn shape(&self) -> Shape<'_> {
        Shape { marks: &self.marks, ends: &self.ends, joins: &self.joins, skel: &self.skel }
    }
}

/// The type on the left of a resolved type-outlives predicate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OutlivesType {
    /// The generic argument at this index.
    Param(u32),
    /// The associated type of the resolved `Future` lang item.
    FutureOutput(u32),
    /// A projection whose outlives components have not been resolved.
    UnreadProjection(u32),
}

impl OutlivesType {
    pub fn param(self) -> u32 {
        match self {
            Self::Param(p) | Self::FutureOutput(p) | Self::UnreadProjection(p) => p,
        }
    }
}

/// A callee's declared type-outlives bounds, borrowed from whoever holds them
/// ([`Facts::call_bounds`]).
#[derive(Clone, Copy, Debug)]
pub struct CallBounds<'s> {
    /// Each type and the region its value must outlive.
    pub outlives: &'s [(OutlivesType, Region)],
    /// The parameters `Param(0..unread_below)` may be under a type-outlives bound the reader
    /// did not resolve (the container's region facts are not read: its parameters; a declared
    /// subject that is no parameter, its `Future::Output` or a projection over one: then
    /// `u32::MAX`): a call whose argument for one of them carries a lifetime is refused.
    pub unread_below: u32,
    /// The parameters with a trait bound, sorted: what it implies on their lifetimes is not
    /// read (`trait Tr: 'static`), so the body's own failures on them are refusals
    /// (param_outlives.rs).
    pub trait_bounded: &'s [u32],
}

/// Why [`read_shape`] gave a head no generic shape, by the input or output it met it in (`part`:
/// the input's index; the output's is the number of inputs). A call of such a head that writes
/// lifetimes is refused `CallWritesLifetimes { lacks: Shape }`; the caller words it with this
/// (rule 19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeRefusal {
    /// A type of the table could not be read.
    Unknown { part: u32 },
    /// The walk went past its bound.
    Bound { part: u32 },
    /// An ADT whose head's lifetime count is not known.
    AdtUnknown { part: u32, adt: ItemKey },
    /// An opaque type's captured lifetimes, or a projection's trait and own lifetime
    /// arguments, are not counted by the facts given ([`Arity`] answered `NotKnown`: the
    /// opaque's or the trait's head holds no regions). Before D148 a projection was refused
    /// `OpenProjection` (its trait's text not read, a generic associated type, a self type
    /// that is no bare parameter) and an opaque `Opaque` (its captures not read): the column
    /// now gives those regions, and only a count the facts do not have is refused.
    CountUnknown { part: u32, what: Unknown },
    /// A closure, async block or coroutine type in a head.
    Unnameable { part: u32 },
    /// The head's regions were read but its type-checker head (its inputs and output) was not
    /// filed, so no shape could be read (blaze-ladder front2/borrows.rs files it, rule 19).
    NoHead,
}

/// Why a call of a head that writes lifetimes was not lined up with its instantiated signature
/// (`call_by_generic_signature` related nothing), the detail of
/// `CallLacks::Unaligned` (rule 19). `part`: the operand's index; the destination's is the
/// number of operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Misfit {
    /// The instantiation was not tried at this call.
    NotTried,
    /// The head's shape has `shape` inputs, its lifetime part `sig`, and the call `call`
    /// operands.
    Inputs { shape: u32, sig: u32, call: u32 },
    /// The shape's marks or the lifetime part's regions for `part` are out of order: a
    /// malformed row.
    Malformed { part: u32 },
    /// The lifetime part has another number of regions for `part` than the shape has written
    /// lifetime positions there.
    RegionCount { part: u32 },
    /// A projection in an input (its demand is the impl's to say: impl_call.rs), or two in one
    /// part, or one that holds regions of its own (its trait's lifetime arguments), or an
    /// opaque type in an input. `why`: which (rule 19).
    InputProjection { part: u32, why: InputProjectionWhy },
    /// The destination's type does not have the head's output's nodes where the output holds
    /// a projection ([`Skel`]): it is not that output instantiated and normalized, or it is a
    /// lowering temporary (`wrap`).
    Skeleton { part: u32 },
    /// The output projection's arguments hold lifetimes that are not positions (a trait
    /// object, a closure's captures), or, where the type check normalized it, a type
    /// parameter of the body. `held`: the second (a normalized type holding a parameter of
    /// the body), else the first.
    ProjectionLoose { part: u32, held: bool },
    /// The operand or destination `part` is no exact place (`exact`), or has `have` positions
    /// where the instantiated parameter has `want`.
    Positions { part: u32, want: u32, have: u32, exact: bool },
}

/// Which condition refused a projection or opaque type in a call's input
/// ([`Misfit::InputProjection`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputProjectionWhy {
    /// An opaque type.
    Opaque,
    /// The projection holds regions of its own (its trait's or a GAT's lifetime arguments, or
    /// lifetimes in its arguments): `regions` of them.
    OwnRegions { regions: u32 },
    /// Two or more projections in one part.
    Several,
    /// The type check's selection rows for the call are not one per projection, or this one
    /// was not a global impl.
    NotSelected,
    /// An argument of the projection holds positions, or a type the facts do not know.
    ArgumentHolds,
    /// The normalized input has a region no position denotes (a binder), or holds a type
    /// parameter of the body.
    Unplaced,
}

/// A table read's error at `part`, whatever the table's error type: [`ShapeRefusal::Unknown`].
fn unread<E>(part: u32) -> impl FnOnce(E) -> ShapeRefusal {
    move |_| ShapeRefusal::Unknown { part }
}

/// The most nodes one walk visits: a type past it is refused.
const MOST: u32 = 4096;

/// The regions written under the argument list `args` of a projection, an opaque type or a
/// trait object (their slots of the head's column, counted by the one counter through
/// `arity`), with every head parameter they name pushed to `joins`. `steps` is the walk's
/// shared budget ([`MOST`]).
fn under<A: Allocator + Copy>(
    tys: PTys<'_>,
    args: List,
    arity: &dyn Arity,
    joins: &mut Vec<u32, A>,
    stack: &mut Vec<PTy, A>,
    steps: &mut u32,
    part: u32,
) -> Result<u32, ShapeRefusal> {
    stack.clear();
    stack.extend_from_slice(tys.list(args).map_err(unread(part))?);
    let mut n = 0u32;
    while let Some(x) = stack.pop() {
        *steps += 1;
        if *steps > MOST {
            return Err(ShapeRefusal::Bound { part });
        }
        let node = tys.node(x).map_err(unread(part))?;
        n = n.checked_add(own_slots(x, node, arity, part)?).ok_or(ShapeRefusal::Bound { part })?;
        match node {
            PNode::Param(i) => joins.push(i),
            PNode::Tuple(l)
            | PNode::Record(_, l)
            | PNode::Union(l)
            | PNode::Adt(_, l)
            | PNode::FnDef(_, l)
            | PNode::FnPtr(l, _)
            | PNode::Opaque(_, l)
            | PNode::Alias { args: l, .. }
            | PNode::Dynamic(l)
            | PNode::ExTrait(_, l) => stack.extend_from_slice(tys.list(l).map_err(unread(part))?),
            PNode::ExProj { args: l, term, .. } => {
                stack.extend_from_slice(tys.list(l).map_err(unread(part))?);
                stack.push(term);
            }
            PNode::Ref(_, c) | PNode::Ptr(_, c) | PNode::Slice(c) | PNode::Array(c, _) | PNode::Pat(c, _) => stack.push(c),
            PNode::Closure { .. } | PNode::Future(..) | PNode::Coroutine { .. } | PNode::Infer => {
                return Err(ShapeRefusal::Unnameable { part });
            }
            _ => {}
        }
    }
    Ok(n)
}

/// `region_arity` of one node, its `NotKnown` named as the shape's refusal.
fn own_slots(t: PTy, node: PNode, arity: &dyn Arity, part: u32) -> Result<u32, ShapeRefusal> {
    region_arity(t, node, arity).map_err(|n: NotKnown| match n.what {
        Unknown::AdtLifetimes(adt) => ShapeRefusal::AdtUnknown { part, adt },
        what => ShapeRefusal::CountUnknown { part, what },
    })
}

/// Sorts and dedups `joins[lo..]`; its new end.
fn dedup_from<A: Allocator>(joins: &mut Vec<u32, A>, lo: usize) -> u32 {
    joins[lo..].sort_unstable();
    let mut kept = lo;
    for j in lo..joins.len() {
        if j == lo || joins[j] != joins[kept - 1] {
            joins[kept] = joins[j];
            kept += 1;
        }
    }
    joins.truncate(kept);
    kept as u32
}

/// Reads the generic shape of a head whose erased inputs and output are `inputs` and `output`
/// in `tys`, counting each node's own region slots with the one counter (`region_arity`,
/// through `arity`: the same facts the head's region column was laid by, D148), so its marks
/// consume the column slot for slot. Refused: a closure or coroutine node, a count the facts
/// do not know ([`ShapeRefusal::AdtUnknown`], [`ShapeRefusal::CountUnknown`]). The output's
/// nodes go to `out.skel` when it holds a projection or an opaque type.
pub fn read_shape<A: Allocator + Copy>(
    tys: PTys<'_>,
    inputs: &[PTy],
    output: PTy,
    arity: &dyn Arity,
    out: &mut ShapeBuf<A>,
    alloc: A,
) -> Result<(), ShapeRefusal> {
    out.marks.clear();
    out.ends.clear();
    out.joins.clear();
    out.skel.clear();
    let mut projections = false;
    // The work list of [`under`], whose order does not matter (a count and a set).
    let mut scratch: Vec<PTy, A> = Vec::new_in(alloc);
    // A work list in the lowering's order: popped last first, so children go in reversed.
    let mut stack: Vec<PTy, A> = Vec::new_in(alloc);
    for (j, &top) in inputs.iter().chain(core::iter::once(&output)).enumerate() {
        let part = j as u32;
        let output_part = j == inputs.len();
        stack.clear();
        stack.push(top);
        let mut steps = 0u32;
        while let Some(t) = stack.pop() {
            steps += 1;
            if steps > MOST {
                return Err(ShapeRefusal::Bound { part });
            }
            let node = tys.node(t).map_err(unread(part))?;
            if output_part {
                out.skel.push(match node {
                    PNode::Ref(..) => Skel::Ref,
                    PNode::Ptr(..) | PNode::Slice(_) | PNode::Pat(..) | PNode::Array(..) => Skel::Under,
                    PNode::Tuple(l) => Skel::Tuple(u32::try_from(tys.list(l).map_err(unread(part))?.len()).map_err(|_| ShapeRefusal::Bound { part })?),
                    PNode::Record(s, l) => Skel::Record(s, u32::try_from(tys.list(l).map_err(unread(part))?.len()).map_err(|_| ShapeRefusal::Bound { part })?),
                    PNode::Union(l) => Skel::Union(u32::try_from(tys.list(l).map_err(unread(part))?.len()).map_err(|_| ShapeRefusal::Bound { part })?),
                    PNode::FnPtr(l, _) => Skel::FnPtr(tys.list(l).map_err(unread(part))?.len() as u32),
                    PNode::Adt(k, _) => Skel::Adt(k),
                    PNode::Alias { .. } | PNode::Opaque(..) => Skel::Proj,
                    _ => Skel::Skip,
                });
            }
            match node {
                PNode::Ref(_, i) => {
                    out.marks.push(Mark::Own);
                    stack.push(i);
                }
                PNode::Ptr(_, i) | PNode::Slice(i) | PNode::Pat(i, _) | PNode::Array(i, _) => stack.push(i),
                // A fn pointer's positions are its inputs' then its output's (lib.rs `npos`), each
                // the next region of the lifetime part (sig.rs reads a bound one as `Bound`).
                PNode::Tuple(l) | PNode::Record(_, l) | PNode::Union(l) | PNode::FnPtr(l, _) => {
                    for &x in tys.list(l).map_err(unread(part))?.iter().rev() {
                        stack.push(x);
                    }
                }
                PNode::Adt(_, l) => {
                    for _ in 0..own_slots(t, node, arity, part)? {
                        out.marks.push(Mark::Own);
                    }
                    for &x in tys.list(l).map_err(unread(part))?.iter().rev() {
                        stack.push(x);
                    }
                }
                // The object bound, then what its bounds' arguments write (the column's slots
                // of the node's children: `region_arity` counts `dyn` one, its children theirs).
                PNode::Dynamic(l) => {
                    let lo = out.joins.len() as u32;
                    let written = under(tys, l, arity, &mut out.joins, &mut scratch, &mut steps, part)?;
                    let hi = dedup_from(&mut out.joins, lo as usize);
                    let regions = written.checked_add(1).ok_or(ShapeRefusal::Bound { part })?;
                    out.marks.push(Mark::Object { lo, hi, regions });
                }
                PNode::Param(i) => out.marks.push(Mark::Param(i)),
                PNode::Alias { args, .. } | PNode::Opaque(_, args) => {
                    projections |= output_part;
                    let own = own_slots(t, node, arity, part)?;
                    let lo = out.joins.len() as u32;
                    let written = under(tys, args, arity, &mut out.joins, &mut scratch, &mut steps, part)?;
                    let hi = dedup_from(&mut out.joins, lo as usize);
                    let regions = own.checked_add(written).ok_or(ShapeRefusal::Bound { part })?;
                    let opaque = match node {
                        PNode::Opaque(k, _) => Some(k),
                        _ => None,
                    };
                    out.marks.push(Mark::Proj { lo, hi, regions, opaque });
                }
                PNode::Closure { .. } | PNode::Future(..) | PNode::Coroutine { .. } => return Err(ShapeRefusal::Unnameable { part }),
                _ => {}
            }
        }
        if j < inputs.len() {
            out.ends.push(out.marks.len() as u32);
        }
    }
    if !projections {
        out.skel.clear();
    }
    Ok(())
}

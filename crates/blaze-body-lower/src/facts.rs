//! Shared facts surface for the one lowering (D119 shared rehome): the `Facts` query trait,
//! its supporting answer types, and the type-walk facts over them. Re-exported by
//! `blaze-flow-lower` until that crate's final deletion.

use blaze_borrow::{FieldRegion, HeadNeed, SelfShape, Variance};
use blaze_own::Vec;
use blaze_query::fact_or_none;
use blaze_typeck::region_facts::{RegionFacts, RegionsUnread, UnreadWhy};
use blaze_typeck::regions::Region;
use blaze_typeck::{Checked, ItemKey, List, Mutbl, Name, PNode, PTy, PTys};
use crate::MOST_POSITIONS;
use crate::Facts;
use core::alloc::Allocator;

use crate::shape::{CallBounds, Shape};
use crate::sig::life::{BodyOut, CallValue, NoRegions, SigLife};
use crate::ties::Ties;

/// What the lowering needs to know about an ADT (flow.md section 7, question (e)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdtFacts {
    /// A `Copy` impl exists; the type is `Copy` when its type arguments are (the derive's rule).
    pub copy: bool,
    /// The type implements `Drop` (its fields cannot be moved out).
    pub drop_impl: bool,
    /// Dropping it may run code (a `Drop` impl, or a field that does).
    pub needs_drop: bool,
    /// How many lifetime parameters its head declares: one origin position each, in declared
    /// order, each invariant (blaze-ladder front2 lifetimes.rs `Grain::PerParam`).
    pub lifetimes: u32,
    pub union: bool,
    pub is_enum: bool,
    pub is_box: bool,
}

/// How a field's declared type begins, for a pattern that peels references under the field
/// ([`Facts::field_lead`]). The Reference, "Binding modes": a non-reference pattern (a struct,
/// tuple struct, tuple or slice pattern) met by a reference derefs it and makes the default
/// binding mode `ref` (`ref mut` for a `&mut` met under a move mode). The type the subpattern
/// meets is the field's declared type at the ADT's type arguments, which the type checker's
/// record does not hold (it records the subpattern's type AFTER its peels, rules/pat.rs
/// `step_pat`, not `pat_adjustments`): this is what lets the lowering rebuild it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FieldLead {
    /// Declared as the ADT's type parameter `i` (`Some(T)`'s field): the field's type is the
    /// `i`th type argument, whatever references it holds.
    Param(u32),
    /// Declared `&'a T` or `&'a mut T` (`mutbl`), whose referent is the ADT's type parameter
    /// `param` (`Some`), or a type whose head is no reference, type parameter, projection,
    /// opaque type or trait object (`None`: after this one peel the subpattern meets its own
    /// type).
    Ref { mutbl: Mutbl, param: Option<u32> },
    /// Declared as a type whose head is no reference, type parameter, projection, opaque type
    /// or trait object (an ADT, a tuple, a scalar, an array): nothing to peel there.
    Plain,
    /// Any other declared type (a projection or an opaque type that may normalize to a
    /// reference, two references over a non-parameter): its peels are not read.
    Unread,
}

/// The enclosing trait impl of the body owner, when the body is a method of a trait impl
/// whose `Self` type has a matchable outer constructor (`Adt`, `Ref`, or `Tuple`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerTraitImpl {
    pub imp: ItemKey,
    pub trait_: ItemKey,
    pub generics: u32,
    pub self_shape: SelfShape,
    /// `true` when `imp` is the body owner's own enclosing impl (whose lifetime and type parameter
    /// indices `0..` coincide with the body's leading parameters); `false` for a supertrait impl.
    pub is_enclosing: bool,
}

/// Metadata for a trait fn's RPITIT opaque (`-> impl Trait` or `async fn` in a trait, RFC 3425):
/// maps the opaque back to its trait, synthetic associated type name, trait fn, method name,
/// trait generic count (including `Self`), and optional default `Twin` opaque key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RpititOpaque {
    pub trait_: ItemKey,
    pub name: Name,
    pub trait_fn: ItemKey,
    pub fn_name: Name,
    pub trait_types: u32,
    pub default_twin: Option<ItemKey>,
}

/// What the lowering needs to know about a callee's signature (flow.md section 7, heads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalleeFacts {
    /// The signature writes a lifetime (`'a`, `'static`): its relations need the heads' lifetime
    /// part, not built; such a call is refused.
    pub writes_lifetimes: bool,
    /// The first input is `&self` or `&mut self`: elided outputs take its lifetime.
    pub self_ref: bool,
    /// A C-variadic foreign fn (`extern "C" fn(..., ...)`): calls may pass extra trailing
    /// arguments beyond the declared formal inputs (each carrying no lifetime slots).
    pub c_variadic: bool,
}

/// The facts the type checker's record does not hold (flow.md section 7: the named questions).
///
/// NO DEFAULT ANSWER (rules 54, 73): every method that states a fact is required, so an
/// implementor, and above all a wrapper (front2 borrows_nested.rs `NestedFacts`, task.rs
/// `KeepFacts`), writes each answer: a wrapper forwards what it wraps, and a fixture writes
/// its "not known" answer (`None`, `false`, `&[]`, `&NoRegions`). A forgotten method does not
/// compile. Three times a wrapper silently took a default here (`implied_bounds`,
/// `constant_initializer`, then `trait_lifetimes` and `alias_lifetimes`: census wave-1119's
/// 30,061 `Count` and 9,512 `HeadUnread`). Only [`Facts::sig`] is provided: it is DERIVED
/// from [`Facts::regions`], not a fact of its own.



/// One extra outlives obligation required by an instantiated ADT's `Copy` impl beyond what the
/// ADT's own well-formedness guarantees (e.g. `impl<'a, T: 'a> Copy for OutlivesToken<'a, T>` or
/// `impl<'a, T: Marker<'a>> Copy for Marked<'a, T>`).
/// A lifetime index of `u32::MAX` denotes `'static`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyOutlives {
    /// ADT lifetime slot `long` must outlive ADT lifetime slot `short`.
    Region { long: u32, short: u32 },
    /// ADT lifetime slot `long` inside a `fn(...)` pointer must outlive ADT lifetime slot `short`
    /// unless `long` is a higher-ranked late-bound `fn`-pointer origin (`is_fn_ptr_late_origin`).
    FnPtrRegion { long: u32, short: u32 },
    /// Every origin and type parameter inside ADT type argument `arg` must outlive ADT lifetime
    /// slot `region`.
    Arg { arg: u32, region: u32 },
    /// ADT lifetime slot `slot` must equal the enclosing owner's region `owner_region` (`u32::MAX`
    /// for `'static`, else `Region::Param(owner_region)`).
    SlotEqOwner { slot: u32, owner_region: u32 },
    /// Enclosing owner type parameter `param` must outlive ADT lifetime slot `region` (`u32::MAX`
    /// for `'static`).
    Param { param: u32, region: u32 },
}

/// Instantiated `Copy` answer for [`Facts::inst_is_copy`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstCopy<'a> {
    /// Proved `Copy` unconditionally for this instantiation.
    Yes,
    /// Proved not `Copy` for this instantiation.
    No,
    /// All non-outlives clauses hold; `Copy` holds iff every obligation holds on the place's live
    /// origins and the body's known outlives bounds.
    IfOutlives(&'a [CopyOutlives]),
    /// Conditional `Copy` evaluation hit an incomplete fact or solver bound; lowering refuses the
    /// body with [`Form::Bound`] rather than falling back to derive-style argument checking.
    Unknown,
}


/// Which drop fact of an ADT ([`Form::DropFactUnread`], [`Form::DropFactUnaligned`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DropFact {
    /// [`Facts::drop_args`].
    Args,
    /// [`Facts::drop_strict`].
    Strict,
    /// [`Facts::drop_lifetimes`].
    Lifetimes,
    /// [`Facts::inst_needs_drop`] of a type of the ADT.
    Instance,
}

/// One end of a [`Requirement`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Need {
    /// Position `j` of the closure value ([`External::Capture`]).
    Capture(u32),
    Static,
    /// Signature position `k` of the closure value, after its captures' ([`External::SigOwner`]).
    Sig(u32),
    /// Universal lifetime parameter `Region::Param(i)` of the enclosing fn ([`External::OwnerParam`]).
    OwnerParam(u32),
    /// Type parameter outlives placeholder `ρ_P` of the enclosing fn ([`External::Param`]).
    Param(u32),
    /// Canonical higher-ranked `dyn for<..>` placeholder `ordinal` ([`External::DynPlaceholder`]).
    DynPlaceholder(u32),
}

impl Need {
    /// Whether this end is a signature position ([`Need::Sig`]): a requirement on one holds
    /// only where every call binds it to the value's region (closure.rs `sig_bound_here`).
    pub fn is_sig(self) -> bool {
        matches!(self, Need::Sig(_))
    }
}

/// A closure requirement (the NLL RFC, "Closures": "the closure's creator ... must prove" the
/// relations among the closure's external regions that the closure body needs and its own
/// signature does not give): `from` outlives `into`, both regions of the closure VALUE's type
/// (or `'static`), proven where the closure is made. The owner's lowering emits it as
/// `subset(from, into)` at the closure expression ([`crate::Facts::closure_requirements`]): a
/// requirement the owner cannot prove is the owner's finding, at the closure's range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Requirement {
    pub from: Need,
    pub into: Need,
}


/// Inline work stack for type walks (`npos_positions`, `positions_all_opaque`, `is_copy`,
/// `needs_drop`): zero heap allocation up to depth 16, spilling to an explicit-allocator `Vec`
/// only past 16.
pub struct TyStack<A: Allocator> {
    inline: [PTy; 16],
    len: usize,
    spill: Vec<PTy, A>,
}

impl<A: Allocator> TyStack<A> {
    #[inline]
    pub fn new(root: PTy, alloc: A) -> Self {
        let mut inline = [PTy(0); 16];
        inline[0] = root;
        Self { inline, len: 1, spill: Vec::new_in(alloc) }
    }

    #[inline]
    pub fn push(&mut self, t: PTy) {
        if self.spill.is_empty() && self.len < self.inline.len() {
            self.inline[self.len] = t;
            self.len += 1;
        } else {
            self.spill.push(t);
        }
    }

    #[inline]
    pub fn extend_from_slice(&mut self, slice: &[PTy]) {
        if self.spill.is_empty() && self.len + slice.len() <= self.inline.len() {
            self.inline[self.len..self.len + slice.len()].copy_from_slice(slice);
            self.len += slice.len();
        } else {
            self.spill.extend_from_slice(slice);
        }
    }

    #[inline]
    pub fn pop(&mut self) -> Option<PTy> {
        if let Some(t) = self.spill.pop() {
            return Some(t);
        }
        if self.len > 0 {
            self.len -= 1;
            return Some(self.inline[self.len]);
        }
        None
    }
}

/// Builds a dense O(1) first-match index table (`u32::MAX` sentinel) from a column of row ids.
pub fn index_rows<T: Copy, A: Allocator>(col: &[T], len: usize, ix: impl Fn(T) -> usize, alloc: A) -> Vec<u32, A> {
    if col.is_empty() {
        return Vec::new_in(alloc);
    }
    let mut table = Vec::from_elem_in(u32::MAX, len, alloc);
    for (i, &k) in col.iter().enumerate() {
        if let Some(slot) = table.get_mut(ix(k))
            && *slot == u32::MAX
        {
            *slot = i as u32;
        }
    }
    table
}

/// Why a type walk in [`pty_is_copy`] stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyWalkError {
    /// A type id, list id, or closure capture record was out of range.
    Malformed,
    /// An ADT's [`AdtFacts`] were missing from [`Facts::adt`].
    UnknownAdt,
    /// The type walk passed `MOST_POSITIONS`.
    Bound,
    /// [`Facts::copy_args`] returned a mask whose length did not match the ADT's type arguments.
    CopyArgsUnaligned { adt: ItemKey },
}

/// How [`pty_is_copy`] checks an ADT's generic arguments once [`AdtFacts::copy`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdtCopyArgs {
    /// Require every type argument of the ADT to be `Copy`.
    All,
    /// Consult [`Facts::copy_args`] to check only the arguments bounded by the ADT's `Copy` impl.
    Facts,
}

/// How [`pty_is_copy`] treats `PNode::Closure` nodes.
#[derive(Clone, Copy)]
pub enum ClosureCopy<'a, 'c> {
    /// Closures are not `Copy` (body lowering).
    Never,
    /// A closure of `owner` is `Copy` if it captures nothing by mutable reference and every
    /// by-value capture's type is `Copy`, using the precomputed CSR index over `ck.captures`
    /// (flow lowering).
    ByValueCaptures {
        owner: ItemKey,
        ck: &'a Checked<'c>,
        cap_offsets: &'a [u32],
        cap_rows: &'a [u32],
    },
}

/// Memo table, facts, and allocator for [`pty_is_copy`].
pub struct CopyWalk<'a, 'c, F: Facts, A: Allocator + Copy> {
    pub facts: &'a F,
    pub copy_memo: &'a [core::cell::Cell<u8>],
    pub adt_args: AdtCopyArgs,
    pub closures: ClosureCopy<'a, 'c>,
    pub alloc: A,
}

/// Whether a value of `root` is `Copy`, memoized in `walk.copy_memo`
/// (`0` = unknown, `1` = false, `2` = true).
pub fn pty_is_copy<'a, 'c, F: Facts, A: Allocator + Copy, E>(
    walk: CopyWalk<'a, 'c, F, A>,
    root: PTy,
    node: impl Fn(PTy) -> Option<PNode>,
    list: impl Fn(List) -> Option<&'a [PTy]>,
    on_err: impl Fn(CopyWalkError) -> E,
) -> Result<bool, E> {
    let root_ix = root.0 as usize;
    if let Some(cell) = walk.copy_memo.get(root_ix) {
        let v = cell.get();
        if v != 0 {
            return Ok(v == 2);
        }
    }
    let quick = match node(root).ok_or_else(|| on_err(CopyWalkError::Malformed))? {
        PNode::Bool
        | PNode::Char
        | PNode::Int(_)
        | PNode::Uint(_)
        | PNode::Float(_)
        | PNode::Never
        | PNode::Ptr(..)
        | PNode::FnDef(..)
        | PNode::FnPtr(..)
        | PNode::ConstValue { .. }
        | PNode::ConstParam(_)
        | PNode::Ref(Mutbl::Not, _) => Some(true),
        PNode::Ref(Mutbl::Mut, _) | PNode::OutRef(_) => Some(false),
        PNode::Param(i) => Some(fact_or_none(walk.facts.param_copy(i)).is_some()),
        PNode::Alias { .. } | PNode::Opaque(..) => Some(fact_or_none(walk.facts.alias_copy(root)).is_some()),
        PNode::Tuple(l) | PNode::Record(_, l) | PNode::Union(l) if l.len == 0 => Some(true),
        PNode::Tuple(_) | PNode::Record(..) | PNode::Union(_) | PNode::Array(..) | PNode::Pat(..) | PNode::Adt(..) => None,
        PNode::Closure { owner, .. } => match walk.closures {
            ClosureCopy::ByValueCaptures { owner: body_owner, .. } if owner == body_owner => None,
            _ => Some(false),
        },
        _ => Some(false),
    };
    if let Some(ans) = quick {
        if let Some(cell) = walk.copy_memo.get(root_ix) {
            cell.set(if ans { 2 } else { 1 });
        }
        return Ok(ans);
    }
    let set_false = || -> Result<bool, E> {
        if let Some(rc) = walk.copy_memo.get(root_ix) {
            rc.set(1);
        }
        Ok(false)
    };
    let mut stack = TyStack::new(root, walk.alloc);
    let mut steps = 0u32;
    while let Some(t) = stack.pop() {
        steps += 1;
        if steps > MOST_POSITIONS {
            return Err(on_err(CopyWalkError::Bound));
        }
        if let Some(cell) = walk.copy_memo.get(t.0 as usize) {
            let v = cell.get();
            if v == 1 {
                return set_false();
            }
            if v == 2 {
                continue;
            }
        }
        match node(t).ok_or_else(|| on_err(CopyWalkError::Malformed))? {
            PNode::Bool
            | PNode::Char
            | PNode::Int(_)
            | PNode::Uint(_)
            | PNode::Float(_)
            | PNode::Never
            | PNode::Ptr(..)
            | PNode::FnDef(..)
            | PNode::FnPtr(..)
            | PNode::ConstValue { .. }
            | PNode::ConstParam(_)
            | PNode::Ref(Mutbl::Not, _) => {}
            PNode::Ref(Mutbl::Mut, _) | PNode::OutRef(_) => return set_false(),
            PNode::Tuple(l) | PNode::Record(_, l) | PNode::Union(l) => {
                let s = list(l).ok_or_else(|| on_err(CopyWalkError::Malformed))?;
                stack.extend_from_slice(s);
            }
            PNode::Array(i, _) | PNode::Pat(i, _) => stack.push(i),
            PNode::Adt(k, l) => {
                let f = fact_or_none(walk.facts.adt(k)).ok_or_else(|| on_err(CopyWalkError::UnknownAdt))?;
                if !f.copy {
                    return set_false();
                }
                // The type is `Copy` when the arguments its `Copy` impl bounds are (the
                // Reference, "Copy": an impl's bounds decide; `impl<T: ?Sized> Copy for
                // NonNull<T>` bounds none, so `NonNull<Header>` is `Copy` and
                // `(head.release)(job.0)` after `job.0.as_ref()` reads a copy, task/threads.rs
                // `run_lent`). Unread: every argument, the derive's rule.
                let args = list(l).ok_or_else(|| on_err(CopyWalkError::Malformed))?;
                match walk.adt_args {
                    AdtCopyArgs::All => stack.extend_from_slice(args),
                    AdtCopyArgs::Facts => match fact_or_none(walk.facts.copy_args(k)) {
                        None => match fact_or_none(walk.facts.inst_is_copy(t)) {
                            Some(InstCopy::Yes) => {}
                            Some(InstCopy::No | InstCopy::IfOutlives(_)) => return set_false(),
                            Some(InstCopy::Unknown) => return Err(on_err(CopyWalkError::Bound)),
                            None => stack.extend_from_slice(args),
                        },
                        Some(need) if need.len() == args.len() => {
                            for (&a, &req) in args.iter().zip(need.iter()) {
                                if req {
                                    stack.push(a);
                                }
                            }
                        }
                        Some(_) => return Err(on_err(CopyWalkError::CopyArgsUnaligned { adt: k })),
                    },
                }
            }
            PNode::Param(i) => {
                if !fact_or_none(walk.facts.param_copy(i)).is_some() {
                    return set_false();
                }
            }
            PNode::Alias { .. } | PNode::Opaque(..) => {
                if !fact_or_none(walk.facts.alias_copy(t)).is_some() {
                    return set_false();
                }
            }
            // A closure of this body (the Reference, "Closure types", "Other traits": a
            // closure is `Copy` when it captures nothing by mutable reference and every value
            // it captures by value is `Copy`). A shared capture is a `&T`, `Copy`. tempo
            // prover connection.rs:123 `let invalid = |..| ..; a.ok_or_else(invalid)?;
            // b.map_err(invalid)?`: the second use read a moved closure (E0382).
            PNode::Closure { owner, ordinal, .. } => match walk.closures {
                ClosureCopy::ByValueCaptures { owner: body_owner, ck, cap_offsets, cap_rows } if owner == body_owner => {
                    let Some(&ce) = ck.closures.column::<0>().get(ordinal as usize) else {
                        return Err(on_err(CopyWalkError::Malformed));
                    };
                    let _ = (cap_offsets, cap_rows);
                    for f in ck.env_fields_by::<blaze_typeck::Places>(ce) {
                        match f.how {
                            blaze_typeck::CaptureKind::ByRef => {}
                            blaze_typeck::CaptureKind::ByMutRef => return set_false(),
                            blaze_typeck::CaptureKind::ByValue => match f.place_ty(ck) {
                                Some(ct) => stack.push(ct),
                                None => return Err(on_err(CopyWalkError::Malformed)),
                            },
                        }
                    }
                }
                _ => return set_false(),
            },
            _ => return set_false(),
        }
    }
    if let Some(rc) = walk.copy_memo.get(root_ix) {
        rc.set(2);
    }
    Ok(true)
}

/// Why a type walk in [`pty_needs_drop`] stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropWalkError {
    /// A type id, list id, or closure capture record was out of range.
    Malformed,
    /// An ADT's [`AdtFacts`] were missing from [`Facts::adt`].
    UnknownAdt,
    /// The type walk passed `MOST_POSITIONS`.
    Bound,
}

/// How [`pty_needs_drop`] treats `PNode::Closure` nodes.
#[derive(Clone, Copy)]
pub enum ClosureDrop<'a, 'c> {
    /// Closures do not need drop (flow lowering).
    Ignore,
    /// A closure of `owner` needs drop if any of its by-value captures in `ck` does; a
    /// closure of another body conservatively needs drop (body lowering).
    ByValueCaptures { owner: ItemKey, ck: &'a Checked<'c> },
}

/// Memo tables, facts, and allocator for [`pty_needs_drop`].
pub struct DropWalk<'a, 'c, F: Facts, A: Allocator + Copy> {
    pub facts: &'a F,
    pub copy_memo: &'a [core::cell::Cell<u8>],
    pub drop_memo: &'a [core::cell::Cell<u8>],
    pub closures: ClosureDrop<'a, 'c>,
    pub alloc: A,
}

/// Whether dropping a value of `root` may run code, memoized in `walk.drop_memo`
/// (`0` = unknown, `1` = false, `2` = true). A drop fact not answered
/// ([`Facts::drop_args`], [`Facts::inst_needs_drop`]) is taken as "drops", unnoted: this is
/// drop elaboration's question (blaze-body-lower), where a drop of a value that needs none runs
/// empty glue and changes no program's behaviour. The borrow lowering, where "drops" reads
/// regions, asks [`pty_needs_drop_noting`].
pub fn pty_needs_drop<'a, 'c, F: Facts, A: Allocator + Copy, E>(
    walk: DropWalk<'a, 'c, F, A>,
    root: PTy,
    is_copy: impl FnOnce() -> Result<bool, E>,
    node: impl Fn(PTy) -> Option<PNode>,
    list: impl Fn(List) -> Option<&'a [PTy]>,
    on_err: impl Fn(DropWalkError) -> E,
) -> Result<bool, E> {
    pty_needs_drop_noting(walk, root, is_copy, node, list, on_err, |_, _| {})
}

/// [`pty_needs_drop`], calling `unread(adt, fact)` each time an unanswered drop fact of `adt`
/// is taken as "drops" (the stricter reading), so the caller can note it. A [`Facts::drop_args`]
/// row of another length than the ADT's arguments is [`DropWalkError::Malformed`].
pub fn pty_needs_drop_noting<'a, 'c, F: Facts, A: Allocator + Copy, E>(
    walk: DropWalk<'a, 'c, F, A>,
    root: PTy,
    is_copy: impl FnOnce() -> Result<bool, E>,
    node: impl Fn(PTy) -> Option<PNode>,
    list: impl Fn(List) -> Option<&'a [PTy]>,
    on_err: impl Fn(DropWalkError) -> E,
    unread: impl Fn(ItemKey, DropFact),
) -> Result<bool, E> {
    let root_ix = root.0 as usize;
    if let Some(cell) = walk.drop_memo.get(root_ix) {
        let v = cell.get();
        if v != 0 {
            return Ok(v == 2);
        }
    }
    if is_copy()? {
        if let Some(cell) = walk.drop_memo.get(root_ix) {
            cell.set(1);
        }
        return Ok(false);
    }
    let quick = match node(root).ok_or_else(|| on_err(DropWalkError::Malformed))? {
        PNode::Tuple(l) | PNode::Record(_, l) | PNode::Union(l) if l.len == 0 => Some(false),
        PNode::Tuple(_) | PNode::Record(..) | PNode::Union(_) | PNode::Array(..) | PNode::Pat(..) | PNode::Adt(..) => None,
        PNode::Param(_)
        | PNode::Alias { .. }
        | PNode::Opaque(..)
        | PNode::Dynamic(_)
        | PNode::Future(..)
        | PNode::Coroutine { .. } => Some(true),
        PNode::Closure { owner, .. } => match walk.closures {
            ClosureDrop::Ignore => Some(false),
            ClosureDrop::ByValueCaptures { owner: body_owner, .. } => {
                if owner != body_owner {
                    Some(true)
                } else {
                    None
                }
            }
        },
        _ => Some(false),
    };
    if let Some(ans) = quick {
        if let Some(cell) = walk.drop_memo.get(root_ix) {
            cell.set(if ans { 2 } else { 1 });
        }
        return Ok(ans);
    }
    let mut stack = TyStack::new(root, walk.alloc);
    let mut steps = 0u32;
    while let Some(t) = stack.pop() {
        steps += 1;
        if steps > MOST_POSITIONS {
            return Err(on_err(DropWalkError::Bound));
        }
        let t_ix = t.0 as usize;
        if let Some(cell) = walk.drop_memo.get(t_ix) {
            let v = cell.get();
            if v == 2 {
                if let Some(rc) = walk.drop_memo.get(root_ix) {
                    rc.set(2);
                }
                return Ok(true);
            }
            if v == 1
                && walk.copy_memo.get(t_ix).is_some_and(|c| c.get() == 1)
            {
                continue;
            }
        }
        match node(t).ok_or_else(|| on_err(DropWalkError::Malformed))? {
            PNode::Tuple(l) | PNode::Record(_, l) | PNode::Union(l) => {
                let s = list(l).ok_or_else(|| on_err(DropWalkError::Malformed))?;
                stack.extend_from_slice(s);
            }
            PNode::Array(i, _) | PNode::Pat(i, _) => stack.push(i),
            PNode::Adt(k, l) => {
                let f = fact_or_none(walk.facts.adt(k)).ok_or_else(|| on_err(DropWalkError::UnknownAdt))?;
                if f.needs_drop {
                    if !f.drop_impl {
                        match fact_or_none(walk.facts.inst_needs_drop(t)) {
                            Some(false) => continue,
                            Some(true) => {}
                            None => unread(k, DropFact::Instance),
                        }
                    }
                    if let Some(rc) = walk.drop_memo.get(root_ix) {
                        rc.set(2);
                    }
                    return Ok(true);
                }
                if f.union && !f.drop_impl {
                    continue;
                }
                let s = list(l).ok_or_else(|| on_err(DropWalkError::Malformed))?;
                match fact_or_none(walk.facts.drop_args(k)) {
                    Some(need) if need.len() == s.len() => {
                        for (&a, &drops) in s.iter().zip(need.iter()) {
                            if drops {
                                stack.push(a);
                            }
                        }
                    }
                    Some(_) => return Err(on_err(DropWalkError::Malformed)),
                    None => {
                        if !s.is_empty() {
                            unread(k, DropFact::Args);
                        }
                        stack.extend_from_slice(s);
                    }
                }
            }
            // A future holds its captures and its saved values: dropping it may run code.
            PNode::Param(_)
            | PNode::Alias { .. }
            | PNode::Opaque(..)
            | PNode::Dynamic(_)
            | PNode::Future(..)
            | PNode::Coroutine { .. } => {
                if let Some(rc) = walk.drop_memo.get(root_ix) {
                    rc.set(2);
                }
                return Ok(true);
            }
            // A closure of this body holds its by-value captures; one of another body is
            // not known here, and its `Drop` row stays for elaboration to judge.
            PNode::Closure { owner, ordinal, .. } => {
                if let ClosureDrop::ByValueCaptures { owner: body_owner, ck } = walk.closures {
                    if owner != body_owner {
                        if let Some(rc) = walk.drop_memo.get(root_ix) {
                            rc.set(2);
                        }
                        return Ok(true);
                    }
                    let Some(&c) = ck.closures.column::<0>().get(ordinal as usize) else {
                        return Err(on_err(DropWalkError::Malformed));
                    };
                    // Its by-value environment fields (blaze-typeck env_fields.rs): a whole
                    // binding's type, or a captured place's (`x.a` by value holds `x.a` only).
                    for f in ck.env_fields_by::<blaze_typeck::Places>(c) {
                        if f.how == blaze_typeck::CaptureKind::ByValue {
                            match f.place_ty(ck) {
                                Some(ct) => stack.push(ct),
                                None => return Err(on_err(DropWalkError::Malformed)),
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(rc) = walk.drop_memo.get(root_ix) {
        rc.set(1);
    }
    Ok(false)
}

/// One element of an exact interior (rehomed from blaze-flow-lower coroutine.rs): a type of the
/// block's record (`Checked::types`), behind a reference `&m` when `wrap` is `Some(m)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InteriorPart {
    pub ty: PTy,
    pub wrap: Option<Mutbl>,
}

/// Where the linearity check met an ADT it asked about (rehomed from blaze-flow-lower linear.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetAt {
    /// At an expression, a pattern or a statement: its item-relative range.
    Range { lo: u32, hi: u32 },
    /// Laying out the place rows of local `local` (before any statement is walked).
    Row { local: u32 },
}

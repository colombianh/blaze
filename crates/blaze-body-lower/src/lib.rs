//! The one lowering (docs/plan/design/backend-next.md, "One lowering", D119): a checked body
//! (`BodyView` and its `Checked` record) to a [`blaze_body::Body`].
//!
//! - Generic: every type is the checker's [`PTy`], never substituted.
//! - Complete: where blaze-flow-lower abstracts a value away, the body holds the row
//!   blaze-build's walk writes (a constant, an operand, a callee, an aggregate, a cast).
//! - Unwind from the start: every call, drop and assert names its unwind edge, and the unwind
//!   path is cleanup blocks of plain `Drop` rows ending in `resume` ([`scope`]).
//! - Drops are un-elaborated: a `Drop` row means "drop if initialized"; drop elaboration is a
//!   later pass (D119 P4).
//!
//! The Reference decides evaluation order, temporaries and drop order; each module quotes the
//! rule it follows. A construct not lowered yet is a typed refusal ([`LowerError`]) naming the
//! expression or pattern and the construct: never a panic, never a dropped row.
//!
//! - [`scope`]: the drop schedule, scope exits and the unwind chain.
//! - [`expr`]: values, places, operands, calls and operators.
//! - [`control`]: blocks, statements, `if`, `loop`, `break`, `continue`, `return`.
//! - [`pat`]: patterns: tests (`match`, `if let`) and bindings (`let`, parameters, arms).
//! - [`closure`]: closure values and closure bodies with their captures as places.

#![no_std]
#![forbid(unsafe_code)]
#![feature(allocator_api, register_tool)]
#![register_tool(blaze)]
#![deny(blaze::std_use)]

#[cfg(test)]
extern crate std;

pub mod facts;
mod bundle;
pub mod shape;
pub mod sig;
pub mod ties;
mod closure;
mod control;
mod coroutine;
mod expr;
mod pat;
mod scope;

#[cfg(test)]
mod tests;

use core::alloc::Allocator;
use core::cell::Cell;

use blaze_body::{Block, BlockKind, Body, BodyBuilder, BuildError, FmtTemplateRow, Local, LocalDecl, LocalKind, Loan, NONE, Place, Proj, Span, StmtKind};
use blaze_borrow::{FieldRegion, Variance};
use blaze_typeck::region_facts::{RegionFacts, RegionsUnread, UnreadWhy};
use blaze_typeck::regions::Region;
use crate::facts::{
    AdtCopyArgs, ClosureCopy, ClosureDrop, CopyWalk, CopyWalkError, DropWalk, DropWalkError, index_rows,
    pty_is_copy, pty_needs_drop,
};
use blaze_own::Vec;
use blaze_typeck::env_fields::EnvField;
use blaze_typeck::{
    AdjustKind, BodyView, Checked, Def, Expr, ExprId, IntTy, ItemKey, List, Mutbl, Name, PNode, PTy, PTys, Pat, PatId, Range,
    UintTy,
};

pub use bundle::{BundleKeys, DefaultKeys, UnifiedBundle, lower_bundle};
pub use facts::{
    AdtCopyArgs, AdtFacts, CalleeFacts, ClosureCopy, ClosureDrop, CopyOutlives, CopyWalk, CopyWalkError, DropFact,
    DropWalk, DropWalkError, FieldLead, InstCopy, InteriorPart, MetAt, Need, OwnerTraitImpl, Requirement, RpititOpaque, TyStack,
    index_rows, pty_is_copy, pty_needs_drop, pty_needs_drop_noting,
};
pub use shape::{CallBounds, InputProjectionWhy, Mark, Misfit, OutlivesType, Shape, ShapeBuf, ShapeRefusal, Skel, read_shape};
pub use sig::life::{BodyOut, CallValue, NoRegions, SigLife};
pub use ties::{Tie, TieMiss, Ties};
pub use closure::lower_closure;
pub use coroutine::{AsyncBodyItems, lower_coroutine};

use scope::{Entry, Pending, ScopeMark, Target};

/// Most positions a type walk (`is_copy`, `needs_drop`) visits before it refuses by name.
const MOST_POSITIONS: u32 = 4096;

/// Most nested expressions the lowering descends through before it refuses by name.
const MOST_DEPTH: u32 = 512;

/// What a refusal points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Expr(ExprId),
    Pat(PatId),
    /// The body as a whole (a builder error at the end).
    Body,
}

/// A construct the lowering does not take yet, or a fact it lacks: named, never guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Construct {
    /// The record does not hold what the body names (an id past its table, a missing row).
    Malformed,
    /// A type walk passed [`MOST_POSITIONS`].
    Bound,
    /// Expressions nested past [`MOST_DEPTH`].
    Depth,
    /// An async fn or coroutine body.
    Coroutine,
    AsyncBlock,
    Await,
    InlineAsm,
    FormatArgs,
    OffsetOf,
    /// A literal whose value [`BodyFacts`] did not give.
    NoLiteralValue,
    /// A C string literal.
    CStr,
    /// `isize`/`usize` arithmetic whose bound needs the target's pointer width.
    PointerWidth,
    /// Whether a callee is a trait's method ([`BodyFacts::trait_item`]) is not known.
    CalleeKind,
    /// A call of a value that is no fn item and no fn pointer (a closure, a `dyn Fn`, an `F: Fn`).
    CallThroughFnTrait,
    /// An overloaded deref (`Deref::deref`), written or by an adjustment.
    OverloadedDeref,
    /// An overloaded index (`Index::index`, `IndexMut::index_mut`).
    OverloadedIndex,
    Union,
    LetElse,
    SuperLet,
    /// `let` inside a condition chain, or outside `if`.
    LetChain,
    OrPattern,
    SlicePattern,
    RangePattern,
    /// A float or string literal pattern, or a constant used as a pattern.
    ValuePattern,
    /// A refutable pattern where only an irrefutable one is taken (`let`, a parameter).
    Refutable,
    /// A guard over an arm that binds a non-`Copy` value by move.
    GuardBindsByMove,
    /// An assignment whose left side is a pattern (`(a, b) = ..`).
    DestructuringAssign,
    /// A cast the kinds below do not name (an enum to an integer, ..).
    Cast,
    /// The field a field expression or pattern names is not known.
    UnknownField,
    /// The discriminant of a variant ([`BodyFacts::discr`]) is not known.
    Discriminant,
    /// `break` or `continue` whose target is no enclosing loop or block.
    Target,
    /// `_` outside an assignment's left side.
    Underscore,
    /// A path the record resolves to no value (a trait, a type).
    PathValue,
    /// A closure environment field holding a captured place below its binding (`x.a`,
    /// `(*r).b`: RFC 2229, blaze-typeck env_fields.rs): not lowered here yet.
    CapturedPlace,
    /// The builder refused a row (blaze-body's [`BuildError`]).
    Build(BuildError),
    /// A `become` (RFC 3407 explicit tail call) of a shape not lowered to a tail call yet.
    Become(BecomeShape),
    /// A fact of the body's `Facts` asked before its head record was filed
    /// ([`blaze_query::Needed`]): refused for this request, never guessed (D225).
    Unmade(blaze_borrow::HeadNeed),
}

/// A `become` shape the lowering does not make a `StmtKind::TailCall` of (expr.rs `become_`).
/// Never lowered as `return f(x)` instead: that keeps the caller's frame across the call (its
/// locals dropped after the callee runs, borrows of them still live, recursion growing the
/// stack). blaze-build's `BecomeRefusal` names the same shapes for its walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BecomeShape {
    /// The operand is no call, after its parentheses.
    NotACall,
    /// More than 16 parentheses around the call.
    Parens,
    /// The operand or the call has an adjustment (a deref, an autoref, a coercion) on its value.
    Adjusted,
    /// The callee is a tuple struct or variant constructor.
    Ctor,
    /// The callee is no fn item and no fn pointer (a closure, a `dyn Fn`, an `F: Fn`).
    CalleeNotFn,
    /// The callee is a fn pointer of the `"rust-call"` ABI.
    RustCallPointer,
    /// The `become` is in a coroutine (`async`) body, whose frame is its state.
    Coroutine,
}

/// Why a body was not lowered: the construct and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]


pub struct LowerError {
    pub construct: Construct,
    pub at: At,
    /// The item-relative range of `at`.
    pub range: Range,
}

impl From<blaze_query::Needed<blaze_borrow::HeadNeed>> for LowerError {
    fn from(need: blaze_query::Needed<blaze_borrow::HeadNeed>) -> LowerError {
        LowerError { construct: Construct::Unmade(need.hand_up()), at: At::Body, range: Range { start: 0, end: 0 } }
    }
}

/// A fact read on a bool/`Option` path that holds no gate proof (D225), as in
/// blaze-flow-lower: a need reads as absent (not proven, stricter, never looser).
pub(crate) fn fact_or_none<T>(answer: blaze_query::Answer<T, blaze_borrow::HeadNeed>) -> Option<T> {
    struct NoProof;
    impl blaze_query::Covers<blaze_borrow::HeadNeed> for NoProof {
        fn covers(&self, _need: &blaze_borrow::HeadNeed) -> bool { false }
    }
    answer.have_or_absent(&NoProof).ok().flatten()
}

/// The integer type of an enum's discriminant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscrInt {
    Int(IntTy),
    Uint(UintTy),
}

/// A variant's discriminant: its integer type and its value's bits, little-endian, masked to
/// the type's width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Discr {
    pub int: DiscrInt,
    pub bits: u128,
}

#[blaze::query]
pub trait Facts {
    fn adt(&self, adt: ItemKey) -> blaze_query::Answer<AdtFacts, blaze_borrow::HeadNeed>;
    fn callee(&self, item: ItemKey) -> blaze_query::Answer<CalleeFacts, blaze_borrow::HeadNeed>;
    /// The head records' regions (D148, flow.md "Lifetimes are produced once and carried beside
    /// the types"): every lifetime of a declared type the lowering reads comes from here, never
    /// from a text. Not known: [`NoRegions`], every item's regions unread, so a call that
    /// carries a lifetime is refused by name ([`Form::RegionsUnread`]), never guessed.
    fn regions(&self) -> &dyn RegionFacts;
    /// The type table the columns of [`Facts::regions`] are laid over (each `ColView::ty`, its
    /// declared types): the head records' (front2 `Store::tys`), never the checked record's,
    /// whose `PTy`s number other types. `None`: the columns were laid over the checked record's
    /// own table (the fixtures import their declared heads into it, region_fixture.rs).
    /// Every declared type of a column is read in this table and only here
    /// ([`Lower::head_node`]); a count of the body's own types is compared with it, never a
    /// `PTy` of one table read in the other.
    fn region_tys(&self) -> blaze_query::Answer<PTys<'_>, blaze_borrow::HeadNeed>;
    /// The lifetime part of `item`'s signature (flow.md, "What the signature must say (H1)"),
    /// read from [`Facts::regions`]: the body's own gives its placeholders and what is known
    /// among them; a callee's is instantiated at each call, each `Param` and each `Late` one
    /// fresh origin a call. `Err`: not read, and why (the one refusal, [`Form::RegionsUnread`]).
    /// Not to be answered another way: there is one source of a fn's regions.
    fn sig(&self, item: ItemKey) -> Result<SigLife<'_>, RegionsUnread> {
        match self.regions().sig(item) {
            Ok(a) => match blaze_typeck::region_facts::fact_or_none(a) { Some(s) => Ok(SigLife::new(s)), None => Err(RegionsUnread { item, why: UnreadWhy::NoHead }) },
            Err(e) => Err(e),
        }
    }
    /// The variance of each generic parameter of ADT `adt` (the Reference, "Subtyping and
    /// Variance": an ADT is variant in a parameter as its fields are), its lifetime parameters
    /// first, then its type parameters, in head order (variance.rs). A slice shorter than the
    /// parameters leaves the rest invariant, as `None` leaves every one (the sound answer).
    /// Whoever answers files the read of what the variances were computed from (rule 21).
    fn adt_variances(&self, adt: ItemKey) -> blaze_query::Answer<&[Variance], blaze_borrow::HeadNeed>;
    /// The bounds the body owner's signature types imply, and its impl's header types (RFC
    /// 1214: a fn assumes its inputs and output well-formed, an impl its header), whole: every
    /// reference's `T: 'r` and every ADT's requirements, declared and inferred (RFC 2093),
    /// split componentwise, in the owner's numbering: `(type parameter, region)` and
    /// `(long, short)`. `None`: not computed (nothing beyond what `signature` reads itself).
    /// Whoever answers files the reads it was computed from (rule 21).
    fn implied_bounds(&self) -> blaze_query::Answer<(&[(u32, Region)], &[(Region, Region)]), blaze_borrow::HeadNeed>;
    /// Whether the body is a constant initializer: a `const` or `static` item's, or an
    /// associated const's (the Reference, "Destructors", "Temporary lifetime extension": "The
    /// temporary scopes for expressions in `const` and `static` items and in `const` blocks are
    /// extended to the end of the program"; rustc region.rs `resolve_body`). Its extending
    /// borrows' temporaries are `'static` (lib.rs `STATIC_EXTENDED`). Asked because such an item's
    /// head is a fn of no inputs (blaze-ladder heads.rs), so the head alone cannot tell it from
    /// `fn f() -> &'static S`, whose `&mk()` is E0515. `false`: a fn's body (every fixture's
    /// owner); whoever lowers item bodies answers it from the owner's kind.
    fn constant_initializer(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed>;
    /// Whether the regions a fn-pointer type's binder binds ([`Region::Late`]) are read as
    /// bound: the body's own an existential origin each, a call
    /// through a fn-pointer parameter instantiating them afresh. `false` is the control of
    /// lane B15 (rule 23, front2 `FactsPlant::FnBindersFree`): every one read as FREE, a
    /// placeholder of the body's like a named lifetime, taken at a call from the parameter's
    /// own position, as a reading that knew no binder would. Every implementor but that
    /// control answers `true`.
    fn fn_binders(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed>;
    /// Whether the caller checks each closure's BODY on its own (its captures as inputs of
    /// their modes). The lowering makes a closure expression the borrows and moves of its
    /// captures and does not descend into its body; while nothing checks that body, a body
    /// holding a closure is refused (`Form::Closure { why: ClosureRefused::BodiesUnchecked }`:
    /// not checked, never accepted), which is what `false` says.
    fn closure_bodies_checked(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed>;
    /// The requirements closure `closure`'s own check put on the flow that makes it
    /// ([`Requirement`]: relations among the closure value's regions its body needs; closure.rs
    /// [`requirement`]): each is emitted as a constraint at the closure expression, so one the
    /// owner cannot prove is the owner's finding at the closure's range. The caller checks a
    /// closure's flow BEFORE the flow that holds its expression and answers with what it found;
    /// empty: nothing required (or the closure not checked yet: then its outlives results must
    /// still be refused, never dropped). An async block's requirements are asked the same way,
    /// by the block's expression (coroutine.rs `LoweredAsync::externals`; `closure_value` makes
    /// both values and emits both).
    fn closure_requirements(&self, closure: ExprId) -> &[Requirement];
    /// Whether the caller checks each async block's BODY on its own ([`lower_async`]). The
    /// lowering makes an async block expression the borrows and moves of its captures (as a
    /// closure's) and does not descend into its body; while nothing checks that body, a body
    /// holding an async block is refused (`Form::AsyncBlock`), which is what `false` says.
    fn async_bodies_checked(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed>;
    /// Whether the caller checks each inline `const { .. }` block's BODY as a flow of its own
    /// ([`lower_const_block`]). The owner's flow takes the block's value as a constant and does
    /// not descend into it (the Reference, "Const blocks": the block is an anonymous constant,
    /// so it names none of the owner's locals and its value borrows nothing of the owner's);
    /// while nothing checks that body, a body holding one is refused
    /// (`Form::ConstBlockBodyUnchecked`: not checked, never accepted), which is what `false`
    /// says. The default is that refusing answer: only a caller that checks those bodies says
    /// `true` (front2 borrows_nested.rs `NestedFacts`).
    fn const_block_bodies_checked(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// Whether `ty` (a type of the body's record, `Checked::types`) implements `Future`. An
    /// `.await`'s operand must: the future it holds is then the operand itself (the library's
    /// `impl<F: Future> IntoFuture for F`, core/src/future/into_future.rs). `None`: not known,
    /// and such an `.await` is refused (`Form::AwaitOperand`). A future of this body
    /// (`PNode::Future`) or a coroutine (`PNode::Coroutine`) is not asked.
    fn is_future(&self, ty: PTy) -> blaze_query::Answer<bool, blaze_borrow::HeadNeed>;
    /// The generic shape of callee `item`'s head ([`read_shape`]): where its generic
    /// parameters stand among its positions. With [`Facts::sig`], a call whose type arguments
    /// carry origins is related by the instantiated signature (generic_call.rs); `None`: such
    /// a call keeps the one origin of `unify_call`.
    fn shape(&self, item: ItemKey) -> blaze_query::Answer<Shape<'_>, blaze_borrow::HeadNeed>;
    /// Whether trait `trait_`, the principal of a trait object of the body's record, declares
    /// a lifetime parameter. `Some(false)` lets an unsized coercion to that object relate the
    /// source's positions into the object lifetime one way ([`Lower::unsize_to_object`]);
    /// `None` (not known) or `Some(true)` keeps the coarse relation, every position equal.
    /// Whoever answers files the read of the trait's text in the body's read list (rule 21).
    fn object_trait_lifetimes(&self, trait_: ItemKey) -> blaze_query::Answer<bool, blaze_borrow::HeadNeed>;
    /// The type-outlives bounds callee `item` declares (`T: 'a`; generic_call.rs
    /// [`CallBounds`]). With [`Facts::sig`] and [`Facts::shape`], a call whose type arguments
    /// carry origins, or whose head writes lifetimes, is related by the instantiated
    /// signature. `None`: not known, and such a call keeps `unify_call`'s one origin, or is
    /// refused [`Form::CallWritesLifetimes`] when the head writes lifetimes.
    fn call_bounds(&self, item: ItemKey) -> blaze_query::Answer<CallBounds<'_>, blaze_borrow::HeadNeed>;
    /// How many lifetime parameters trait `trait_` declares: the own slots of a clause's trait
    /// reference and of a trait object's principal, as the one region counter counts them
    /// (blaze-typeck regions.rs `Arity::trait_lifetimes`). Read by the one call rule
    /// (one_call.rs) only. `None`: not known, and a call whose types hold the trait is refused
    /// by the one rule with the count named (`Refused::Count`), never counted as 0.
    fn trait_lifetimes(&self, trait_: ItemKey) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed>;
    /// For `<_ as trait_>::name`: the trait's lifetime arguments plus a GAT's own lifetimes
    /// (`Arity::alias_lifetimes`). As [`Facts::trait_lifetimes`].
    fn alias_lifetimes(&self, trait_: ItemKey, name: Name) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed>;
    /// Whether EVERY proof of trait `trait_` relates no region, whatever its instance: no impl
    /// may be written for it, and its builtin rule reads no lifetime (`Sized` and its kin,
    /// `Destruct`; front2 borrows.rs `BorrowLangs::relates_nothing` quotes core). Read by the
    /// one call rule only (one_call.rs `CallSel`, blaze-borrow relate.rs `tie_of`): such a
    /// clause asks no selection. `false`, the provided answer: not known, and the clause is
    /// tied through what selected it, or refused by name (stricter, never looser). Whoever
    /// answers `true` files the read of the trait (rule 21; a lang item of the toolchain).
    fn trait_relates_nothing(&self, trait_: ItemKey) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        let _ = trait_;
        blaze_query::Answer::absent()
    }
    /// Whether `trait_` is an `auto trait` (`Send`, `Sync`, `Unpin`, `Freeze`, etc.), forwarded to
    /// `blaze_borrow::Selected::is_auto_trait`.
    fn is_auto_trait(&self, trait_: ItemKey) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        let _ = trait_;
        blaze_query::Answer::absent()
    }
    /// Whether `trait_` is one of the callable traits (`Fn`, `FnMut`, `FnOnce`: lang items `fn`,
    /// `fn_mut`, `fn_once`). Used by `call_through_value` to locate a generic parameter's or
    /// trait object's callable signature in the owner's clause or signature columns.
    fn is_fn_trait(&self, trait_: ItemKey) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        let _ = trait_;
        blaze_query::Answer::absent()
    }
    /// Whether `trait_` is `core::future::Future`.
    fn is_future_trait(&self, trait_: ItemKey) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        let _ = trait_;
        blaze_query::Answer::absent()
    }
    /// Whether `trait_` is the compiler's `TryAsDynCompatible` lang trait (`lang("try_as_dyn")`),
    /// forwarded to `blaze_borrow::Selected::is_try_as_dyn_trait`.
    fn is_try_as_dyn_trait(&self, _trait_: ItemKey) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// Whether `trait_` is `core::future::IntoFuture`.
    fn is_into_future_trait(&self, trait_: ItemKey) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        let _ = trait_;
        blaze_query::Answer::absent()
    }
    /// The `AssocTyDef::item` key of associated type `trait_::name` (whose head record holds its
    /// item bounds such as `type Searcher<'a>: Searcher<'a>` or `type Structural: UniqueSet`).
    fn assoc_item(&self, trait_: ItemKey, name: Name) -> blaze_query::Answer<ItemKey, blaze_borrow::HeadNeed> {
        let _ = (trait_, name);
        blaze_query::Answer::absent()
    }
    /// If the body owner is a method of a trait impl `impl<..> Trait for SelfTy` (where `SelfTy`
    /// is an `Adt`, `Ref`, or `Tuple`), returns the [`OwnerTraitImpl`] for `trait_` (either `Trait`
    /// itself or a supertrait of `Trait` with a unique impl for `SelfTy`) so `blaze-borrow` can
    /// normalize projections on the enclosing impl's own `Self` (e.g. `Cycle<I>::Item`,
    /// `Zip<A, B>::Item`, `(&T0, &T1)::Item`, `Cloned<I>::Item`) even when the call site has no
    /// explicit selection row.
    fn owner_trait_impl(&self, trait_: ItemKey) -> blaze_query::Answer<OwnerTraitImpl, blaze_borrow::HeadNeed> {
        let _ = trait_;
        blaze_query::Answer::absent()
    }
    /// The unique `Deref` impl for ADT `adt`, when known (`answer_impls(Deref, Adt(adt))` has
    /// exactly one impl). Used by overloaded deref lowering to map `Deref::Target` positions
    /// precisely from `Self` without unifying unrelated generic parameters (e.g. `Vec<T, A>`'s
    /// allocator lifetime).
    fn deref_impl(&self, adt: ItemKey) -> blaze_query::Answer<ItemKey, blaze_borrow::HeadNeed> {
        let _ = adt;
        blaze_query::Answer::absent()
    }
    /// Whether `<T as trait_>::name` is a compiler-builtin zero-slot associated type
    /// (`DiscriminantKind::Discriminant`, `Pointee::Metadata`).
    fn is_zero_slot_builtin_assoc(&self, trait_: ItemKey, name: Name) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        let _ = (trait_, name);
        blaze_query::Answer::absent()
    }
    /// If `opaque` is an RPITIT opaque of a trait fn, returns its [`RpititOpaque`] metadata so
    /// `blaze-borrow` can normalize concrete RPITIT calls through the selected impl's method.
    fn rpitit_opaque(&self, opaque: ItemKey) -> blaze_query::Answer<RpititOpaque, blaze_borrow::HeadNeed> {
        let _ = opaque;
        blaze_query::Answer::absent()
    }
    /// The impl method key overriding `fn_name` in trait impl `imp`, if overridden.
    fn impl_fn(&self, imp: ItemKey, fn_name: Name) -> blaze_query::Answer<ItemKey, blaze_borrow::HeadNeed> {
        let _ = (imp, fn_name);
        blaze_query::Answer::absent()
    }
    /// Declared or inferred partial-borrow field view (`&self.{a, mut b}`, `&T.{a, mut b}`,
    /// `&self.{.. - b}`, or private-method inferred view) for parameter `param` of `callee`.
    fn callee_param_view(&self, callee: ItemKey, param: u16) -> blaze_query::Answer<blaze_typeck::FieldView, blaze_borrow::HeadNeed> {
        let _ = (callee, param);
        blaze_query::Answer::absent()
    }
    /// The trait bounds with lifetime arguments of fn `item` ([`Ties`]): a callee's tie its
    /// trait lifetimes to what the call's arguments answer them with, the body's own say what
    /// its type parameters answer them with (trait_ties.rs). Whoever answers files the read of
    /// the fn's text and each trait's header in the body's read list (rule 21). `None`: not
    /// known, and a callee's trait lifetimes are fresh per call as before piece RB8.
    fn ties(&self, item: ItemKey) -> blaze_query::Answer<Ties<'_>, blaze_borrow::HeadNeed>;
    /// The index of field `name` of `variant`.
    fn field(&self, adt: ItemKey, variant: u32, name: Name) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed>;
    /// The type parameter field `field` of `variant` is declared as, when its declared type is
    /// a bare one (`Some(T)`'s field is `T`): its index among the ADT's type arguments. `None`:
    /// not known or another type, and a constructor call filling it keeps `unify_call`'s one
    /// origin.
    fn field_param(&self, adt: ItemKey, variant: u32, field: u32) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed>;
    /// How field `field` of `variant`'s DECLARED type begins ([`FieldLead`]): what a pattern
    /// that peels references under that field (`Some(Cmd::Hello { who })` against
    /// `Option<&Cmd>`, a field declared `&'a E` matched by `E::V(x)`) peels. `None`: not known,
    /// and only a field [`Facts::field_param`] names is taken; a peeling pattern under any
    /// other field is refused (`Form::PeelUnderAdtField`). Whoever answers files the read of
    /// the ADT's field types in the body's read list (rule 21).
    fn field_lead(&self, adt: ItemKey, variant: u32, field: u32) -> blaze_query::Answer<FieldLead, blaze_borrow::HeadNeed>;
    /// Where each origin position of field `field` of `variant`'s DECLARED type stands among
    /// the ADT's own ([`FieldRegion`], in the field type's position order). With it, a field
    /// of an ADT place is a place of exactly those positions (`Lower::field_slot`), and a
    /// struct literal relates each field's value into its own positions only, as a tuple's
    /// element goes into its own; without it (`None`), a field stands for all of the ADT's
    /// positions, and a literal goes through `unify_call`'s one origin, which ties distinct
    /// lifetime parameters together (`Buffered<'f, 'a>`'s `held: Bytes<'a>` took `'f`).
    /// Whoever answers files the read of the ADT's field types in the body's read list
    /// (rule 21), and gives no row for a field whose declared type holds a projection, an
    /// opaque type or an alias (its positions after normalizing are not the declared ones).
    fn field_regions(&self, adt: ItemKey, variant: u32, field: u32) -> blaze_query::Answer<&[FieldRegion], blaze_borrow::HeadNeed>;
    /// For each type argument of `adt` (the record's argument list, as
    /// [`Facts::field_param`] counts it), whether its `Copy` impl needs that argument to be
    /// `Copy`: `[false]` for `impl<T: ?Sized> Copy for NonNull<T>`, every `true` for a derived
    /// `Copy` (the derive bounds every type parameter by `Copy`). `None`: not read, and every
    /// argument must be `Copy` (the derive's rule, [`AdtFacts::copy`]). Only an impl whose
    /// bounds are nothing but `Copy` on parameters (or none) may be answered: a bound the
    /// lowering does not check (`T: Tr`) gives `None`. Whoever answers files the read of the
    /// impl's header in the body's read list (rule 21).
    fn copy_args(&self, adt: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed>;
    /// Whether the instantiated type `ty` (in the body's own `PTys` table) implements `Copy`,
    /// consulted when an ADT's `Copy` impl has clauses beyond simple per-argument `T: Copy`
    /// bounds (`Facts::copy_args(k)` returned `None`, e.g. `impl<T: ?Sized, I: Invariants<Aliasing = Shared>> Copy for Ptr<'_, T, I>`
    /// or `impl<'a, T: 'a> Copy for OutlivesToken<'a, T>`).
    /// `Some(InstCopy::Yes)` proves `ty: Copy`; `Some(InstCopy::No)` proves `ty: !Copy`;
    /// `Some(InstCopy::IfOutlives(obs))` proves `ty: Copy` iff every outlives obligation in `obs`
    /// holds on the place's live origins; `Some(InstCopy::Unknown)` reports an incomplete or
    /// budget-exhausted proof and refuses the body instead of falling back to derive-style checks;
    /// `None` falls back to checking every generic argument.
    fn inst_is_copy(&self, _ty: PTy) -> blaze_query::Answer<InstCopy<'_>, blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// For each generic argument of `adt` (the record's argument list, as
    /// [`Facts::copy_args`] counts it), whether `adt`'s drop glue drops a value of that
    /// argument: `[false]` for `slice::Iter<'a, T>` (holds `NonNull<T>`, `*const T`,
    /// `PhantomData<&'a T>`), `[true]` for `Option<T>`. Read only when
    /// [`AdtFacts::needs_drop`] is `false`. `None`: not read; every argument is taken as
    /// dropped and the step noted ([`Form::DropFactUnread`], [`Lowered::coarse`]). A row of
    /// another length than the type's arguments is refused ([`Form::DropFactUnaligned`]).
    fn drop_args(&self, _adt: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// Whether the instantiated type `ty` (in the body's own `PTys` table) actually needs drop,
    /// overriding an ADT's uninstantiated structural `needs_drop: true` (e.g. `Flatten<I>` or
    /// `Split<'a, P>` whose generic `PNode::Alias` field resolves to a non-dropping type at this
    /// concrete instantiation). Only consulted when `f.needs_drop && !f.drop_impl`.
    /// `None`: not known; taken as `true` and the step noted ([`Form::DropFactUnread`],
    /// [`Lowered::coarse`]).
    fn inst_needs_drop(&self, _ty: PTy) -> blaze_query::Answer<bool, blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// For each generic argument of `adt`, whether dropping `adt` may directly inspect arbitrary
    /// lifetimes inside that argument via a non-`#[may_dangle]` `Drop` impl (RFC 1327):
    /// `[true]` for `BufWriter<W>` (and `struct Outer<W>(BufWriter<W>)`), `[false, true]` for
    /// `Arc<T, A>` / `Vec<T, A>` / `Box<T, A>` (`#[may_dangle] T`), `[false, false]` for
    /// `Map<S, F>` (holds `Arc<F>`). `None`: not read; every dropped argument is taken as
    /// strict (but a `Box`'s `#[may_dangle] T`) and the step noted ([`Form::DropFactUnread`],
    /// [`Lowered::coarse`]): taking it as glue could accept an invalid drop. A row of another
    /// length than the type's arguments is refused ([`Form::DropFactUnaligned`]).
    fn drop_strict(&self, _adt: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// For each declared lifetime parameter `0..lifetimes` of `adt`, whether dropping `adt` may
    /// observe that lifetime (via a `Drop` impl, a dropping field whose drop observes it, a
    /// strict `Drop` arg, or a trait object/opaque/alias in a dropping field). `None` for an ADT
    /// with a `Drop` impl: every lifetime observed, RFC 1327's rule for a lifetime that is not
    /// `#[may_dangle]` (the answerer does not read `#[may_dangle]` on lifetimes yet). `None` for
    /// structural drop glue: not read; every lifetime taken as observed and the step noted
    /// ([`Form::DropFactUnread`], [`Lowered::coarse`]). A row of another length than the ADT's
    /// lifetimes is refused ([`Form::DropFactUnaligned`]).
    fn drop_lifetimes(&self, _adt: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
    /// The number of fields of `variant`.
    fn field_count(&self, adt: ItemKey, variant: u32) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed>;
    /// Whether the body's generic parameter `index` is bounded by `Copy`.
    fn param_copy(&self, index: u32) -> blaze_query::Answer<(), blaze_borrow::HeadNeed>;
    /// Whether a projection `PNode::Alias` in this body is bounded by `Copy` (via its
    /// associated type item's bounds or the body owner's `where` clauses).
    fn alias_copy(&self, _alias: PTy) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        blaze_query::Answer::absent()
    }
}

/// The facts the checked record does not hold and the full body needs, beside blaze-flow-lower's
/// [`Facts`]: literal values (as blaze-build's `Adts` gives them), discriminants and the target's
/// pointer width. `None` is "not known": the construct is refused by name, never guessed.
pub trait BodyFacts: Facts {
    /// The value of integer literal `e`, its bits masked to its type's width.
    fn int_lit(&self, _e: ExprId) -> Option<u128> {
        None
    }
    /// The bits of float literal `e` in its type's format.
    fn float_lit(&self, _e: ExprId) -> Option<u128> {
        None
    }
    /// The scalar value of char literal `e`.
    fn char_lit(&self, _e: ExprId) -> Option<u32> {
        None
    }
    /// The bytes of string or byte-string literal `e`.
    fn str_lit(&self, _e: ExprId) -> Option<&[u8]> {
        None
    }
    /// Whether static `item` is a foreign `#[linkage = "extern_weak"]` static: reading it as a
    /// value yields the symbol's address itself, never a load through that address (the old
    /// walk's `Expr::Path` rule for `weak!` symbols such as `gettid`).
    fn static_extern_weak(&self, _item: ItemKey) -> bool {
        false
    }
    /// The bits of integer or char literal pattern `p` (a `NegLit` already negated, masked to
    /// the type's width).
    fn int_pat(&self, _p: PatId) -> Option<u128> {
        None
    }
    /// The magnitude bits of float literal pattern `p` in its type's format (`Pat::NegLit` flips
    /// the sign bit during lowering).
    fn float_pat(&self, _p: PatId) -> Option<u128> {
        None
    }
    /// Whether ADT `adt` carries `#[blaze::linear]`. By-value destructuring of a linear ADT
    /// (`let Buf { id } = self;`, `let Token = t;`) consumes the linear shell even when all
    /// fields are `Copy` or unit, so move-init marks the destructured place uninitialized and
    /// suppresses automatic `DropWith<C>` elaboration after destructuring.
    fn adt_is_linear(&self, _adt: ItemKey) -> bool {
        false
    }
    /// The bytes of string or byte-string literal pattern `p`.
    fn str_pat(&self, _p: PatId) -> Option<&[u8]> {
        None
    }
    /// The discriminant of `variant` of enum `adt`.
    fn discr(&self, _adt: ItemKey, _variant: u32) -> Option<Discr> {
        None
    }
    /// The target's pointer width in bits, for `isize` bounds.
    fn pointer_bits(&self) -> Option<u32> {
        None
    }
    /// Whether `item` is a trait's method (its call is `Callee::Method`, resolved per
    /// instance) or not (`Callee::FnItem`).
    fn trait_item(&self, item: ItemKey) -> Option<bool>;
    /// The `Deref::deref` (`Mutbl::Not`) or `DerefMut::deref_mut` (`Mutbl::Mut`) trait method item.
    fn deref_fn(&self, _mutbl: Mutbl) -> Option<ItemKey> {
        None
    }
    /// The `Index::index` (`Mutbl::Not`) or `IndexMut::index_mut` (`Mutbl::Mut`) trait method item.
    fn index_fn(&self, _mutbl: Mutbl) -> Option<ItemKey> {
        None
    }
    /// The `Fn::call` / `FnMut::call_mut` / `FnOnce::call_once` trait method item for `kind`.
    fn fn_trait_method(&self, _kind: blaze_typeck::ClosureKind) -> Option<ItemKey> {
        None
    }
    /// The `ClosureKind` of closure `(owner, ordinal)` when defined in another body.
    fn closure_kind(&self, _owner: ItemKey, _ordinal: u32) -> Option<blaze_typeck::ClosureKind> {
        None
    }
    /// The declared type of parameter `index` of the body's owner, in `types`'s table, when
    /// known. `Checked::pat_ty` is the pattern's peeled type (a struct pattern under `&T`
    /// records `T`), so a parameter local needs the unpeeled declared input type; `None`:
    /// not known, and the pattern's type is used.
    fn param_ty(&self, _index: u32) -> Option<(PTy, blaze_typeck::PTys<'_>)> {
        None
    }
    /// Library items needed to lower `.await` inside a coroutine body (`Future::poll`, `Poll`, `Pin`).
    fn async_items(&self) -> Option<AsyncBodyItems> {
        None
    }
    /// Generic parameter count of the owner item (used to construct `PNode::Coroutine` args).
    /// When `None`, inferred from the highest `Param`/`ConstParam` in the checked type table.
    fn owner_generics(&self) -> Option<u32> {
        None
    }
}

/// Lowers the body of a fn (`body`, checked as `ck`) to a [`Body`] in `alloc`.
///
/// Locals are the return place `_0`, then one argument per parameter, then bindings and
/// temporaries. A parameter whose pattern is a plain by-value binding is that binding; any
/// other parameter pattern binds from its argument at entry.
pub fn lower<A: Allocator + Copy, F: BodyFacts>(
    body: &BodyView<'_>,
    ck: &Checked<'_>,
    facts: &F,
    alloc: A,
) -> Result<Body<A>, LowerError> {
    lower_root(body, ck, facts, None, None, alloc)
}

/// Lowers a checked body from an overridden root (an anonymous const block or promoted borrow,
/// with no parameters) and skips the adjustment rows of `skip_adjusts` (an expression whose
/// adjustments belong to its enclosing context).
pub fn lower_root<A: Allocator + Copy, F: BodyFacts>(
    body: &BodyView<'_>,
    ck: &Checked<'_>,
    facts: &F,
    root: Option<ExprId>,
    skip_adjusts: Option<ExprId>,
    alloc: A,
) -> Result<Body<A>, LowerError> {
    let mut view = *body;
    if let Some(root) = root {
        view.root = root;
        view.params = &[];
    }
    if view.coroutine.is_some()
        && !matches!(view.exprs.get(view.root.ix()), Some(Expr::AsyncBlock { .. }))
    {
        return Err(LowerError { construct: Construct::Coroutine, at: At::Body, range: range_of(&view, view.root) });
    }
    let root_block = root.filter(|&r| matches!(view.exprs.get(r.ix()), Some(Expr::ConstBlock { .. })));
    let const_context = root.is_some() || fact_or_none::<()>(facts.constant_initializer()).is_some();
    let mut l = Lower::new_with_skip(&view, ck, facts, skip_adjusts, root_block, const_context, alloc);
    l.fn_frame()?;
    let root = view.root;
    l.finish(root)
}

/// Why a checked body was not kept (run.md R4): its lowering refused a construct, or the kept
/// record refused the body (blaze-body kept.rs). The caller names the body's item (rule 19).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum KeepError {
    Lower(LowerError),
    Kept(blaze_body::KeptError),
}

/// The kept record of a fn body checked clean as `ck` (run.md R4, D119): [`lower`]'s generic
/// body written with the table its handles index, `ck`'s own (`ck.types.view()`, the table the
/// lowering built against), as one blaze-body kept record in `alloc`. What the Bodies stage
/// leaves beside the facts record; a run builds instances from it (`blaze_body_build::build`
/// over `blaze_body::kept::open`'s `verified()` and `tys()`) and lowers nothing again.
///
/// Two bodies whose verdicts agree but whose code differs (`return 1`, `return 2`) keep two
/// records: the record is the code, not the verdict.
pub fn keep<A: Allocator + Copy, F: BodyFacts>(
    body: &BodyView<'_>,
    ck: &Checked<'_>,
    facts: &F,
    alloc: A,
) -> Result<Vec<u8, A>, KeepError> {
    let lowered = lower(body, ck, facts, alloc).map_err(KeepError::Lower)?;
    blaze_body::kept::encode(&lowered, ck.types.view(), alloc).map_err(KeepError::Kept)
}

fn range_of(body: &BodyView<'_>, e: ExprId) -> Range {
    body.expr_ranges.get(e.ix()).copied().unwrap_or(Range { start: 0, end: 0 })
}

fn pat_range_of(body: &BodyView<'_>, p: PatId) -> Range {
    body.pat_ranges.get(p.ix()).copied().unwrap_or(Range { start: 0, end: 0 })
}

/// The lowering's state over one body.
pub(crate) struct Lower<'b, 'v, 'c, F, A: Allocator + Copy> {
    pub(crate) body: &'b BodyView<'v>,
    pub(crate) ck: &'b Checked<'c>,
    pub(crate) tys: PTys<'b>,
    pub(crate) facts: &'b F,
    pub(crate) alloc: A,
    pub(crate) b: BodyBuilder<A>,
    /// The return place `_0` and its type.
    pub(crate) ret: Place,
    pub(crate) ret_ty: PTy,
    /// Each binding pattern's place (indexed by `PatId`, `Place(NONE)` until bound):
    /// its local's, or a closure's upvar place.
    pub(crate) pat_place: Vec<Place, A>,
    /// Dense O(1) first-match lookup tables into `ck` columns (`u32::MAX` = absent).
    expr_def_row: Vec<u32, A>,
    pat_def_row: Vec<u32, A>,
    callee_row: Vec<u32, A>,
    field_row: Vec<u32, A>,
    /// Per-`PTy` memo tables for `is_copy` and `needs_drop` (0 = unknown, 1 = false, 2 = true).
    copy_memo: Vec<Cell<u8>, A>,
    drop_memo: Vec<Cell<u8>, A>,
    /// The drop schedule: what is live, in declaration order ([`scope`]).
    pub(crate) sched: Vec<Entry, A>,
    /// Where each open scope begins in `sched`.
    pub(crate) marks: Vec<u32, A>,
    /// The enclosing loops and labelled blocks, innermost last.
    pub(crate) targets: Vec<Target, A>,
    /// Every expression a `break` or `continue` names, sorted.
    pub(crate) break_targets: Vec<ExprId, A>,
    /// Cleanup blocks made, filled after the body ([`scope`]).
    pub(crate) pending: Vec<Pending, A>,
    /// The one `resume` block, made when first needed.
    pub(crate) resume: Option<Block>,
    /// The operands of extending borrows of the `let` being lowered (the Reference, "Temporary
    /// lifetime extension"), extending blocks (for `super let`), and the index in `marks` of its
    /// statement's scope.
    pub(crate) extended: Vec<ExprId, A>,
    pub(crate) extended_blocks: Vec<ExprId, A>,
    pub(crate) ext_mark: Option<usize>,
    /// Two-phase loans made for the call being lowered, activated at the call.
    pub(crate) activate: Vec<Loan, A>,
    /// Whether this body contains any `Expr::AsyncBlock` (gates `PNode::Future` canonicalization).
    pub(crate) has_async_blocks: bool,
    /// Whether we are currently lowering a coroutine's own body (`.await` is allowed).
    pub(crate) in_coroutine: bool,
    /// Cached `[Param(0), .., Param(n - 1)]` list for canonical `PNode::Coroutine` types.
    pub(crate) owner_params: Option<List>,
    /// RFC 2229 projected captures in the current closure/coroutine frame, parallel with
    /// `env_places` (deref'd place) and `env_raw_places` (raw field place, for `Cover::RefOf`).
    pub(crate) env_fields: Vec<EnvField, A>,
    pub(crate) env_places: Vec<Place, A>,
    pub(crate) env_raw_places: Vec<Place, A>,
    /// Registered `defer { expr }` cleanups: `(sched_len_at_defer, body_expr)`.
    pub(crate) defers: Vec<(u32, ExprId), A>,
    /// Lexical block scopes' depths in `marks`, innermost last (for `defer` registration).
    pub(crate) block_depths: Vec<u32, A>,
    /// Re-entrancy guard while emitting a `defer` body on scope exit.
    pub(crate) in_defer: bool,
    /// `format_args!` template metadata rows and serialized piece/use payload.
    pub(crate) fmt_templates: Vec<FmtTemplateRow, A>,
    pub(crate) fmt_data: Vec<u8, A>,
    pub(crate) depth: u32,
    /// The expression whose adjustment rows are skipped in this lowering (const block/promoted root).
    pub(crate) skip_adjusts: Option<ExprId>,
    /// The root expression when it is a const block lowered as its own statements, not an
    /// inline anon-const load.
    pub(crate) root_block: Option<ExprId>,
    /// A const/static initializer, const block or promoted operand: temporaries are extended
    /// to the end of the constant, so their storage is not ended before the root returns.
    pub(crate) const_context: bool,
}

impl<'b, 'v, 'c, F: BodyFacts, A: Allocator + Copy> Lower<'b, 'v, 'c, F, A> {
    pub(crate) fn new(body: &'b BodyView<'v>, ck: &'b Checked<'c>, facts: &'b F, alloc: A) -> Self {
        let const_context = fact_or_none::<()>(facts.constant_initializer()).is_some();
        Self::new_with_skip(body, ck, facts, None, None, const_context, alloc)
    }

    pub(crate) fn new_with_skip(body: &'b BodyView<'v>, ck: &'b Checked<'c>, facts: &'b F, skip_adjusts: Option<ExprId>, root_block: Option<ExprId>, const_context: bool, alloc: A) -> Self {
        let mut break_targets = Vec::new_in(alloc);
        for x in body.exprs.iter() {
            match *x {
                Expr::Break { target, .. } | Expr::Continue { target } => break_targets.push(target),
                _ => {}
            }
        }
        break_targets.sort_unstable();
        break_targets.dedup();
        let tys = ck.types.view();
        let n_exprs = body.exprs.len();
        let n_pats = body.pats.len();
        let n_tys = tys.len();
        let expr_def_row = index_rows(ck.expr_defs.column::<0>(), n_exprs, ExprId::ix, alloc);
        let pat_def_row = index_rows(ck.pat_defs.column::<0>(), n_pats, PatId::ix, alloc);
        let callee_row = index_rows(ck.callees.column::<0>(), n_exprs, ExprId::ix, alloc);
        let field_row = index_rows(ck.fields.column::<0>(), n_exprs, ExprId::ix, alloc);
        let has_async_blocks = body.exprs.iter().any(|x| matches!(x, Expr::AsyncBlock { .. }));
        Lower {
            body,
            ck,
            tys,
            facts,
            b: BodyBuilder::new_with_types_in(tys, alloc),
            ret: Place(0),
            ret_ty: PTy(0),
            pat_place: Vec::from_elem_in(Place(NONE), n_pats, alloc),
            expr_def_row,
            pat_def_row,
            callee_row,
            field_row,
            copy_memo: Vec::from_elem_in(Cell::new(0u8), n_tys, alloc),
            drop_memo: Vec::from_elem_in(Cell::new(0u8), n_tys, alloc),
            sched: Vec::new_in(alloc),
            marks: Vec::new_in(alloc),
            targets: Vec::new_in(alloc),
            break_targets,
            pending: Vec::new_in(alloc),
            resume: None,
            extended: Vec::new_in(alloc),
            extended_blocks: Vec::new_in(alloc),
            ext_mark: None,
            activate: Vec::new_in(alloc),
            has_async_blocks,
            in_coroutine: false,
            owner_params: None,
            env_fields: Vec::new_in(alloc),
            env_places: Vec::new_in(alloc),
            env_raw_places: Vec::new_in(alloc),
            defers: Vec::new_in(alloc),
            block_depths: Vec::new_in(alloc),
            in_defer: false,
            fmt_templates: Vec::new_in(alloc),
            fmt_data: Vec::new_in(alloc),
            depth: 0,
            skip_adjusts,
            root_block,
            const_context,
            alloc,
        }
    }

    /// The return place and the parameters of a fn body, then the entry block open.
    fn fn_frame(&mut self) -> Result<(), LowerError> {
        let root = self.body.root;
        let ret_ty = self.adjusted_ty(root)?;
        let ret_ty = self.canonical_ty(ret_ty, At::Expr(root))?;
        self.return_place(ret_ty);
        let params = self.body.params;
        let mut args: Vec<(PatId, Local, Place, PTy), A> = Vec::new_in(self.alloc);
        for (i, &p) in params.iter().enumerate() {
            let pat_ty = self.pat_ty(p)?;
            let raw_ty = match u32::try_from(i).ok().and_then(|i| self.facts.param_ty(i)) {
                Some((ty, tys)) => self.import_ty(ty, tys, At::Pat(p)).unwrap_or(pat_ty),
                None => pat_ty,
            };
            let ty = self.canonical_ty(raw_ty, At::Pat(p))?;
            let mutbl = match self.pat(p)? {
                Pat::Bind { ann, sub: None, .. } if ann.by_ref.is_none() && ann.mutable => Mutbl::Mut,
                _ => Mutbl::Not,
            };
            let local = self.b.new_local(LocalDecl { ty, kind: LocalKind::Arg(i as u32), mutbl });
            let place = self.b.local_place(local);
            args.push((p, local, place, raw_ty));
        }
        // The Reference, "Destructors", function parameters: each parameter's scope holds the
        // ones after it, and its pattern's bindings are dropped before it.
        for &(p, local, place, ty) in args.iter() {
            let drops = self.needs_drop(ty, At::Pat(p))?;
            self.sched.push(Entry { local, place, drops, unwind_only: false, storage: false, cleanup: None });
            if let PNode::OutRef(inner) = self.node(ty, At::Pat(p))?
                && self.needs_drop(inner, At::Pat(p))?
            {
                // On normal return, ownership of the initialized `*dst` transfers to the caller.
                // On unwind after initialization, `*dst` must be dropped to avoid leaking.
                let deref_place = self.b.project(place, Proj::Deref);
                self.sched.push(Entry {
                    local,
                    place: deref_place,
                    drops: true,
                    unwind_only: true,
                    storage: false,
                    cleanup: None,
                });
            }
            if self.simple_bind(p)? {
                self.bind(p, place);
                continue;
            }
            let mut out = Vec::new_in(self.alloc);
            self.bind_irrefutable(p, place, ty, &mut out)?;
            self.schedule(&out);
        }
        self.emit_requires()?;
        Ok(())
    }

    /// Lowers `requires(...)` preconditions at function entry as `StmtKind::Assume` facts so the
    /// LIR optimizer (`bce` / `bce_hoist`) can eliminate dominated bounds checks.
    pub(crate) fn emit_requires(&mut self) -> Result<(), LowerError> {
        if self.body.requires.is_empty() {
            return Ok(());
        }
        let m = self.open();
        let mut last_span = self.span(self.body.root);
        for &req in self.body.requires {
            let span = self.span(req);
            last_span = span;
            let cond = self.operand(req)?;
            self.b.push(StmtKind::Assume(cond), span);
        }
        self.emit_exit(m, last_span)?;
        self.pop_scope();
        Ok(())
    }

    /// Lowers `ensures(...)` postconditions just before a normal return, binding `ensures_ret`
    /// (`-> (r: T)` or synthetic `result`) to the return place `_0`.
    pub(crate) fn emit_ensures(&mut self, span: Span) -> Result<(), LowerError> {
        if self.body.ensures.is_empty() {
            return Ok(());
        }
        if let Some(ret_pat) = self.body.ensures_ret {
            self.bind(ret_pat, self.ret);
        }
        let m = self.open();
        for &ens in self.body.ensures {
            let cond = self.operand(ens)?;
            self.b.push(StmtKind::Assume(cond), self.span(ens));
        }
        self.emit_exit(m, span)?;
        self.pop_scope();
        Ok(())
    }

    /// The return place `_0` of `ty`, and the entry block open.
    pub(crate) fn return_place(&mut self, ty: PTy) {
        let ret = self.b.new_local(LocalDecl { ty, kind: LocalKind::Return, mutbl: Mutbl::Mut });
        self.ret = self.b.local_place(ret);
        self.ret_ty = ty;
        let entry = self.b.new_block(BlockKind::Normal);
        self.b.start(entry);
    }

    /// `_0 = root`, every live value dropped, `return`; the cleanup blocks filled; the body.
    pub(crate) fn finish(mut self, root: ExprId) -> Result<Body<A>, LowerError> {
        let ret = self.ret;
        self.lower_into(ret, root)?;
        let span = self.span(root);
        self.emit_ensures(span)?;
        self.emit_exit(ScopeMark::all(), span)?;
        self.b.terminate(StmtKind::Return, span);
        self.fill_cleanups(span);
        let range = range_of(self.body, root);
        let templates = core::mem::replace(&mut self.fmt_templates, Vec::new_in(self.alloc));
        let data = core::mem::replace(&mut self.fmt_data, Vec::new_in(self.alloc));
        self.b.set_fmt_tables(&templates, &data);
        self.b.finish().map_err(|e| LowerError { construct: Construct::Build(e), at: At::Body, range })
    }

    pub(crate) fn refuse<T>(&self, construct: Construct, e: ExprId) -> Result<T, LowerError> {
        Err(LowerError { construct, at: At::Expr(e), range: range_of(self.body, e) })
    }

    pub(crate) fn refuse_pat<T>(&self, construct: Construct, p: PatId) -> Result<T, LowerError> {
        Err(LowerError { construct, at: At::Pat(p), range: pat_range_of(self.body, p) })
    }

    pub(crate) fn error_at(&self, construct: Construct, at: At) -> LowerError {
        let range = match at {
            At::Expr(e) => range_of(self.body, e),
            At::Pat(p) => pat_range_of(self.body, p),
            At::Body => range_of(self.body, self.body.root),
        };
        LowerError { construct, at, range }
    }

    pub(crate) fn refuse_at<T>(&self, construct: Construct, at: At) -> Result<T, LowerError> {
        Err(self.error_at(construct, at))
    }

    pub(crate) fn span(&self, e: ExprId) -> Span {
        let r = range_of(self.body, e);
        Span { lo: r.start, hi: r.end }
    }

    pub(crate) fn pat_span(&self, p: PatId) -> Span {
        let r = pat_range_of(self.body, p);
        Span { lo: r.start, hi: r.end }
    }

    pub(crate) fn expr(&self, e: ExprId) -> Result<Expr, LowerError> {
        match self.body.exprs.get(e.ix()) {
            Some(x) => Ok(*x),
            None => self.refuse(Construct::Malformed, self.body.root),
        }
    }

    pub(crate) fn pat(&self, p: PatId) -> Result<Pat, LowerError> {
        match self.body.pats.get(p.ix()) {
            Some(x) => Ok(*x),
            None => self.refuse(Construct::Malformed, self.body.root),
        }
    }

    pub(crate) fn expr_ty(&self, e: ExprId) -> Result<PTy, LowerError> {
        match self.ck.expr_ty.get(e.ix()) {
            Some(t) => Ok(*t),
            None => self.refuse(Construct::Malformed, e),
        }
    }

    /// The type of the place pattern `p` matches.
    pub(crate) fn pat_ty(&self, p: PatId) -> Result<PTy, LowerError> {
        match self.ck.pat_ty.get(p.ix()) {
            Some(t) => Ok(*t),
            None => self.refuse_pat(Construct::Malformed, p),
        }
    }

    /// The type of the variable binding pattern `p` makes.
    pub(crate) fn local_ty(&self, p: PatId) -> Result<PTy, LowerError> {
        match self.ck.local_ty.get(p.ix()) {
            Some(t) => Ok(*t),
            None => self.refuse_pat(Construct::Malformed, p),
        }
    }

    /// The type of `e` after its adjustments.
    pub(crate) fn adjusted_ty(&self, e: ExprId) -> Result<PTy, LowerError> {
        let (lo, hi) = self.adjust_rows(e);
        if hi > lo {
            let Some(&ty) = self.ck.adjusts.column::<2>().get(hi - 1) else {
                return self.refuse(Construct::Malformed, e);
            };
            return Ok(ty);
        }
        self.expr_ty(e)
    }

    /// The rows of `Checked::adjusts` for `e`, in the order they apply.
    pub(crate) fn adjust_rows(&self, e: ExprId) -> (usize, usize) {
        if self.skip_adjusts == Some(e) {
            return (0, 0);
        }
        let col = self.ck.adjusts.column::<0>();
        let lo = col.partition_point(|x| *x < e);
        let hi = col.partition_point(|x| *x <= e);
        (lo, hi)
    }

    pub(crate) fn adjust(&self, i: usize) -> Option<(AdjustKind, PTy)> {
        let &kind = self.ck.adjusts.column::<1>().get(i)?;
        let &ty = self.ck.adjusts.column::<2>().get(i)?;
        Some((kind, ty))
    }

    pub(crate) fn expr_def(&self, e: ExprId) -> Option<Def> {
        let row = *self.expr_def_row.get(e.ix())?;
        if row == u32::MAX {
            return None;
        }
        self.ck.expr_defs.column::<1>().get(row as usize).copied()
    }

    pub(crate) fn pat_def(&self, p: PatId) -> Option<Def> {
        let row = *self.pat_def_row.get(p.ix())?;
        if row == u32::MAX {
            return None;
        }
        self.ck.pat_defs.column::<1>().get(row as usize).copied()
    }

    /// The method or operator trait method the check chose for `e`, and its arguments.
    pub(crate) fn callee_of(&self, e: ExprId) -> Option<(ItemKey, List)> {
        let row = *self.callee_row.get(e.ix())?;
        if row == u32::MAX {
            return None;
        }
        let i = row as usize;
        let &k = self.ck.callees.column::<1>().get(i)?;
        let &l = self.ck.callees.column::<2>().get(i)?;
        Some((k, l))
    }

    /// The index of the field field expression `e` names.
    pub(crate) fn field_of(&self, e: ExprId) -> Option<u32> {
        let row = *self.field_row.get(e.ix())?;
        if row == u32::MAX {
            return None;
        }
        self.ck.fields.column::<2>().get(row as usize).copied()
    }

    /// Type `t`'s node: the body's own (an overlay type this lowering made) or the record's.
    pub(crate) fn node(&self, t: PTy, at: At) -> Result<PNode, LowerError> {
        match self.b.body().view().own_ty(t) {
            Ok(Some(n)) => return Ok(n),
            Ok(None) => {}
            Err(_) => return self.refuse_at(Construct::Malformed, at),
        }
        match self.tys.node(t) {
            Ok(n) => Ok(n),
            Err(_) => self.refuse_at(Construct::Malformed, at),
        }
    }

    /// List `l`'s entries, the record's or the body's own: the builder holds both, so the
    /// slice borrows `self`.
    pub(crate) fn list(&self, l: List, at: At) -> Result<&[PTy], LowerError> {
        match self.b.list_entries(l) {
            Some(s) => Ok(s),
            None => self.refuse_at(Construct::Malformed, at),
        }
    }

    /// The type whose node is `n`: the record's when its table holds it, else the body's
    /// own (blaze-body's overlay), made once.
    pub(crate) fn find_ty(&mut self, n: PNode, at: At) -> Result<PTy, LowerError> {
        match self.b.intern_ty(n) {
            Ok(t) => Ok(t),
            Err(_) => self.refuse_at(Construct::Malformed, at),
        }
    }

    /// Copies type `t` of another portable table `src` into this body's type table (the
    /// record's and its own overlay), translating its children.
    pub(crate) fn import_ty(&mut self, t: PTy, src: blaze_typeck::PTys<'_>, at: At) -> Result<PTy, LowerError> {
        self.import_ty_at(t, src, at, 0)
    }

    fn import_list_at(&mut self, l: List, src: blaze_typeck::PTys<'_>, at: At, depth: u32) -> Result<List, LowerError> {
        let entries = src.list(l).map_err(|_| self.error_at(Construct::Malformed, at))?;
        let mut out: Vec<PTy, A> = Vec::with_capacity_in(entries.len(), self.alloc);
        for &e in entries {
            out.push(self.import_ty_at(e, src, at, depth + 1)?);
        }
        self.b.intern_list(&out).map_err(|_| self.error_at(Construct::Malformed, at))
    }

    fn import_ty_at(&mut self, t: PTy, src: blaze_typeck::PTys<'_>, at: At, depth: u32) -> Result<PTy, LowerError> {
        if depth > MOST_POSITIONS {
            return self.refuse_at(Construct::Bound, at);
        }
        let node = *src.get(t).ok_or_else(|| self.error_at(Construct::Malformed, at))?;
        let malformed = |l: &Self| l.error_at(Construct::Malformed, at);
        let built = match node {
            PNode::Bool
            | PNode::Char
            | PNode::Int(_)
            | PNode::Uint(_)
            | PNode::Float(_)
            | PNode::Str
            | PNode::Never
            | PNode::Param(_)
            | PNode::ConstParam(_)
            | PNode::ExAuto(_)
            | PNode::Foreign(_) => node,
            PNode::ConstValue { ty, bits } => {
                let ty = self.import_ty_at(ty, src, at, depth + 1)?;
                PNode::ConstValue { ty, bits }
            }
            PNode::Ref(mu, a) => PNode::Ref(mu, self.import_ty_at(a, src, at, depth + 1)?),
            PNode::OutRef(a) => PNode::OutRef(self.import_ty_at(a, src, at, depth + 1)?),
            PNode::Ptr(mu, a) => PNode::Ptr(mu, self.import_ty_at(a, src, at, depth + 1)?),
            PNode::Array(a, len) => {
                let a = self.import_ty_at(a, src, at, depth + 1)?;
                let len = self.import_ty_at(len, src, at, depth + 1)?;
                PNode::Array(a, len)
            }
            PNode::Slice(a) => PNode::Slice(self.import_ty_at(a, src, at, depth + 1)?),
            PNode::Pat(a, r) => {
                let a = self.import_ty_at(a, src, at, depth + 1)?;
                let r = self.import_list_at(r, src, at, depth + 1)?;
                PNode::Pat(a, r)
            }
            PNode::Tuple(l) => PNode::Tuple(self.import_list_at(l, src, at, depth + 1)?),
            PNode::Union(l) => PNode::Union(self.import_list_at(l, src, at, depth + 1)?),
            PNode::Adt(k, l) => PNode::Adt(k, self.import_list_at(l, src, at, depth + 1)?),
            PNode::FnDef(k, l) => PNode::FnDef(k, self.import_list_at(l, src, at, depth + 1)?),
            PNode::FnPtr(l, h) => PNode::FnPtr(self.import_list_at(l, src, at, depth + 1)?, h),
            PNode::Closure { owner, ordinal, args } => {
                PNode::Closure { owner, ordinal, args: self.import_list_at(args, src, at, depth + 1)? }
            }
            PNode::Coroutine { owner, ordinal, args } => {
                PNode::Coroutine { owner, ordinal, args: self.import_list_at(args, src, at, depth + 1)? }
            }
            PNode::Alias { trait_, name, args } => {
                PNode::Alias { trait_, name, args: self.import_list_at(args, src, at, depth + 1)? }
            }
            PNode::Opaque(k, l) => PNode::Opaque(k, self.import_list_at(l, src, at, depth + 1)?),
            PNode::Dynamic(l) => PNode::Dynamic(self.import_list_at(l, src, at, depth + 1)?),
            PNode::ExTrait(k, l) => PNode::ExTrait(k, self.import_list_at(l, src, at, depth + 1)?),
            PNode::ExProj { trait_, name, args, term } => {
                let args = self.import_list_at(args, src, at, depth + 1)?;
                let term = self.import_ty_at(term, src, at, depth + 1)?;
                PNode::ExProj { trait_, name, args, term }
            }
            PNode::Record(..) | PNode::Infer | PNode::Error | PNode::Future(..) => return Err(malformed(self)),
        };
        self.find_ty(built, at)
    }

    /// The tuple type `(a, b)`: the record's or the body's own.
    pub(crate) fn find_pair(&mut self, a: PTy, b: PTy, at: At) -> Result<PTy, LowerError> {
        match self.b.intern_list(&[a, b]) {
            Ok(l) => self.find_ty(PNode::Tuple(l), at),
            Err(_) => self.refuse_at(Construct::Malformed, at),
        }
    }

    pub(crate) fn adt_facts(&self, k: ItemKey, at: At) -> Result<crate::facts::AdtFacts, LowerError> {
        match self.facts.adt(k)? {
            Some(f) => Ok(f),
            None => self.refuse_at(Construct::Malformed, at),
        }
    }

    /// Whether a value of `t` is `Copy` (a use copies it rather than moving it).
    pub(crate) fn is_copy(&self, root: PTy, at: At) -> Result<bool, LowerError> {
        pty_is_copy(
            CopyWalk {
                facts: self.facts,
                copy_memo: &self.copy_memo,
                adt_args: AdtCopyArgs::All,
                closures: ClosureCopy::Never,
                alloc: self.alloc,
            },
            root,
            |t| self.node(t, at).ok(),
            |l| self.b.list_entries(l),
            |err| match err {
                CopyWalkError::Malformed
                | CopyWalkError::UnknownAdt
                | CopyWalkError::CopyArgsUnaligned { .. } => self.error_at(Construct::Malformed, at),
                CopyWalkError::Bound => self.error_at(Construct::Bound, at),
            },
        )
    }

    /// Whether dropping a value of `t` may run code: its `Drop` row is written, and drop
    /// elaboration (D119 P4) removes the ones that do nothing at an instance.
    pub(crate) fn needs_drop(&self, root: PTy, at: At) -> Result<bool, LowerError> {
        pty_needs_drop(
            DropWalk {
                facts: self.facts,
                copy_memo: &self.copy_memo,
                drop_memo: &self.drop_memo,
                closures: ClosureDrop::ByValueCaptures { owner: self.body.owner, ck: self.ck },
                alloc: self.alloc,
            },
            root,
            || self.is_copy(root, at),
            |t| self.node(t, at).ok(),
            |l| self.b.list_entries(l),
            |err| match err {
                DropWalkError::Malformed | DropWalkError::UnknownAdt => self.error_at(Construct::Malformed, at),
                DropWalkError::Bound => self.error_at(Construct::Bound, at),
            },
        )
    }

    /// Whether parameter or binding pattern `p` is a plain by-value binding of the place's type.
    pub(crate) fn simple_bind(&self, p: PatId) -> Result<bool, LowerError> {
        Ok(match self.pat(p)? {
            Pat::Bind { ann, sub: None, .. } => {
                ann.by_ref.is_none() && self.ck.union_pat_of(p).is_none() && self.local_ty(p)? == self.pat_ty(p)?
            }
            _ => false,
        })
    }

    /// Records `place` as the binding place for pattern `p` (latest binding wins).
    #[inline]
    pub(crate) fn bind(&mut self, p: PatId, place: Place) {
        let i = p.ix();
        if i >= self.pat_place.len() {
            self.pat_place.resize(i + 1, Place(NONE));
        }
        if let Some(slot) = self.pat_place.get_mut(i) {
            *slot = place;
        }
    }

    /// The place binding pattern `p` was given.
    pub(crate) fn bound(&self, p: PatId, e: ExprId) -> Result<Place, LowerError> {
        match self.pat_place.get(p.ix()) {
            Some(&place) if place.0 != NONE => Ok(place),
            _ => self.refuse(Construct::Malformed, e),
        }
    }

    pub(crate) fn is_break_target(&self, e: ExprId) -> bool {
        self.break_targets.binary_search(&e).is_ok()
    }
}

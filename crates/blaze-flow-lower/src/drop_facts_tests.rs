//! An unanswered or misaligned drop fact is never a quiet default (dedup-1127 fallback lane,
//! NEVER COMPILED when written, 2026-11-27). Before: [`Facts::drop_args`],
//! [`Facts::drop_strict`], [`Facts::drop_lifetimes`] and [`Facts::inst_needs_drop`] answering
//! `None`, or a row of another length than the type's arguments, were taken as "drops" with no
//! note (a false E0597 reported as the program's), and an absent `drop_strict` row was taken
//! as glue (`DropMode::Glue`), which can accept a drop that a non-`#[may_dangle]` `Drop` impl
//! makes invalid. Now: an absent row is the stricter reading, noted
//! ([`Form::DropFactUnread`], [`crate::Lowered::coarse`]), so a finding it makes refuses the
//! body by that name; a misaligned row is refused ([`Form::DropFactUnaligned`], or
//! [`Form::Malformed`] from the shared drop walk `pty_needs_drop_noting`).
//!
//! The program (copy_args_tests.rs's): `struct D<'a> { r: &'a u32 }` with a `Drop` impl,
//! `struct W<T> { inner: T }` (structural, no `Drop` impl), `fn make<'a>(_: &'a u32) ->
//! W<D<'a>>`, and `fn f(mut x: u32) { let _w = make(&x); mutate(&mut x); }`: `_w` dropped at
//! the scope's end keeps `x` borrowed across `mutate` exactly when dropping `W` drops `D`.

use blaze_typeck::fixture::{Bb, Fx};
use blaze_typeck::{ItemKey, Name};
use std::string::String;
use std::vec::Vec;

use crate::region_fixture::{Decls, FnHead, findings};
use crate::{AdtFacts, CalleeFacts, DropFact, Facts, Form, Plant, Refusal};

/// `W`'s drop rows as given (`None`: not read).
struct DropWorld {
    w: ItemKey,
    d: ItemKey,
    drop_args: Option<&'static [bool]>,
    drop_strict: StrictRow,
}

#[derive(Clone, Copy)]
enum StrictRow {
    Unmade,
    Filed(Option<&'static [bool]>),
}

impl Facts for DropWorld {
    fn regions(&self) -> &dyn crate::RegionFacts { &crate::NoRegions }
    fn region_tys(&self) -> blaze_query::Answer<blaze_typeck::PTys<'_>, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn adt_variances(&self, k: ItemKey) -> blaze_query::Answer<&[crate::Variance], blaze_borrow::HeadNeed> {
        match (|| {
            if k == self.d || k == self.w { Some(&[crate::Variance::Co]) } else { None }
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn implied_bounds(&self) -> blaze_query::Answer<(&[(u32, crate::Region)], &[(crate::Region, crate::Region)]), blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn constant_initializer(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        if (|| {
            false
        })() { blaze_query::Answer::have(()) } else { blaze_query::Answer::absent() }
    }
    fn fn_binders(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        if (|| {
            true
        })() { blaze_query::Answer::have(()) } else { blaze_query::Answer::absent() }
    }
    fn closure_bodies_checked(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        if (|| {
            false
        })() { blaze_query::Answer::have(()) } else { blaze_query::Answer::absent() }
    }
    fn closure_requirements(&self, _: blaze_typeck::ExprId) -> &[crate::Requirement] { &[] }
    fn async_bodies_checked(&self) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        if (|| {
            false
        })() { blaze_query::Answer::have(()) } else { blaze_query::Answer::absent() }
    }
    fn is_future(&self, _: blaze_typeck::PTy) -> blaze_query::Answer<bool, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn shape(&self, _: ItemKey) -> blaze_query::Answer<crate::Shape<'_>, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn object_trait_lifetimes(&self, _: ItemKey) -> blaze_query::Answer<bool, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn call_bounds(&self, _: ItemKey) -> blaze_query::Answer<crate::CallBounds<'_>, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn trait_lifetimes(&self, _: ItemKey) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn alias_lifetimes(&self, _: ItemKey, _: Name) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn ties(&self, _: ItemKey) -> blaze_query::Answer<crate::Ties<'_>, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn field_param(&self, _: ItemKey, _: u32, _: u32) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn field_lead(&self, _: ItemKey, _: u32, _: u32) -> blaze_query::Answer<crate::FieldLead, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn field_regions(&self, _: ItemKey, _: u32, _: u32) -> blaze_query::Answer<&[crate::FieldRegion], blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn adt(&self, k: ItemKey) -> blaze_query::Answer<AdtFacts, blaze_borrow::HeadNeed> {
        match (|| {
            if k == self.d {
                Some(AdtFacts { copy: false, drop_impl: true, needs_drop: true, lifetimes: 1, union: false, is_enum: false, is_box: false })
            } else if k == self.w {
                Some(AdtFacts { copy: false, drop_impl: false, needs_drop: false, lifetimes: 0, union: false, is_enum: false, is_box: false })
            } else {
                None
            }
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn callee(&self, _: ItemKey) -> blaze_query::Answer<CalleeFacts, blaze_borrow::HeadNeed> {
        match (|| {
            Some(CalleeFacts { writes_lifetimes: false, self_ref: false, c_variadic: false })
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn field(&self, _: ItemKey, _: u32, _: Name) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn field_count(&self, _: ItemKey, _: u32) -> blaze_query::Answer<u32, blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn copy_args(&self, _: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed> {
        match (|| {
            None
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn drop_args(&self, adt: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed> {
        match (|| {
            if adt == self.w { self.drop_args } else { None }
        })() {
            Some(v) => blaze_query::Answer::have(v),
            None => blaze_query::Answer::absent(),
        }
    }
    fn drop_strict(&self, adt: ItemKey) -> blaze_query::Answer<&[bool], blaze_borrow::HeadNeed> {
        if adt != self.w {
            return blaze_query::Answer::absent();
        }
        match self.drop_strict {
            StrictRow::Unmade => blaze_query::Answer::need(blaze_borrow::HeadNeed { item: adt }),
            StrictRow::Filed(Some(v)) => blaze_query::Answer::have(v),
            StrictRow::Filed(None) => blaze_query::Answer::absent(),
        }
    }
    fn param_copy(&self, _: u32) -> blaze_query::Answer<(), blaze_borrow::HeadNeed> {
        if (|| {
            false
        })() { blaze_query::Answer::have(()) } else { blaze_query::Answer::absent() }
    }
}

fn run_case(drop_args: Option<&'static [bool]>, drop_strict: Option<&'static [bool]>) -> Result<Vec<String>, Refusal> {
    run_with_row(drop_args, StrictRow::Filed(drop_strict))
}

fn run_with_row(drop_args: Option<&'static [bool]>, drop_strict: StrictRow) -> Result<Vec<String>, Refusal> {
    let mut fx = Fx::new();
    let u32_t = fx.u32();
    let ref_u32 = fx.r(blaze_typeck::Mutbl::Not, u32_t);
    let mut_u32 = fx.r(blaze_typeck::Mutbl::Mut, u32_t);
    let d = fx.strukt("D", 0, &[("r", ref_u32)]);
    let dt = fx.adt(d, &[]);
    let t0 = fx.param(0);
    let w = fx.strukt("W", 1, &[("inner", t0)]);
    let wd = fx.adt(w, &[dt]);
    let unit = fx.unit();
    let make = fx.func("make", 0, &[ref_u32], wd, Default::default());
    let mutate = fx.func("mutate", 0, &[mut_u32], unit, Default::default());
    let f = fx.func("f", 0, &[u32_t], unit, Default::default());
    fx.finish();

    let mut decls = Decls::new();
    decls.adt(d, 1);
    decls.adt(w, 0);
    let r0 = crate::Region::Param(0);
    decls.func(make, FnHead { lifetimes: 1, late: &[0], outlives: &[], inputs: &[ref_u32], output: wd, slots: &[r0, r0] });
    decls.func(mutate, FnHead { lifetimes: 1, late: &[0], outlives: &[], inputs: &[mut_u32], output: unit, slots: &[r0] });
    decls.func(f, FnHead { lifetimes: 0, late: &[], outlives: &[], inputs: &[u32_t], output: unit, slots: &[] });

    let mut b = Bb::new();
    let px = b.param("x");
    let pw = b.bind("_w");
    let lx1 = b.local(px);
    let r_x = b.borrow(blaze_typeck::Mutbl::Not, lx1);
    let p_make = b.path(&["make"]);
    let call = b.call(p_make, &[r_x]);
    let s_let = b.let_(pw, None, call);
    let lx2 = b.local(px);
    let m_x = b.borrow(blaze_typeck::Mutbl::Mut, lx2);
    let p_mut = b.path(&["mutate"]);
    let call_mut = b.call(p_mut, &[m_x]);
    let s_mut = b.semi(call_mut);
    let root = b.block(&[s_let, s_mut], None);

    let mut world = DropWorld { w, d, drop_args, drop_strict };
    if matches!(drop_strict, StrictRow::Unmade) {
        let pending = findings(&fx, &b, f, root, &world, &decls, Plant::None);
        assert!(matches!(pending, Err(Refusal { form: Form::Unmade(need), .. }) if need.item == w), "{pending:?}");
        world.drop_strict = StrictRow::Filed(None);
        let absent = findings(&fx, &b, f, root, &world, &decls, Plant::None);
        assert!(matches!(absent, Err(Refusal { form: Form::DropFactUnread { adt, fact: DropFact::Strict }, .. }) if adt == w), "{absent:?}");
        world.drop_strict = StrictRow::Filed(Some(&[true]));
    }
    findings(&fx, &b, f, root, &world, &decls, Plant::None)
}

#[test]
fn strict_need_survives_region_overlay_and_retry() {
    let checked = run_with_row(Some(&[true]), StrictRow::Unmade).expect("strict row filed on retry");
    assert!(checked.iter().any(|line| line.starts_with("borrow ")), "the destructor still keeps x borrowed: {checked:?}");
}

/// Class "an unanswered drop fact": the drop is related by the stricter reading and the
/// finding it makes refuses the body as `DropFactUnread`, never reported as the program's.
/// Removing the `unread(k, DropFact::Args)` call in lib.rs `pty_needs_drop_noting` and the
/// `coarse_step(.. DropFact::Args ..)` in `drop_positions` makes the first assert fail (the
/// finding comes back as `Ok`). CONTROL: every row answered and saying `W` drops `D`, the same
/// finding is the program's (`Ok`, non-empty); saying it does not, no finding.
#[test]
fn an_unread_drop_row_refuses_by_name_on_a_finding() {
    let unread = run_case(None, Some(&[false]));
    std::println!("drop_args unread: {unread:?}");
    assert!(
        matches!(unread, Err(Refusal { form: Form::DropFactUnread { fact: DropFact::Args, .. }, .. })),
        "{unread:?}"
    );
    let strict_unread = run_case(Some(&[true]), None);
    std::println!("drop_strict unread: {strict_unread:?}");
    assert!(
        matches!(strict_unread, Err(Refusal { form: Form::DropFactUnread { fact: DropFact::Strict, .. }, .. })),
        "an unread drop_strict row is the stricter reading (strict), noted; never glue: {strict_unread:?}"
    );
    let answered = run_case(Some(&[true]), Some(&[false])).expect("every row answered: checked");
    assert!(!answered.is_empty(), "W drops D: the borrow of x is live across mutate");
    assert_eq!(run_case(Some(&[false]), Some(&[false])), Ok(Vec::new()), "W drops nothing of D");
}

/// Class "a misaligned drop row": a row of another length than `W`'s one argument is a
/// malformed record, refused by name. Removing the `Some(_) => return Err(on_err(
/// DropWalkError::Malformed))` arm in `pty_needs_drop_noting` and `drop_row`'s length check
/// makes it fail (the row was read as absent: "every argument drops", a finding).
#[test]
fn a_misaligned_drop_row_is_refused() {
    let wrong = run_case(Some(&[true, true]), Some(&[false]));
    std::println!("drop_args misaligned: {wrong:?}");
    // Which refuses first, the drop walk or the drop's positions, is the lowering's order.
    assert!(
        matches!(
            wrong,
            Err(Refusal { form: Form::Malformed, .. })
                | Err(Refusal { form: Form::DropFactUnaligned { fact: DropFact::Args, row: 2, args: 1, .. }, .. })
        ),
        "{wrong:?}"
    );
    let wrong_strict = run_case(Some(&[true]), Some(&[false, false]));
    std::println!("drop_strict misaligned: {wrong_strict:?}");
    assert!(
        matches!(wrong_strict, Err(Refusal { form: Form::DropFactUnaligned { fact: DropFact::Strict, row: 2, args: 1, .. }, .. })),
        "{wrong_strict:?}"
    );
}

//! The consteval fixture's evaluator suite ported to `blaze-body-eval` (D119, rule 7).

use std::string::String;
use std::vec::Vec as StdVec;

use blaze_consteval::fixture::{World, int_of};
use blaze_consteval::{
    ConstError, ConstRecord, Intrinsic, Limits, Refusal,
};
use blaze_own::Alloc;
use blaze_typeck::PNode;

pub use crate::fixture_eval::FixtureEval;

mod byte_intrinsics;
mod core;
mod wide_floats;
mod ub_checks;
mod type_id;
mod transmute_unchecked;
mod read_via_copy;
mod needs_drop;
mod fn_fact;
mod dst_tail;
mod closure_fn_ptr;

/// A world with the intrinsics and the panic entry core's code reaches.
pub fn world() -> World {
    let mut w = World::new();
    let fx = &mut w.fx;
    let p0 = fx.param(0);
    let p1 = fx.param(1);
    let usize_ = fx.usize();
    let b = fx.ty(PNode::Bool);
    let pair = fx.tuple(&[p0, b]);
    w.intrinsic("size_of", 1, &[], usize_, Intrinsic::SizeOf);
    w.intrinsic("align_of", 1, &[], usize_, Intrinsic::AlignOf);
    w.intrinsic("transmute", 2, &[p0], p1, Intrinsic::Transmute);
    w.intrinsic("wrapping_add", 1, &[p0, p0], p0, Intrinsic::WrappingAdd);
    w.intrinsic("wrapping_sub", 1, &[p0, p0], p0, Intrinsic::WrappingSub);
    w.intrinsic("wrapping_mul", 1, &[p0, p0], p0, Intrinsic::WrappingMul);
    w.intrinsic("add_with_overflow", 1, &[p0, p0], pair, Intrinsic::AddWithOverflow);
    w.intrinsic("rotate_left", 1, &[p0, p0], p0, Intrinsic::RotateLeft);
    w.intrinsic("ctpop", 1, &[p0], p0, Intrinsic::Ctpop);
    w.intrinsic("ctlz", 1, &[p0], p0, Intrinsic::Ctlz);
    w.intrinsic("ctlz_nonzero", 1, &[p0], p0, Intrinsic::CtlzNonzero);
    w.intrinsic("cttz_nonzero", 1, &[p0], p0, Intrinsic::CttzNonzero);
    w.intrinsic("bswap", 1, &[p0], p0, Intrinsic::Bswap);
    w.intrinsic("saturating_sub", 1, &[p0, p0], p0, Intrinsic::SaturatingSub);
    w.panic_fn("panic_display", "&str");
    w
}

pub fn eval_int(w: &mut World, name: &str) -> Result<u128, String> {
    w.eval(name).map(int_of).map_err(|e| std::format!("{:?}", e.refusal))
}

pub fn refusal(w: &mut World, name: &str) -> String {
    match w.eval(name) {
        Ok(r) => panic!("`{name}` evaluated to {:?}, a refusal was expected", r),
        Err(e) => std::format!("{:?}", e.refusal),
    }
}

pub fn refused(ty: &str, body: &str) -> String {
    match int(ty, body) {
        Ok(v) => panic!("`{body}` evaluated to {v:#x}, a refusal was expected"),
        Err(e) => e,
    }
}

pub fn int(ty: &str, body: &str) -> Result<u128, String> {
    let mut w = world();
    w.konst("C", ty, body);
    w.build();
    eval_int(&mut w, "C")
}

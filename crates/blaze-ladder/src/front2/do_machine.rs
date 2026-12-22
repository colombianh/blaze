//! `.do` machine lowering from a checked front-end body through the one body lowering
//! (`keep_frontend_body`) into `blaze_body_build`'s zero-`Pin` machine builder.

use blaze_own::Alloc;
use blaze_typeck::{Checked, FnSig};
use blaze_build::{Adts, Built, Subst};
use blaze_typeck::ItemKey;

use crate::seam::FrontEnd;
use crate::front2::tables::task::keep_frontend_body;

pub use blaze_body_build::DoMachineError;

fn with_kept<'a, P: FrontEnd, R>(
    program: &P,
    fn_index: usize,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    alloc: Alloc<'a>,
    f: impl FnOnce(blaze_body::Kept<'_, Alloc<'a>>) -> Result<R, DoMachineError>,
) -> Result<R, DoMachineError> {
    let bytes = keep_frontend_body(program, fn_index, done, checked, alloc).map_err(|_| {
        DoMachineError::Build(blaze_body_build::BuildError::Malformed {
            stmt: None,
            what: "a `.do` machine body lower refused a construct",
        })
    })?;
    let aligned = blaze_body::kept::AlignedIn::copy_from(&bytes, alloc);
    let kept = blaze_body::kept::open(&aligned, alloc).map_err(|_| {
        DoMachineError::Build(blaze_body_build::BuildError::Malformed {
            stmt: None,
            what: "a `.do` machine body's kept record did not open",
        })
    })?;
    f(kept)
}

pub fn build_do_machine_body<'a, P: FrontEnd>(
    program: &P,
    fn_index: usize,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    _sig: &FnSig<'_>,
    subst: &mut Subst<'_, '_>,
    adts: &dyn Adts,
    grace_max_steps: u32,
    alloc: Alloc<'a>,
) -> Result<(blaze_lir::Func<Alloc<'a>>, blaze_lir::coroutine_machine::MachineShape), DoMachineError> {
    let owner = program.function(fn_index).key;
    with_kept(program, fn_index, done, checked, alloc, |kept| {
        blaze_body_build::build_do_machine_body(kept.verified(), kept.tys(), owner, subst, adts, grace_max_steps, alloc)
            .map_err(DoMachineError::Build)
    })
}

pub fn split_do_machine_body<'a, P: FrontEnd>(
    program: &P,
    fn_index: usize,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    _sig: &FnSig<'_>,
    subst: &mut Subst<'_, '_>,
    adts: &dyn Adts,
    grace_max_steps: u32,
    alloc: Alloc<'a>,
) -> Result<blaze_lir::coroutine_machine::MachineSplit<Alloc<'a>>, DoMachineError> {
    let owner = program.function(fn_index).key;
    with_kept(program, fn_index, done, checked, alloc, |kept| {
        blaze_body_build::split_do_machine_body(kept.verified(), kept.tys(), owner, subst, adts, grace_max_steps, alloc)
    })
}

pub fn split_do_machine_body_bounded<'a, P: FrontEnd>(
    program: &P,
    fn_index: usize,
    done: &Checked<'_>,
    checked: &[Option<Checked<'static>>],
    _sig: &FnSig<'_>,
    subst: &mut Subst<'_, '_>,
    adts: &dyn Adts,
    grace_max_steps: u32,
    budget: blaze_lir::coroutine_machine::MachineBudget,
    alloc: Alloc<'a>,
) -> Result<blaze_lir::coroutine_machine::MachineSplit<Alloc<'a>>, DoMachineError> {
    let owner = program.function(fn_index).key;
    with_kept(program, fn_index, done, checked, alloc, |kept| {
        blaze_body_build::split_do_machine_body_bounded(kept.verified(), kept.tys(), owner, subst, adts, grace_max_steps, budget, alloc)
    })
}

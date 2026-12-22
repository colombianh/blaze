//! A coroutine state's saved locals, as types: the recipe shared by the flow lowering, the
//! builder's state layout and the run's state laying. Moved here so the shared types leave
//! blaze-flow-lower before its deletion (D119 shared rehome).

use core::alloc::Allocator;

use blaze_own::Vec;
use blaze_typeck::{Mutbl, PTy};

use crate::LocalKind;

/// One saved local: its type in the body's record, whether it is a reference wrapper, and
/// what local it stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SavedLocal {
    pub ty: PTy,
    pub wrap: Option<Mutbl>,
    pub identity: LocalKind,
}

/// The saved locals of one async block, as types: the state's fields past the upvars.
pub struct StateRecipe<A: Allocator> {
    /// Per saved local past the arguments, in local order.
    pub saved: Vec<SavedLocal, A>,
    /// Pairwise storage-conflict bit matrix over `saved`.
    pub conflicts: Vec<u64, A>,
    /// The number of suspensions of the body.
    pub points: u32,
}

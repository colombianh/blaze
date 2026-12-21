//! The evaluator's sans-IO needs and the settling loop (consteval.md, "Records and cycles"):
//! kept apart from the old machine so the body evaluator and its drivers share them.

use blaze_own::{Alloc, Vec};
use blaze_typeck::{ItemKey, List};

use crate::error::{ConstError, Refusal};
use crate::record::ConstRecord;

/// What a record or body an evaluation lacks is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeedKind {
    /// Another constant's (or static's) value record: evaluate it first.
    Value,
    /// A body not checked yet: check it first.
    Body,
}

/// The one thing an evaluation stopped for: the item and its ground arguments (a list of the
/// caller's ground table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    pub kind: NeedKind,
    pub item: ItemKey,
    pub args: List,
}

/// What an evaluation entry gives.
pub type Outcome<'a> = blaze_query::Answer<ConstRecord<Alloc<'a>>, Need>;

/// A `ConstWorld` fact read on a path holding no gate proof (D225): a need reads as absent
/// (not proven, stricter, never looser); today's worlds never need on these paths.
pub fn fact_or_none<T>(answer: blaze_query::Answer<T, Need>) -> Option<T> {
    struct NoProof;
    impl blaze_query::Covers<Need> for NoProof {
        fn covers(&self, _need: &Need) -> bool {
            false
        }
    }
    answer.have_or_absent(&NoProof).ok().flatten()
}

/// An evaluation answer taken apart (D225): `Ok` the value, `Err(Some)` the need, `Err(None)`
/// an absence (evaluations answer have/need only; absence is a bug there).
pub fn fact_or_need<T>(answer: blaze_query::Answer<T, Need>) -> Result<T, Option<Need>> {
    struct NoProof;
    impl blaze_query::Covers<Need> for NoProof {
        fn covers(&self, _need: &Need) -> bool {
            false
        }
    }
    match answer.have_or_absent(&NoProof) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => Err(None),
        Err(blaze_query::GateGap::Uncovered(q)) => Err(Some(q)),
        Err(blaze_query::GateGap::Contradicted(q)) => Err(Some(q)),
    }
}

/// The sans-IO loop a driver runs to settle one constant and everything it needs, which names
/// a cycle (consteval.md, "Records and cycles"). The driver asks [`Settle::next`], evaluates it
/// and reports [`Settle::done`] or [`Settle::need`].
pub struct Settle<'a> {
    stack: Vec<Need, Alloc<'a>>,
    alloc: Alloc<'a>,
    depth: u32,
}

impl<'a> Settle<'a> {
    /// Settles `root`; needs nest at most `depth` deep (rule 18).
    pub fn new(root: Need, depth: u32, alloc: Alloc<'a>) -> Settle<'a> {
        let mut stack = Vec::new_in(alloc);
        stack.push(root);
        Settle { stack, alloc, depth }
    }

    /// The constant to evaluate now; `None` when the root is done.
    pub fn next(&self) -> Option<Need> {
        self.stack.last().copied()
    }

    /// The constant `next` gave is evaluated and its record stored.
    pub fn done(&mut self) {
        self.stack.pop();
    }

    /// The constant `next` gave needs `need` first. A value already being settled is a cycle:
    /// refused naming every constant on it.
    pub fn need(&mut self, need: Need) -> Result<(), ConstError<'a>> {
        if need.kind == NeedKind::Value {
            if let Some(first) = self
                .stack
                .iter()
                .position(|n| n.kind == NeedKind::Value && n.item == need.item && n.args == need.args)
            {
                let mut chain = Vec::new_in(self.alloc);
                for n in self.stack[first..].iter() {
                    chain.push(n.item);
                }
                chain.push(need.item);
                return Err(ConstError { constant: need.item, at: None, refusal: Refusal::Cycle { chain } });
            }
        }
        if self.stack.len() as u32 >= self.depth {
            return Err(ConstError { constant: need.item, at: None, refusal: Refusal::CallDepth { limit: self.depth } });
        }
        self.stack.push(need);
        Ok(())
    }
}

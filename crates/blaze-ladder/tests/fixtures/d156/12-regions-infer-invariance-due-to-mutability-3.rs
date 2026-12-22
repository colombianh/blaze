// D156 case 12 (regions/regions-infer-invariance-due-to-mutability-3.rs) -- reject
// Invariant<'r> passed and returned as Invariant<'static>: ADT invariance
// by declaration.

use std::cell::Cell;
use std::marker::PhantomData;

struct Invariant<'r> {
    _marker: PhantomData<Cell<&'r ()>>,
}

fn foo<'a>(x: Invariant<'a>) -> Invariant<'static> {
    x
}

fn main() {}

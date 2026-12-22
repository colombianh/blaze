// D156 case 43 (nll/ty-outlives/ty-param-fn.rs) -- reject
// Box<T> into Box<dyn Debug + 'a>: T: 'a from a where-clause or not
// (edition 2015..2021).

use std::fmt::Debug;

fn into_obj<'a, T>(x: Box<T>) -> Box<dyn Debug + 'a>
where
    T: Debug,
{
    x
}

fn main() {}

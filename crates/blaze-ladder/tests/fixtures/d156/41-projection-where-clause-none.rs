// D156 case 41 (nll/ty-outlives/projection-where-clause-none.rs) -- reject
// The twin of case 40 without the where-clause (and without T: 'a), so
// <T as MyTrait<'a>>::Output: 'a is not known.

trait MyTrait<'a> {
    type Output;
}

fn test<'a, T>()
where
    T: MyTrait<'a>,
{
    let _: &'a <T as MyTrait<'a>>::Output;
}

fn main() {}

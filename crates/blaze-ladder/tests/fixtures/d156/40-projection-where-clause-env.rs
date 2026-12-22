// D156 case 40 (nll/ty-outlives/projection-where-clause-env.rs) -- accept (check-pass)
// <T as MyTrait<'a>>::Output: 'a in the environment: no need to prove
// T: 'a.

trait MyTrait<'a> {
    type Output;
}

fn test<'a, T>()
where
    T: MyTrait<'a>,
    <T as MyTrait<'a>>::Output: 'a,
{
    let _: &'a <T as MyTrait<'a>>::Output;
}

fn main() {}

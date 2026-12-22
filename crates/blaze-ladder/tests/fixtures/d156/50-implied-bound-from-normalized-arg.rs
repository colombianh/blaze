// D156 case 50 (borrowck/implied-bound-from-normalized-arg.rs) -- accept (check-pass)
// test<'a, T>(_: <T as Ref<'a>>::Assoc): implied bounds of the normalized
// argument &'a T.

trait Ref<'a> {
    type Assoc;
}

impl<'a, T: 'a> Ref<'a> for T {
    type Assoc = &'a T;
}

fn test<'a, T>(x: <T as Ref<'a>>::Assoc) -> &'a T {
    x
}

fn main() {}

// D156 case 38 (nll/issue-112604-closure-output-normalize.rs) -- accept (check-pass)
// A closure whose output type is a GAT projection
// (<() as Trait>::Gat<'a>, i.e. for<'a> Trait<Gat<'a> = ()>) normalized.

trait Trait {
    type Gat<'a>;
}

impl Trait for () {
    type Gat<'a> = ();
}

fn with_closure<F>(f: F)
where
    F: for<'a> FnOnce(&'a u32) -> <() as Trait>::Gat<'a>,
{
    let v = 0u32;
    let _: () = f(&v);
}

fn main() {
    let c = |_x: &u32| ();
    with_closure(c);
}

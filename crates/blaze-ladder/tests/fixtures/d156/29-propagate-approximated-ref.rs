// D156 case 29 (nll/closure-requirements/propagate-approximated-ref.rs) -- reject
// A relation between two bound regions in a closure's signature
// propagated to the owner's free regions.

fn run<'x, F>(f: F) -> F
where
    F: for<'a, 'b> FnOnce(&'a &'b u32) -> &'a u32,
{
    let _ = core::marker::PhantomData::<&'x u32>;
    f
}

fn main() {
    let v = 0u32;
    let r = &v;
    let _ = run(|_a: &&u32| r);
}

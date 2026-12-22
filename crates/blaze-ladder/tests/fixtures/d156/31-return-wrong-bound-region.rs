// D156 case 31 (nll/closure-requirements/return-wrong-bound-region.rs) -- reject
// A closure returns its second argument where its signature says the first.

fn with_closure<F>(f: F)
where
    F: for<'a, 'b> FnOnce(&'a u32, &'b u32) -> &'a u32,
{
    let a = 0u32;
    let b = 0u32;
    let _ = f(&a, &b);
}

fn main() {
    with_closure(|_x: &u32, y: &u32| y);
}

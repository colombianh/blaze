// D156 case 34 (lifetimes/closure-must-return-bound-lifetime.rs) -- reject
// #52533: impl for<'a> FnOnce(&'a u32, &u32) -> &'a u32 given a closure
// returning the second argument.

fn take<F>(f: F)
where
    F: for<'a> FnOnce(&'a u32, &u32) -> &'a u32,
{
    let a = 0u32;
    let b = 0u32;
    let _ = f(&a, &b);
}

fn main() {
    take(|_x: &u32, y: &u32| y);
}

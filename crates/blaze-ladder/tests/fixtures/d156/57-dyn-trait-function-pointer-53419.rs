// D156 case 57 (lifetimes/dyn-trait-function-pointer-53419.rs) -- accept (check-pass)
// #53419: a dyn over a fn pointer type with a higher-ranked binder.

fn foo(_: &dyn for<'a> Fn(&'a u32) -> &'a u32) {}

fn main() {
    let f: for<'a> fn(&'a u32) -> &'a u32 = |x| x;
    foo(&f);
}

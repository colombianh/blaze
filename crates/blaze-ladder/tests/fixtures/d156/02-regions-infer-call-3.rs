// D156 case 02 (regions/regions-infer-call-3.rs) -- reject
// select<'r>(&'r isize, &'r isize) -> &'r isize called inside an
// F: FnOnce(&isize) -> T closure: the result escapes the binder.

fn select<'r>(x: &'r isize, y: &'r isize) -> &'r isize {
    if *x > *y { x } else { y }
}

fn apply<F, T>(f: F, input: &isize) -> T
where
    F: FnOnce(&isize) -> T,
{
    f(input)
}

fn main() {
    let local = 5isize;
    let out: &isize = apply(|x: &isize| select(x, &local), &local);
    println!("{}", out);
}

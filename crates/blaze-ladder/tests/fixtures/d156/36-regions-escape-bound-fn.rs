// D156 case 36 (borrowck/regions-escape-bound-fn.rs) -- reject
// The same as case 35 through with_int<F>(f: F) with an
// F: FnOnce(Option<&isize>) bound.

fn with_int<F>(f: F)
where
    F: for<'a> FnOnce(Option<&'a isize>),
{
    let v = 0isize;
    f(Some(&v));
}

fn main() {
    let mut slot: Option<&'static isize> = None;
    with_int(|arg| {
        slot = arg;
    });
}

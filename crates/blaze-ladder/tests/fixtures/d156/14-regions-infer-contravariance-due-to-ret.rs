// D156 case 14 (regions/regions-infer-contravariance-due-to-ret.rs) -- accept (run-pass)
// max<'r>(bi: &'r boxed_int, f: &'r isize): two arguments unify on one
// late-bound region.

fn max<'r>(bi: &'r isize, f: &'r isize) -> &'r isize {
    if *bi > *f { bi } else { f }
}

fn main() {
    let a = 10isize;
    let b = 20isize;
    let c = {
        let t = &a;
        max(t, &b)
    };
    println!("{}", c);
}

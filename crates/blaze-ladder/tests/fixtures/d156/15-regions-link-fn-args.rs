// D156 case 15 (regions/regions-link-fn-args.rs) -- accept (run-pass)
// with<'a, F: FnOnce(&'a Vec<isize>) -> &'a Vec<isize>>: early-bound 'a
// threaded through an F: Fn bound.

fn with<'a, F>(v: &'a Vec<isize>, f: F) -> &'a Vec<isize>
where
    F: FnOnce(&'a Vec<isize>) -> &'a Vec<isize>,
{
    f(v)
}

fn main() {
    let v = vec![1isize, 2, 3];
    let r = with(&v, |x: &Vec<isize>| x);
    println!("{:?}", r);
}

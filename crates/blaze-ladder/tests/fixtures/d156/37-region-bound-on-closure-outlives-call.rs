// D156 case 37 (regions/region-bound-on-closure-outlives-call.rs) -- reject
// call_rec<F: FnMut(usize) -> usize>: the closure called while borrowed by
// itself.

fn call_rec<F: FnMut(usize) -> usize>(mut f: F, x: usize) -> usize {
    let r = &mut f;
    f(x) + r(x)
}

fn main() {
    let mut c = |n: usize| n + 1;
    println!("{}", call_rec(&mut c, 1));
}

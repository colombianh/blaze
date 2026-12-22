// D156 case 01 (regions/regions-infer-call.rs) -- accept (run-pass)
// Calls takes_two(&isize, &isize) with two distinct caller lifetimes:
// fresh late-bound regions per call.

fn takes_two(x: &isize, y: &isize) -> isize {
    *x + *y
}

fn main() {
    let a = 22;
    let b = 44;
    let c = {
        let inner = &a;
        takes_two(inner, &b)
    };
    println!("{}", c);
}

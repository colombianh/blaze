// D156 case 35 (borrowck/regions-escape-unboxed-closure.rs) -- reject
// with_int(f: &mut dyn FnMut(&isize)): a closure stores its higher-ranked
// argument outside.

fn with_int(f: &mut dyn FnMut(&isize)) {
    let x = 0isize;
    f(&x);
}

fn main() {
    let mut slot: &isize = &0;
    let mut closure = |arg: &isize| {
        slot = arg;
    };
    with_int(&mut closure);
}

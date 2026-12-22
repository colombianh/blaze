// D156 case 27 (nll/closure-requirements/escape-argument-callee.rs) -- reject
// A closure stores its argument (anonymous 'a) into a longer-lived 'b
// spot: error inside the closure.

fn callee<'b>(target: &mut &'b u32) {
    let mut closure = |arg: &u32| {
        *target = arg;
    };
    let local = 0u32;
    closure(&local);
}

fn main() {
    let outer = 0u32;
    let mut slot: &u32 = &outer;
    callee(&mut slot);
}

// D156 case 28 (nll/closure-requirements/escape-argument.rs) -- reject
// A closure's argument escapes to its caller's local.

fn with_arg<F>(f: F)
where
    F: for<'a> FnOnce(&'a u32),
{
    let local = 0u32;
    f(&local);
}

fn main() {
    let outer = 0u32;
    let mut saved: &u32 = &outer;
    with_arg(|arg: &u32| {
        saved = arg;
    });
    println!("{}", saved);
}

// D156 case 16 (regions/regions-escape-method.rs) -- reject (run-rustfix)
// A method call whose type parameter would capture a region bound in the
// closure argument.

struct S;

impl S {
    fn store<T: 'static>(&self, _t: T) {}
}

fn with_closure<F: FnOnce(&isize)>(f: F) {
    let v = 0isize;
    f(&v);
}

fn main() {
    let s = S;
    with_closure(|x: &isize| {
        s.store(x);
    });
}

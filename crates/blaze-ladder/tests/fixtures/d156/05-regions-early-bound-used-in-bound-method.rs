// D156 case 05 (regions/regions-early-bound-used-in-bound-method.rs) -- accept (run-pass)
// Passing twin of case 03: a trait's early-bound lifetime is used
// correctly through a method.

trait Trait<'a> {
    fn get(&self) -> &'a isize;
}

struct S;

impl<'a> Trait<'a> for S {
    fn get(&self) -> &'a isize {
        static VALUE: isize = 22;
        &VALUE
    }
}

fn get<'a, 'b: 'a, T: Trait<'a>>(x: &'b T) -> &'a isize {
    x.get()
}

fn main() {
    let s = S;
    let r: &isize = get(&s);
    println!("{}", r);
}

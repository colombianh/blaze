// D156 case 51 (regions/region-object-lifetime-1.rs) -- accept (check-pass)
// borrowed<'a>(&'a self) -> &'a () called on a dyn receiver, one lifetime
// throughout.

trait Trait {
    fn borrowed<'a>(&'a self) -> &'a ();
}

impl Trait for () {
    fn borrowed<'a>(&'a self) -> &'a () {
        self
    }
}

fn foo<'a>(x: &'a dyn Trait) -> &'a () {
    x.borrowed()
}

fn main() {
    let x = ();
    let _ = foo(&x);
}

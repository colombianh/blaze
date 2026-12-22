// D156 case 52 (regions/region-object-lifetime-2.rs) -- reject
// The same as case 51 with two distinct lifetimes: the object's method
// result outlives the borrow.

trait Trait {
    fn borrowed<'a>(&'a self) -> &'a ();
}

impl Trait for () {
    fn borrowed<'a>(&'a self) -> &'a () {
        self
    }
}

fn foo<'a, 'b>(x: &'a dyn Trait, _y: &'b ()) -> &'b () {
    x.borrowed()
}

fn main() {}

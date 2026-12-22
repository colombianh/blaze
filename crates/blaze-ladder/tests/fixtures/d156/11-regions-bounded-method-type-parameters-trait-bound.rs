// D156 case 11 (regions/regions-bounded-method-type-parameters-trait-bound.rs) -- reject
// fn method<'y: 'x>(self, y: Inv<'y>) on a trait: clause from the trait's
// method with an invariant ADT.

struct Inv<'a> {
    _r: &'a mut &'a u32,
}

trait Trait<'x> {
    fn method<'y: 'x>(self, y: Inv<'y>);
}

fn call<'x, 'y, T: Trait<'x>>(t: T, y: Inv<'y>) {
    t.method(y);
}

fn main() {}

// D156 case 10 (regions/regions-bounded-method-type-parameters.rs) -- reject
// A method with a <'x, 'y: 'x> region bound checked at the call.

trait Trait {
    fn method<'x, 'y: 'x>(&self, x: &'x u32, y: &'y u32) -> &'x u32;
}

fn call<'a, 'b, T: Trait>(t: &T, x: &'a u32, y: &'b u32) -> &'a u32 {
    t.method(x, y)
}

fn main() {}

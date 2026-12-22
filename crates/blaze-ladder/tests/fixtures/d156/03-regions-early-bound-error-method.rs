// D156 case 03 (regions/regions-early-bound-error-method.rs) -- reject
// A trait method get(&self) -> &'a isize with an early-bound 'a from the
// trait is returned at a shorter lifetime 'b.

trait Trait<'a> {
    fn get(&self) -> &'a isize;
}

fn get<'a, 'b, T: Trait<'a>>(x: &'b T) -> &'b isize {
    x.get()
}

fn main() {}

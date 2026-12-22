// D156 case 04 (regions/regions-early-bound-error.rs) -- reject
// The same early-bound trait lifetime error through a type parameter T
// in a bound (&'a T).

trait Trait<'a> {
    fn get(&self) -> &'a isize;
}

fn get<'a, 'b, T: Trait<'a>>(x: &'b T, _y: &'a T) -> &'b isize {
    x.get()
}

fn main() {}

// D156 case 53 (regions/regions-close-object-into-object-2.rs) -- reject
// g<'a, T: 'static>(v: Box<dyn A<T> + 'a>) -> Box<dyn X + 'static>: the
// object's own region.

trait X {}

trait A<T>: X {}

fn g<'a, T: 'static>(v: Box<dyn A<T> + 'a>) -> Box<dyn X + 'static> {
    v
}

fn main() {}

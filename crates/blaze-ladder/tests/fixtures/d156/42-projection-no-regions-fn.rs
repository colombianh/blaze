// D156 case 42 (nll/ty-outlives/projection-no-regions-fn.rs) -- reject
// Box<dyn Anything + 'a> from x.next() of a T: Iterator: T::Item: 'a needed.

trait Anything {}

impl<T> Anything for T {}

fn collect<'a, T: Iterator>(x: &mut T) -> Box<dyn Anything + 'a> {
    let item = x.next().unwrap();
    Box::new(item)
}

fn main() {}

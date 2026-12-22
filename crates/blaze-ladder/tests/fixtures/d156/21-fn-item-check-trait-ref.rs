// D156 case 21 (borrowck/fn-item-check-trait-ref.rs) -- reject (check-fail)
// A method callable only for 'static values through the impl's implied
// T: 'static.

trait Consume {
    fn consume(self);
}

impl<T: 'static> Consume for T {
    fn consume(self) {}
}

fn call<'a>(x: &'a u32) {
    x.consume();
}

fn main() {}

// D156 case 49 (nll/user-annotations/normalization.rs) -- reject
// A &'static requirement visible only after normalizing <() as Foo>::Out.

trait Foo {
    type Out;
}

impl Foo for () {
    type Out = &'static u32;
}

fn bar<'a>(x: &'a u32) -> <() as Foo>::Out {
    x
}

fn main() {}

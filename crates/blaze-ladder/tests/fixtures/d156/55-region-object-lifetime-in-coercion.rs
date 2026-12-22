// D156 case 55 (regions/region-object-lifetime-in-coercion.rs) -- reject
// &[u8] coerced into Box<dyn Foo + 'static>.

trait Foo {}

impl Foo for &[u8] {}

fn foo<'a>(x: &'a [u8]) -> Box<dyn Foo + 'static> {
    Box::new(x)
}

fn main() {}

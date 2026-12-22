// D156 case 60 (nll/ty-outlives/impl-trait-captures.rs) -- reject
// foo<'a, T>(x: &T) -> impl Foo<'a>: an opaque's captures, the hidden
// type's region is not captured.

trait Foo<'a> {}

impl<'a, T> Foo<'a> for &'a T {}

fn foo<'a, 'b, T>(x: &'b T) -> impl Foo<'a> {
    x
}

fn main() {}

// D156 case 48 (regions/regions-implied-bounds-projection-gap-1.rs) -- reject
// The projection gap: T::Foo: 'x does not give T: 'x.

trait Trait {
    type Foo;
}

fn need<'x, T: 'x>() {}

fn test<'x, T>()
where
    T: Trait,
    <T as Trait>::Foo: 'x,
{
    need::<'x, T>();
}

fn main() {}

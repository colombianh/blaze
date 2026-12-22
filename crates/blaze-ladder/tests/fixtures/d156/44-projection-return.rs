// D156 case 44 (nll/projection-return.rs) -- accept (check-pass)
// fn foo() -> <() as Foo>::Bar: a return type normalized through the impl.

trait Foo {
    type Bar;
}

impl Foo for () {
    type Bar = u32;
}

fn foo() -> <() as Foo>::Bar {
    22
}

fn main() {
    let x: u32 = foo();
    println!("{}", x);
}

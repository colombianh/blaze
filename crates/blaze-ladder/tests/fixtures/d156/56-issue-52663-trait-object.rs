// D156 case 56 (nll/issue-52663-trait-object.rs) -- reject
// A method called on a Box<dyn Foo> built from a borrow of a local that
// dies.

trait Foo {
    fn foo(&self);
}

impl Foo for &u32 {
    fn foo(&self) {}
}

fn main() {
    let b = {
        let x = 0u32;
        let r = &x;
        let b: Box<dyn Foo> = Box::new(r);
        b
    };
    b.foo();
}

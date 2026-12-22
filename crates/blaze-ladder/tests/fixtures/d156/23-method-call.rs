// D156 case 23 (nll/user-annotations/method-call.rs) -- reject
// User-annotated method generics x.method::<&'static u32>(..) instantiated
// at the call.

struct Foo;

impl Foo {
    fn method<T>(&self, x: T) -> T {
        x
    }
}

fn main() {
    let x = 0u32;
    let r = &x;
    let _y: &'static u32 = Foo.method::<&'static u32>(r);
}

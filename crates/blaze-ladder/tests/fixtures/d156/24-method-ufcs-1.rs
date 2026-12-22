// D156 case 24 (nll/user-annotations/method-ufcs-1.rs) -- reject
// The same as case 23 via UFCS <_ as Bazoom<_>>::method::<_>(..).

trait Bazoom<T> {
    fn method<U>(&self, x: U) -> U;
}

impl<T> Bazoom<T> for () {
    fn method<U>(&self, x: U) -> U {
        x
    }
}

fn main() {
    let x = 0u32;
    let r = &x;
    let _y: &'static u32 = <() as Bazoom<()>>::method::<&'static u32>(&(), r);
}

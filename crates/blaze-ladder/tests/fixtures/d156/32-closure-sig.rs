// D156 case 32 (nll/user-annotations/closure-sig.rs) -- accept (check-pass)
// #104477: a closure's annotated signature in a method on Printer<'_, '_>.

struct Printer<'a, 'b>(&'a u32, &'b u32);

impl<'a, 'b> Printer<'a, 'b> {
    fn with_closure<F>(&self, f: F)
    where
        F: FnOnce(&u32) -> &u32,
    {
        let _ = f(self.0);
    }
}

fn make() {
    let (x, y) = (1u32, 2u32);
    let p: Printer<'_, '_> = Printer(&x, &y);
    p.with_closure(|v: &u32| -> &u32 { v });
}

fn main() {
    make();
}

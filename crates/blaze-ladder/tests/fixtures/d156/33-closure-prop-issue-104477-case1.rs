// D156 case 33 (regions/closure-prop-issue-104477-case1.rs) -- accept (check-pass)
// Closure propagation must not invent 'a: 'b between two non-local upper
// bounds ('a and 'b from the impl).

struct Printer<'a, 'b> {
    a: &'a u32,
    b: &'b u32,
}

impl<'a, 'b> Printer<'a, 'b> {
    fn print(&self) {
        let closure = |x: &'a u32, y: &'b u32| -> bool { *x > *y };
        let _ = closure(self.a, self.b);
    }
}

fn main() {
    let y = 2u32;
    let x = 1u32;
    let p = Printer { a: &x, b: &y };
    p.print();
}

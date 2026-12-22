// D156 case 59 (nll/relate_tys/hr-fn-aba-as-aaa.rs) -- accept (check-pass)
// Higher-ranked fn pointer upcast for<'a, 'b> fn(&'a, &'b) -> &'a to
// for<'a> fn(&'a, &'a) -> &'a (originally with -Zno-leak-check).

fn pick<'a, 'b>(x: &'a u32, _y: &'b u32) -> &'a u32 {
    x
}

fn upcast(
    f: for<'a, 'b> fn(&'a u32, &'b u32) -> &'a u32,
) -> for<'a> fn(&'a u32, &'a u32) -> &'a u32 {
    f
}

fn main() {
    let f: for<'a, 'b> fn(&'a u32, &'b u32) -> &'a u32 = pick;
    let _g: for<'a> fn(&'a u32, &'a u32) -> &'a u32 = upcast(f);
}

// D156 case 30 (nll/closure-requirements/region-lbr1-does-outlive-lbr2-because-implied-bound.rs) -- accept (check-pass)
// foo<'a, 'b>(x: &'a &'b u32) -> &'a u32: the implied 'b: 'a from the
// argument's type.

fn foo<'a, 'b>(x: &'a &'b u32) -> &'a u32 {
    x
}

fn main() {
    let v = 0u32;
    let r = &v;
    let out = foo(&r);
    let _ = out;
}

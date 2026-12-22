// D156 case 26 (regions/regions-infer-bound-from-trait.rs) -- reject
// check_bound<'a, A: 'a>(x: Inv<'a>, a: A): a type-outlives clause met (or
// not) by bounds inherited through traits.

struct Inv<'a> {
    _r: &'a mut &'a u32,
}

trait Bound: 'static {}

fn check_bound<'a, A: 'a>(_x: Inv<'a>, _a: A) {}

fn met<'a, T: Bound>(x: Inv<'a>, t: T) {
    check_bound(x, t);
}

fn not_met<'a, T>(x: Inv<'a>, t: T) {
    check_bound(x, t);
}

fn main() {}

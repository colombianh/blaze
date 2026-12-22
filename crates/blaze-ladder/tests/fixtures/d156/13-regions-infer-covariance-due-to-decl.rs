// D156 case 13 (regions/regions-infer-covariance-due-to-decl.rs) -- reject
// A covariant ADT used in a contravariant position.

struct Covariant<'r> {
    _r: &'r (),
}

fn shrink<'a>(g: fn(Covariant<'static>)) -> fn(Covariant<'a>) {
    g
}

fn main() {}

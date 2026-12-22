// D156 case 47 (regions/regions-assoc-type-region-bound-in-trait-not-met.rs) -- reject
// #20890: a trait's associated type region bound not met by the impl's
// value.

trait Trait<'a> {
    type Assoc: 'a;
}

struct S<'b> {
    _r: &'b u32,
}

impl<'a, 'b> Trait<'a> for S<'b> {
    type Assoc = &'b u32;
}

fn main() {}

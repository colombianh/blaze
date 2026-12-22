// D156 case 08 (regions/region-lifetime-bounds-on-fns-where-clause.rs) -- reject
// fn a<'a, 'b>(..) where 'b: 'a: the callee's where-clause becomes a
// requirement at the call.

fn a<'a, 'b>(x: &'a i32, _y: &'b i32) -> &'a i32
where
    'b: 'a,
{
    x
}

fn b<'a, 'b>(x: &'a i32, y: &'b i32) -> &'a i32 {
    a(x, y)
}

fn main() {}

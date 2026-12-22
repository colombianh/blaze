// D156 case 09 (regions/regions-lifetime-bounds-on-fns.rs) -- reject
// Same as case 08 with an inline 'b: 'a bound (early-bound by it).

fn a<'a, 'b: 'a>(x: &'a i32, _y: &'b i32) -> &'a i32 {
    x
}

fn b<'a, 'b>(x: &'a i32, y: &'b i32) -> &'a i32 {
    a(x, y)
}

fn main() {}

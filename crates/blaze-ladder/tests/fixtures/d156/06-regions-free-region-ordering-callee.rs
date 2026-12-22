// D156 case 06 (regions/regions-free-region-ordering-callee.rs) -- reject
// ordering1<'a, 'b>(x: &'a &'b usize) -> &'a usize: implied 'b: 'a from
// the argument type; ordering2 violates the implied ordering.

fn ordering1<'a, 'b>(x: &'a &'b usize) -> &'a usize {
    x
}

fn ordering2<'a, 'b>(x: &'a &'b usize) -> &'b usize {
    let y: &'a usize = x;
    y
}

fn main() {}

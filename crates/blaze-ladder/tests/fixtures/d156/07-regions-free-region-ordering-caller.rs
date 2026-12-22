// D156 case 07 (regions/regions-free-region-ordering-caller.rs) -- reject
// Caller side of case 06: building &'a &'b where 'b: 'a does not hold.

fn ordering1<'a, 'b>(x: &'a &'b usize) -> &'a usize {
    x
}

fn main() {
    let _a = 1usize;
    let r: &usize;
    {
        let b = 2usize;
        let inner = &b;
        r = ordering1(&inner);
    }
    println!("{}", r);
}

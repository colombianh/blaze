// D156 case 18 (lifetimes/lifetime-errors/ex3-both-anon-regions-using-fn-items.rs) -- reject
// foo(x: fn(&u8, &u8), y: Vec<&u8>, z: &u8): a push between two anonymous
// regions.

fn foo(_x: fn(&u8, &u8), mut y: Vec<&u8>, z: &u8) {
    y.push(z);
}

fn main() {}

// D156 case 19 (lifetimes/lifetime-errors/ex3-both-anon-regions-using-impl-items.rs) -- reject
// The same as case 18 as an impl method foo(x: &mut Vec<&u8>, y: &u8).

struct S;

impl S {
    fn foo(&self, x: &mut Vec<&u8>, y: &u8) {
        x.push(y);
    }
}

fn main() {}

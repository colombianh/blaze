// D156 case 17 (lifetimes/lifetime-errors/ex2a-push-one-existing-name-early-bound.rs) -- reject
// baz<'a, 'b, T>(x: &mut Vec<&'a T>, y: &'b T): x.push(y) fails through
// &mut invariance.

fn baz<'a, 'b, T>(x: &mut Vec<&'a T>, y: &'b T) {
    x.push(y);
}

fn main() {}

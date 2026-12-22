// D156 case 22 (borrowck/assign-op-invariance-lifetime.rs) -- reject
// #52126: += relates its LHS invariantly (an operator call through its
// trait method).

use std::ops::AddAssign;

struct Inv<'a> {
    r: &'a u32,
}

impl<'a> AddAssign<&'a u32> for Inv<'a> {
    fn add_assign(&mut self, other: &'a u32) {
        self.r = other;
    }
}

fn test<'a, 'b>(x: &mut Inv<'a>, y: &'b u32) {
    *x += y;
}

fn main() {}

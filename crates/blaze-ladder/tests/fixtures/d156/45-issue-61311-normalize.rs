// D156 case 45 (nll/issue-61311-normalize.rs) -- accept (check-pass)
// #61311: Self::Proj in an impl method's argument normalized (ICE
// regression).

trait Trait {
    type Proj;
    fn method(x: Self::Proj);
}

impl Trait for () {
    type Proj = u32;
    fn method(_x: Self::Proj) {}
}

fn call<T: Trait>(x: T::Proj) {
    T::method(x);
}

fn main() {
    call::<()>(22);
}

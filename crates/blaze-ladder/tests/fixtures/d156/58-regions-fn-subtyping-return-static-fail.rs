// D156 case 58 (regions/regions-fn-subtyping-return-static-fail.rs) -- reject
// Fn pointer subtyping: fn(&S) -> &S given where a 'static return is
// wanted.

struct S;

fn inner(x: &S) -> &S {
    x
}

fn bar() -> fn(&S) -> &'static S {
    inner
}

fn main() {}

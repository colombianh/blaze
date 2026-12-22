// D156 case 20 (borrowck/fn-item-check-type-params.rs) -- reject (check-fail)
// #104005: a fn item's type parameters' well-formedness (T: 'static hidden
// in an arg) checked at the call.

struct StaticArg<T: 'static> {
    _v: T,
}

fn foo<T>(_: StaticArg<T>) {}

fn take<'a>(r: &'a u32) {
    foo(StaticArg { _v: r });
}

fn main() {}

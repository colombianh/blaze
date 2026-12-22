// D156 case 25 (nll/user-annotations/adt-tuple-struct-calls.rs) -- reject
// Tuple-struct constructors as calls with annotated lifetimes.

struct SomeStruct<T>(T);

fn main() {
    let x = 0u32;
    let r = &x;
    let _s = SomeStruct::<&'static u32>(r);
}

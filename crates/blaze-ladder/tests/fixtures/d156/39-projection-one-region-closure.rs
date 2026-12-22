// D156 case 39 (nll/ty-outlives/projection-one-region-closure.rs) -- reject
// <T as Anything<'b>>::AssocType: 'a with no bounds in the trait: met only
// via T: 'a and 'b: 'a (which are not known here).

trait Anything<'b> {
    type AssocType;
}

fn test<'a, 'b, T: Anything<'b>>() {
    let closure = || {
        let _: &'a <T as Anything<'b>>::AssocType;
    };
    closure();
}

fn main() {}

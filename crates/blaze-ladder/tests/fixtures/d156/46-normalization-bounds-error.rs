// D156 case 46 (nll/normalization-bounds-error.rs) -- reject
// visit_seq<'d, 'a: 'd>() -> <&'a () as Visitor<'d>>::Value: the impl's
// bound ('d: 'a) checked when normalizing (Deserializer/Visitor shape).

trait Visitor<'de> {
    type Value;
}

impl<'de, 'a> Visitor<'de> for &'a ()
where
    'de: 'a,
{
    type Value = ();
}

trait Deserializer {
    fn visit_seq<'d, 'a: 'd>() -> <&'a () as Visitor<'d>>::Value;
}

struct S;

impl Deserializer for S {
    fn visit_seq<'d, 'a: 'd>() -> <&'a () as Visitor<'d>>::Value {}
}

fn main() {}

// D156 case 54 (regions/regions-close-param-into-object.rs) -- reject
// p1<T>(v: T) -> Box<dyn X + 'static> without T: 'static (four variants).

trait X {}

fn p1<T: X>(v: T) -> Box<dyn X + 'static> {
    Box::new(v)
}

fn p2<T: X + Clone>(v: T) -> Box<dyn X + 'static> {
    Box::new(v.clone())
}

fn p3<T: X + Clone>(v: &T) -> Box<dyn X + 'static> {
    Box::new(v.clone())
}

fn p4<T: X>(v: Option<T>) -> Box<dyn X + 'static> {
    Box::new(v.unwrap())
}

fn main() {}

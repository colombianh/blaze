//! D156 UI fixture matrix: 60 reconstructed UI cases (see fixtures/d156/EXPECTED.tsv and
//! crates/blaze-borrow/tests/ui-cases.md), checked through the real front2 + borrow check.

#![feature(allocator_api)]

use blaze_ladder::crates::{DirShelf, Inputs, Toolchain, UserCrate};
use blaze_ladder::front2::project::{BodyRef, ProjectWorld};
use blaze_ladder::front2::project_records::Listing;
use blaze_ladder::refusal::SourceFile;

const EDITION: &str = "blaze-2026.11";

struct Case {
    number: u32,
    accept: bool,
    name: &'static str,
    note: &'static str,
    text: &'static str,
}

const CASES: &[Case] = &[
    Case { number: 1, accept: true, name: "01-regions-infer-call.rs", note: "calls takes_two(&isize, &isize) with two distinct caller lifetimes: fresh late-bound regions per call", text: include_str!("fixtures/d156/01-regions-infer-call.rs") },
    Case { number: 2, accept: false, name: "02-regions-infer-call-3.rs", note: "select<'r>(&'r, &'r) -> &'r inside an F: FnOnce(&isize) -> T closure: result escapes the binder", text: include_str!("fixtures/d156/02-regions-infer-call-3.rs") },
    Case { number: 3, accept: false, name: "03-regions-early-bound-error-method.rs", note: "trait method get(&self) -> &'a isize with early-bound 'a from the trait, returned at a shorter lifetime", text: include_str!("fixtures/d156/03-regions-early-bound-error-method.rs") },
    Case { number: 4, accept: false, name: "04-regions-early-bound-error.rs", note: "the same through a type parameter T in a bound (&'a T)", text: include_str!("fixtures/d156/04-regions-early-bound-error.rs") },
    Case { number: 5, accept: true, name: "05-regions-early-bound-used-in-bound-method.rs", note: "passing twin of case 3: trait's early-bound lifetime used correctly through a method", text: include_str!("fixtures/d156/05-regions-early-bound-used-in-bound-method.rs") },
    Case { number: 6, accept: false, name: "06-regions-free-region-ordering-callee.rs", note: "ordering1<'a, 'b>(x: &'a &'b usize) -> &'a usize: implied 'b: 'a from an argument type and its violations", text: include_str!("fixtures/d156/06-regions-free-region-ordering-callee.rs") },
    Case { number: 7, accept: false, name: "07-regions-free-region-ordering-caller.rs", note: "caller side of case 6: building &'a &'b where 'b: 'a does not hold", text: include_str!("fixtures/d156/07-regions-free-region-ordering-caller.rs") },
    Case { number: 8, accept: false, name: "08-region-lifetime-bounds-on-fns-where-clause.rs", note: "fn a<'a, 'b>(..) where 'b: 'a: callee's where-clause becomes a requirement at the call", text: include_str!("fixtures/d156/08-region-lifetime-bounds-on-fns-where-clause.rs") },
    Case { number: 9, accept: false, name: "09-regions-lifetime-bounds-on-fns.rs", note: "same as case 8 with inline 'b: 'a bound (early-bound by it)", text: include_str!("fixtures/d156/09-regions-lifetime-bounds-on-fns.rs") },
    Case { number: 10, accept: false, name: "10-regions-bounded-method-type-parameters.rs", note: "method <'x, 'y: 'x> region bound checked at the call", text: include_str!("fixtures/d156/10-regions-bounded-method-type-parameters.rs") },
    Case { number: 11, accept: false, name: "11-regions-bounded-method-type-parameters-trait-bound.rs", note: "fn method<'y: 'x>(self, y: Inv<'y>) on a trait: clause from the trait's method, invariant ADT", text: include_str!("fixtures/d156/11-regions-bounded-method-type-parameters-trait-bound.rs") },
    Case { number: 12, accept: false, name: "12-regions-infer-invariance-due-to-mutability-3.rs", note: "Invariant<'r> passed and returned as Invariant<'static>: ADT invariance by declaration", text: include_str!("fixtures/d156/12-regions-infer-invariance-due-to-mutability-3.rs") },
    Case { number: 13, accept: false, name: "13-regions-infer-covariance-due-to-decl.rs", note: "covariant ADT used in a contravariant position", text: include_str!("fixtures/d156/13-regions-infer-covariance-due-to-decl.rs") },
    Case { number: 14, accept: true, name: "14-regions-infer-contravariance-due-to-ret.rs", note: "max<'r>(bi: &'r boxed_int, f: &'r isize): two arguments unify on one late-bound region", text: include_str!("fixtures/d156/14-regions-infer-contravariance-due-to-ret.rs") },
    Case { number: 15, accept: true, name: "15-regions-link-fn-args.rs", note: "with<'a, F: FnOnce(&'a Vec<isize>) -> &'a Vec<isize>>: early-bound 'a through an F: Fn bound", text: include_str!("fixtures/d156/15-regions-link-fn-args.rs") },
    Case { number: 16, accept: false, name: "16-regions-escape-method.rs", note: "method call whose type parameter captures a region bound in the closure argument (run-rustfix)", text: include_str!("fixtures/d156/16-regions-escape-method.rs") },
    Case { number: 17, accept: false, name: "17-ex2a-push-one-existing-name-early-bound.rs", note: "baz<'a, 'b, T>(x: &mut Vec<&'a T>, y: &T): x.push(y) through &mut invariance", text: include_str!("fixtures/d156/17-ex2a-push-one-existing-name-early-bound.rs") },
    Case { number: 18, accept: false, name: "18-ex3-both-anon-regions-using-fn-items.rs", note: "foo(x: fn(&u8, &u8), y: Vec<&u8>, z: &u8): a push between two anonymous regions", text: include_str!("fixtures/d156/18-ex3-both-anon-regions-using-fn-items.rs") },
    Case { number: 19, accept: false, name: "19-ex3-both-anon-regions-using-impl-items.rs", note: "the same as an impl method foo(x: &mut Vec<&u8>, y: &u8)", text: include_str!("fixtures/d156/19-ex3-both-anon-regions-using-impl-items.rs") },
    Case { number: 20, accept: false, name: "20-fn-item-check-type-params.rs", note: "#104005: fn item's type parameters' well-formedness (T: 'static hidden in an arg) checked at the call", text: include_str!("fixtures/d156/20-fn-item-check-type-params.rs") },
    Case { number: 21, accept: false, name: "21-fn-item-check-trait-ref.rs", note: "method callable only for 'static values through the impl's implied T: 'static", text: include_str!("fixtures/d156/21-fn-item-check-trait-ref.rs") },
    Case { number: 22, accept: false, name: "22-assign-op-invariance-lifetime.rs", note: "#52126: += relates its LHS invariantly (operator call through its trait method)", text: include_str!("fixtures/d156/22-assign-op-invariance-lifetime.rs") },
    Case { number: 23, accept: false, name: "23-method-call.rs", note: "user-annotated method generics x.method::<&'static u32>(..) instantiated at the call", text: include_str!("fixtures/d156/23-method-call.rs") },
    Case { number: 24, accept: false, name: "24-method-ufcs-1.rs", note: "same via UFCS <_ as Bazoom<_>>::method::<_>(..)", text: include_str!("fixtures/d156/24-method-ufcs-1.rs") },
    Case { number: 25, accept: false, name: "25-adt-tuple-struct-calls.rs", note: "tuple-struct constructors as calls with annotated lifetimes (SomeStruct::<&'static u32>(..))", text: include_str!("fixtures/d156/25-adt-tuple-struct-calls.rs") },
    Case { number: 26, accept: false, name: "26-regions-infer-bound-from-trait.rs", note: "check_bound<'a, A: 'a>(x: Inv<'a>, a: A): type-outlives clause met or not by bounds inherited through traits", text: include_str!("fixtures/d156/26-regions-infer-bound-from-trait.rs") },
    Case { number: 27, accept: false, name: "27-escape-argument-callee.rs", note: "closure stores its argument (anonymous 'a) into a longer-lived 'b spot: error inside the closure", text: include_str!("fixtures/d156/27-escape-argument-callee.rs") },
    Case { number: 28, accept: false, name: "28-escape-argument.rs", note: "closure's argument escapes to its caller's local", text: include_str!("fixtures/d156/28-escape-argument.rs") },
    Case { number: 29, accept: false, name: "29-propagate-approximated-ref.rs", note: "relation between two bound regions in a closure's signature propagated to the owner's free regions", text: include_str!("fixtures/d156/29-propagate-approximated-ref.rs") },
    Case { number: 30, accept: true, name: "30-region-lbr1-does-outlive-lbr2-because-implied-bound.rs", note: "foo<'a, 'b>(x: &'a &'b u32) -> &'a u32: implied 'b: 'a from the argument's type", text: include_str!("fixtures/d156/30-region-lbr1-does-outlive-lbr2-because-implied-bound.rs") },
    Case { number: 31, accept: false, name: "31-return-wrong-bound-region.rs", note: "closure returns its second argument where its signature says the first", text: include_str!("fixtures/d156/31-return-wrong-bound-region.rs") },
    Case { number: 32, accept: true, name: "32-closure-sig.rs", note: "#104477: closure's annotated signature in a method on Printer<'_, '_>", text: include_str!("fixtures/d156/32-closure-sig.rs") },
    Case { number: 33, accept: true, name: "33-closure-prop-issue-104477-case1.rs", note: "#104477 case 1: closure propagation must not invent 'a: 'b between two non-local upper bounds", text: include_str!("fixtures/d156/33-closure-prop-issue-104477-case1.rs") },
    Case { number: 34, accept: false, name: "34-closure-must-return-bound-lifetime.rs", note: "#52533: impl for<'a> FnOnce(&'a u32, &u32) -> &'a u32 given a closure returning the second argument", text: include_str!("fixtures/d156/34-closure-must-return-bound-lifetime.rs") },
    Case { number: 35, accept: false, name: "35-regions-escape-unboxed-closure.rs", note: "with_int(f: &mut dyn FnMut(&isize)): closure stores its higher-ranked argument outside", text: include_str!("fixtures/d156/35-regions-escape-unboxed-closure.rs") },
    Case { number: 36, accept: false, name: "36-regions-escape-bound-fn.rs", note: "same through with_int<F>(f: F) with F: FnOnce(Option<&isize>) bound", text: include_str!("fixtures/d156/36-regions-escape-bound-fn.rs") },
    Case { number: 37, accept: false, name: "37-region-bound-on-closure-outlives-call.rs", note: "call_rec<F: FnMut(usize) -> usize>: closure called while borrowed by itself", text: include_str!("fixtures/d156/37-region-bound-on-closure-outlives-call.rs") },
    Case { number: 38, accept: true, name: "38-issue-112604-closure-output-normalize.rs", note: "closure whose output type is a GAT projection (for<'a> Trait<Gat<'a> = ()>) normalized", text: include_str!("fixtures/d156/38-issue-112604-closure-output-normalize.rs") },
    Case { number: 39, accept: false, name: "39-projection-one-region-closure.rs", note: "<T as Anything<'b>>::AssocType: 'a with no bounds in the trait: met only via T: 'a and 'b: 'a", text: include_str!("fixtures/d156/39-projection-one-region-closure.rs") },
    Case { number: 40, accept: true, name: "40-projection-where-clause-env.rs", note: "<T as MyTrait<'a>>::Output: 'a in the environment: no need to prove T: 'a", text: include_str!("fixtures/d156/40-projection-where-clause-env.rs") },
    Case { number: 41, accept: false, name: "41-projection-where-clause-none.rs", note: "twin of case 40 without the where-clause: T: 'a is not known", text: include_str!("fixtures/d156/41-projection-where-clause-none.rs") },
    Case { number: 42, accept: false, name: "42-projection-no-regions-fn.rs", note: "Box<dyn Anything + 'a> from x.next() of a T: Iterator: T::Item: 'a needed", text: include_str!("fixtures/d156/42-projection-no-regions-fn.rs") },
    Case { number: 43, accept: false, name: "43-ty-param-fn.rs", note: "Box<T> into Box<dyn Debug + 'a>: T: 'a from a where-clause or not (edition 2015..2021)", text: include_str!("fixtures/d156/43-ty-param-fn.rs") },
    Case { number: 44, accept: true, name: "44-projection-return.rs", note: "fn foo() -> <() as Foo>::Bar: return type normalized through the impl", text: include_str!("fixtures/d156/44-projection-return.rs") },
    Case { number: 45, accept: true, name: "45-issue-61311-normalize.rs", note: "#61311: Self::Proj in an impl method's argument normalized (ICE regression)", text: include_str!("fixtures/d156/45-issue-61311-normalize.rs") },
    Case { number: 46, accept: false, name: "46-normalization-bounds-error.rs", note: "visit_seq<'d, 'a: 'd>() -> <&'a () as Visitor<'d>>::Value: impl's bound checked when normalizing", text: include_str!("fixtures/d156/46-normalization-bounds-error.rs") },
    Case { number: 47, accept: false, name: "47-regions-assoc-type-region-bound-in-trait-not-met.rs", note: "#20890: trait's associated type region bound not met by the impl's value", text: include_str!("fixtures/d156/47-regions-assoc-type-region-bound-in-trait-not-met.rs") },
    Case { number: 48, accept: false, name: "48-regions-implied-bounds-projection-gap-1.rs", note: "projection gap: T::Foo: 'x does not give T: 'x", text: include_str!("fixtures/d156/48-regions-implied-bounds-projection-gap-1.rs") },
    Case { number: 49, accept: false, name: "49-normalization.rs", note: "a &'static requirement visible only after normalizing <() as Foo>::Out", text: include_str!("fixtures/d156/49-normalization.rs") },
    Case { number: 50, accept: true, name: "50-implied-bound-from-normalized-arg.rs", note: "test<'a, T>(_: <T as Ref<'a>>::Assoc): implied bounds of the normalized argument &'a T", text: include_str!("fixtures/d156/50-implied-bound-from-normalized-arg.rs") },
    Case { number: 51, accept: true, name: "51-region-object-lifetime-1.rs", note: "borrowed<'a>(&'a self) -> &'a () called on a dyn receiver, one lifetime throughout", text: include_str!("fixtures/d156/51-region-object-lifetime-1.rs") },
    Case { number: 52, accept: false, name: "52-region-object-lifetime-2.rs", note: "same with two distinct lifetimes: the object's method result outlives the borrow", text: include_str!("fixtures/d156/52-region-object-lifetime-2.rs") },
    Case { number: 53, accept: false, name: "53-regions-close-object-into-object-2.rs", note: "g<'a, T: 'static>(v: Box<dyn A<T> + 'a>) -> Box<dyn X + 'static>: the object's own region", text: include_str!("fixtures/d156/53-regions-close-object-into-object-2.rs") },
    Case { number: 54, accept: false, name: "54-regions-close-param-into-object.rs", note: "p1<T>(v: T) -> Box<dyn X + 'static> without T: 'static (four variants)", text: include_str!("fixtures/d156/54-regions-close-param-into-object.rs") },
    Case { number: 55, accept: false, name: "55-region-object-lifetime-in-coercion.rs", note: "&[u8] coerced into Box<dyn Foo + 'static>", text: include_str!("fixtures/d156/55-region-object-lifetime-in-coercion.rs") },
    Case { number: 56, accept: false, name: "56-issue-52663-trait-object.rs", note: "a method called on a Box<dyn Foo> built from a borrow of a local that dies", text: include_str!("fixtures/d156/56-issue-52663-trait-object.rs") },
    Case { number: 57, accept: true, name: "57-dyn-trait-function-pointer-53419.rs", note: "#53419: a dyn over a fn pointer type with a higher-ranked binder", text: include_str!("fixtures/d156/57-dyn-trait-function-pointer-53419.rs") },
    Case { number: 58, accept: false, name: "58-regions-fn-subtyping-return-static-fail.rs", note: "fn pointer subtyping: fn(&S) -> &S given where a 'static return is wanted", text: include_str!("fixtures/d156/58-regions-fn-subtyping-return-static-fail.rs") },
    Case { number: 59, accept: true, name: "59-hr-fn-aba-as-aaa.rs", note: "higher-ranked fn pointer upcast for<'a, 'b> fn(&'a, &'b) -> &'a to for<'a> fn(&'a, &'a) -> &'a (-Zno-leak-check)", text: include_str!("fixtures/d156/59-hr-fn-aba-as-aaa.rs") },
    Case { number: 60, accept: false, name: "60-impl-trait-captures.rs", note: "foo<'a, T>(x: &T) -> impl Foo<'a>: opaque captures, the hidden type's region not captured", text: include_str!("fixtures/d156/60-impl-trait-captures.rs") },
];

fn d156_ui_case_matrix_part(part: usize, parts: usize) {
    let heap = blaze_own::testing::heap();
    let home = std::env::var("HOME").expect("HOME is set");
    let shelf = format!("{home}/{}", blaze_paths::home::TOOLCHAIN);
    let tc = Toolchain::open(&mut DirShelf::new(shelf)).unwrap_or_else(|e| panic!("the toolchain: {e}"));
    let edition = edition::PackageEdition::of_manifest(EDITION).expect("a known edition");
    let mut mismatches = std::vec::Vec::new();
    let mut accepted_count = 0u32;
    let mut rejected_count = 0u32;
    for (idx, case) in CASES.iter().enumerate() {
        if idx % parts != part { continue; }
        let root = format!("/d156-{}/src/main.rs", case.number);
        let files = [(root.clone(), case.text.to_string())];
        let user = UserCrate {
            name: "d156_ui",
            dir: "/d156/",
            root: &root,
            files: &files,
            edition,
            panic: blaze_build::Panic::Unwind,
        };
        let inputs = match Inputs::new(&user, &tc) {
            Ok(i) => i,
            Err(e) => {
                mismatches.push(format!("#{} {}: Inputs::new failed: {e:?}", case.number, case.name));
                continue;
            }
        };
        let crates = inputs.crates();
        let names = match inputs.resolve(&crates, blaze_own::testing::bump()) {
            Ok(n) => n,
            Err(e) => {
                mismatches.push(format!("#{} {}: resolve failed: {e:?}", case.number, case.name));
                continue;
            }
        };
        let sources = [SourceFile { path: "src/main.rs", text: case.text }];
        let frame = blaze_mem::Frame::new(blaze_mem::tag::Tag::Infer).expect("frame");
        let mut world = match ProjectWorld::new(&names, &frame, &sources, heap.alloc()) {
            Ok(w) => w,
            Err(e) => {
                mismatches.push(format!("#{} {}: ProjectWorld::new failed: {e:?}", case.number, case.name));
                continue;
            }
        };
        let bodies = world.listed_with(Listing::FnsAndInitializers, heap.alloc());
        let mut accepted = true;
        let mut why = std::string::String::new();
        for listed in bodies.iter() {
            let body: BodyRef<'_> = listed.body;
            let (types, borrows) = world.check_borrows(body, heap.alloc());
            if !types.is_clean() || !borrows.is_clean() {
                accepted = false;
                let _ = core::fmt::Write::write_fmt(
                    &mut why,
                    format_args!(" body {:?}: types={:?} borrows={:?};", body, types.refused, borrows.refused),
                );
            }
        }
        if accepted == case.accept {
            if accepted { accepted_count += 1; } else { rejected_count += 1; }
        } else {
            mismatches.push(format!(
                "#{} {}: expected {} got {} ({}){}",
                case.number,
                case.name,
                if case.accept { "accept" } else { "reject" },
                if accepted { "accept" } else { "reject" },
                case.note,
                why
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "D156 UI matrix: {} accept, {} reject matched; {} mismatches:\n{}",
        accepted_count,
        rejected_count,
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn d156_ui_60_case_matrix() { d156_ui_case_matrix_part(0, 8); }

#[test]
fn d156_ui_60_case_matrix_part2() { d156_ui_case_matrix_part(1, 8); }

#[test]
fn d156_ui_60_case_matrix_part3() { d156_ui_case_matrix_part(2, 8); }

#[test]
fn d156_ui_60_case_matrix_part4() { d156_ui_case_matrix_part(3, 8); }

#[test]
fn d156_ui_60_case_matrix_part5() { d156_ui_case_matrix_part(4, 8); }

#[test]
fn d156_ui_60_case_matrix_part6() { d156_ui_case_matrix_part(5, 8); }

#[test]
fn d156_ui_60_case_matrix_part7() { d156_ui_case_matrix_part(6, 8); }

#[test]
fn d156_ui_60_case_matrix_part8() { d156_ui_case_matrix_part(7, 8); }

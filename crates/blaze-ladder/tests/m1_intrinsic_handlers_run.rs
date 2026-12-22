//! Special table intrinsics in the production body builder (const_eval_select, catch_unwind,
//! validity assertions, diverging unreachable/abort_immediate) build and run from a small
//! #![no_core] program. Cases run in order and print their markers so a crash names its case.

use blaze_ladder::refusal::SourceFile;
use blaze_ladder::run::{NewFront, run};

const NEW: NewFront<'static> = NewFront {
    package: "m1-intrinsics",
    edition: "blaze-2026.11",
    shelf: None,
    overflow: blaze_build::OverflowChecks::Off,
};

const HEAD: &str = r#"#![feature(no_core, lang_items, intrinsics, rustc_attrs)]
#![no_core]
#![no_main]

#[lang = "sized"]
trait Sized {}

#[lang = "copy"]
trait Copy {}

impl Copy for u8 {}
impl Copy for u32 {}
impl Copy for u64 {}

#[rustc_intrinsic]
const fn const_eval_select<ARG, F, G, RET>(arg: ARG, c: F, r: G) -> RET;

#[rustc_intrinsic]
const fn assert_inhabited<T>();

#[rustc_intrinsic]
const fn unreachable() -> !;

#[rustc_intrinsic]
const fn abort_immediate() -> !;

#[rustc_intrinsic]
unsafe fn catch_unwind(
    try_fn: unsafe fn(*mut u8),
    data: *mut u8,
    catch_fn: unsafe fn(*mut u8, *mut u8),
) -> bool;

#[lang = "panic_nounwind"]
fn panic_nounwind(_msg: &'static str) -> ! {
    unreachable()
}

const fn ces_const(_a: u32, _b: u64) -> u32 {
    100u32
}

fn ces_rt(a: u32, b: u64) -> u32 {
    a + b as u32
}

fn use_ces(x: u32) -> u32 {
    const_eval_select((x, 1u64), ces_const, ces_rt)
}

fn checked() -> u32 {
    assert_inhabited::<u32>();
    7u32
}

unsafe fn try_fn(data: *mut u8) {
    *data = 9u8;
}

unsafe fn catch_fn(_data: *mut u8, _ex: *mut u8) {}

fn run_catch() -> u32 {
    let mut data: u32 = 0u32;
    let caught = unsafe { catch_unwind(try_fn, &mut data as *mut u32 as *mut u8, catch_fn) };
    if caught {
        200u32
    } else {
        data
    }
}

fn never_unreachable() -> ! {
    unreachable()
}

fn never_abort() -> ! {
    abort_immediate()
}
"#;

const BASIC: &str = r#"
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    42
}
"#;

const CONST_EVAL: &str = r#"
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    use_ces(5u32) as i32
}
"#;

const VALIDITY: &str = r#"
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checked() as i32
}
"#;

const VALIDITY_UNINHABITED: &str = r#"
enum Void {}

fn impossible() {
    assert_inhabited::<Void>();
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let d = 4u32;
    if d == 250u32 {
        impossible();
    }
    5
}
"#;

const CATCH_ABORT: &str = r#"
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    run_catch() as i32
}
"#;

const DIVERGING: &str = r#"
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let d = 4u32;
    if d == 250u32 {
        never_unreachable();
    }
    if d == 251u32 {
        never_abort();
    }
    4
}
"#;

const COMBINED: &str = r#"
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let a = use_ces(5u32);
    let b = checked();
    let c = run_catch();
    let d = 4u32;
    if d == 250u32 {
        never_unreachable();
    }
    if d == 251u32 {
        never_abort();
    }
    (a + b + c) as i32
}
"#;

#[test]
fn special_intrinsics_build_and_run() {
    for (name, body, want) in [
        ("basic", BASIC, 42u8),
        ("const_eval", CONST_EVAL, 6u8),
        ("validity", VALIDITY, 7u8),
        ("validity_uninhabited", VALIDITY_UNINHABITED, 5u8),
        ("catch_abort", CATCH_ABORT, 9u8),
        ("diverging", DIVERGING, 4u8),
        ("combined", COMBINED, 22u8),
    ] {
        eprintln!("CASE {name} start");
        let text = [HEAD, body].concat();
        let files = [SourceFile { path: "src/main.rs", text: &text }];
        let got = run(&files, "src/main.rs", None, NEW, blaze_own::testing::heap().shared()).map_err(|e| format!("{e}"));
        eprintln!("CASE {name} got {got:?}");
        assert_eq!(got, Ok(want), "case {name}: {got:?}");
    }
}

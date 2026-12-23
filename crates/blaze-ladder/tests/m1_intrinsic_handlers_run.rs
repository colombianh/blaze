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

const HEAD: &str = r#"#![feature(no_core, lang_items, intrinsics, rustc_attrs, repr_simd)]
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

/// Target intrinsics the launcher build reaches: the aarch64 barrier, NEON table lookups
/// (tbl1..=tbl4 at v16i8), the pairwise unsigned maximum (vpmaxq_u8), and a scalar narrowing
/// shift (sqshrn.i32). Each is built by the production body builder and run natively.
const TARGET_BODY: &str = r#"
#[repr(simd)]
struct U8x16([u8; 16]);

impl Copy for U8x16 {}
impl Copy for i32 {}
impl Copy for i64 {}

#[lang = "panic_bounds_check"]
fn panic_bounds_check(_index: usize, _len: usize) -> ! {
    loop {}
}

unsafe extern "llvm-intrinsic" {
    #[link_name = "llvm.aarch64.isb"]
    fn isb(_: i32);
    #[link_name = "llvm.aarch64.neon.tbl1.v16i8"]
    fn tbl1(a: U8x16, b: U8x16) -> U8x16;
    #[link_name = "llvm.aarch64.neon.tbl2.v16i8"]
    fn tbl2(a: U8x16, b: U8x16, c: U8x16) -> U8x16;
    #[link_name = "llvm.aarch64.neon.tbl3.v16i8"]
    fn tbl3(a: U8x16, b: U8x16, c: U8x16, d: U8x16) -> U8x16;
    #[link_name = "llvm.aarch64.neon.tbl4.v16i8"]
    fn tbl4(a: U8x16, b: U8x16, c: U8x16, d: U8x16, e: U8x16) -> U8x16;
    #[link_name = "llvm.aarch64.neon.umaxp.v16i8"]
    fn umaxp(a: U8x16, b: U8x16) -> U8x16;
    #[link_name = "llvm.aarch64.neon.sqshrn.i32"]
    fn sqshrn(a: i64, n: i32) -> i32;
}

#[inline(never)]
fn v(bytes: [u8; 16]) -> U8x16 {
    U8x16(bytes)
}

fn check() -> i32 {
    unsafe {
    isb(15);
    let table = v([10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25]);
    let idx = v([15, 0, 16, 255, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    let t1 = tbl1(table, idx);
    if t1.0[0] != 25 || t1.0[1] != 10 || t1.0[2] != 0 || t1.0[3] != 0 || t1.0[4] != 11 || t1.0[15] != 22 {
        return 11;
    }
    let a = v([1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
    let b = v([2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2]);
    let c = v([3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3]);
    let d = v([4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4]);
    let ti = v([0, 15, 16, 31, 32, 47, 48, 63, 64, 255, 0, 0, 0, 0, 0, 0]);
    let t2 = tbl2(a, b, ti);
    if t2.0[0] != 1 || t2.0[1] != 1 || t2.0[2] != 2 || t2.0[3] != 2 || t2.0[4] != 0 || t2.0[5] != 0 {
        return 12;
    }
    let t3 = tbl3(a, b, c, ti);
    if t3.0[0] != 1 || t3.0[2] != 2 || t3.0[4] != 3 || t3.0[6] != 0 || t3.0[8] != 0 {
        return 13;
    }
    let t4 = tbl4(a, b, c, d, ti);
    if t4.0[0] != 1 || t4.0[2] != 2 || t4.0[4] != 3 || t4.0[6] != 4 || t4.0[8] != 0 || t4.0[9] != 0 {
        return 14;
    }
    let p = v([1, 5, 2, 8, 3, 3, 4, 9, 6, 7, 0, 2, 10, 11, 12, 13]);
    let q = v([14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29]);
    let m = umaxp(p, q);
    if m.0[0] != 5 || m.0[1] != 8 || m.0[2] != 3 || m.0[3] != 9 || m.0[4] != 7 || m.0[5] != 2 || m.0[6] != 11 || m.0[7] != 13
        || m.0[8] != 15 || m.0[9] != 17 || m.0[10] != 19 || m.0[11] != 21 || m.0[12] != 23 || m.0[13] != 25 || m.0[14] != 27 || m.0[15] != 29
    {
        return 15;
    }
    if sqshrn(1i64 << 40, 16) != 16777216 {
        return 16;
    }
    if sqshrn(1i64 << 40, 8) != 2147483647 {
        return 17;
    }
    42
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    check()
}
"#;

#[test]
fn target_intrinsics_build_and_run() {
    let text = [HEAD, TARGET_BODY].concat();
    let files = [SourceFile { path: "src/main.rs", text: &text }];
    let got = run(&files, "src/main.rs", None, NEW, blaze_own::testing::heap().shared()).map_err(|e| format!("{e}"));
    assert_eq!(got, Ok(42), "target intrinsics: {got:?}");
}

/// A slice element's drop place: resolving `self.bufs[at]` after an overloaded `DerefMut`
/// must clear the slice's length metadata so `drop_in_place::<T>` receives a thin pointer.
const SLICE_ELEMENT_DROP_BODY: &str = r#"#![feature(no_core, lang_items, rustc_attrs, unboxed_closures)]
#![no_core]
#![no_main]
#![allow(internal_features)]

#[lang = "pointee_sized"]
trait PointeeSized {}
#[lang = "meta_sized"]
trait MetaSized: PointeeSized {}
#[lang = "sized"]
trait Sized: MetaSized {}
#[lang = "copy"]
trait Copy {}
impl Copy for u8 {}
impl Copy for u32 {}
impl Copy for i32 {}
impl Copy for usize {}
impl Copy for bool {}
impl Copy for Errno {}
impl<T: PointeeSized> Copy for *const T {}
impl<T: PointeeSized> Copy for *mut T {}
#[lang = "tuple_trait"]
trait Tuple {}
#[lang = "fn_once"]
#[rustc_paren_sugar]
trait FnOnce<Args: Tuple> {
    #[lang = "fn_once_output"]
    type Output;
    extern "rust-call" fn call_once(self, args: Args) -> Self::Output;
}
#[lang = "fn_mut"]
#[rustc_paren_sugar]
trait FnMut<Args: Tuple>: FnOnce<Args> {
    extern "rust-call" fn call_mut(&mut self, args: Args) -> Self::Output;
}
#[lang = "fn"]
#[rustc_paren_sugar]
trait Fn<Args: Tuple>: FnMut<Args> {
    extern "rust-call" fn call(&self, args: Args) -> Self::Output;
}
#[lang = "drop"]
trait Drop {
    fn drop(&mut self);
}
#[lang = "drop_in_place"]
unsafe fn drop_in_place<T: PointeeSized>(_to_drop: *mut T) {}

struct Errno {}
enum Result { Ok, Err }

struct Layer { n: u32 }
struct Sys { n: u32 }
impl Sys {
    fn denied(&mut self, _b: &[u8], _e: Errno) -> Result {
        self.n = 1;
        Result::Ok
    }
}

fn c<T>(f: impl FnOnce(&mut Layer) -> T) -> T {
    let mut l = Layer { n: 0 };
    f(&mut l)
}

fn ask(layer: &mut Layer, start: impl FnOnce(&mut Sys) -> Result) -> Result {
    let _ = layer;
    let mut s = Sys { n: 0 };
    start(&mut s)
}

fn null_mut<T>() -> *mut T { loop {} }

unsafe extern "C" fn dlopen(path: *const u8, _: i32) -> *mut u8 {
    c(|layer| {
        let _ = path;
        let _ = ask(layer, |sys| sys.denied(b"dlopen", Errno {}));
        null_mut()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let p = dlopen as usize;
    if p == 0 { 1 } else { 42 }
}
"#;

/// `let _ = path;` inside a closure: a bare local initializer of a wildcard let neither moves
/// nor captures the local; lowering must not try to resolve it as a closure environment place.
const WILDCARD_LOCAL_LET_BODY: &str = r#"#![feature(no_core, lang_items, rustc_attrs, unboxed_closures)]
#![no_core]
#![no_main]
#![allow(internal_features)]

#[lang = "pointee_sized"]
trait PointeeSized {}
#[lang = "meta_sized"]
trait MetaSized: PointeeSized {}
#[lang = "sized"]
trait Sized: MetaSized {}
#[lang = "copy"]
trait Copy {}
impl Copy for u8 {}
impl Copy for u32 {}
impl Copy for i32 {}
impl Copy for usize {}
impl Copy for bool {}
impl Copy for Errno {}
impl<T: PointeeSized> Copy for *const T {}
impl<T: PointeeSized> Copy for *mut T {}
#[lang = "tuple_trait"]
trait Tuple {}
#[lang = "fn_once"]
#[rustc_paren_sugar]
trait FnOnce<Args: Tuple> {
    #[lang = "fn_once_output"]
    type Output;
    extern "rust-call" fn call_once(self, args: Args) -> Self::Output;
}
#[lang = "fn_mut"]
#[rustc_paren_sugar]
trait FnMut<Args: Tuple>: FnOnce<Args> {
    extern "rust-call" fn call_mut(&mut self, args: Args) -> Self::Output;
}
#[lang = "fn"]
#[rustc_paren_sugar]
trait Fn<Args: Tuple>: FnMut<Args> {
    extern "rust-call" fn call(&self, args: Args) -> Self::Output;
}
#[lang = "drop"]
trait Drop {
    fn drop(&mut self);
}
#[lang = "drop_in_place"]
unsafe fn drop_in_place<T: PointeeSized>(_to_drop: *mut T) {}

struct Errno {}
enum Result { Ok, Err }

struct Layer { n: u32 }
struct Sys { n: u32 }
impl Sys {
    fn denied(&mut self, _b: &[u8], _e: Errno) -> Result {
        self.n = 1;
        Result::Ok
    }
}

fn c<T>(f: impl FnOnce(&mut Layer) -> T) -> T {
    let mut l = Layer { n: 0 };
    f(&mut l)
}

fn ask(layer: &mut Layer, start: impl FnOnce(&mut Sys) -> Result) -> Result {
    let _ = layer;
    let mut s = Sys { n: 0 };
    start(&mut s)
}

fn null_mut<T>() -> *mut T { loop {} }

unsafe extern "C" fn dlopen(path: *const u8, _: i32) -> *mut u8 {
    c(|layer| {
        let _ = path;
        let _ = ask(layer, |sys| sys.denied(b"dlopen", Errno {}));
        null_mut()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let p = dlopen as usize;
    if p == 0 { 1 } else { 42 }
}
"#;

#[test]
fn slice_element_drop_place_builds_and_runs() {
    let files = [SourceFile { path: "src/main.rs", text: SLICE_ELEMENT_DROP_BODY }];
    let got = run(&files, "src/main.rs", None, NEW, blaze_own::testing::heap().shared()).map_err(|e| format!("{e}"));
    assert_eq!(got, Ok(42), "slice element drop place: {got:?}");
}

#[test]
fn wildcard_local_let_builds_and_runs() {
    let files = [SourceFile { path: "src/main.rs", text: WILDCARD_LOCAL_LET_BODY }];
    let got = run(&files, "src/main.rs", None, NEW, blaze_own::testing::heap().shared()).map_err(|e| format!("{e}"));
    assert_eq!(got, Ok(42), "wildcard let of a bare local: {got:?}");
}

/// A foreign `#[linkage = "extern_weak"]` static read as a value yields the symbol's address
/// (null when absent), never a load through that address: the shape of `std`'s `weak!`
/// `gettid` wrapper. Here `getpid` resolves to libc's function and is called.
const EXTERN_WEAK_VALUE_BODY: &str = r#"#![feature(no_core, lang_items, rustc_attrs, linkage)]
#![no_core]
#![no_main]
#![allow(internal_features)]

#[lang = "sized"]
trait Sized {}
#[lang = "copy"]
trait Copy {}
impl Copy for i32 {}
impl Copy for bool {}
impl Copy for usize {}

enum Option<T> {
    None,
    Some(T),
}

unsafe extern "C" {
    #[linkage = "extern_weak"]
    static getpid: Option<unsafe extern "C" fn() -> i32>;
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let f = unsafe { getpid };
    if let Option::Some(get_pid) = f {
        let p = unsafe { get_pid() };
        if p > 0 { 42 } else { 1 }
    } else {
        2
    }
}
"#;

#[test]
fn extern_weak_static_value_is_symbol_address() {
    let files = [SourceFile { path: "src/main.rs", text: EXTERN_WEAK_VALUE_BODY }];
    let got = run(&files, "src/main.rs", None, NEW, blaze_own::testing::heap().shared()).map_err(|e| format!("{e}"));
    assert_eq!(got, Ok(42), "extern_weak static value: {got:?}");
}

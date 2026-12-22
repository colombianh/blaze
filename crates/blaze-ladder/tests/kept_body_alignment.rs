//! Regression: a kept body record is a blaze-format record, whose reader needs the buffer at a
//! 16-byte-aligned address; the bytes `keep_frontend_body` returns live in an `AVec<u8>` (aligned
//! to 1). The instance builder must copy them into aligned storage before `kept::open`, or an
//! allocation that happens to land unaligned refuses every body with `BuildError::Keep` (empty
//! main included). This program is `#![no_core]` with no toolchain, so it runs in-process.

#![feature(allocator_api)]

use blaze_ladder::crates::{Inputs, Toolchain};
use blaze_ladder::front2::keys::checker_of;
use blaze_ladder::front2::program::lazy::LazyProgram;
use blaze_ladder::front2::program::run_entry::root_main;
use blaze_ladder::front2::tables::task::keep_frontend_body;
use blaze_ladder::program_texts::ProgramTexts;
use blaze_ladder::refusal::SourceFile;
use blaze_ladder::run::NewFront;
use blaze_ladder::run::make_one::{CheckCount, MakerState, SecondCheck, make_instance};
use blaze_ladder::seam::FrontEnd;
use blaze_own::{AVec, Alloc};
use blaze_typeck::{List, PortableTys};

const SRC: &str = r#"#![feature(no_core, lang_items)]
#![no_core]
#![no_main]
#[lang = "pointee_sized"] trait PointeeSized {}
#[lang = "meta_sized"] trait MetaSized: PointeeSized {}
#[lang = "sized"] trait Sized: MetaSized {}
#[lang = "copy"] trait Copy {}
impl Copy for u8 {}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> u32 { 0 }
"#;

#[test]
fn kept_body_bytes_open_and_empty_body_builds() {
    let heap = blaze_own::testing::heap();
    let alloc: Alloc<'static> = heap.alloc();
    let mut views: AVec<'static, SourceFile<'static>> = AVec::with_capacity_in(1, alloc);
    views.push(SourceFile { path: "src/main.rs", text: SRC });
    let new = NewFront { package: "ladder", edition: "2024", shelf: None, overflow: blaze_build::OverflowChecks::Off };
    let tc = Toolchain::none(alloc);
    let texts = ProgramTexts::new(&views, "src/main.rs", new, &tc, blaze_build::Panic::Abort).expect("program texts");
    let user = texts.user();
    let names_frame = blaze_mem::Frame::new(blaze_mem::tag::Tag::Infer).expect("names frame");
    let names_erased = blaze_own::Erased::new(&names_frame);
    let inputs = Inputs::new(&user, &tc).expect("inputs");
    let crates = inputs.crates();
    let names = inputs.resolve(&crates, names_erased.bump()).expect("names resolve");
    let main_key = checker_of(root_main(&names).expect("root_main"));
    let isa = blaze_emit::Isa { lse: true, os: blaze_emit::Os::Linux };

    // 1. make_instance on an empty-checked no_core main must keep, align, open and build.
    let frame = blaze_mem::Frame::new(blaze_mem::tag::Tag::Infer).expect("lazy frame");
    let mut lazy = LazyProgram::new(&names, &frame, &views, Some(main_key), alloc).expect("lazy program");
    let mut state = MakerState::new(&lazy, main_key, isa, blaze_build::OverflowChecks::Off, blaze_build::UbChecks::Off, blaze_build::Panic::Abort, alloc).expect("MakerState");
    let mut checks = CheckCount::default();
    let ground = PortableTys::new_in(alloc);
    let mut name: AVec<'_, u8> = AVec::new_in(alloc);
    blaze_ladder::symbols::encode_instance(main_key, List::EMPTY, ground.view(), alloc, &mut name).expect("encode main");
    let mut entry: AVec<'static, u8> = AVec::new_in(alloc);
    make_instance(&mut lazy, &mut SecondCheck, &mut state, &mut checks, main_key, &name, &mut entry).expect("empty main makes");
    assert!(!entry.is_empty(), "made entry bytes");

    // 2. The kept record opens from a deliberately misaligned copy (what a Vec<u8> gives at
    //    align 1) when copied to AlignedIn, as the instance builder must do.
    let frame2 = blaze_mem::Frame::new(blaze_mem::tag::Tag::Infer).expect("frame2");
    let mut lazy2 = LazyProgram::new(&names, &frame2, &views, Some(main_key), alloc).expect("lazy2");
    let answer = lazy2.check_one(main_key).expect("check main");
    let (row, done) = blaze_build::fact_or_error(answer).expect("main checked").expect("main row");
    let bytes = keep_frontend_body(&lazy2, row, &done, &[], alloc).expect("kept bytes");
    let mut storage = vec![0u8; bytes.len() + 1];
    storage[1..].copy_from_slice(&bytes);
    let unaligned = &storage[1..];
    assert_ne!(unaligned.as_ptr() as usize % 16, 0, "test buffer is unaligned");
    assert!(blaze_body::kept::open(unaligned, alloc).is_err(), "control: unaligned bytes are refused");
    let aligned = blaze_body::kept::AlignedIn::copy_from(unaligned, alloc);
    assert!(blaze_body::kept::open(&aligned, alloc).is_ok(), "aligned copy opens");
}

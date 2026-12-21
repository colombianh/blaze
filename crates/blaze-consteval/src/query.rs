//! Evaluator queries that outlive the old machine: a `usize` record's value and an enum
//! variant's discriminant, read over a `ConstWorld`'s layout facts and explicit-discriminant
//! records (D119).

use blaze_ids::ContentId;
use blaze_own::Alloc;
use blaze_typeck::{ItemKey, List, PTy, PortableTys};

use crate::arith::{int_info, mask, sext};
use crate::error::{ConstError, Refusal};
use crate::layout::{IntRepr, LayoutFacts, Missing};
use crate::need::{Need, NeedKind, fact_or_need};
use crate::record::{ConstRecord, RecordKey};
use crate::{ConstWorld, Layout, Layouts};

/// A `usize` constant's value from its record.
pub fn len_of<'a, A: core::alloc::Allocator>(record: &ConstRecord<A>) -> Result<u64, Refusal<'a>> {
    let root = record.data.allocs.first().ok_or(Refusal::Malformed { what: "a record with no root" })?;
    if !root.relocs.is_empty() {
        return Err(Refusal::PointerAsInt);
    }
    let b: [u8; 8] = root.bytes.as_slice().try_into().map_err(|_| Refusal::Malformed { what: "a length that is not 8 bytes" })?;
    Ok(u64::from_le_bytes(b))
}

/// The discriminant of variant `variant` of enum `adt` (the Reference, "Enumerations":
/// "Discriminants"): its explicit value, or the previous variant's plus one, the first's 0,
/// in the enum's `repr` integer type (`isize` without one).
pub fn eval_discriminant<'a, W: ConstWorld>(world: &W, adt: ItemKey, variant: u32, alloc: Alloc<'a>) -> Result<blaze_query::Answer<i128, Need>, ConstError<'a>> {
    let mut reads = blaze_own::Vec::new_in(alloc);
    match discriminant(world, adt, variant, &mut reads, alloc) {
        Ok(v) => Ok(blaze_query::Answer::have(v)),
        Err(Disc::Need(n)) => Ok(blaze_query::Answer::need(n)),
        Err(Disc::Refused(refusal)) => Err(ConstError { constant: adt, at: None, refusal }),
    }
}

enum Disc<'a> {
    Need(Need),
    Refused(Refusal<'a>),
}

impl<'a> From<Refusal<'a>> for Disc<'a> {
    fn from(r: Refusal<'a>) -> Disc<'a> {
        Disc::Refused(r)
    }
}

fn malformed<'a>(what: &'static str) -> Disc<'a> {
    Disc::Refused(Refusal::Malformed { what })
}

fn discriminant<'a, W: ConstWorld>(world: &W, adt: ItemKey, variant: u32, reads: &mut blaze_own::Vec<ContentId, Alloc<'a>>, alloc: Alloc<'a>) -> Result<i128, Disc<'a>> {
    let repr = discriminant_repr(world, adt)?;
    let mut base: i128 = 0;
    let mut from = 0u32;
    let mut j = variant;
    loop {
        if let Some(d) = explicit_discriminant(world, adt, j, repr, reads, alloc)? {
            base = d;
            from = j;
            break;
        }
        if j == 0 {
            break;
        }
        j -= 1;
    }
    let d = base.checked_add(i128::from(variant - from)).ok_or_else(|| malformed("a discriminant overflow"))?;
    discriminant_fits(d, variant, repr)
}

fn discriminant_repr<'a, W: ConstWorld>(world: &W, adt: ItemKey) -> Result<(u32, bool), Disc<'a>> {
    let attrs = world.repr(adt).map_err(|m| Disc::Need(Need { kind: NeedKind::Value, item: m.item, args: List::EMPTY }))?;
    let repr = match attrs.int {
        Some(IntRepr::Signed(i)) => blaze_typeck::PNode::Int(i),
        Some(IntRepr::Unsigned(u)) => blaze_typeck::PNode::Uint(u),
        None => blaze_typeck::PNode::Int(blaze_typeck::IntTy::Isize),
    };
    Ok(int_info(repr).ok_or_else(|| malformed("an enum repr that is not an integer"))?)
}

fn explicit_discriminant<'a, W: ConstWorld>(world: &W, adt: ItemKey, v: u32, (bits, signed): (u32, bool), reads: &mut blaze_own::Vec<ContentId, Alloc<'a>>, alloc: Alloc<'a>) -> Result<Option<i128>, Disc<'a>> {
    let written = LayoutFacts::discriminant(world, adt, v)
        .map_err(|m| Disc::Need(Need { kind: NeedKind::Value, item: m.item, args: List::EMPTY }))?;
    let Some(d) = written else { return Ok(None) };
    match fact_or_need(world.explicit_discriminant(adt, v)) {
        Ok(item) => {
            if let Ok(inst) = blaze_build::instance_key(world.code_id(item), List::EMPTY, blaze_typeck::PTys::EMPTY, alloc) {
                reads.push(RecordKey::of(inst).0);
            }
        }
        Err(Some(n)) => return Err(Disc::Need(n)),
        Err(None) => {}
    }
    let x = d as u128;
    Ok(Some(if signed { sext(x, bits) } else { mask(x, bits) as i128 }))
}

fn discriminant_fits<'a>(d: i128, variant: u32, (bits, signed): (u32, bool)) -> Result<i128, Disc<'a>> {
    let fits = if signed {
        let max = if bits == 128 { i128::MAX } else { (1i128 << (bits - 1)) - 1 };
        let min = if bits == 128 { i128::MIN } else { -(1i128 << (bits - 1)) };
        d >= min && d <= max
    } else {
        d >= 0 && (d as u128) <= if bits == 128 { u128::MAX } else { (1u128 << bits) - 1 }
    };
    if !fits {
        return Err(Disc::Refused(Refusal::DiscriminantOverflow { variant }));
    }
    Ok(d)
}

//! Ported fixture evaluation over the one body (D119): lowers the consteval fixture's checked
//! bodies once to `blaze_body` and evaluates them with `blaze-body-eval`.

use std::string::String;
use std::vec::Vec as StdVec;

use crate::{Bodied, BodyWorld, DropGlue, eval_body_record};
use blaze_build::layout::IntRepr;
use blaze_consteval::fixture::{World, float_literal};
use blaze_consteval::{
    Answer, At, ConstError, ConstRecord, ConstWorld, FnTraitMethod, Limits, Need, NeedKind, Refusal,
    Settle, fact_or_need, lit,
};
use blaze_consteval::{LayoutFacts, Layouts};
use blaze_flow_lower::{AdtFacts, CalleeFacts, FieldLead, FieldRegion, Facts, NoRegions, Requirement, Variance};
use blaze_own::Alloc;
use blaze_typeck::{
    AdtKind, ClosureKind, ExprId, Fetch, FloatTy, IntTy, ItemKey, Name, PNode, PTy, PatId,
    PortableTys, UintTy,
};
use blaze_body_lower::{BodyFacts, Discr, DiscrInt};

type OwnVec<T> = blaze_own::Vec<T, Alloc<'static>>;

fn heap() -> Alloc<'static> {
    blaze_own::testing::heap().alloc()
}

/// A lowered body fixture world: the checked body and its facts.
struct FixtureFacts<'a> {
    world: &'a World,
    typed: blaze_consteval::Typed<'a>,
    checked: &'a blaze_typeck::Checked<'static>,
    strs: StdVec<(ExprId, StdVec<u8>)>,
    str_pats: StdVec<(PatId, StdVec<u8>)>,
}

impl<'a> FixtureFacts<'a> {
    fn new(world: &'a World, typed: blaze_consteval::Typed<'a>, checked: &'a blaze_typeck::Checked<'static>) -> Self {
        let alloc = heap();
        let mut strs = StdVec::new();
        for &e in typed.lits.exprs.0.iter() {
            if let Some(t) = typed.lits.expr(e) {
                let bytes = if t.starts_with('c') {
                    lit::c_bytes(t, alloc).ok()
                } else {
                    lit::bytes(t, alloc).ok()
                };
                if let Some(b) = bytes {
                    strs.push((e, b.iter().copied().collect()));
                }
            }
        }
        let mut str_pats = StdVec::new();
        for &p in typed.lits.pats.0.iter() {
            if let Some(t) = typed.lits.pat(p) {
                let bytes = if t.starts_with('c') { lit::c_bytes(t, alloc).ok() } else { lit::bytes(t, alloc).ok() };
                if let Some(b) = bytes {
                    str_pats.push((p, b.iter().copied().collect()));
                }
            }
        }
        FixtureFacts { world, typed, checked, strs, str_pats }
    }

    fn node(&self, ty: PTy) -> Option<PNode> {
        self.typed.types.node(ty).ok()
    }

    fn adt(&self, key: ItemKey) -> Option<blaze_typeck::Adt<'_>> {
        LayoutFacts::adt(self.world, key)
    }

    fn int_width(node: PNode, bits: u128) -> u128 {
        let width: u32 = match node {
            PNode::Int(IntTy::I8) | PNode::Uint(UintTy::U8) => 8,
            PNode::Int(IntTy::I16) | PNode::Uint(UintTy::U16) => 16,
            PNode::Int(IntTy::I32) | PNode::Uint(UintTy::U32) => 32,
            PNode::Int(IntTy::I64) | PNode::Uint(UintTy::U64) | PNode::Int(IntTy::Isize) | PNode::Uint(UintTy::Usize) => 64,
            PNode::Int(IntTy::I128) | PNode::Uint(UintTy::U128) => 128,
            _ => 128,
        };
        if width == 128 { bits } else { bits & ((1u128 << width) - 1) }
    }

    fn float_ty(&self, ty: PTy) -> Option<FloatTy> {
        match self.node(ty)? {
            PNode::Float(f) => Some(f),
            _ => None,
        }
    }
}

fn absent<T>() -> Answer<T, blaze_flow_lower::HeadNeed> {
    Answer::absent()
}

impl Facts for FixtureFacts<'_> {
    fn adt(&self, adt: ItemKey) -> Answer<AdtFacts, blaze_flow_lower::HeadNeed> {
        let Some(a) = LayoutFacts::adt(self.world, adt) else { return absent() };
        let drop_impl = self.world.drop_impl_on_key(adt);
        Answer::have(AdtFacts {
            copy: false,
            drop_impl,
            needs_drop: drop_impl,
            lifetimes: 0,
            union: a.kind == AdtKind::Union,
            is_enum: a.kind == AdtKind::Enum,
            is_box: false,
        })
    }

    fn callee(&self, _item: ItemKey) -> Answer<CalleeFacts, blaze_flow_lower::HeadNeed> {
        Answer::have(CalleeFacts { writes_lifetimes: false, self_ref: false, c_variadic: false })
    }

    fn regions(&self) -> &dyn blaze_flow_lower::RegionFacts {
        &NoRegions
    }

    fn region_tys(&self) -> Answer<blaze_typeck::PTys<'_>, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn adt_variances(&self, _adt: ItemKey) -> Answer<&[Variance], blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn implied_bounds(&self) -> Answer<(&[(u32, blaze_flow_lower::Region)], &[(blaze_flow_lower::Region, blaze_flow_lower::Region)]), blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn constant_initializer(&self) -> Answer<(), blaze_flow_lower::HeadNeed> {
        if self.world.item_is_const_initializer(self.typed.body.owner) {
            Answer::have(())
        } else {
            Answer::absent()
        }
    }

    fn fn_binders(&self) -> Answer<(), blaze_flow_lower::HeadNeed> {
        Answer::have(())
    }

    fn closure_bodies_checked(&self) -> Answer<(), blaze_flow_lower::HeadNeed> {
        Answer::have(())
    }

    fn closure_requirements(&self, _closure: ExprId) -> &[Requirement] {
        &[]
    }

    fn async_bodies_checked(&self) -> Answer<(), blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn is_future(&self, _ty: PTy) -> Answer<bool, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn shape(&self, _item: ItemKey) -> Answer<blaze_flow_lower::Shape<'_>, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn object_trait_lifetimes(&self, _trait_: ItemKey) -> Answer<bool, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn call_bounds(&self, _item: ItemKey) -> Answer<blaze_flow_lower::CallBounds<'_>, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn trait_lifetimes(&self, _trait_: ItemKey) -> Answer<u32, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn alias_lifetimes(&self, _trait_: ItemKey, _name: Name) -> Answer<u32, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn ties(&self, _item: ItemKey) -> Answer<blaze_flow_lower::Ties<'_>, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn field(&self, adt: ItemKey, variant: u32, name: Name) -> Answer<u32, blaze_flow_lower::HeadNeed> {
        let Some(a) = self.adt(adt) else { return absent() };
        let Some(v) = a.variants.get(variant as usize) else { return absent() };
        let start = v.fields.start as usize;
        let len = v.fields.len as usize;
        let Some(fields) = a.fields.get(start..start + len) else { return absent() };
        for (i, f) in fields.iter().enumerate() {
            if f.name == name || Name::of_index(i as u32) == name {
                return Answer::have(i as u32);
            }
        }
        absent()
    }

    fn field_param(&self, _adt: ItemKey, _variant: u32, _field: u32) -> Answer<u32, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn field_lead(&self, _adt: ItemKey, _variant: u32, _field: u32) -> Answer<FieldLead, blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn field_regions(&self, _adt: ItemKey, _variant: u32, _field: u32) -> Answer<&[FieldRegion], blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn copy_args(&self, _adt: ItemKey) -> Answer<&[bool], blaze_flow_lower::HeadNeed> {
        absent()
    }

    fn field_count(&self, adt: ItemKey, variant: u32) -> Answer<u32, blaze_flow_lower::HeadNeed> {
        let Some(a) = self.adt(adt) else { return absent() };
        let Some(v) = a.variants.get(variant as usize) else { return absent() };
        Answer::have(v.fields.len)
    }

    fn param_copy(&self, _index: u32) -> Answer<(), blaze_flow_lower::HeadNeed> {
        absent()
    }
}

impl BodyFacts for FixtureFacts<'_> {
    fn int_lit(&self, e: ExprId) -> Option<u128> {
        let text = self.typed.lits.expr(e)?;
        lit::int(text).ok()
    }

    fn float_lit(&self, e: ExprId) -> Option<u128> {
        let text = self.typed.lits.expr(e)?;
        let ty = *self.typed.expr_ty.get(usize::try_from(e.0).ok()?)?;
        let f = self.float_ty(ty)?;
        float_literal(text, f)
    }

    fn char_lit(&self, e: ExprId) -> Option<u32> {
        let text = self.typed.lits.expr(e)?;
        lit::char(text).ok()
    }

    fn str_lit(&self, e: ExprId) -> Option<&[u8]> {
        self.strs.iter().find(|(k, _)| *k == e).map(|(_, b)| b.as_slice())
    }

    fn int_pat(&self, p: PatId) -> Option<u128> {
        let text = self.typed.lits.pat(p)?;
        let neg = text.trim_start().starts_with('-');
        let digits = text.trim_start().trim_start_matches('-').trim();
        let v = lit::int(digits).ok()?;
        let ty = *self.typed.pat_ty.get(usize::try_from(p.0).ok()?)?;
        let node = self.node(ty)?;
        let v = if neg { v.wrapping_neg() } else { v };
        Some(Self::int_width(node, v))
    }

    fn float_pat(&self, p: PatId) -> Option<u128> {
        let text = self.typed.lits.pat(p)?;
        let mag = text.trim().trim_start_matches('-').trim();
        let ty = *self.typed.pat_ty.get(usize::try_from(p.0).ok()?)?;
        let f = self.float_ty(ty)?;
        float_literal(mag, f)
    }

    fn str_pat(&self, p: PatId) -> Option<&[u8]> {
        self.str_pats.iter().find(|(k, _)| *k == p).map(|(_, b)| b.as_slice())
    }

    fn discr(&self, adt: ItemKey, variant: u32) -> Option<Discr> {
        let attrs = LayoutFacts::repr(self.world, adt).ok()?;
        let (int, width, signed): (DiscrInt, u32, bool) = match attrs.int {
            Some(IntRepr::Signed(it)) => {
                let w = match it {
                    IntTy::I8 => 8,
                    IntTy::I16 => 16,
                    IntTy::I32 => 32,
                    IntTy::I64 | IntTy::Isize => 64,
                    IntTy::I128 => 128,
                };
                (DiscrInt::Int(it), w, true)
            }
            Some(IntRepr::Unsigned(ut)) => {
                let w = match ut {
                    UintTy::U8 => 8,
                    UintTy::U16 => 16,
                    UintTy::U32 => 32,
                    UintTy::U64 | UintTy::Usize => 64,
                    UintTy::U128 => 128,
                };
                (DiscrInt::Uint(ut), w, false)
            }
            None => (DiscrInt::Int(IntTy::Isize), 64, true),
        };
        let mut base: i128 = 0;
        let mut from = 0u32;
        for j in (0..=variant).rev() {
            if let Ok(Some(d)) = LayoutFacts::discriminant(self.world, adt, j) {
                base = d;
                from = j;
                break;
            }
        }
        let val = base + i128::from(variant - from);
        let _ = signed;
        let mask = if width == 128 { u128::MAX } else { (1u128 << width) - 1 };
        Some(Discr { int, bits: val.cast_unsigned() & mask })
    }

    fn pointer_bits(&self) -> Option<u32> {
        Some(64)
    }

    fn trait_item(&self, item: ItemKey) -> Option<bool> {
        Some(self.world.is_trait_fn_item(item))
    }

    fn deref_fn(&self, mutbl: blaze_typeck::Mutbl) -> Option<ItemKey> {
        self.world.deref_fn_item(mutbl)
    }

    fn index_fn(&self, _mutbl: blaze_typeck::Mutbl) -> Option<ItemKey> {
        None
    }

    fn fn_trait_method(&self, kind: ClosureKind) -> Option<ItemKey> {
        let which = match kind {
            ClosureKind::Fn => blaze_build::FnTrait::Fn,
            ClosureKind::FnMut => blaze_build::FnTrait::FnMut,
            ClosureKind::FnOnce => blaze_build::FnTrait::FnOnce,
        };
        match ConstWorld::fn_trait_method(self.world, which) {
            FnTraitMethod::Found(k) => Some(k),
            _ => None,
        }
    }

    fn closure_kind(&self, owner: ItemKey, ordinal: u32) -> Option<ClosureKind> {
        if owner != self.typed.body.owner {
            return None;
        }
        self.checked.closures.column::<1>().get(ordinal as usize).copied()
    }

    fn param_ty(&self, index: u32) -> Option<(PTy, blaze_typeck::PTys<'_>)> {
        let inputs = self.world.fx.fn_inputs(self.typed.body.owner)?;
        let t = *inputs.get(usize::try_from(index).ok()?)?;
        Some((t, self.world.fx.t.view()))
    }
}

/// The fixture's evaluation entry points, now over `blaze-body-eval`.
pub trait FixtureEval {
    fn eval(&mut self, name: &str) -> Result<&ConstRecord<Alloc<'static>>, ConstError<'static>>;
    fn eval_item(&mut self, item: ItemKey) -> Result<&ConstRecord<Alloc<'static>>, ConstError<'static>>;
    fn eval_at(&mut self, name: &str, usizes: &[u64]) -> Result<&ConstRecord<Alloc<'static>>, ConstError<'static>>;
    fn read_back(&mut self, name: &str, ty: PTy) -> Result<StdVec<u64>, blaze_build::read_back::ReadBackError>;
}

/// Lowers the refusal a body's lowering gave, as the constant error the old evaluator gave:
/// an unavailable overloaded deref is `Unsupported` (no answer) or `Missing` (pending trait).
fn lower_refusal(world: &World, err: blaze_body_lower::LowerError) -> Refusal<'static> {
    use blaze_body_lower::Construct;
    match err.construct {
        Construct::OverloadedDeref => {
            use blaze_consteval::FnTraitMethod;
            use blaze_typeck::Mutbl;
            for mutbl in [Mutbl::Not, Mutbl::Mut] {
                if let FnTraitMethod::Pending { trait_ } = ConstWorld::deref_method(world, mutbl) {
                    return Refusal::Missing {
                        what: "the trait members for `Deref` (ConstWorld::deref_method)",
                        item: trait_,
                    };
                }
            }
            Refusal::Unsupported {
                what: "an overloaded `Deref` in a constant in a world that names no `Deref::deref` (ConstWorld::deref_method)",
            }
        }
        Construct::OverloadedIndex => Refusal::Unsupported {
            what: "an overloaded `Index` in a constant (a const trait)",
        },
        _ => Refusal::Unsupported { what: "a construct this body lowering does not take yet" },
    }
}

/// Lowers one body into the world's IR, or gives its refusal.
fn lower_item(world: &mut World, item: ItemKey) -> Result<(), ConstError<'static>> {
    if world.verified_ir(item).is_some() {
        return Ok(());
    }
    let attempt = {
        let Some((typed, checked)) = world.checked_parts(item) else {
            return Err(ConstError { constant: item, at: None, refusal: Refusal::NotConstFn { item } });
        };
        let facts = FixtureFacts::new(world, typed, checked);
        let alloc = heap();
        blaze_body_lower::lower(&typed.body, checked, &facts, alloc).map_err(|e| (e.range, lower_refusal(world, e)))
    };
    match attempt {
        Ok(body) => {
            if blaze_body::verify(&body).is_err() {
                return Err(ConstError {
                    constant: item,
                    at: None,
                    refusal: Refusal::Malformed { what: "a lowered body that did not verify" },
                });
            }
            world.put_irs([(item, body)]);
            Ok(())
        }
        Err((range, refusal)) => Err(ConstError { constant: item, at: Some(At { body: item, range }), refusal }),
    }
}

fn prepare(world: &mut World) {
    let keys: StdVec<ItemKey> = world.body_keys().collect();
    let mut bodies: StdVec<(ItemKey, blaze_body::Body<Alloc<'static>>)> = StdVec::new();
    for item in keys {
        if world.verified_ir(item).is_some() {
            continue;
        }
        let Some((typed, checked)) = world.checked_parts(item) else { continue };
        let facts = FixtureFacts::new(world, typed, checked);
        let alloc = heap();
        if let Ok(body) = blaze_body_lower::lower(&typed.body, checked, &facts, alloc)
            && blaze_body::verify(&body).is_ok()
        {
            bodies.push((item, body));
        }
    }
    world.put_irs(bodies);
    world.mark_ir_ready();
}

impl BodyWorld for World {
    fn verified(&self, item: ItemKey) -> Fetch<Option<Bodied<'_>>> {
        let Some(body) = self.verified_ir(item) else { return Ok(None) };
        let Some(types) = self.item_types(item) else { return Ok(None) };
        Ok(Some(Bodied { item, body, types }))
    }

    fn drop_glue(&self, _ty: PTy, _ground: &mut PortableTys<'_>, _scratch: Alloc<'_>) -> Result<DropGlue, Refusal<'static>> {
        Ok(DropGlue::Nothing)
    }

    fn is_mut_static(&self, item: ItemKey) -> bool {
        self.is_mut_static_key(item)
    }
}

fn literal_refusal(world: &World, item: ItemKey) -> Option<ConstError<'static>> {
    let (typed, _) = world.checked_parts(item)?;
    let alloc = heap();
    for (idx, expr) in typed.body.exprs.iter().enumerate() {
        if !matches!(expr, blaze_typeck::Expr::Lit(blaze_typeck::Lit::CStr)) {
            continue;
        }
        let Ok(idx) = u32::try_from(idx) else { continue };
        let e = ExprId(idx);
        let Some(text) = typed.lits.expr(e) else { continue };
        if let Err(err) = lit::c_bytes(text, alloc) {
            let range = typed.body.expr_ranges.get(idx as usize).copied().unwrap_or(blaze_typeck::Range { start: 0, end: 0 });
            return Some(ConstError {
                constant: item,
                at: Some(At { body: item, range }),
                refusal: Refusal::Literal(err),
            });
        }
    }
    None
}

fn eval_item_at<'a>(world: &'a mut World, item: ItemKey, usizes: &[u64]) -> Result<&'a ConstRecord<Alloc<'static>>, ConstError<'static>> {
    if let Some(err) = literal_refusal(world, item) {
        return Err(err);
    }
    prepare(world);
    if world.verified_ir(item).is_none() {
        lower_item(world, item)?;
    }
    let alloc = heap();
    let (mut ground, mut layout) = world
        .take_eval_unit()
        .unwrap_or_else(|| (PortableTys::new_in(alloc), Layouts::new_in(alloc)));
    let result = (|| -> Result<blaze_consteval::RecordKey, ConstError<'static>> {
        let mut values: OwnVec<PTy> = OwnVec::new_in(alloc);
        for &n in usizes {
            values.push(ground.usize_value(n).expect("a const argument in the ground table"));
        }
        let args = ground.intern_list(&values).expect("the arguments in the ground table");
        let mut settle = Settle::new(Need { kind: NeedKind::Value, item, args }, 64, alloc);
        let mut last = None;
        while let Some(n) = settle.next() {
            let answer = eval_body_record(world, &mut layout, &mut ground, n.item, n.args, world.limits, alloc)
                .map_err(|e| e.into_const_error())?;
            let step = match fact_or_need(answer) {
                Ok(rec) => {
                    let key = rec.key;
                    world.insert_record(rec);
                    last = Some(key);
                    settle.done();
                    Ok(())
                }
                Err(Some(m)) => settle.need(m),
                Err(None) => Err(ConstError { constant: item, at: None, refusal: Refusal::Malformed { what: "a const evaluation with no answer" } }),
            };
            step?;
        }
        Ok(last.expect("settled"))
    })();
    world.put_eval_unit(ground, layout);
    let key = result?;
    Ok(world.record_by_key(key).expect("stored"))
}

#[cfg(test)]
mod smoke {
    use super::*;
    #[test]
    fn fixture_body_eval_smoke() {
        let mut w = World::new();
        w.konst("C", "u8", "1 + 2 * 3");
        w.build();
        let rec = w.eval("C").expect("fixture eval");
        assert_eq!(blaze_consteval::fixture::int_of(rec), 7);
    }
}

impl FixtureEval for World {
    fn eval(&mut self, name: &str) -> Result<&ConstRecord<Alloc<'static>>, ConstError<'static>> {
        let item = self.key(name);
        eval_item_at(self, item, &[])
    }

    fn eval_item(&mut self, item: ItemKey) -> Result<&ConstRecord<Alloc<'static>>, ConstError<'static>> {
        eval_item_at(self, item, &[])
    }

    fn eval_at(&mut self, name: &str, usizes: &[u64]) -> Result<&ConstRecord<Alloc<'static>>, ConstError<'static>> {
        let item = self.key(name);
        eval_item_at(self, item, usizes)
    }

    fn read_back(&mut self, name: &str, ty: PTy) -> Result<StdVec<u64>, blaze_build::read_back::ReadBackError> {
        let key = self.eval(name).unwrap_or_else(|e| panic!("{name}: {e}")).key;
        let alloc = heap();
        let mut ground = PortableTys::new_in(alloc);
        let mut layouts = Layouts::new_in(alloc);
        let g = blaze_build::ground(self.fx.t.view(), ty, &[], &mut ground, alloc, &*self).expect("a ground type");
        let rec = self.record_by_key(key).expect("stored");
        let mut cx = blaze_build::layout::LayoutCx { ground: &mut ground, facts: &*self, scratch: alloc };
        blaze_build::read_back::read_back(g, &rec.data, &mut layouts, &mut cx).map(|v| v.into_iter().collect())
    }
}

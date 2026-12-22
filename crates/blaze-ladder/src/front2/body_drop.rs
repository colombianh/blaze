//! Drop facts over `blaze_body_flow::Projected` + `blaze_flow::moves::inits` + the front end
//! (run.md R4 / D119): the production `DropFacts` used by the body-driven code builder and by
//! the kept-body oracles to elaborate a lowered body's drops without the walk.

use blaze_own::{AVec, Alloc};
use blaze_typeck::{ItemKey, PNode, PTy};

/// Precomputed per-Drop-row plan for `FlowDropFacts`.
pub(crate) enum PreDrop<'a> {
    Uninit,
    Init,
    Maybe,
    Partial(AVec<'a, blaze_body_drops::Part<'a>>),
    Enum { discr_ty: blaze_typeck::PTy, variants: AVec<'a, blaze_body_drops::VariantDrop<'a>> },
}

/// Why [`FlowDropFacts::build`] made no plan: the flow's bound, or a fact of a dropped place
/// that could not be read (never read as "not an enum" or as the default repr).
#[derive(Debug)]
pub(crate) enum DropFactsError {
    Bound(blaze_flow::Bound),
    Front(blaze_build::BuildError),
    /// The type of the place dropped by `stmt` is not in the body's type table.
    PlaceTy { stmt: blaze_body::Stmt, error: blaze_body::TyError },
    /// The front end could not answer the dropped enum's `#[repr]` or a variant's
    /// discriminant.
    Layout { adt: blaze_typeck::ItemKey, error: blaze_build::layout::Missing },
}

impl From<blaze_flow::Bound> for DropFactsError {
    fn from(b: blaze_flow::Bound) -> Self {
        DropFactsError::Bound(b)
    }
}

/// DropFacts over `blaze_body_flow::Projected` + `blaze_flow::moves::inits` + `FrontEnd`,
/// supporting full structural (struct/tuple), enum-variant partial drops, and `DropWith<C>`.
pub(crate) struct FlowDropFacts<'a, P> {
    program: &'a P,
    body: blaze_body::Verified<'a>,
    tys: blaze_typeck::PTys<'a>,
    plans: AVec<'a, (blaze_body::Stmt, PreDrop<'a>)>,
    drop_with_plans: crate::front2::drop_with::BodyDropWithPlans<'a>,
    bool_ty: blaze_typeck::PTy,
    alloc: Alloc<'a>,
}

impl<'a, P: crate::seam::FrontEnd> FlowDropFacts<'a, P> {
    pub(crate) fn build(
        program: &'a P,
        fn_index: usize,
        body: blaze_body::Verified<'a>,
        tys: blaze_typeck::PTys<'a>,
        proj: &blaze_body_flow::Projected<Alloc<'a>>,
        body_params: &[blaze_typeck::PatId],
        local_region_owners: &[(blaze_typeck::PatId, blaze_typeck::PatId)],
        alloc: Alloc<'a>,
        arena: &'a blaze_mem::Frame,
    ) -> Result<Self, DropFactsError> {
        let st = blaze_flow::moves::inits(&proj.flow, blaze_flow::record::Plant::None, alloc)?;
        let drop_with_plans = crate::front2::drop_with::compute_body_drop_with_plans(
            program,
            fn_index,
            body,
            tys,
            proj,
            body_params,
            local_region_owners,
            alloc,
        )
        .unwrap_or_else(|_| crate::front2::drop_with::BodyDropWithPlans::empty_in(alloc));
        let find_node = |want: blaze_typeck::PNode| -> Option<blaze_typeck::PTy> {
            for (idx, n) in tys.nodes().enumerate() {
                if *n == want {
                    return u32::try_from(idx).ok().map(blaze_typeck::PTy);
                }
            }
            if let Some(base) = body.body().ty_base() {
                for i in 0..body.own_tys() {
                    let t = blaze_typeck::PTy(base + i);
                    if matches!(body.own_ty(t), Ok(Some(n)) if n == want) {
                        return Some(t);
                    }
                }
            }
            None
        };
        // A body with no `bool` type in its checked record still needs one for drop flags:
        // `PTy(NONE)` tells drop elaboration to intern `bool` into the output overlay.
        let bool_ty = find_node(blaze_typeck::PNode::Bool).unwrap_or(blaze_typeck::PTy(blaze_body::body::NONE));
        let mut plans = AVec::new_in(alloc);

        // Helper: find child flow place of `parent` with projection `want_proj`.
        let child_flow_place = |parent: blaze_flow::Place, want: blaze_flow::Proj| -> Option<blaze_flow::Place> {
            for idx in 0..proj.flow.places.len() {
                let qp = blaze_flow::Place(u32::try_from(idx).unwrap_or(0));
                let row = proj.flow.place(qp);
                if row.parent == Some(parent) && row.proj == Some(want) {
                    return Some(qp);
                }
            }
            None
        };

        // Recursively collect remaining initialized/maybe parts under `(fp, ty)`.
        fn collect_parts<'a, P: crate::seam::FrontEnd>(
            program: &P,
            body: blaze_body::Verified<'a>,
            tys: blaze_typeck::PTys<'a>,
            flow: &blaze_flow::Flow<Alloc<'a>>,
            st: &blaze_flow::moves::Inits<Alloc<'a>>,
            fs: blaze_flow::Stmt,
            fp: Option<blaze_flow::Place>,
            parent_kind: blaze_flow::DropKind,
            ty: blaze_typeck::PTy,
            prefix: &mut AVec<'a, blaze_body_drops::Field>,
            out: &mut AVec<'a, blaze_body_drops::Part<'a>>,
            arena: &'a blaze_mem::Frame,
            alloc: Alloc<'a>,
            depth: u32,
        ) -> Result<(), DropFactsError> {
            use blaze_body_drops::{Field, Part, PartState};
            use blaze_flow::{DropKind, Proj};
            use blaze_typeck::PNode;
            if depth > 16 {
                return Ok(());
            }
            let child_of = |parent: blaze_flow::Place, want: Proj| -> Option<blaze_flow::Place> {
                for idx in 0..flow.places.len() {
                    let qp = blaze_flow::Place(u32::try_from(idx).unwrap_or(0));
                    let row = flow.place(qp);
                    if row.parent == Some(parent) && row.proj == Some(want) {
                        return Some(qp);
                    }
                }
                None
            };
            let Ok(node) = body.body().ty(&tys, ty) else { return Ok(()) };
            // Extract ordered field types for tuples and structs.
            let mut field_tys: AVec<'a, blaze_typeck::PTy> = AVec::new_in(alloc);
            match node {
                PNode::Tuple(l) => {
                    if let Ok(entries) = body.body().ty_list(&tys, l) {
                        for sub in entries.iter() {
                            field_tys.push(sub);
                        }
                    }
                }
                PNode::Adt(adt_key, adt_args) => {
                    if let Some(info) = blaze_build::fact_or_error(program.adt(adt_key)).map_err(DropFactsError::Front)?
                        && matches!(info.kind, blaze_typeck::AdtKind::Struct)
                        && let Some(v0) = info.variants.first()
                    {
                        let start = usize::try_from(v0.fields.start).unwrap_or(0);
                        let len = usize::try_from(v0.fields.len).unwrap_or(0);
                        if let Some(fields) = info.fields.get(start..start + len) {
                            // Map field type into body's table when possible (non-generic fields match by node).
                            for f in fields {
                                if let Ok(fnode) = info.types.node(f.ty) {
                                    let mapped = match fnode {
                                        PNode::Param(pidx) => body
                                            .body()
                                            .ty_list(&tys, adt_args)
                                            .ok()
                                            .and_then(|l| l.iter().nth(pidx as usize)),
                                        other => {
                                            let mut found = None;
                                            for (ti, n) in tys.nodes().enumerate() {
                                                if *n == other {
                                                    found = u32::try_from(ti).ok().map(blaze_typeck::PTy);
                                                    break;
                                                }
                                            }
                                            if found.is_none()
                                                && let Some(base) = body.body().ty_base()
                                            {
                                                for i in 0..body.own_tys() {
                                                    let t = blaze_typeck::PTy(base + i);
                                                    if matches!(body.body().own_ty(t), Ok(Some(n)) if n == other) {
                                                        found = Some(t);
                                                        break;
                                                    }
                                                }
                                            }
                                            found
                                        }
                                    };
                                    if let Some(ft) = mapped {
                                        field_tys.push(ft);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            for (fi, &fty) in field_tys.iter().enumerate() {
                let fidx = u32::try_from(fi).unwrap_or(0);
                let cfp = fp.and_then(|p| child_of(p, Proj::Field(fidx)));
                let ckind = match cfp {
                    Some(q) => blaze_flow::moves::drop_kind(flow, st, fs, q),
                    None => match parent_kind {
                        DropKind::Nothing => DropKind::Nothing,
                        DropKind::Flag => DropKind::Flag,
                        DropKind::Static | DropKind::Open => DropKind::Static,
                    },
                };
                prefix.push(Field { index: fidx, ty: fty });
                match ckind {
                    DropKind::Nothing => {}
                    DropKind::Static => {
                        let slice = arena.alloc_slice_copy(prefix.as_slice());
                        out.push(Part { path: slice, state: PartState::Init });
                    }
                    DropKind::Flag => {
                        let slice = arena.alloc_slice_copy(prefix.as_slice());
                        out.push(Part { path: slice, state: PartState::Maybe });
                    }
                    DropKind::Open => {
                        collect_parts(program, body, tys, flow, st, fs, cfp, ckind, fty, prefix, out, arena, alloc, depth + 1)?;
                    }
                }
                prefix.pop();
            }
            Ok(())
        }

        // Compute plan for every Drop statement in the body.
        for s in 0..body.stmts() {
            let stmt = blaze_body::Stmt(s);
            let blaze_body::StmtKind::Drop { place, .. } = body.stmt(stmt).kind else { continue };
            let (Some(fs), Some(fp)) = (proj.flow_stmt(stmt), proj.flow_place(place)) else {
                let is_dw = drop_with_plans.plans.binary_search_by_key(&stmt.0, |&(s, _)| s.0).is_ok();
                plans.push((stmt, if is_dw { PreDrop::Maybe } else { PreDrop::Init }));
                continue;
            };
            let dk = blaze_flow::moves::drop_kind(&proj.flow, &st, fs, fp);
            let plan = match dk {
                blaze_flow::DropKind::Nothing => PreDrop::Uninit,
                blaze_flow::DropKind::Static => PreDrop::Init,
                blaze_flow::DropKind::Flag => PreDrop::Maybe,
                blaze_flow::DropKind::Open => {
                    let place_ty = body.local(body.place(place).local).ty;
                    let node = body.body().ty(&tys, place_ty).map_err(|error| DropFactsError::PlaceTy { stmt, error })?;
                    if let blaze_typeck::PNode::Adt(adt_key, adt_args) = node
                        && let Some(info) = blaze_build::fact_or_error(program.adt(adt_key)).map_err(DropFactsError::Front)?
                        && matches!(info.kind, blaze_typeck::AdtKind::Enum)
                    {
                        let repr = program.repr(adt_key).map_err(|error| DropFactsError::Layout { adt: adt_key, error })?;
                        let (discr_node, width): (blaze_typeck::PNode, u32) = match repr.int {
                            Some(blaze_build::layout::IntRepr::Signed(it)) => {
                                let w = match it {
                                    blaze_typeck::IntTy::I8 => 8,
                                    blaze_typeck::IntTy::I16 => 16,
                                    blaze_typeck::IntTy::I32 => 32,
                                    blaze_typeck::IntTy::I64 | blaze_typeck::IntTy::Isize => 64,
                                    blaze_typeck::IntTy::I128 => 128,
                                };
                                (blaze_typeck::PNode::Int(it), w)
                            }
                            Some(blaze_build::layout::IntRepr::Unsigned(ut)) => {
                                let w = match ut {
                                    blaze_typeck::UintTy::U8 => 8,
                                    blaze_typeck::UintTy::U16 => 16,
                                    blaze_typeck::UintTy::U32 => 32,
                                    blaze_typeck::UintTy::U64 | blaze_typeck::UintTy::Usize => 64,
                                    blaze_typeck::UintTy::U128 => 128,
                                };
                                (blaze_typeck::PNode::Uint(ut), w)
                            }
                            None => (blaze_typeck::PNode::Int(blaze_typeck::IntTy::Isize), 64),
                        };
                        let mask = if width == 128 { u128::MAX } else { (1u128 << width) - 1 };
                        let discr_ty = find_node(discr_node).unwrap_or(bool_ty);
                        let mut variants = AVec::new_in(alloc);
                        for (vi, variant) in info.variants.iter().enumerate() {
                            let v_idx = u32::try_from(vi).unwrap_or(0);
                            let discriminant = program.discriminant(adt_key, v_idx)
                                .map_err(|error| DropFactsError::Layout { adt: adt_key, error })?;
                            let raw_d = blaze_build::fact_or_error(discriminant)
                                .map_err(DropFactsError::Front)?
                                .unwrap_or_else(|| i128::from(v_idx));
                            let discr = raw_d.cast_unsigned() & mask;
                            let vfp = child_flow_place(fp, blaze_flow::Proj::Downcast(v_idx));
                            let vkind = match vfp {
                                Some(q) => blaze_flow::moves::drop_kind(&proj.flow, &st, fs, q),
                                None => blaze_flow::DropKind::Static,
                            };
                            let start = usize::try_from(variant.fields.start).unwrap_or(0);
                            let len = usize::try_from(variant.fields.len).unwrap_or(0);
                            let mut vparts = AVec::new_in(alloc);
                            if let Some(fields) = info.fields.get(start..start + len) {
                                for (fi, f) in fields.iter().enumerate() {
                                    let fidx = u32::try_from(fi).unwrap_or(0);
                                    let Ok(fnode) = info.types.node(f.ty) else { continue };
                                    let mapped = match fnode {
                                        blaze_typeck::PNode::Param(pidx) => body
                                            .body()
                                            .ty_list(&tys, adt_args)
                                            .ok()
                                            .and_then(|l| l.iter().nth(pidx as usize)),
                                        other => find_node(other),
                                    };
                                    let Some(fty) = mapped else { continue };
                                    let cfp = vfp.and_then(|p| child_flow_place(p, blaze_flow::Proj::Field(fidx)));
                                    let ckind = match cfp {
                                        Some(q) => blaze_flow::moves::drop_kind(&proj.flow, &st, fs, q),
                                        None => match vkind {
                                            blaze_flow::DropKind::Nothing => blaze_flow::DropKind::Nothing,
                                            blaze_flow::DropKind::Flag => blaze_flow::DropKind::Flag,
                                            blaze_flow::DropKind::Static | blaze_flow::DropKind::Open => blaze_flow::DropKind::Static,
                                        },
                                    };
                                    let mut prefix = AVec::new_in(alloc);
                                    prefix.push(blaze_body_drops::Field { index: fidx, ty: fty });
                                    match ckind {
                                        blaze_flow::DropKind::Nothing => {}
                                        blaze_flow::DropKind::Static => {
                                            let slice = arena.alloc_slice_copy(prefix.as_slice());
                                            vparts.push(blaze_body_drops::Part { path: slice, state: blaze_body_drops::PartState::Init });
                                        }
                                        blaze_flow::DropKind::Flag => {
                                            let slice = arena.alloc_slice_copy(prefix.as_slice());
                                            vparts.push(blaze_body_drops::Part { path: slice, state: blaze_body_drops::PartState::Maybe });
                                        }
                                        blaze_flow::DropKind::Open => {
                                            collect_parts(program, body, tys, &proj.flow, &st, fs, cfp, ckind, fty, &mut prefix, &mut vparts, arena, alloc, 1)?;
                                        }
                                    }
                                }
                            }
                            let parts_slice = arena.alloc_slice_copy(vparts.as_slice());
                            variants.push(blaze_body_drops::VariantDrop { variant: v_idx, discr, parts: parts_slice });
                        }
                        PreDrop::Enum { discr_ty, variants }
                    } else {
                        let mut prefix = AVec::new_in(alloc);
                        let mut parts = AVec::new_in(alloc);
                        collect_parts(program, body, tys, &proj.flow, &st, fs, Some(fp), dk, place_ty, &mut prefix, &mut parts, arena, alloc, 0)?;
                        if parts.is_empty() {
                            PreDrop::Uninit
                        } else {
                            PreDrop::Partial(parts)
                        }
                    }
                }
            };
            plans.push((stmt, plan));
        }
        Ok(Self { program, body, tys, plans, drop_with_plans, bool_ty, alloc })
    }

    fn ty_node(&self, t: blaze_typeck::PTy) -> Option<blaze_typeck::PNode> {
        self.body.body().ty(&self.tys, t).ok()
    }

    fn classify_needs_drop(&self, t: blaze_typeck::PTy, depth: u32) -> blaze_body_drops::NeedsDrop {
        use blaze_body_drops::NeedsDrop;
        use blaze_typeck::PNode;
        if depth > 32 {
            return NeedsDrop::Yes;
        }
        let Some(node) = self.ty_node(t) else { return NeedsDrop::Yes };
        match node {
            PNode::Bool
            | PNode::Char
            | PNode::Int(_)
            | PNode::Uint(_)
            | PNode::Float(_)
            | PNode::Never
            | PNode::Ref(..)
            | PNode::Ptr(..)
            | PNode::FnDef(..)
            | PNode::FnPtr(..)
            | PNode::Str => NeedsDrop::No,
            PNode::Param(_) | PNode::Alias { .. } | PNode::Opaque(..) | PNode::ConstParam(_) => NeedsDrop::Generic,
            PNode::Tuple(l) => {
                let Ok(entries) = self.body.body().ty_list(&self.tys, l) else { return NeedsDrop::Yes };
                let mut generic = false;
                for sub in entries.iter() {
                    match self.classify_needs_drop(sub, depth + 1) {
                        NeedsDrop::Yes => return NeedsDrop::Yes,
                        NeedsDrop::Generic => generic = true,
                        NeedsDrop::No => {}
                    }
                }
                if generic { NeedsDrop::Generic } else { NeedsDrop::No }
            }
            PNode::Array(elem, _) | PNode::Slice(elem) => self.classify_needs_drop(elem, depth + 1),
            PNode::Adt(k, args) => {
                if self.program.lang_item(blaze_typeck::LangItem::ManuallyDrop).ok().and_then(|a| blaze_query::fact_or_none(a)) == Some(k) {
                    return NeedsDrop::No;
                }
                if self.program.lang_item(blaze_typeck::LangItem::OwnedBox).ok().and_then(|a| blaze_query::fact_or_none(a)) == Some(k) {
                    return NeedsDrop::Yes;
                }
                if let Some((drop_trait, _)) =blaze_query::fact_or_none( self.program.drop_trait()) {
                    if self.program.adt_drop_impl(0, drop_trait, k, self.alloc).ok().and_then(|a| blaze_query::fact_or_none(a)).is_some() {
                        return NeedsDrop::Yes;
                    }
                }
                let Some(info) =blaze_query::fact_or_none( self.program.adt(k)) else { return NeedsDrop::Yes };
                if matches!(info.kind, blaze_typeck::AdtKind::Union) {
                    return NeedsDrop::No;
                }
                if args.len > 0 {
                    if let Ok(entries) = self.body.body().ty_list(&self.tys, args) {
                        for a in entries.iter() {
                            if matches!(self.classify_needs_drop(a, depth + 1), NeedsDrop::Generic | NeedsDrop::Yes) {
                                return NeedsDrop::Generic;
                            }
                        }
                    }
                }
                let mut generic = false;
                for f in info.fields {
                    if let Ok(fn_node) = info.types.node(f.ty) {
                        if matches!(fn_node, PNode::Param(_) | PNode::Adt(..)) {
                            generic = true;
                        }
                    }
                }
                if generic { NeedsDrop::Yes } else { NeedsDrop::No }
            }
            _ => NeedsDrop::Yes,
        }
    }
}

impl<P: crate::seam::FrontEnd> blaze_body_drops::DropFacts for FlowDropFacts<'_, P> {
    fn at(&self, drop: blaze_body::Stmt) -> blaze_body_drops::DropState<'_> {
        use blaze_body_drops::DropState;
        match self.plans.iter().find(|(s, _)| *s == drop).map(|(_, p)| p) {
            Some(PreDrop::Uninit) => DropState::Uninit,
            Some(PreDrop::Init) | None => DropState::Init,
            Some(PreDrop::Maybe) => DropState::Maybe,
            Some(PreDrop::Partial(parts)) => DropState::Partial(parts.as_slice()),
            Some(PreDrop::Enum { discr_ty, variants }) => DropState::Enum { discr_ty: *discr_ty, variants: variants.as_slice() },
        }
    }

    fn needs_drop(&self, ty: blaze_typeck::PTy) -> blaze_body_drops::NeedsDrop {
        self.classify_needs_drop(ty, 0)
    }

    fn bool_ty(&self) -> blaze_typeck::PTy {
        self.bool_ty
    }

    fn type_table(&self) -> Option<blaze_typeck::PTys<'_>> {
        Some(self.tys)
    }

    fn project_ty(&self, ty: blaze_typeck::PTy, proj: blaze_body::Proj) -> Option<blaze_typeck::PTy> {
        use blaze_body::Proj;
        use blaze_typeck::PNode;
        let node = self.ty_node(ty)?;
        match (proj, node) {
            (Proj::Deref, PNode::Ref(_, inner) | PNode::Ptr(_, inner)) => Some(inner),
            (Proj::DerefBox, PNode::Adt(_, args)) => self.body.body().ty_list(&self.tys, args).ok()?.iter().next(),
            (Proj::Index(_) | Proj::ConstIndex { .. }, PNode::Array(elem, _) | PNode::Slice(elem)) => Some(elem),
            (Proj::Subslice { .. }, PNode::Slice(_)) => Some(ty),
            (Proj::Downcast(_), _) => Some(ty),
            _ => None,
        }
    }

    fn drop_with(&self, drop: blaze_body::Stmt) -> blaze_body_drops::DropWithPlan {
        self.drop_with_plans.plan_for(drop)
    }

    fn structural_drops(&self) -> blaze_body_drops::StructuralDropTree<'_> {
        self.drop_with_plans.tree()
    }
}

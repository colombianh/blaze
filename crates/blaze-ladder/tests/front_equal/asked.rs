//! A RECORDING `FrontEnd`: every question the back half asks of a program, with its answer,
//! written as text (shown.rs) into a log in the test's frame, the program answering as it
//! would with no wrapper. Two logs, one of each program over the same names, are compared
//! question by question (front_equal.rs).
//!
//! A question names what it is about by item key; a row index (`i`) is written as its fn's
//! key, a type as its tree. A question whose answer is the program's own shape rather than a
//! fact of the Rust program is forwarded and not logged: `fn_count`, `types`, `fn_index` (a row
//! index), `check_all` (the whole program's form), `make_asked`, `done`, `last_projection` (the
//! text of a cause), `static_records` (the statics made SO FAR: the lazy program makes them
//! one body at a time; each static's value is logged where the walk takes it, front_equal/
//! over.rs).
//!
//! THE PLANT (the control, rule 23): `plant: Some(key)` flips the ABI `fn_abi` answers for
//! `key` (Rust to C, C and rust-call to Rust). The flipped answer is the one logged and the one
//! the build is given, as a wrong program would give it.

use core::cell::{Cell, Ref, RefCell};
use core::fmt::{Arguments, Write as _};

use blaze_build::layout::{ReprAttrs, ValidRange};
use blaze_build::{Abi, Answer, CallerSite, FmtPiece, HeadNeed, Instance, InstanceKey, Intrinsic, StaticItem};
use blaze_ids::ContentId;
use blaze_ladder::front_words::FnLang;
use blaze_ladder::front2::body_reads::ReadsDigest;
use blaze_ladder::front2::builtins_shim::Builtins;
use blaze_ladder::front2::const_at::{ConstAtWhy, ConstNeed};
use blaze_ladder::front2::start::RustStart;
use blaze_ladder::run::{ClosureTable, RunError};
use blaze_ladder::seam::{CheckedBodies, FnFacts, FrontEnd, LangRefusal, PositionGap, SeamData, SeamRecipe};
use blaze_own::{AString, AVec, Alloc};
use blaze_typeck::{Adt, Checked, ExprId, FmtTrait, FnSig, ItemKey, LangItem, List, Name, PTy, PTys, PatId, PortableTys, ResolveError};

use super::shown;

const WRITES: &str = "an answer writes into the test's frame";

// Observe the settled value by reference, returning ownership to the caller. A need
// writes its own log entry and exits through Answer's residual, never through None.
fn render<'a, T>(
    out: &mut AString<'a>,
    answer: Answer<T, HeadNeed>,
    show: impl FnOnce(&mut AString<'a>, Option<&T>) -> core::fmt::Result,
) -> Answer<T, HeadNeed> {
    let value = answer.map_need(|need| {
        write!(out, "need {:?}", need.item).expect(WRITES);
        need
    })?;
    show(out, value.as_ref()).expect(WRITES);
    match value {
        Some(value) => Answer::have(value),
        None => Answer::absent(),
    }
}

fn render_result<'a, T, E>(
    out: &mut AString<'a>,
    result: Result<Answer<T, HeadNeed>, E>,
    show: impl FnOnce(&mut AString<'a>, Result<Option<&T>, &E>) -> core::fmt::Result,
) -> Result<Answer<T, HeadNeed>, E> {
    match result {
        Ok(answer) => Ok(render(out, answer, |o, value| show(o, Ok(value)))),
        Err(error) => {
            show(out, Err(&error)).expect(WRITES);
            Err(error)
        }
    }
}

fn planted_abi(first: &Cell<Option<ItemKey>>, plant: Option<ItemKey>, key: ItemKey, answer: Answer<Abi, HeadNeed>) -> Answer<Abi, HeadNeed> {
    answer.map(|abi| {
        if first.get().is_none() {
            first.set(Some(key));
        }
        if plant != Some(key) {
            return abi;
        }
        match abi {
            Abi::Rust => Abi::C,
            Abi::C | Abi::RustCall => Abi::Rust,
        }
    })
}

/// One question and the answer it was given.
pub struct Entry<'a> {
    pub question: AString<'a>,
    pub answer: AString<'a>,
}

/// `inner` answering, every answer logged.
pub struct Asked<'a, P> {
    pub inner: P,
    log: RefCell<AVec<'a, Entry<'a>>>,
    plant: Option<ItemKey>,
    /// The first fn `fn_abi` answered `Some` for: the control's key.
    first_abi: Cell<Option<ItemKey>>,
    a: Alloc<'a>,
}

impl<'a, P: FrontEnd> Asked<'a, P> {
    pub fn new(inner: P, plant: Option<ItemKey>, a: Alloc<'a>) -> Asked<'a, P> {
        Asked { inner, log: RefCell::new(AVec::new_in(a)), plant, first_abi: Cell::new(None), a }
    }

    /// Every question asked, in the order asked.
    pub fn log(&self) -> Ref<'_, AVec<'a, Entry<'a>>> {
        self.log.borrow()
    }

    pub fn first_abi(&self) -> Option<ItemKey> {
        self.first_abi.get()
    }

    /// A question the walk's maker asks outside the seam (front_equal/over.rs: a static's value).
    pub fn note(&self, question: Arguments<'_>, answer: impl FnOnce(&mut AString<'a>) -> core::fmt::Result) {
        let mut q = AString::new_in(self.a);
        q.write_fmt(question).expect(WRITES);
        let mut o = AString::new_in(self.a);
        answer(&mut o).expect(WRITES);
        self.log.borrow_mut().push(Entry { question: q, answer: o });
    }

    fn text(&self) -> AString<'a> {
        AString::new_in(self.a)
    }

    fn push(&self, question: AString<'a>, answer: AString<'a>) {
        self.log.borrow_mut().push(Entry { question, answer });
    }

    fn fact<T>(&self, question: Arguments<'_>, answer: Answer<T, HeadNeed>, show: impl FnOnce(&mut AString<'a>, Option<&T>) -> core::fmt::Result) -> Answer<T, HeadNeed> {
        let mut q = self.text();
        q.write_fmt(question).expect(WRITES);
        let mut o = self.text();
        let answer = render(&mut o, answer, show);
        self.push(q, o);
        answer
    }

    fn result<T, E>(&self, question: Arguments<'_>, result: Result<Answer<T, HeadNeed>, E>, show: impl FnOnce(&mut AString<'a>, Result<Option<&T>, &E>) -> core::fmt::Result) -> Result<Answer<T, HeadNeed>, E> {
        let mut q = self.text();
        q.write_fmt(question).expect(WRITES);
        let mut o = self.text();
        let result = render_result(&mut o, result, show);
        self.push(q, o);
        result
    }

    fn key_of(&self, i: usize) -> ItemKey {
        self.inner.function(i).key
    }
}

/// A ground list's answer: the item and its arguments as trees.
fn instance(o: &mut AString<'_>, ground: &PortableTys<'_>, item: ItemKey, args: List) -> core::fmt::Result {
    write!(o, "{item:?}<")?;
    shown::args(o, ground.view(), args)?;
    o.write_str(">")
}

impl<'a, P: FrontEnd> FrontEnd for Asked<'a, P> {
    fn fn_count(&self) -> usize {
        self.inner.fn_count()
    }

    fn function(&self, i: usize) -> FnFacts<'_> {
        let f = self.inner.function(i);
        self.note(format_args!("function {:?}", f.key), |o| shown::facts(o, &f));
        f
    }

    fn c_variadic(&self, key: ItemKey) -> Answer<u32, HeadNeed> {
        let r = self.inner.c_variadic(key);
        self.fact(format_args!("c_variadic {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn legacy_const_generics(&self, key: ItemKey) -> &[u32] {
        let r = self.inner.legacy_const_generics(key);
        self.note(format_args!("legacy_const_generics {key:?}"), |o| write!(o, "{r:?}"));
        r
    }

    fn entry(&self) -> Answer<usize, HeadNeed> {
        let r = self.inner.entry();
        self.fact(format_args!("entry"), r, |o, value| write!(o, "{:?}", value.map(|&i| self.key_of(i))))
    }

    fn types(&self) -> PTys<'_> {
        self.inner.types()
    }

    fn body_types(&self, i: usize) -> PTys<'_> {
        self.inner.body_types(i)
    }

    fn resolve(&self, i: usize, item: ItemKey, args: List, ground: &mut PortableTys<'_>) -> Result<(ItemKey, List), ResolveError> {
        let mut q = self.text();
        write!(q, "resolve in {:?}: ", self.key_of(i)).expect(WRITES);
        instance(&mut q, ground, item, args).expect(WRITES);
        let r = self.inner.resolve(i, item, args, ground);
        let mut o = self.text();
        match &r {
            Ok((k, l)) => instance(&mut o, ground, *k, *l),
            Err(e) => write!(o, "{e:?}"),
        }
        .expect(WRITES);
        self.push(q, o);
        r
    }

    fn holds(&self, i: usize, trait_: ItemKey, ty: PTy, ground: &mut PortableTys<'_>) -> Result<Answer<bool, HeadNeed>, ResolveError> {
        let mut q = self.text();
        write!(q, "holds in {:?}: {trait_:?} for ", self.key_of(i)).expect(WRITES);
        shown::ty(&mut q, ground.view(), ty).expect(WRITES);
        let r = self.inner.holds(i, trait_, ty, ground);
        let mut o = self.text();
        let r = render_result(&mut o, r, |o, result| match result {
            Ok(Some(value)) => write!(o, "Ok({value})"),
            Ok(None) => o.write_str("Ok(None)"),
            Err(error) => write!(o, "Err({error:?})"),
        });
        self.push(q, o);
        r
    }

    fn adt_drop_impl(&self, i: usize, drop_trait: ItemKey, adt: ItemKey, alloc: Alloc<'_>) -> Result<Answer<ItemKey, HeadNeed>, ResolveError> {
        let r = self.inner.adt_drop_impl(i, drop_trait, adt, alloc);
        self.result(format_args!("adt_drop_impl in {:?}: {drop_trait:?} {adt:?}", self.key_of(i)), r, |o, value| write!(o, "{value:?}"))
    }

    fn make_asked(&mut self, i: usize) -> Result<Answer<bool, HeadNeed>, RunError> {
        self.inner.make_asked(i)
    }

    fn sig(&self, i: usize) -> FnSig<'_> {
        let s = self.inner.sig(i);
        self.note(format_args!("sig {:?}", self.key_of(i)), |o| shown::sig(o, &s));
        s
    }

    fn fn_index(&self, key: ItemKey) -> Answer<usize, HeadNeed> {
        self.inner.fn_index(key)
    }

    fn specialized_row(&self, i: usize, args: &[PTy], ground: PTys<'_>) -> Answer<usize, HeadNeed> {
        self.inner.specialized_row(i, args, ground)
    }

    fn specialize_inline_for(&mut self, i: usize, args: &[PTy], ground: PTys<'_>) -> Result<Answer<(usize, Option<Checked<'static>>), HeadNeed>, RunError> {
        self.inner.specialize_inline_for(i, args, ground)
    }

    fn soft_float_routines(&self, alloc: Alloc<'_>) -> Builtins {
        let r = self.inner.soft_float_routines(alloc);
        self.note(format_args!("soft_float_routines"), |o| write!(o, "{r:?}"));
        r
    }

    fn fn_abi(&self, key: ItemKey) -> Answer<Abi, HeadNeed> {
        let answer = planted_abi(&self.first_abi, self.plant, key, self.inner.fn_abi(key));
        self.fact(format_args!("fn_abi {key:?}"), answer, |o, value| write!(o, "{value:?}"))
    }

    fn check_all(&mut self) -> Result<CheckedBodies, RunError> {
        self.inner.check_all()
    }

    fn restore_checked(&mut self, checked: &mut [Option<Checked<'static>>]) {
        self.inner.restore_checked(checked)
    }

    fn body_reads(&self, i: usize, checked: &Checked<'static>) -> Answer<ReadsDigest, HeadNeed> {
        let r = self.inner.body_reads(i, checked);
        self.fact(format_args!("body_reads {:?}", self.key_of(i)), r, |o, value| write!(o, "{value:?}"))
    }

    fn check_one(&mut self, key: ItemKey) -> Result<Answer<(usize, Checked<'static>), HeadNeed>, RunError> {
        let r = self.inner.check_one(key);
        self.result(format_args!("check_one {key:?}"), r, |o, value| match value {
            Ok(Some(_)) => o.write_str("a checked body"),
            Ok(None) => o.write_str("none"),
            Err(e) => write!(o, "refused: {e}"),
        })
    }

    fn head_row(&mut self, key: ItemKey) -> Result<Answer<usize, HeadNeed>, RunError> {
        let r = self.inner.head_row(key);
        self.result(format_args!("head_row {key:?}"), r, |o, value| match value {
            Ok(Some(_)) => o.write_str("a row"),
            Ok(None) => o.write_str("none"),
            Err(e) => write!(o, "refused: {e}"),
        })
    }

    fn done(&mut self, i: usize) {
        self.inner.done(i)
    }

    fn fn_lang(&self, l: FnLang) -> Answer<ItemKey, HeadNeed> {
        let r = self.inner.fn_lang(l);
        self.fact(format_args!("fn_lang {l:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn drop_trait(&self) -> Answer<(ItemKey, Option<ItemKey>), HeadNeed> {
        let r = self.inner.drop_trait();
        self.fact(format_args!("drop_trait"), r, |o, value| write!(o, "{value:?}"))
    }

    fn drop_with_trait(&self) -> Answer<(ItemKey, Option<ItemKey>), HeadNeed> {
        self.inner.drop_with_trait()
    }

    fn adt_is_linear(&self, adt: ItemKey) -> Answer<(), HeadNeed> {
        self.inner.adt_is_linear(adt)
    }
    fn adt_is_holds(&self, adt: ItemKey) -> Answer<(), HeadNeed> {
        self.inner.adt_is_holds(adt)
    }
    fn adt_is_bump_alloc(
        &self,
        i: usize,
        adt: ItemKey,
        alloc: Alloc<'_>,
    ) -> Result<Answer<bool, HeadNeed>, ResolveError> {
        self.inner.adt_is_bump_alloc(i, adt, alloc)
    }

    fn drop_with_types(&self) -> PTys<'_> {
        self.inner.drop_with_types()
    }

    fn drop_with_impls<'scratch>(
        &self,
        i: usize,
        drop_with_trait: ItemKey,
        shape: blaze_typeck::Shape,
        alloc: Alloc<'scratch>,
    ) -> Result<blaze_own::Vec<blaze_ladder::front2::drop_with::ImplPattern, Alloc<'scratch>>, ResolveError> {
        self.inner.drop_with_impls(i, drop_with_trait, shape, alloc)
    }

    fn lang_item(&self, item: LangItem) -> Result<Answer<ItemKey, HeadNeed>, LangRefusal> {
        let r = self.inner.lang_item(item);
        self.result(format_args!("lang_item {item:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn lang_trait_fn(&self, trait_: LangItem, name: &str) -> Answer<ItemKey, HeadNeed> {
        let r = self.inner.lang_trait_fn(trait_, name);
        self.fact(format_args!("lang_trait_fn {trait_:?} {name}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn termination_report(&self) -> Answer<ItemKey, HeadNeed> {
        let r = self.inner.termination_report();
        self.fact(format_args!("termination_report"), r, |o, value| write!(o, "{value:?}"))
    }

    fn object_trait(&self, t: ItemKey) -> Answer<blaze_build::vtable::ObjectTrait<'_>, HeadNeed> {
        let r = self.inner.object_trait(t);
        self.fact(format_args!("object_trait {t:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn object_table(&mut self, t: ItemKey) -> Result<Answer<bool, HeadNeed>, RunError> {
        let r = self.inner.object_table(t);
        self.result(format_args!("object_table {t:?}"), r, |o, value| match value {
            Ok(Some(made)) => write!(o, "{made}"),
            Ok(None) => o.write_str("none"),
            Err(e) => write!(o, "refused: {e}"),
        })
    }

    fn adt(&self, key: ItemKey) -> Answer<Adt<'_>, HeadNeed> {
        let r = self.inner.adt(key);
        self.fact(format_args!("adt {key:?}"), r, |o, value| shown::adt(o, value.copied()))
    }

    fn item_named(&self, key: ItemKey) -> Answer<Box<str>, HeadNeed> {
        let r = self.inner.item_named(key);
        self.fact(format_args!("item_named {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn left_out(&self, key: ItemKey) -> Answer<&str, HeadNeed> {
        let r = self.inner.left_out(key);
        self.fact(format_args!("left_out {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn nounwind(&self, key: ItemKey) -> Answer<bool, HeadNeed> {
        let r = self.inner.nounwind(key);
        self.fact(format_args!("nounwind {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn fn_attrs(&self, key: ItemKey) -> blaze_lir::func::FnAttrs {
        let r = self.inner.fn_attrs(key);
        self.note(format_args!("fn_attrs {key:?}"), |o| write!(o, "{r:?}"));
        r
    }

    // A table of type names, not an answer to log (as `types`).
    fn type_names(&self) -> Answer<&dyn blaze_build::type_name::TypeNames, HeadNeed> {
        self.inner.type_names()
    }

    fn track_caller(&self, key: ItemKey) -> Answer<bool, HeadNeed> {
        let r = self.inner.track_caller(key);
        self.fact(format_args!("track_caller {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    // The site only, not the gap: the two fronts give no place by different steps (the old
    // front's `NotLive`, the lazy one's own), and the log compares what was answered.
    fn caller_site(&self, owner: ItemKey, expr: ExprId) -> Result<CallerSite<'_>, blaze_build::SiteGap> {
        let r = self.inner.caller_site(owner, expr);
        self.note(format_args!("caller_site {owner:?} {expr:?}"), |o| write!(o, "{:?}", r.as_ref().ok()));
        r
    }

    fn caller_site_at(&self, owner: ItemKey, offset: u32) -> Result<CallerSite<'_>, blaze_build::SiteGap> {
        let r = self.inner.caller_site_at(owner, offset);
        self.note(format_args!("caller_site_at {owner:?} {offset}"), |o| write!(o, "{:?}", r.as_ref().ok()));
        r
    }

    fn def_site(&self, item: ItemKey) -> Result<CallerSite<'_>, blaze_build::SiteGap> {
        let r = self.inner.def_site(item);
        self.note(format_args!("def_site {item:?}"), |o| write!(o, "{:?}", r.as_ref().ok()));
        r
    }

    fn site_heads(&mut self, owner: ItemKey) -> Result<(), RunError> {
        let r = self.inner.site_heads(owner);
        self.note(format_args!("site_heads {owner:?}"), |o| match &r {
            Ok(()) => write!(o, "asked"),
            Err(e) => write!(o, "refused: {e}"),
        });
        r
    }

    fn expr_site(&self, owner: ItemKey, expr: ExprId) -> Answer<u32, HeadNeed> {
        let r = self.inner.expr_site(owner, expr);
        self.fact(format_args!("expr_site {owner:?} {expr:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn source_position(&self, item: ItemKey, site: u32) -> Result<(u32, u32), PositionGap> {
        let r = self.inner.source_position(item, site);
        self.note(format_args!("source_position {item:?} {site}"), |o| write!(o, "{r:?}"));
        r
    }

    fn rust_start(&self) -> Answer<&RustStart, HeadNeed> {
        let r = self.inner.rust_start();
        self.fact(format_args!("rust_start"), r, |o, value| match value {
            Some(s) => {
                write!(o, "lang_start {:?} main {:?} returns ", s.lang_start, s.main)?;
                shown::ty(o, self.inner.types(), s.returns)
            }
            None => o.write_str("none"),
        })
    }

    fn lang_named(&self, name: &str) -> Answer<ItemKey, HeadNeed> {
        let r = self.inner.lang_named(name);
        self.fact(format_args!("lang_named {name}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn coroutine_recipe(&self, owner: ItemKey, ordinal: u32) -> Result<Answer<&SeamRecipe, HeadNeed>, blaze_flow_lower::Refusal> {
        let r = self.inner.coroutine_recipe(owner, ordinal);
        self.result(format_args!("coroutine_recipe {owner:?} #{ordinal}"), r, |o, value| match value {
            Ok(Some(_)) => o.write_str("a recipe"),
            Ok(None) => o.write_str("none"),
            Err(e) => write!(o, "refused {e:?}"),
        })
    }

    fn opaque_of(&self, opaque: ItemKey) -> Answer<(ItemKey, u32), HeadNeed> {
        let r = self.inner.opaque_of(opaque);
        self.fact(format_args!("opaque_of {opaque:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn opaque_filed(&self, opaque: ItemKey) -> ItemKey {
        self.inner.opaque_filed(opaque)
    }

    fn opaque_head(&mut self, opaque: ItemKey) -> Result<Answer<bool, HeadNeed>, RunError> {
        self.inner.opaque_head(opaque)
    }

    fn alias_definer(&self, alias: ItemKey) -> Result<ItemKey, blaze_ladder::front2::tait::DefinerMiss> {
        let r = self.inner.alias_definer(alias);
        self.note(format_args!("alias_definer {alias:?}"), |o| write!(o, "{r:?}"));
        r
    }

    fn last_projection(&self) -> Answer<Box<str>, HeadNeed> {
        self.inner.last_projection()
    }

    fn const_record(&self, item: ItemKey) -> Answer<&SeamData, HeadNeed> {
        let r = self.inner.const_record(item);
        self.fact(format_args!("const_record {item:?}"), r, |o, value| match value {
            Some(d) => shown::data(o, d),
            None => o.write_str("none"),
        })
    }

    fn const_at(&mut self, need: ConstNeed, from: PTys<'_>, args: &[PTy], build: blaze_ladder::front2::const_at::BuildFacts<'_>) -> Result<SeamData, ConstAtWhy> {
        let mut q = self.text();
        write!(q, "const_at {need:?} <").expect(WRITES);
        shown::types(&mut q, from, args).expect(WRITES);
        q.push_str(">");
        let r = self.inner.const_at(need, from, args, build);
        let mut o = self.text();
        match &r {
            Ok(d) => shown::data(&mut o, d),
            Err(why) => write!(o, "{why:?}"),
        }
        .expect(WRITES);
        self.push(q, o);
        r
    }

    fn const_fn_instance(&self, key: InstanceKey, ground: &mut PortableTys<'_>, scratch: Alloc<'_>) -> Answer<Instance, HeadNeed> {
        let r = self.inner.const_fn_instance(key, ground, scratch);
        let mut o = self.text();
        let r = render(&mut o, r, |o, value| match value {
            Some(Instance { item, args }) => instance(o, ground, *item, *args),
            None => o.write_str("none"),
        });
        let mut q = self.text();
        write!(q, "const_fn_instance {key:?}").expect(WRITES);
        self.push(q, o);
        r
    }

    fn const_vtable_ref(&self, key: blaze_build::vtable::VtableKey, ground: &mut PortableTys<'_>, scratch: Alloc<'_>) -> Answer<blaze_build::vtable::VtableRef, HeadNeed> {
        let r = self.inner.const_vtable_ref(key, ground, scratch);
        let mut o = self.text();
        let r = render(&mut o, r, |o, value| match value {
            Some(v) => write!(o, "{v:?}"),
            None => o.write_str("none"),
        });
        let mut q = self.text();
        write!(q, "const_vtable_ref {key:?}").expect(WRITES);
        self.push(q, o);
        r
    }

    fn evaluates_at_args(&self) -> Answer<bool, HeadNeed> {
        let r = self.inner.evaluates_at_args();
        self.fact(format_args!("evaluates_at_args"), r, |o, value| match value { Some(value) => write!(o, "{value}"), None => o.write_str("none") })
    }

    fn static_records(&self) -> &[(ItemKey, SeamData)] {
        self.inner.static_records()
    }

    fn format_template(&self, owner: ItemKey, e: ExprId) -> Answer<&[FmtPiece<'_>], HeadNeed> {
        let r = self.inner.format_template(owner, e);
        self.fact(format_args!("format_template {owner:?} {e:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn fmt_argument_new(&self, trait_: FmtTrait) -> Answer<ItemKey, HeadNeed> {
        let r = self.inner.fmt_argument_new(trait_);
        self.fact(format_args!("fmt_argument_new {trait_:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn fmt_argument_adt(&self) -> Answer<ItemKey, HeadNeed> {
        let r = self.inner.fmt_argument_adt();
        self.fact(format_args!("fmt_argument_adt"), r, |o, value| write!(o, "{value:?}"))
    }

    fn int_lit(&self, owner: ItemKey, e: ExprId) -> Answer<u128, HeadNeed> {
        let r = self.inner.int_lit(owner, e);
        self.fact(format_args!("int_lit {owner:?} {e:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn int_pat(&self, owner: ItemKey, p: PatId) -> Answer<u128, HeadNeed> {
        let r = self.inner.int_pat(owner, p);
        self.fact(format_args!("int_pat {owner:?} {p:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn string(&self, owner: ItemKey, e: ExprId) -> Answer<&[u8], HeadNeed> {
        let r = self.inner.string(owner, e);
        self.fact(format_args!("string {owner:?} {e:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn float_lit(&self, owner: ItemKey, e: ExprId) -> Answer<(u64, u32), HeadNeed> {
        let r = self.inner.float_lit(owner, e);
        self.fact(format_args!("float_lit {owner:?} {e:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn float_pat(&self, owner: ItemKey, p: PatId) -> Answer<(u64, u32), HeadNeed> {
        let r = self.inner.float_pat(owner, p);
        self.fact(format_args!("float_pat {owner:?} {p:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn str_pat(&self, owner: ItemKey, p: PatId) -> Answer<&[u8], HeadNeed> {
        let r = self.inner.str_pat(owner, p);
        self.fact(format_args!("str_pat {owner:?} {p:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn normalize(&self, trait_: ItemKey, name: Name, args: &[PTy], ground: &mut PortableTys<'_>) -> Result<Answer<PTy, HeadNeed>, ResolveError> {
        let mut q = self.text();
        write!(q, "normalize <{trait_:?}>::{name:?} <").expect(WRITES);
        shown::types(&mut q, ground.view(), args).expect(WRITES);
        q.push_str(">");
        let r = self.inner.normalize(trait_, name, args, ground);
        let mut o = self.text();
        let r = render_result(&mut o, r, |o, value| match value {
            Ok(Some(t)) => shown::ty(o, ground.view(), *t),
            Ok(None) => o.write_str("none"),
            Err(e) => write!(o, "{e:?}"),
        });
        self.push(q, o);
        r
    }

    fn repr(&self, key: ItemKey) -> Result<ReprAttrs, blaze_build::layout::Missing> {
        let r = self.inner.repr(key);
        self.note(format_args!("repr {key:?}"), |o| write!(o, "{r:?}"));
        r
    }

    fn valid_range(&self, key: ItemKey) -> Result<ValidRange, blaze_build::layout::Missing> {
        let r = self.inner.valid_range(key);
        self.note(format_args!("valid_range {key:?}"), |o| write!(o, "{r:?}"));
        r
    }

    fn intrinsic(&self, item: ItemKey) -> Answer<Intrinsic, HeadNeed> {
        let r = self.inner.intrinsic(item);
        self.fact(format_args!("intrinsic {item:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn foreign_static(&self, key: ItemKey) -> Answer<&str, HeadNeed> {
        let r = self.inner.foreign_static(key);
        self.fact(format_args!("foreign_static {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }
    fn static_item(&self, key: ItemKey) -> Answer<StaticItem, HeadNeed> {
        let r = self.inner.static_item(key);
        self.fact(format_args!("static_item {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn discriminant(&self, adt: ItemKey, variant: u32) -> Result<Answer<i128, HeadNeed>, blaze_build::layout::Missing> {
        let r = self.inner.discriminant(adt, variant);
        self.result(format_args!("discriminant {adt:?} {variant}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn ctor_of(&self, key: ItemKey) -> Answer<(ItemKey, u32), HeadNeed> {
        let r = self.inner.ctor_of(key);
        self.fact(format_args!("ctor_of {key:?}"), r, |o, value| write!(o, "{value:?}"))
    }

    fn code_of(&self, i: usize) -> ContentId {
        let r = self.inner.code_of(i);
        self.note(format_args!("code_of {:?}", self.key_of(i)), |o| write!(o, "{r:?}"));
        r
    }

    fn item_text(&self, i: usize) -> Answer<&str, HeadNeed> {
        self.inner.item_text(i)
    }

    fn has_inline_for(&self, i: usize) -> Answer<bool, HeadNeed> {
        self.inner.has_inline_for(i)
    }

    fn shared_front(&self) -> Answer<blaze_ladder::front2::program::lazy::SharedLazyFrontHandle, HeadNeed> {
        self.inner.shared_front()
    }

    fn can_share_resolve(&self, item: ItemKey, resolved: Option<ItemKey>) -> Answer<bool, HeadNeed> {
        self.inner.can_share_resolve(item, resolved)
    }

    fn key_origin(&self, key: ItemKey, alloc: blaze_own::SharedAlloc<'static>) -> Answer<blaze_ladder::front2::program::lazy::shared::SharedKeyOrigin, HeadNeed> {
        self.inner.key_origin(key, alloc)
    }

    fn ensure_key_origin(&mut self, key: ItemKey, origin: &blaze_ladder::front2::program::lazy::shared::SharedKeyOrigin) -> Answer<bool, HeadNeed> {
        self.inner.ensure_key_origin(key, origin)
    }
}

#[test]
fn only_a_present_abi_is_planted_and_a_need_keeps_its_item() {
    let first = Cell::new(None);
    let key = ItemKey(7);
    let missing = HeadNeed { item: ItemKey(9) };
    let a = super::world().a;
    let record = |answer| {
        let mut out = AString::new_in(a);
        let answer = planted_abi(&first, Some(key), key, answer);
        let answer = render(&mut out, answer, |o, value| write!(o, "{value:?}"));
        (out, blaze_build::fact_or_error(answer))
    };
    let (pending, result) = record(Answer::need(missing));
    assert!(matches!(result, Err(blaze_build::BuildError::Unmade(q)) if q == missing));
    let (absent, result) = record(Answer::absent());
    assert!(matches!(result, Ok(None)));
    assert_ne!(pending.as_str(), absent.as_str());
    assert_eq!(first.get(), None);

    let (present, result) = record(Answer::have(Abi::Rust));
    assert!(matches!(result, Ok(Some(Abi::C))));
    assert_eq!(present.as_str(), "Some(C)");
    assert_eq!(first.get(), Some(key));
    let next = planted_abi(&first, Some(key), ItemKey(8), Answer::have(Abi::RustCall));
    assert!(matches!(blaze_build::fact_or_error(next), Ok(Some(Abi::RustCall))));
    assert_eq!(first.get(), Some(key));
}

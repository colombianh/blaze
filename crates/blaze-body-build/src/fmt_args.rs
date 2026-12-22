//! `format_args!` (`Value::FormatArgs`): a `core::fmt::Arguments` value built from the
//! body's template row, its per-use reference operands and the world's template text and
//! `rt::Argument` constructors (blaze-build walk/fmt.rs is the oracle; the template encoding and
//! spec grammar are the pinned library's, quoted there).
//!
//! The body carries for each `format_args!` expression a `FmtTemplateRow` whose `flags` is the
//! source `ExprId` (the world answers the template's literals and specs through
//! `Adts::format_template`), whose `pieces_*` range is a sequence of 8-byte use rows in
//! `fmt_data` (`arg` index u32 LE then the `FmtTrait` tag u32 LE, in the checker's use order:
//! per placeholder its width/precision count uses then its value use), and whose `args` operand
//! list holds one shared-reference operand per use row in that same order.

use blaze_own::Vec;
use core::alloc::Allocator;

use blaze_build::layout::Prim;
use blaze_build::{Abi, FmtPiece, Instance};
use blaze_lir::func::SlotKind;
use blaze_lir::{Ty, Value};
use blaze_typeck::{FmtTrait, List, Mutbl, Name, PNode};

use crate::{BuildError, Cx, V};

/// A literal piece's longest length in the one-byte form.
const SHORT_MAX: usize = 0x7F;
/// The longest literal piece; a longer one is split at char boundaries.
const PIECE_MAX: usize = u16::MAX as usize;
/// The byte of a placeholder with default options formatting the next argument.
const PLAIN_PLACEHOLDER: u8 = 0xC0;

/// The pinned `rt::Argument` constructor for `t`, by name (the refusal names it).
const fn argument_new_name(t: FmtTrait) -> &'static str {
    match t {
        FmtTrait::Display => "new_display",
        FmtTrait::Debug => "new_debug",
        FmtTrait::LowerHex => "new_lower_hex",
        FmtTrait::UpperHex => "new_upper_hex",
        FmtTrait::Octal => "new_octal",
        FmtTrait::Binary => "new_binary",
        FmtTrait::LowerExp => "new_lower_exp",
        FmtTrait::UpperExp => "new_upper_exp",
        FmtTrait::Pointer => "new_pointer",
        FmtTrait::Count => "from_usize",
    }
}

/// The `FmtTrait` of a use row's tag (the encoding blaze-body-lower writes).
fn trait_from_tag(tag: u32) -> Option<FmtTrait> {
    Some(match tag {
        0 => FmtTrait::Display,
        1 => FmtTrait::Debug,
        2 => FmtTrait::LowerHex,
        3 => FmtTrait::UpperHex,
        4 => FmtTrait::Octal,
        5 => FmtTrait::Binary,
        6 => FmtTrait::LowerExp,
        7 => FmtTrait::UpperExp,
        8 => FmtTrait::Pointer,
        9 => FmtTrait::Count,
        _ => return None,
    })
}

/// Appends literal `text` to template `out` in the pinned encoding, split into pieces of at
/// most `u16::MAX` bytes at char boundaries.
fn encode_text<A: Allocator>(text: &str, out: &mut Vec<u8, A>) {
    let mut rest = text;
    while !rest.is_empty() {
        let mut cut = rest.len().min(PIECE_MAX);
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (piece, tail) = rest.split_at(cut);
        if piece.len() <= SHORT_MAX {
            out.push(piece.len() as u8);
        } else {
            out.push(0x80);
            out.extend_from_slice(&(piece.len() as u16).to_le_bytes());
        }
        out.extend_from_slice(piece.as_bytes());
        rest = tail;
    }
}

const FILL_BITS: u32 = (1 << 21) - 1;
const SIGN_PLUS: u32 = 1 << 21;
const SIGN_MINUS: u32 = 1 << 22;
const ALTERNATE: u32 = 1 << 23;
const ZERO_PAD: u32 = 1 << 24;
const DEBUG_LOWER_HEX: u32 = 1 << 25;
const DEBUG_UPPER_HEX: u32 = 1 << 26;
const WIDTH_SET: u32 = 1 << 27;
const PRECISION_SET: u32 = 1 << 28;
const ALIGN_BITS: u32 = 0b11 << 29;
const ALIGN_LEFT: u32 = 0;
const ALIGN_RIGHT: u32 = 1 << 29;
const ALIGN_CENTER: u32 = 2 << 29;
const ALIGN_UNKNOWN: u32 = 3 << 29;
const DEFAULT_FLAGS: u32 = ' ' as u32 | ALIGN_UNKNOWN;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Options {
    flags: u32,
    width: Option<Count>,
    precision: Option<Count>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Count {
    Is(u16),
    Arg,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SpecError {
    Width,
    Precision,
    Type,
}

impl SpecError {
    const fn what(self) -> &'static str {
        match self {
            SpecError::Width => "a format width past `u16::MAX` (a spec rustc refuses)",
            SpecError::Precision => "a format precision without digits or past `u16::MAX` (a spec rustc refuses)",
            SpecError::Type => "a format spec whose type is not `?`, `x?`, `X?`, `x`, `X`, `o`, `b`, `e`, `E`, `p` or none (a spec rustc refuses)",
        }
    }
}

fn parse_spec(spec: &str) -> Result<Options, SpecError> {
    let align_of = |c: char| match c {
        '<' => Some(ALIGN_LEFT),
        '>' => Some(ALIGN_RIGHT),
        '^' => Some(ALIGN_CENTER),
        _ => None,
    };
    let mut flags = DEFAULT_FLAGS;
    let mut rest = spec;
    let mut chars = rest.chars();
    let (first, second) = (chars.next(), chars.next());
    if let (Some(fill), Some(align)) = (first, second.and_then(align_of)) {
        flags = (flags & !(FILL_BITS | ALIGN_BITS)) | fill as u32 | align;
        rest = &rest[fill.len_utf8() + 1..];
    } else if let Some(align) = first.and_then(align_of) {
        flags = (flags & !ALIGN_BITS) | align;
        rest = &rest[1..];
    }
    if let Some(r) = rest.strip_prefix('+') {
        flags |= SIGN_PLUS;
        rest = r;
    } else if let Some(r) = rest.strip_prefix('-') {
        flags |= SIGN_MINUS;
        rest = r;
    }
    if let Some(r) = rest.strip_prefix('#') {
        flags |= ALTERNATE;
        rest = r;
    }
    if let Some(r) = rest.strip_prefix('0')
        && !r.starts_with('$')
    {
        flags |= ZERO_PAD;
        rest = r;
    }
    let (width, r) = count(rest, SpecError::Width)?;
    rest = r;
    if width.is_some() {
        flags |= WIDTH_SET;
    }
    let precision = match rest.strip_prefix('.') {
        Some(r) => {
            let (precision, r) = match r.strip_prefix('*') {
                Some(r) => (Some(Count::Arg), r),
                None => count(r, SpecError::Precision)?,
            };
            rest = r;
            if precision.is_none() {
                return Err(SpecError::Precision);
            }
            flags |= PRECISION_SET;
            precision
        }
        None => None,
    };
    match rest {
        "" | "?" | "x" | "X" | "o" | "b" | "e" | "E" | "p" => {}
        "x?" => flags |= DEBUG_LOWER_HEX,
        "X?" => flags |= DEBUG_UPPER_HEX,
        _ => return Err(SpecError::Type),
    }
    Ok(Options { flags, width, precision })
}

fn split_digits(s: &str) -> (&str, &str) {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    s.split_at(n)
}

fn count(s: &str, too_big: SpecError) -> Result<(Option<Count>, &str), SpecError> {
    let (digits, r) = split_digits(s);
    if !digits.is_empty() {
        if let Some(r) = r.strip_prefix('$') {
            return Ok((Some(Count::Arg), r));
        }
        return Ok((Some(Count::Is(digits.parse::<u16>().map_err(|_| too_big)?)), r));
    }
    let starts = s.chars().next().is_some_and(|c| c == '_' || c.is_alphabetic());
    let n = s.char_indices().find(|&(_, c)| !(c == '_' || c.is_alphanumeric())).map_or(s.len(), |(i, _)| i);
    if starts && let Some(r) = s[n..].strip_prefix('$') {
        return Ok((Some(Count::Arg), r));
    }
    Ok((None, s))
}

fn encode_placeholder<A: Allocator>(o: Options, next_count: &mut u16, out: &mut Vec<u8, A>) {
    let has_flags = o.flags != DEFAULT_FLAGS;
    let indirect = |c: Option<Count>| u8::from(c == Some(Count::Arg));
    let head = PLAIN_PLACEHOLDER
        | u8::from(has_flags)
        | u8::from(o.width.is_some()) << 1
        | u8::from(o.precision.is_some()) << 2
        | indirect(o.width) << 4
        | indirect(o.precision) << 5;
    out.push(head);
    if has_flags {
        out.extend_from_slice(&o.flags.to_le_bytes());
    }
    for c in [o.width, o.precision].into_iter().flatten() {
        let field = match c {
            Count::Is(n) => n,
            Count::Arg => {
                let at = *next_count;
                *next_count += 1;
                at
            }
        };
        out.extend_from_slice(&field.to_le_bytes());
    }
}

const fn counts_of(o: Options) -> usize {
    matches!(o.width, Some(Count::Arg)) as usize + matches!(o.precision, Some(Count::Arg)) as usize
}

impl<A: Allocator + Copy> Cx<'_, '_, '_, A> {
    /// Builds `dest = Value::FormatArgs { template, args }` in the destination's layout
    /// `dlay`.
    pub(crate) fn format_args(
        &mut self,
        dest: blaze_body::Place,
        dlay: blaze_build::layout::LayoutId,
        template: u32,
        args: blaze_body::Ops,
    ) -> Result<(), BuildError> {
        let row = *self
            .v
            .fmt_templates()
            .get(usize::try_from(template).unwrap_or(usize::MAX))
            .ok_or_else(|| self.malformed("a `format_args!` template ordinal past the body's table"))?;

        // Decode the use rows (8 bytes each: arg index u32 LE, trait tag u32 LE).
        let data = self.v.fmt_data();
        let start = usize::try_from(row.pieces_start).unwrap_or(usize::MAX);
        let len = usize::try_from(row.pieces_len).unwrap_or(usize::MAX);
        let end = start.checked_add(len).ok_or_else(|| self.malformed("a `format_args!` use range past `fmt_data`"))?;
        let raw = data.get(start..end).ok_or_else(|| self.malformed("a `format_args!` use range past `fmt_data`"))?;
        if raw.len() % 8 != 0 {
            return Err(self.malformed("a `format_args!` use table whose length is not a multiple of 8"));
        }
        let mut uses: Vec<(u32, FmtTrait), A> = Vec::with_capacity_in(raw.len() / 8, self.alloc);
        for chunk in raw.chunks_exact(8) {
            let arg = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let tag = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let trait_ = trait_from_tag(tag).ok_or_else(|| self.malformed("a `format_args!` use with an unknown formatting trait tag"))?;
            uses.push((arg, trait_));
        }

        let adts = self.adts;
        let pieces = crate::fact_or_error(adts.format_template(self.item, blaze_typeck::ExprId(row.flags)))?
            .ok_or_else(|| self.unsupported("`format_args!` whose template the world does not give (`Adts::format_template`)"))?;

        // Check the template against its uses, as walk/fmt.rs `fmt_template_checked`.
        let mut at = 0usize;
        let mut placeholders = 0usize;
        for p in pieces.iter() {
            if let FmtPiece::Arg { spec } = *p {
                let o = parse_spec(spec).map_err(|why| self.unsupported(why.what()))?;
                let n = counts_of(o);
                let counts = uses
                    .get(at..at + n)
                    .ok_or_else(|| self.malformed("a `format_args!` template whose placeholders and counts are not its uses"))?;
                at += n;
                let value = uses
                    .get(at)
                    .ok_or_else(|| self.malformed("a `format_args!` template whose placeholders and counts are not its uses"))?;
                at += 1;
                if counts.iter().any(|u| u.1 != FmtTrait::Count) || value.1 == FmtTrait::Count {
                    return Err(self.malformed("a `format_args!` template whose placeholders and counts are not its uses"));
                }
                placeholders += 1;
            }
        }
        if at != uses.len() {
            return Err(self.malformed("a `format_args!` template whose placeholders and counts are not its uses"));
        }
        if uses.len() > usize::from(u16::MAX) {
            return Err(self.unsupported("a `format_args!` with more than `u16::MAX` placeholders and counts"));
        }
        let has_placeholders = placeholders > 0;

        // The template bytes as read-only data.
        let mut bytes: Vec<u8, A> = Vec::new_in(self.alloc);
        if has_placeholders {
            let values = uses.iter().filter(|u| u.1 != FmtTrait::Count).count();
            let mut next_count = u16::try_from(values).map_err(|_| self.unsupported("a `format_args!` with more than `u16::MAX` arguments"))?;
            for p in pieces.iter() {
                match *p {
                    FmtPiece::Text(t) => encode_text(t, &mut bytes),
                    FmtPiece::Arg { spec } => {
                        let o = parse_spec(spec).map_err(|why| self.unsupported(why.what()))?;
                        encode_placeholder(o, &mut next_count, &mut bytes);
                    }
                }
            }
            bytes.push(0);
        } else {
            for p in pieces.iter() {
                if let FmtPiece::Text(t) = *p {
                    bytes.extend_from_slice(t.as_bytes());
                }
            }
        }
        let data_ref = self.b.data(bytes.as_slice(), 0, &[]);
        let tp = self.b.data_addr(data_ref);

        // The `Arguments` layout and its `template` / `args` fields, by name.
        let dest_g = self.resolve(dest)?.1;
        let PNode::Adt(arg_key, _) = self.node(dest_g)? else {
            return Err(self.unsupported("a `format_args!` whose `Arguments` type is not a struct of two pointers"));
        };
        let adt = crate::fact_or_error(adts.adt(arg_key))?
            .ok_or_else(|| self.malformed("a `format_args!` `Arguments` type without its definition"))?;
        let variant = adt
            .variants
            .get(0)
            .ok_or_else(|| self.malformed("a `format_args!` `Arguments` type without its variant"))?;
        let fields = adt
            .fields
            .get(variant.fields.range())
            .ok_or_else(|| self.malformed("a `format_args!` `Arguments` type whose fields are past the ADT"))?;
        let field_idx = |name: &str| -> Option<u32> {
            fields
                .iter()
                .position(|f| f.name == Name::of(name))
                .and_then(|i| u32::try_from(i).ok())
        };
        let template_idx = field_idx("template")
            .ok_or_else(|| self.unsupported("a `core::fmt::Arguments` without its `template` field"))?;
        let args_idx = field_idx("args")
            .ok_or_else(|| self.unsupported("a `core::fmt::Arguments` without its `args` field"))?;
        let unit_l = self.subst.ground.intern_list(&[]).map_err(|_| self.malformed("the ground table is full"))?;
        let unit = self.subst.ground.intern(PNode::Tuple(unit_l)).map_err(|_| self.malformed("the ground table is full"))?;
        let ptr_ty = self.subst.ground.intern(PNode::Ptr(Mutbl::Not, unit)).map_err(|_| self.malformed("the ground table is full"))?;
        let ptr_lay = self.layout(ptr_ty)?;

        if !has_placeholders {
            // "String literal representation": `args` holds `len << 1 | 1`.
            let tagged = ((bytes.len() as u128) << 1) | 1;
            let x = self.b.iconst(Ty::I64, tagged);
            return self.write_fields(
                dest,
                dlay,
                None,
                &[(template_idx, V::One(tp), ptr_lay), (args_idx, V::One(x), ptr_lay)],
            );
        }

        // The `rt::Argument` array: one per placeholder in template order, then one per count.
        let stmt = self.row()?;
        let arg_adt = crate::fact_or_error(adts.fmt_argument_adt())?
            .ok_or(BuildError::NoLangFn { stmt, name: "format_argument" })?;
        let g_arg = self
            .subst
            .ground
            .intern(PNode::Adt(arg_adt, List::EMPTY))
            .map_err(|_| self.malformed("the ground table is full"))?;
        let arg_lay = self.layout(g_arg)?;
        let arg_size = self.layouts.get(arg_lay).size;
        let arg_align = self.layouts.get(arg_lay).align;
        let count_u32 = u32::try_from(uses.len()).map_err(|_| self.malformed("more `format_args!` placeholders than fit"))?;
        let total = arg_size.checked_mul(u64::from(count_u32)).ok_or_else(|| self.unsupported("a `format_args!` argument array past 4 GiB"))?;
        let total_u32 = u32::try_from(total).map_err(|_| self.unsupported("a `format_args!` argument array past 4 GiB"))?;
        let slot = self.b.slot(total_u32, arg_align, SlotKind::Temp);
        let arr = self.b.slot_addr(slot);

        let arg_ops: Vec<blaze_body::Operand, A> = {
            let mut out = Vec::with_capacity_in(uses.len(), self.alloc);
            out.extend(self.v.ops(args));
            out
        };
        if arg_ops.len() != uses.len() {
            return Err(self.malformed("a `format_args!` body whose argument operands do not match its use rows"));
        }
        let order = (0..uses.len())
            .filter(|&k| uses[k].1 != FmtTrait::Count)
            .chain((0..uses.len()).filter(|&k| uses[k].1 == FmtTrait::Count));
        for (i, u_idx) in order.enumerate() {
            let trait_ = uses[u_idx].1;
            let o = arg_ops[u_idx];
            // `operand` answers the operand's ground type already (the frame holds every
            // local's type in the ground table); grounding it again would read a ground-table
            // handle as a body handle.
            let (val_ref, g_ref) = self.operand(o)?;
            let ref_lay = self.layout(g_ref)?;
            let rl = *self.layouts.get(ref_lay);
            if rl.pair.is_some() || !rl.scalar.is_some_and(|s| s.prim == Prim::Ptr) {
                return Err(self.unsupported("a `format_args!` argument of an unsized type (its reference is wide)"));
            }
            let PNode::Ref(Mutbl::Not, t) = self.node(g_ref)? else {
                return Err(self.malformed("a `format_args!` argument without its shared borrow"));
            };
            let name = argument_new_name(trait_);
            let item = crate::fact_or_error(adts.fmt_argument_new(trait_))?
                .ok_or(BuildError::NoLangFn { stmt, name })?;
            let abi = crate::fact_or_error(adts.abi(item))?.ok_or(BuildError::NoAbi { item })?;
            if abi != Abi::Rust {
                return Err(self.unsupported("an `rt::Argument` constructor not of the Rust ABI"));
            }
            let targs = match trait_ {
                FmtTrait::Count => List::EMPTY,
                _ => self.subst.ground.intern_list(&[t]).map_err(|_| self.malformed("the ground table is full"))?,
            };
            let made = self.synth_call(Instance { item, args: targs }, &[(val_ref, g_ref)], g_arg)?;
            let off_u64 = arg_size.checked_mul(i as u64).ok_or_else(|| self.malformed("an argument array offset past 2 GiB"))?;
            let off = i32::try_from(off_u64).map_err(|_| self.malformed("an argument array offset past 2 GiB"))?;
            self.store_v(arr, off, arg_lay, made)?;
        }
        self.write_fields(
            dest,
            dlay,
            None,
            &[(template_idx, V::One(tp), ptr_lay), (args_idx, V::One(arr), ptr_lay)],
        )
    }
}

//! `engine-check`'s stored answer (end-state.md D157, the incremental half): the engine's answer and
//! causes as pages (blaze-engine pages.rs), the leaf table of what the request read (sweep.rs
//! `Leaves`), and a sealed pointer naming both (seal.rs), under one root of the store per
//! checkout ([`root_name`]).
//!
//! THE TOOLS are not in the root's name: the answer is one per checkout whichever blaze wrote it.
//! Every row's key holds its own kind's producer (blaze-engine `Tools::key`), and each file's
//! plan digest holds every kind's (pages.rs `plan_digest`), so a request under other tools reads
//! the same answer: a file whose plan digest moved is in its edit, a task whose key moved is
//! entered, and the rest stand by their keys and reads (a moved names solver enters the names,
//! and a body whose scopes came out the same is not entered). Only the certificate, which reads
//! no row, needs the tools: the pointer keeps their digest ([`tools_digest`]), and it stands on
//! equal tools alone. Before (BEL6), the root hashed the tools, so every new blaze build (every
//! producer that moved) started from no answer and entered every task: a whole check of tempo
//! per new binary.
//!
//! Each changed page gets a CAS reach index containing its key, row payloads, and the
//! expansion records its names rows own. The checkout pins the sealed pointer alone,
//! and `<name>.pages` pins the root, printed lines and all live page indexes. The store's
//! generation flip publishes both roots together (pages_sim.rs).
//!
//! The read, before any work: the root name's one key is the sealed pointer; the sweep
//! follows its leaf table; nothing moved, nothing owed and no findings kept is the certificate,
//! from the pointer and the printed lines' record (engine_lines.rs, one get), no page read.
//! Else [`open_root`] reads the directory. [`Stored`] authenticates a page on its first
//! lookup. All consumers share that page's proof for the rest of the request. A refused
//! page stops the edit. A pointer of an older form is reported and rebuilt (rule 26).
//!
//! ```text
//! the root name   engine.<16 hex of H(checkout)>
//! it names        the sealed pointer's key; `<it>.pages` reaches the root, lines and page
//!                 indexes, with their payloads
//! sealed pointer  seal.rs form: last = "BELA" | answer root key [32] | lines key [32] |
//!                 files u32 | printed u8 (bit 0 names checked, 1 bodies whole, 2 every
//!                 printed line is in the lines record) | findings u32 | owed u32 (the
//!                 certificate's facts) | tools digest [32] | headers u8 (0 current, 1
//!                 absent) | since u64 | 128 x producer header shard key [32] (all zero when
//!                 absent) | the journal's places; leaves = the BCL table
//! ```
//!
//! BEL6 had no tools digest: its root's name held the tools. A BEL6 pointer is an old home's
//! answer, reported and rebuilt ([`Unreadable::Older`]).
//!
//! BEL4 named pages without stored reverse-reader runs or page-local payload reach indexes.
//! BEL5 named 128 shard keys and no state: it could not say that the `Ready` driver's commit
//! (D187: pages alone, no shard read or written) left the shards behind the pages, so a BEL5
//! pointer is an old home's answer, reported and rebuilt ([`Unreadable::Older`]), never read
//! as BEL6 (the form is the pointer's place, D160: the magic is checked before any byte).

use core::fmt;
use core::fmt::Write as _;
use std::sync::OnceLock;

use blaze_cas::plain::Snapshot;
use blaze_core::Driver;
use blaze_drive::{Key, Name};
use blaze_engine::{Check, Got, Header, HeaderPages, Headers, Kept, PagesError, Sealed, StoreProof, StoredPages, Tools, Writer};
use crate::engine_directory::{self as pages, Root};

/// The store's proof that a held record's bytes are its key's (rule 74): what the pages take
/// in place of hashing each page at its open (blaze-engine pages.rs, "Checked once").
impl StoreProof for crate::store::plain_place::Checked<'_> {}
use blaze_ids::ContentId;
use blaze_own::SharedAlloc;
use bstd::Cx;
use bstd::mem::Frame;

use crate::store::{CommandStore, Sharing, Store as _};
use crate::engine_names::keep_first;
use crate::sweep::{Leaves, Rows};
use crate::{CliError, seal};

/// Why engine_answer.rs drops an error on purpose ([`bstd::error::ignored`]): one variant per reason.
#[derive(Clone, Copy)]
enum Ignore {
    /// A carried page's reach index the store does not hold (`RootNamesUnheld` for a key this
    /// command did not index): the same failure is returned as `PagesError::Reach`, naming it.
    SaidAsReach,
    /// The snapshot's refusal of a page's key, returned as `PagesError::PageRecord` naming the
    /// page and key: `PagesError` is blaze-engine's `Copy` error and holds no store error.
    SaidAsPageRecord,
}

impl bstd::error::Why for Ignore {
    fn id(self) -> &'static str {
        match self {
            Ignore::SaidAsReach => "said-as-reach: the store's RootNamesUnheld for a carried page's index is returned as PagesError::Reach naming the same key and owner",
            Ignore::SaidAsPageRecord => "said-as-page-record: the snapshot refused a page's key; the read fails as PagesError::PageRecord naming the page and the key (blaze-engine's Copy PagesError carries no store error)",
        }
    }
}

/// The pointer's form inside its seal.
/// BEL8: a file's lint row is ONE (engine_lints.rs, sparse rows: its units' keys in its record,
/// no row a unit); a BEL7 answer's unit rows are an old home's, reported and rebuilt.
/// BEL9 (2026-11-28): written under blaze-cas's fate groups (core.rs `fate_head`), so an
/// answer's roots are evicted and expire together and a hole is an error
/// ([`Unreadable::is_hole`]); a BEL8 answer may already have lost a `.reach*` root to the
/// per-root eviction before it, so it is an old home's answer, rebuilt (rule 26).
/// BELA (2026-11-29): combines `BEL9`'s `fate_head` fate-group rooting with compact
/// `BER7`/`BEP7`/`BEXT` pages (`TaskTable` + `ModBloom`); pre-BELA pointers are old-home answers,
/// reported and rebuilt (rule 26).
pub(crate) const POINTER_MAGIC: &[u8; 4] = b"BELA";
/// The magic, the answer's root, the lines record's key, then the [`Facts`]: files u32, printed
/// u8, findings u32, owed u32; then the tools' digest ([`tools_digest`]). The header index's
/// state ([`Headers`]) follows: its tag, its `since`, then every shard's key; then the
/// journal's places, of their own length.
const TOOLS_AT: usize = 4 + 32 + 32 + 4 + 1 + 4 + 4;
const HEADERS_AT: usize = TOOLS_AT + 32;
const SHARDS_AT: usize = HEADERS_AT + 1 + 8;
const BAS1_AT: usize = SHARDS_AT + 32 * HeaderPages::COUNT;
const POINTER_BYTES: usize = BAS1_AT + 32;
const HEADERS_CURRENT: u8 = 0;
const HEADERS_ABSENT: u8 = 1;
const POINTER_DOMAIN: &str = "blaze-cli engine-check pointer";

/// Formats an answer root name from `prefix` and `input` under the checkout root domain.
fn root_name_with<'f>(prefix: &str, input: &[u8], frame: &'f Frame) -> blaze_own::String<&'f Frame> {
    let id = ContentId::of("blaze-cli engine-check root 2", input);
    let mut name = blaze_own::String::new_in(frame);
    name.push_str(prefix);
    // A home made before the root stopped hashing the tools holds its answers under names no
    // request asks for again: dead roots, whose records the store's cleanup takes when their
    // pins expire, `ROOT_LIFE_NS` after their last renewal (store/plain_place.rs `pin`).
    // Nothing reads or migrates them (AGENTS.md: an old home's
    // answer is rebuilt, never migrated).
    for byte in &id.0[..8] {
        // A frame string's write fails only when the frame is full: the name is then short and
        // names no root, so the request answers in full.
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// The root the checkout's stored answer hangs from, whichever tools wrote it (the module's doc,
/// "THE TOOLS"; a machine's path is hashed here alone: a root is local, never shared).
/// When `--manifest-path` selects a nested workspace (e.g. `apps/Cargo.toml`), mix its normalized
/// path into the root key so sibling workspaces sharing `.blaze/` never collide (Rule 21).
pub(crate) fn root_name<'f>(checkout: &str, frame: &'f Frame) -> blaze_own::String<&'f Frame> {
    if let Some(manifest) = crate::units::active_manifest_path(frame) {
        let mut key = blaze_own::Vec::new_in(frame);
        key.extend_from_slice(checkout.as_bytes());
        key.push(0);
        key.extend_from_slice(b"manifest=");
        key.extend_from_slice(manifest.as_bytes());
        return root_name_with("engine.", key.as_slice(), frame);
    }
    root_name_with("engine.", checkout.as_bytes(), frame)
}

/// Whether `name` is the checkout's own root (`checkout_root`) or one of its auxiliary / scoped
/// roots (`<checkout_root>.*`), so `blaze clean` can discard this checkout's cached answers
/// without touching any other checkout or shared store data.
pub(crate) fn is_checkout_root(name: &str, checkout_root: &str) -> bool {
    name == checkout_root
        || (name.starts_with(checkout_root) && name.as_bytes().get(checkout_root.len()) == Some(&b'.'))
}

/// The root a check of `scope` hangs from: equal to [`root_name`] for whole-workspace checks, and
/// a disjoint `"<root_name>.s.<hex>"` root for scoped `blaze test` / `blaze run` / `blaze export`
/// requests so scoped checks never overwrite the whole-workspace answer while still supporting
/// certificate hits, incremental edits, and per-checkout cleanup (`blaze clean`).
pub(crate) fn scoped_root_name<'f>(checkout: &str, scope: crate::engine_check::CheckScope<'_>, frame: &'f Frame) -> blaze_own::String<&'f Frame> {
    match scope {
        crate::engine_check::CheckScope::Whole => root_name(checkout, frame),
        crate::engine_check::CheckScope::Test { packages, bin, bin_roots } => {
            let mut key = blaze_own::Vec::new_in(frame);
            let push_part = |buf: &mut blaze_own::Vec<u8, &'f Frame>, bytes: &[u8]| {
                let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                buf.extend_from_slice(&len.to_le_bytes());
                buf.extend_from_slice(bytes);
            };
            push_part(&mut key, checkout.as_bytes());
            push_part(&mut key, b"test");
            let pkg_count = u64::try_from(packages.len()).unwrap_or(u64::MAX);
            key.extend_from_slice(&pkg_count.to_le_bytes());
            for package in packages {
                push_part(&mut key, package.as_bytes());
            }
            match bin {
                Some(name) => {
                    key.push(1);
                    push_part(&mut key, name.as_bytes());
                }
                None => key.push(0),
            }
            let root_count = u64::try_from(bin_roots.len()).unwrap_or(u64::MAX);
            key.extend_from_slice(&root_count.to_le_bytes());
            for root in bin_roots {
                push_part(&mut key, root.as_bytes());
            }
            let prefix = bstd::mem::format_in!(frame, "{}.s.", root_name(checkout, frame).as_str());
            root_name_with(prefix.as_str(), key.as_slice(), frame)
        }
        crate::engine_check::CheckScope::Bin { package, root } => {
            let mut key = blaze_own::Vec::new_in(frame);
            let push_part = |buf: &mut blaze_own::Vec<u8, &'f Frame>, bytes: &[u8]| {
                let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                buf.extend_from_slice(&len.to_le_bytes());
                buf.extend_from_slice(bytes);
            };
            push_part(&mut key, checkout.as_bytes());
            push_part(&mut key, b"bin");
            push_part(&mut key, package.as_bytes());
            push_part(&mut key, root.as_bytes());
            let prefix = bstd::mem::format_in!(frame, "{}.s.", root_name(checkout, frame).as_str());
            root_name_with(prefix.as_str(), key.as_slice(), frame)
        }
    }
}

/// Unroots every stored answer root (whole-workspace, scoped, reach, journal, grains, members,
/// scripts, view) belonging to `checkout` from `lent`, and removes any pointer owned by this
/// checkout from [`BASES_ROOT`] / [`BASES_KEPT_ROOT`] so a subsequent check does not immediately
/// reload the just-discarded answer as a workspace base. Returns the number of roots unrooted.
pub(crate) fn unroot_checkout<D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    checkout: &str,
    frame: &Frame,
) -> Result<u32, CliError> {
    let prefix = root_name(checkout, frame);
    let mut removed_pointers: blaze_own::Vec<Key, &Frame> = blaze_own::Vec::new_in(frame);
    if let Some(root_rec_key) = lent.root_named(prefix.as_str())
        && let Some(held) = lent.get(&root_rec_key).map_err(crate::store::PlaceError::from)?
        && held.bytes.len() == 32
    {
        removed_pointers.push(key_at(held.bytes, 0));
    }
    let roots = lent.roots();
    let mut unrooted = 0u32;
    for (name, _) in roots.iter() {
        if is_checkout_root(name.as_str(), prefix.as_str()) {
            lent.unroot(name.as_str());
            unrooted = unrooted.saturating_add(1);
        }
    }
    if unrooted == 0 {
        return Ok(0);
    }
    if !removed_pointers.is_empty()
        && let Some(bases_rec_key) = lent.root_named(BASES_ROOT)
        && let Some(held_keys) = lent.get(&bases_rec_key).map_err(crate::store::PlaceError::from)?
        && held_keys.bytes.len() == 32
        && let Some(held_bases) = lent.get(&cas_key_at(held_keys.bytes, 0)).map_err(crate::store::PlaceError::from)?
        && let Some(bases) = decode_bases(held_bases.bytes, frame)
    {
        let mut kept: blaze_own::Vec<Base, &Frame> = blaze_own::Vec::with_capacity_in(bases.len(), frame);
        for base in bases.iter() {
            if removed_pointers.scan_for(&base.pointer).is_none() {
                kept.push(*base);
            } else {
                unroot_base_slot(lent, base.workspace, base.layout, frame);
            }
        }
        if kept.len() != bases.len() {
            if kept.is_empty() {
                lent.unroot(BASES_ROOT);
                if lent.has_root(BASES_KEPT_ROOT) {
                    lent.unroot(BASES_KEPT_ROOT);
                }
            } else {
                let bytes = encode_bases(&kept, frame);
                let record = blaze_cas::Key(ContentId::of(BASES_DOMAIN, &bytes));
                lent.put_parts(
                    &record,
                    blaze_cas::plain::Namespace::LOCAL,
                    blaze_keyed::kind::ReservedTag::Drive.tag(),
                    &[bytes.as_slice()],
                ).map_err(crate::store::PlaceError::from)?;
                lent.root_for(BASES_ROOT, &[record], blaze_cas::plain::ROOT_LIFE_NS).map_err(crate::store::PlaceError::from)?;
                let mut kept_indexes: blaze_own::Vec<blaze_cas::Key, &Frame> = blaze_own::Vec::with_capacity_in(kept.len(), frame);
                for base in kept.iter() {
                    kept_indexes.push(kept_index_for_base(lent, base.pointer)?);
                    renew_base_slot(lent, base.workspace, base.layout, frame);
                }
                lent.root_through(BASES_KEPT_ROOT, &kept_indexes, blaze_cas::plain::ROOT_LIFE_NS).map_err(crate::store::PlaceError::from)?;
            }
        }
    }
    lent.commit().map_err(crate::store::PlaceError::from)?;
    Ok(unrooted)
}

/// Auxiliary per-answer record keys (`<root>.members` and `<root>.grains`) carried beside a
/// saved workspace base so cross-worktree adoption (`adopt_certified`) and `OtherCheckout` starts
/// inherit standing member reach and `ReadGrains` without rebuilding them.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct BaseAux {
    pub(crate) members: Option<Key>,
    pub(crate) grains: Option<Key>,
}

/// Whether a saved answer should update the home's shared workspace bases (`BASES_ROOT`): whole-
/// workspace checks keep their base (with optional auxiliary `.members`/`.grains` keys); scoped
/// checks skip it so a partial answer never replaces a workspace base.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SaveBase {
    Keep,
    KeepWith(BaseAux),
    Skip,
}

/// The control of main.rs tests `a_moved_body_checker_enters_its_bodies_alone` (rule 23):
/// [`RootPlant::PerTools`] reads no stored answer written under other tools, as the root did
/// when its name hashed the tools (BEL6).
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RootPlant {
    None,
    PerTools,
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static ROOT_PLANT: core::cell::Cell<RootPlant> = const { core::cell::Cell::new(RootPlant::None) };
}

/// The root that named the home's latest sealed pointer, whichever checkout saved it: since
/// 2026-11-21 only the tests' control ([`BasePlant::OnePointer`]); a checkout with no answer of
/// its own starts from its workspace's base ([`BASES_ROOT`], [`load_base`]). What held of the
/// one pointer holds of a base: a checkout with no answer of its own starts from it: every row
/// is valid by its key and reads against today's facts, and the pointer's leaves are
/// checkout-relative, so the sweep follows them here, every row looked at (its journal places
/// are the other checkout's and are not read), and the certificate never stands on it
/// (engine_check.rs, `StoredBase::OtherCheckout`). Its pages stay reachable while the checkout
/// that wrote it keeps them under its own `<root>.pages`; a page that is gone makes the answer
/// unreadable, reported, and the request answers in full (rule 3: a stated path).
#[cfg_attr(not(test), allow(dead_code, reason = "the bases' test control alone (`BasePlant::OnePointer`)"))]
pub(crate) const LATEST_ROOT: &str = "engine.latest";

// ---- The bases: one list of answers to start from, keyed by the workspace (thoughts2 1.5) ----
//
// Until 2026-11-21 a checkout with no answer of its own started from [`LATEST_ROOT`], the
// home's ONE latest pointer: working in repository B replaced the base a new worktree of
// repository A started from, which then entered every body B's answer did not hold. Now the
// home keeps [`BASES_ROOT`]: one record of up to [`BASES_MOST`] entries (workspace, lock digest,
// layout digest, pointer key), at most [`BASES_PER_WORKSPACE`] a workspace, newest first, and a
// checkout with none of its own starts from the newest entry of its lock digest, else of its
// workspace ([`pick_base`]). The single pointer is kept only as the tests' control
// ([`BasePlant`]).
//
// THE WORKSPACE'S IDENTITY ([`workspace_of_lock`]): the digest of the names of the workspace's
// path packages: a lock's packages with no `source` (cargo writes `source` for every registry
// and git package, none for a path package: the members and the path dependencies in the
// repository), or, for a workspace whose layout reads no lock (nothing outside it, units.rs),
// the members' own lock (graph.rs `members_lock`, the same form). It is equal for two
// worktrees of one repository (one lock, or one with the same members on another branch),
// different for two repositories with different members, holds no path, and moves with no
// checkout's place. Two repositories whose members share every name (two forks, or two `cli`
// + `core` pairs) share one list: harmless, since the pick is by an equal lock digest first,
// and every row of any base is valid by its key and reads against today's facts; such a base
// costs entered tasks, never a wrong answer. Versions are left out: a version bump on a branch
// keeps its workspace.
//
// KNOWN WITH NO READ: a save learns its workspace from the request's own read of the lock
// ([`Rows::workspace`]), and on a request whose layout stood (no manifest moved, nothing read)
// from the entry of its layout digest ([`layout_of`]: the manifest rows' paths and ids, which
// the rows hold), else of its lock digest. A request that read nothing and matches no entry
// keeps none ([`BaseKept::Unknown`]: its last base stays, older, still valid). The start
// ([`load_base`], only for a checkout with no answer of its own, after the bases record is
// read) reads the checkout's `Cargo.lock` once: its workspace's entry of that lock, else its
// workspace's newest. With no lock on disk, or no entry of its workspace, it reads the root
// `Cargo.toml` once (the first file the layout reads anyway) and starts from the newest entry
// whose root manifest has those bytes ([`Base::root`], [`pick_by_root`]): a members-only
// workspace (blaze itself; a fixture with no lock) whose save learned its workspace from the
// members' own lock finds its base too, as it did from the one pointer before 2026-11-21
// (main.rs `a_second_worktree_answers_from_the_first_ones_records`).
//
// THE BOUND (rule 18): [`BASES_PER_WORKSPACE`] (4) layouts a workspace and [`BASES_MOST`] (32)
// entries in all; past either the oldest entry (by the record's own counter, never a clock:
// rule 25) is dropped. Each save rewrites the record (about 4.4 KiB at the cap) and pins it
// under [`BASES_ROOT`] and the pointers it lists under [`BASES_KEPT_ROOT`], both through the
// store's root commit (`store.pin`: the pointer/root commit path of blaze-cas plain
// pointer_tests.rs and root_commit_tests.rs), so the list moves with the answer it names, in
// one commit. Two roots, because a root's record holds its keys SORTED (blaze-cas
// `Plain::root_for`, `sorted_keys`): under one root the bases record was wherever its key
// sorted among the pointers, and a read of the root's first key found a pointer, "not of this
// form", on 2026-11-21 (engine_bases_worktrees_tests.rs, every save `Replaced`).

/// The root that names the bases record alone: one key.
pub(crate) const BASES_ROOT: &str = "engine.bases";
/// The root that names every pointer the bases record lists, so cleanup keeps each answer a
/// base names (in key order; the record says which is whose).
pub(crate) const BASES_KEPT_ROOT: &str = "engine.bases.kept";
/// The bases record's form: magic, entries u32, then each entry (workspace 32, lock 32 (zero
/// for a layout that read none), layout 32, root manifest 32 (zero for none), pointer 32, its
/// counter u64), newest first. `BEB1` (no root manifest) is another form: rewritten.
const BASES_MAGIC: &[u8; 4] = b"BEB2";
const BASES_DOMAIN: &str = "blaze-cli engine-check bases 2";
const BASE_ENTRY: usize = 32 * 5 + 8;
/// The checkout's root manifest, the first file every layout reads (its row's path).
const ROOT_MANIFEST: &str = "Cargo.toml";
/// No root manifest row: the entry's [`Base::root`].
const NO_ROOT: ContentId = ContentId([0; 32]);
/// Layouts a workspace keeps a base for.
pub(crate) const BASES_PER_WORKSPACE: usize = 4;
/// Entries the record keeps in all.
pub(crate) const BASES_MOST: usize = 32;
/// The digest's domain of a workspace's identity.
const WORKSPACE_DOMAIN: &str = "blaze-cli workspace of a lock 1";
/// The digest's domain of a layout's manifests ([`layout_of`]).
const LAYOUT_DOMAIN: &str = "blaze-cli engine-check layout of the manifests 1";
/// The checkout's lock, from its root (units.rs `LOCK`).
const LOCK_FILE: &str = "Cargo.lock";
/// No lock read: the entry's lock digest.
const NO_LOCK: ContentId = ContentId([0; 32]);

/// A checkout's workspace ([`workspace_of_lock`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Workspace {
    pub(crate) id: ContentId,
}

impl Workspace {
    /// The workspace of the lock whose bytes are `text` (a `Cargo.lock`, or graph.rs
    /// `members_lock`); `None` for a lock of no path package.
    pub(crate) fn of_lock(text: &[u8], frame: &Frame) -> Option<Workspace> {
        Some(Workspace { id: workspace_of_lock(text, frame)? })
    }
}

/// The digest of the rows' manifests (each `Manifest` row's path, flags and id, by path): equal
/// for two checkouts whose layouts read equal files; `None` with no manifest row.
pub(crate) fn layout_of(rows: &Rows<'_>, frame: &Frame) -> Option<ContentId> {
    let mut manifests: blaze_own::Vec<(&str, u8, ContentId), &Frame> = blaze_own::Vec::new_in(frame);
    manifests.extend(rows.rows.iter().filter(|leaf| leaf.kind == crate::sweep::LeafKind::Manifest).map(|leaf| (rows.path(leaf), leaf.flags, leaf.id)));
    if manifests.is_empty() {
        return None;
    }
    manifests.sort_unstable();
    let mut h = blaze_ids::Hasher::new(LAYOUT_DOMAIN);
    for (path, flags, id) in manifests.iter() {
        h.part(path.as_bytes()).part(&[*flags]).part(&id.0);
    }
    Some(h.finish())
}

/// The digest of the lock's path packages' names (the module's "THE WORKSPACE'S IDENTITY"),
/// sorted and each once; `None` when it has none. Read line by line in cargo's own form
/// (`[[package]]`, then `name = "x"` and, for a fetched package, `source = "..."`): only the
/// names and whether a source is written are read, so a lock this reader cannot follow gives
/// fewer names (a weaker identity, never a wrong answer: the module's doc).
pub(crate) fn workspace_of_lock(text: &[u8], frame: &Frame) -> Option<ContentId> {
    let mut names: blaze_own::Vec<&[u8], &Frame> = blaze_own::Vec::new_in(frame);
    let mut in_package = false;
    let mut name: Option<&[u8]> = None;
    let mut sourced = false;
    fn flush<'t>(in_package: bool, name: Option<&'t [u8]>, sourced: bool, names: &mut blaze_own::Vec<&'t [u8], &Frame>) {
        if let (true, Some(name), false) = (in_package, name, sourced) {
            names.push(name);
        }
    }
    for line in text.split(|b| *b == b'\n') {
        let line = line.trim_ascii();
        if line.starts_with(b"[") {
            flush(in_package, name.take(), sourced, &mut names);
            in_package = line == b"[[package]]";
            sourced = false;
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(rest) = line.strip_prefix(b"name") {
            let rest = rest.trim_ascii_start();
            if let Some(value) = rest.strip_prefix(b"=") {
                let value = value.trim_ascii();
                name = value.strip_prefix(b"\"").and_then(|it| it.strip_suffix(b"\""));
            }
        } else if line.strip_prefix(b"source").is_some_and(|rest| rest.trim_ascii_start().starts_with(b"=")) {
            sourced = true;
        }
    }
    flush(in_package, name, sourced, &mut names);
    if names.is_empty() {
        return None;
    }
    names.sort_unstable();
    names.dedup();
    let mut h = blaze_ids::Hasher::new(WORKSPACE_DOMAIN);
    for name in names.iter() {
        h.part(name);
    }
    Some(h.finish())
}

/// One base: the answer `pointer` a checkout of `workspace` saved with lock `lock` ([`NO_LOCK`]
/// for a layout that read none) and layout `layout` ([`layout_of`]), and its place in the
/// record's order (`seq`: larger is newer).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Base {
    pub(crate) workspace: ContentId,
    pub(crate) lock: ContentId,
    pub(crate) layout: ContentId,
    /// The id of the root manifest's bytes (its row's, `sweep::FILE_DOMAIN`), [`NO_ROOT`] for
    /// rows with none: how a checkout with no lock on disk finds its base ([`pick_by_root`]).
    pub(crate) root: ContentId,
    pub(crate) pointer: Key,
    pub(crate) seq: u64,
}

/// The id of the rows' root manifest ([`Base::root`]), with no read: its row's.
pub(crate) fn root_of(rows: &Rows<'_>) -> ContentId {
    rows.rows
        .iter()
        .find(|leaf| leaf.kind == crate::sweep::LeafKind::Manifest && !leaf.absent() && rows.path(leaf) == ROOT_MANIFEST)
        .map_or(NO_ROOT, |leaf| leaf.id)
}

/// The base a checkout whose root manifest has the id `root` starts from when its lock names
/// none (sans-IO): the newest entry of an equal root manifest; never a zero-root match.
#[cfg_attr(not(test), allow(dead_code, reason = "tested sans-IO entry point beside candidate_bases"))]
pub(crate) fn pick_by_root(bases: &[Base], root: ContentId) -> Option<Base> {
    bases.iter().find(|it| it.root == root && root != NO_ROOT).copied()
}

/// The bases record's entries, newest first; `None` for bytes not of this form (the record is
/// then written anew, [`BaseKept::Replaced`]).
pub(crate) fn decode_bases<'f>(bytes: &[u8], frame: &'f Frame) -> Option<blaze_own::Vec<Base, &'f Frame>> {
    let rest = bytes.strip_prefix(BASES_MAGIC.as_slice())?;
    let count = usize::try_from(u32::from_le_bytes(rest.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &rest[4..];
    if count > BASES_MOST || rest.len() != count * BASE_ENTRY {
        return None;
    }
    let mut out = blaze_own::Vec::with_capacity_in(count, frame);
    for entry in rest.chunks_exact(BASE_ENTRY) {
        let id = |at: usize| ContentId(entry[at..at + 32].try_into().expect("32 bytes"));
        let seq = u64::from_le_bytes(entry[160..168].try_into().expect("eight bytes"));
        out.push(Base { workspace: id(0), lock: id(32), layout: id(64), root: id(96), pointer: Key(id(128)), seq });
    }
    // Newest first, each seq once: else not a record this writer made.
    out.windows(2).all(|pair| pair[0].seq > pair[1].seq).then_some(out)
}

/// The record's bytes of `bases` (newest first).
pub(crate) fn encode_bases<'f>(bases: &[Base], frame: &'f Frame) -> blaze_own::Vec<u8, &'f Frame> {
    let mut out = blaze_own::Vec::with_capacity_in(8 + bases.len() * BASE_ENTRY, frame);
    out.extend_from_slice(BASES_MAGIC);
    out.extend_from_slice(&u32::try_from(bases.len()).unwrap_or(u32::MAX).to_le_bytes());
    for base in bases {
        out.extend_from_slice(&base.workspace.0);
        out.extend_from_slice(&base.lock.0);
        out.extend_from_slice(&base.layout.0);
        out.extend_from_slice(&base.root.0);
        out.extend_from_slice(&base.pointer.0.0);
        out.extend_from_slice(&base.seq.to_le_bytes());
    }
    out
}

/// `bases` with `now` as its newest entry (sans-IO; `now.seq` is ignored and set past every
/// other): the entry of the same workspace and layout replaced, then the oldest dropped past
/// [`BASES_PER_WORKSPACE`] of one workspace and past [`BASES_MOST`] in all.
pub(crate) fn with_base<'f>(bases: &[Base], now: Base, frame: &'f Frame) -> blaze_own::Vec<Base, &'f Frame> {
    let seq = bases.iter().map(|it| it.seq).max().map_or(0, |most| most.saturating_add(1));
    let mut out = blaze_own::Vec::with_capacity_in(bases.len() + 1, frame);
    out.push(Base { seq, ..now });
    for base in bases {
        if out.len() == BASES_MOST {
            break;
        }
        let same = base.workspace == now.workspace && base.layout == now.layout;
        let of_workspace = out.iter().filter(|it| it.workspace == base.workspace).count();
        if !same && of_workspace < BASES_PER_WORKSPACE {
            out.push(*base);
        }
    }
    out
}

/// The base a checkout of `workspace` with lock `lock` starts from (sans-IO): the newest of its
/// workspace and lock digest, else the newest of its workspace, else none.
#[cfg_attr(not(test), allow(dead_code, reason = "tested sans-IO entry point beside candidate_bases"))]
pub(crate) fn pick_base(bases: &[Base], workspace: Workspace, lock: ContentId) -> Option<Base> {
    let mine = |it: &&Base| it.workspace == workspace.id;
    bases.iter().filter(mine).find(|it| it.lock == lock && lock != NO_LOCK).or_else(|| bases.iter().find(mine)).copied()
}

/// Every candidate base in `bases` matching `(workspace, lock)` or `root` in priority order
/// (sans-IO, newest first within each tier, deduplicated by pointer):
/// 1. Same `workspace` and equal non-zero `lock` digest;
/// 2. Same `workspace` (other lock digest);
/// 3. If neither workspace tier matched, equal non-zero `root` manifest digest.
pub(crate) fn candidate_bases<'f>(
    bases: &[Base],
    workspace: Option<Workspace>,
    lock: ContentId,
    root: ContentId,
    frame: &'f Frame,
) -> blaze_own::Vec<Base, &'f Frame> {
    fn push_unique<'f>(out: &mut blaze_own::Vec<Base, &'f Frame>, base: Base) {
        if !out.iter().any(|existing: &Base| existing.pointer == base.pointer) {
            out.push(base);
        }
    }
    let mut out = blaze_own::Vec::new_in(frame);
    if let Some(ws) = workspace {
        if lock != NO_LOCK {
            for &base in bases {
                if base.workspace == ws.id && base.lock == lock {
                    push_unique(&mut out, base);
                }
            }
        }
        for &base in bases {
            if base.workspace == ws.id {
                push_unique(&mut out, base);
            }
        }
    }
    if out.is_empty() && root != NO_ROOT {
        for &base in bases {
            if base.root == root {
                push_unique(&mut out, base);
            }
        }
    }
    out
}

/// The workspace a save's rows are of, with no read (the module's "KNOWN WITH NO READ"): the
/// request's own read, else the entry of an equal layout, else of an equal lock digest.
pub(crate) fn workspace_of_rows(bases: &[Base], read: Option<Workspace>, layout: ContentId, lock: ContentId) -> Option<Workspace> {
    read.or_else(|| bases.iter().find(|it| it.layout == layout).map(|it| Workspace { id: it.workspace }))
        .or_else(|| bases.iter().find(|it| it.lock == lock && lock != NO_LOCK).map(|it| Workspace { id: it.workspace }))
}

/// What a save did with the bases ([`Saved::base`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum BaseKept {
    /// Not a save that keeps one (a test's plain encode).
    #[default]
    NotAsked,
    /// This answer is its workspace's newest base for its layout.
    Kept { entries: u32 },
    /// The record read was not of this form, and was written anew with this answer alone.
    Replaced,
    /// The rows hold no manifest: no layout, no workspace.
    NoWorkspace,
    /// No workspace was had: this request read no lock (nor the members' own) and no entry has
    /// its layout or lock digest, or what it read names no path package. Known again when the
    /// layout is next read; the last base stays.
    Unknown,
}

impl fmt::Display for BaseKept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BaseKept::NotAsked => f.write_str("base not kept (not asked)"),
            BaseKept::Kept { entries } => write!(f, "kept as its workspace's newest base ({entries} bases in the home)"),
            BaseKept::Replaced => f.write_str("kept as the one base: the home's bases record was not of this form"),
            BaseKept::NoWorkspace => f.write_str("base not kept: the rows hold no manifest"),
            BaseKept::Unknown => f.write_str("base not kept: this request read no lock and no base has its layout or lock"),
        }
    }
}

/// The tests' control of the bases (rule 23):
/// - [`BasePlant::OnePointer`] keeps and reads the one [`LATEST_ROOT`] as before 2026-11-21, so a
///   second repository's answer replaces the first's.
/// - [`BasePlant::NoStaleFallback`] skips cross-worktree base fallback when the checkout's own
///   stored answer is unreadable or from older tools, proving the stale-answer fallback test
///   catches the pre-fix regression.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BasePlant {
    None,
    OnePointer,
    NoStaleFallback,
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static BASE_PLANT: core::cell::Cell<BasePlant> = const { core::cell::Cell::new(BasePlant::None) };
}

#[cfg(test)]
pub(crate) fn base_plant() -> BasePlant {
    BASE_PLANT.get()
}

/// The digest of every kind's tool, in kind order: what the pointer keeps so the certificate
/// stands only under the tools that wrote the answer (the module's doc, "THE TOOLS").
pub(crate) fn tools_digest(tools: &Tools) -> ContentId {
    let mut h = blaze_ids::Hasher::new("blaze-cli engine-check pointer tools 1");
    for tool in tools.0.iter() {
        h.update(&tool.0.0);
    }
    h.finish()
}

/// Which CAS reach root of a stored answer was missing or expired when validated at load time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MissingReachRoot {
    /// `<prefix>.answer` (pins root directory, radix leaf shards, lines, headers).
    Answer,
    /// `<prefix>.reach` (flat or single-root page reach index).
    Reach,
    /// `<prefix>.reach.<shard:02x>` (sharded radix page reach root).
    Shard(u16),
    /// `<prefix>.reach.delta` (sharded radix incremental delta reach root).
    Delta,
}

impl fmt::Display for MissingReachRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MissingReachRoot::Answer => f.write_str("its `.answer` root is missing or expired"),
            MissingReachRoot::Reach => f.write_str("its `.reach` root is missing or expired"),
            MissingReachRoot::Shard(shard) => write!(f, "its `.reach.{shard:02x}` shard root is missing or expired"),
            MissingReachRoot::Delta => f.write_str("its `.reach.delta` root is missing or expired"),
        }
    }
}

/// Why the stored answer is not read: the request answers in full and writes it anew.
#[derive(Debug)]
pub(crate) enum Unreadable {
    /// The root names other than one key (its pointer's).
    Names { bytes: usize },
    /// A record the root names is not in the store.
    Missing { key: Key },
    /// The pointer is of an older form (`BEL5`, `BEL4`, or older still): an old home's answer.
    Older,
    /// The printed lines' record (engine_lines.rs).
    Lines(crate::engine_lines::LinesError),
    /// The pointer's write was cut short.
    Torn(seal::Torn),
    /// A pointer of this form whose header index field no writer makes: a tag of no state, or an
    /// absent index naming a shard key.
    Headers { tag: u8 },
    /// A page or the answer's root (pages.rs).
    Pages(PagesError),
    /// One of the stored answer's CAS reach roots is missing or expired (e.g. partially evicted
    /// during compaction or unrooted after a crash), so its pages' `beside_key` reach indexes can
    /// no longer be assumed held.
    MissingReach { what: MissingReachRoot },
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Unreadable::Older = self {
            return write!(f, "the stored engine answer is an old home's answer (its pointer is of an older form than `BELA`, which requires fate_head + compact BER7/BEP7/BEXT), rebuilt (rule 26)");
        }
        write!(f, "the stored engine answer is not read (engine_answer.rs `load`): ")?;
        self.reason(f)?;
        write!(f, "; answering in full and writing it anew")
    }
}

impl Unreadable {
    /// What is wrong with the stored answer, with no word of what is done about it.
    pub(crate) fn reason(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unreadable::Names { bytes } => write!(f, "its root names {bytes} bytes, not its pointer's one key")?,
            Unreadable::Missing { key } => write!(f, "{key:?}, which its root names, is not in the store")?,
            Unreadable::Older => {}
            Unreadable::Lines(why) => write!(f, "{why}")?,
            Unreadable::Torn(torn) => write!(f, "{torn}")?,
            Unreadable::Headers { tag } => write!(f, "its producer header index field (tag {tag}) is no state a writer makes (engine_answer.rs `load_pointer`)")?,
            Unreadable::Pages(why) => write!(f, "{why}")?,
            Unreadable::MissingReach { what } => write!(f, "{what}")?,
        }
        Ok(())
    }
}

/// Which [`Unreadable`] a stored answer was, without its payload: what the profile's `base:`
/// line (engine_check.rs `BaseLine`) keeps after the reason itself is printed or replaced.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum UnreadableKind {
    Names,
    Missing,
    Older,
    Lines,
    Torn,
    Headers,
    Pages,
    MissingReach,
}

impl Unreadable {
    /// A HOLE: a record or root the stored answer's live root names is not in the store (its
    /// pointer, its lines, a page or a page's `beside_key` index, its `.answer` or a `.reach*`
    /// root). Impossible by construction: a save puts every record in the one commit that sets
    /// the roots naming them ([`save`]), and blaze-cas evicts and expires an answer's roots as
    /// ONE fate group (`<root>`, `<root>.answer`, `<root>.reach*`, `<root>.s.*`: blaze-cas
    /// core.rs `fate_head`). So a hole is a store or save bug, reported as
    /// [`crate::engine_check::EngineCheckError::AnswerHole`] naming the root and the record,
    /// never answered in full in its place (rule 3). Not holes: an older pointer form, a torn
    /// pointer, a record that does not decode.
    pub(crate) const fn is_hole(&self) -> bool {
        matches!(self, Unreadable::Missing { .. } | Unreadable::MissingReach { .. } | Unreadable::Pages(PagesError::Missing { .. }))
    }

    pub(crate) const fn kind(&self) -> UnreadableKind {
        match self {
            Unreadable::Names { .. } => UnreadableKind::Names,
            Unreadable::Missing { .. } => UnreadableKind::Missing,
            Unreadable::Older => UnreadableKind::Older,
            Unreadable::Lines(_) => UnreadableKind::Lines,
            Unreadable::Torn(_) => UnreadableKind::Torn,
            Unreadable::Headers { .. } => UnreadableKind::Headers,
            Unreadable::Pages(_) => UnreadableKind::Pages,
            Unreadable::MissingReach { .. } => UnreadableKind::MissingReach,
        }
    }
}

impl fmt::Display for UnreadableKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UnreadableKind::Names => "its root names other than one key",
            UnreadableKind::Missing => "a record its root names is not in the store",
            UnreadableKind::Older => "its pointer is of an older form",
            UnreadableKind::Lines => "its lines record",
            UnreadableKind::Torn => "its pointer's write was cut short",
            UnreadableKind::Headers => "its pointer's header index field",
            UnreadableKind::Pages => "a page or its root is missing or unreadable",
            UnreadableKind::MissingReach => "one of its reach roots is missing",
        })
    }
}

/// What the certificate prints, kept in the pointer so a request with nothing changed reads no
/// page: the files outlined, whether the crates' names were checked, the rows with findings,
/// and the cells and tasks owed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Facts {
    pub(crate) files: u32,
    pub(crate) printed: Printed,
    pub(crate) findings: u32,
    pub(crate) owed: u32,
}

/// What the last request printed that the answer's rows do not say, from the driver: which
/// stages it checked whole, and whether every line it printed beyond the closing one is in the
/// lines record (`replayable`: no note of a count the rows do not keep). The certificate stands
/// only after a replayable request: it prints the lines record and its coverage.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Printed {
    pub(crate) names: bool,
    /// Every body's TYPES were checked to the end (engine_lines.rs `not_checked_whole`). Whether
    /// their borrows were too is not kept here: it is a count of the lines record itself (its
    /// `Class::Borrows` notes, `Tally::borrows`), which the certificate prints whole, so the
    /// two can never disagree.
    pub(crate) bodies_whole: bool,
    pub(crate) replayable: bool,
}

impl Printed {
    fn byte(self) -> u8 {
        u8::from(self.names) | u8::from(self.bodies_whole) << 1 | u8::from(self.replayable) << 2
    }

    fn of_byte(byte: u8) -> Printed {
        Printed { names: byte & 1 != 0, bodies_whole: byte & 2 != 0, replayable: byte & 4 != 0 }
    }
}

/// The pointer as read: the answer's root, the certificate's facts, and the leaf table of what
/// the last request read.
pub(crate) struct Pointer<'m> {
    /// The sealed pointer's own key, as the root named it when read: what a journal
    /// checkpoint extends (journal_checkpoint.rs).
    pub(crate) key: Key,
    pub(crate) root: Key,
    /// The rows (BAS1) root this pointer's answer was dual-written under (D5 S5:
    /// appended after the header shards; pointers without it are refused Older).
    pub(crate) bas1: Key,
    /// The producer header index: current with the pages, or absent since a ready commit.
    pub(crate) headers: Headers,
    /// The printed lines' record (engine_lines.rs).
    pub(crate) lines: Key,
    pub(crate) facts: Facts,
    /// The digest of the tools that wrote the answer ([`tools_digest`]): the certificate stands
    /// only when today's are equal ([`Pointer::certifies_under`]).
    pub(crate) tools: ContentId,
    pub(crate) leaves: Leaves<'m>,
    /// Raw encoded leaf-table bytes from the sealed pointer, reused or patched in place by
    /// [`save_changes`] when the leaf set did not change.
    pub(crate) leaves_bytes: &'m [u8],
    /// Where the journal of changes stood when the request that wrote it began its reads.
    pub(crate) journal: crate::journal_sweep::Stored<'m>,
}

impl Pointer<'_> {
    /// THE ONE PLACE the tools decide anything of a stored answer (the module's doc, "THE
    /// TOOLS"): whether the certificate, which reads no row, may stand under `tools`. Equal
    /// digests: yes. Else the request takes the phase path over this same answer, where each
    /// row stands or is entered by its own key (its kind's producer) and reads.
    pub(crate) fn certifies_under(&self, tools: &Tools) -> bool {
        self.tools == tools_digest(tools)
    }
}

fn key_at(bytes: &[u8], at: usize) -> Key {
    let mut id = [0; 32];
    id.copy_from_slice(&bytes[at..at + 32]);
    Key(ContentId(id))
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Only the directory the pointer names. The certificate does not need even this read.
/// For 2-level radix roots (`bits > RADIX_FLAT_MAX_BITS`), reads only the top root and its
/// directory sub-records — ZERO page leaf shards are read upfront.
pub(crate) fn open_root<'a, D: Driver, S: Sharing>(
    cx: &Cx, store: &mut CommandStore<'_, '_, D, S>, key: Key, alloc: SharedAlloc<'a>,
) -> Result<Result<Root<'a>, Unreadable>, CliError> {
    let Some(held) = store.get(cx, key)? else { return Ok(Err(Unreadable::Missing { key })) };
    let mut store_err: Option<CliError> = None;
    let decoded = pages::decode_root_with(
        Sealed::by_store(key, held.bytes, held.proof),
        |sub_key| match store.get(cx, sub_key) {
            Ok(found) => found.map(|h| Ok(Sealed::by_store(sub_key, h.bytes, h.proof))),
            Err(err) => {
                keep_first(&mut store_err, err);
                None
            }
        },
        alloc,
    );
    if let Some(err) = store_err {
        return Err(err);
    }
    Ok(decoded.map_err(Unreadable::Pages))
}

pub(crate) fn page_error(why: PagesError) -> CliError {
    blaze_engine::EngineError::from(blaze_engine::last::LastError::Pages(why)).into()
}

/// Hot atomic read/byte counters for [`Stored`], each padded to its own 128-byte cache line
/// (`bstd::sync::CachePadded`, rule 86) and boxed off-stack so `Stored` stays `<= 1 KiB` by value
/// while eliminating 128-core false sharing across parallel readers.
struct StoredMetrics {
    task_reads: bstd::sync::CachePadded<core::sync::atomic::AtomicUsize>,
    header_reads: bstd::sync::CachePadded<core::sync::atomic::AtomicUsize>,
    /// The bytes of the task and header pages read, and of those hashed (zero on the store's
    /// proof): the `pages:` line ([`PagesRead`]).
    task_bytes: bstd::sync::CachePadded<core::sync::atomic::AtomicU64>,
    header_bytes: bstd::sync::CachePadded<core::sync::atomic::AtomicU64>,
    hashed_bytes: bstd::sync::CachePadded<core::sync::atomic::AtomicU64>,
}

/// One cache-line-isolated shard of [`Stored::asked`]: holds both its own ask counter and its
/// capped entry list so parallel workers pick a shard by `Name`'s hash bytes with zero shared
/// global `asks.fetch_add(1)` contention across 128 cores (rule 86).
struct AskedShard<'a> {
    asks: core::sync::atomic::AtomicUsize,
    entries: blaze_core::lock::Lock<blaze_own::Vec<(Name, blaze_engine::Ask), SharedAlloc<'a>>>,
}

pub(crate) struct Stored<'a> {
    pub(crate) root: &'a Root<'a>,
    snapshot: &'a Snapshot<SharedAlloc<'a>>,
    alloc: SharedAlloc<'a>,
    /// Lazy cache of the rows form dictionary as a `TaskTable` (D5 S5: the
    /// `BEXT` page-form table is gone with the pages); boxed off-stack so
    /// `Stored` stays `<= 1 KiB` by value.
    task_table: OnceLock<Option<blaze_own::Box<blaze_engine::TaskTable<'a>, SharedAlloc<'a>>>>,
    metrics: blaze_own::Box<StoredMetrics, SharedAlloc<'a>>,
    /// Each name asked, sharded across [`ASKED_SHARDS`] 128-byte `CachePadded` shards indexed
    /// directly by `name`'s hash bytes (zero shared atomic counter): what [`Stored::asked`] tells
    /// by kind, repeats and distinct names apart (rule 17).
    asked: AskedShards<'a>,
    /// The same answer in the rows (BAS1) form, when dual-written and read back at
    /// open (D5 S2): [`Stored::answer`], [`Stored::header`] and
    /// [`Stored::planner_row`] answer from it, falling back to the pages when it
    /// cannot answer faithfully. Boxed off-stack like `task_table`.
    rows: Option<blaze_own::Box<crate::engine_answer_rows::RowsAnswer<'a>, SharedAlloc<'a>>>,
}

/// Shards for [`Stored::asked`] so parallel 128-core body workers never serialize on one global
/// lock or a shared `asks` atomic counter (power of two for bitmask indexing).
const ASKED_SHARDS: usize = 32;

/// Per-shard cap on kept ask entries (rule 18: bounded table): `4096` per shard (`131,072` across
/// all shards), so even a hot repeated `Name` stays told while asks past the cap are counted in
/// `AskedShard::asks` (`AskedByKind::untold`).
const MOST_ASKS_PER_SHARD: usize = 4096;

type AskedShards<'a> = blaze_own::Box<[bstd::sync::CachePadded<AskedShard<'a>>; ASKED_SHARDS], SharedAlloc<'a>>;

/// A request's rows asked of the stored answer, by kind ([`Stored::asked`]): each kind's asks
/// (repeats included) and distinct names, and the asks past the cap not told; and by purpose
/// ([`blaze_engine::Ask`]): each purpose's asks and its distinct reads (a name and purpose, a
/// cell ask's cell too), so a repeat is the same read asked again, never another cell's read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct AskedByKind {
    pub(crate) asks: [u32; blaze_drive::key::KINDS],
    pub(crate) distinct: [u32; blaze_drive::key::KINDS],
    pub(crate) by_purpose: [u32; blaze_engine::Ask::PURPOSES],
    pub(crate) purpose_distinct: [u32; blaze_engine::Ask::PURPOSES],
    /// Each kind's asks by purpose (repeats included): which of a kind's asks repeat (rule 17:
    /// a row asked 9 times is told as its purposes before anyone guesses which reader asks).
    pub(crate) kind_purpose: [[u32; blaze_engine::Ask::PURPOSES]; blaze_drive::key::KINDS],
    pub(crate) untold: u32,
}

impl Default for AskedByKind {
    fn default() -> AskedByKind {
        AskedByKind {
            asks: [0; blaze_drive::key::KINDS],
            distinct: [0; blaze_drive::key::KINDS],
            by_purpose: [0; blaze_engine::Ask::PURPOSES],
            purpose_distinct: [0; blaze_engine::Ask::PURPOSES],
            kind_purpose: [[0; blaze_engine::Ask::PURPOSES]; blaze_drive::key::KINDS],
            untold: 0,
        }
    }
}

impl AskedByKind {
    /// The purposes whose distinct reads differ between `self` and `other`, by word: what a
    /// world test names when a request's reads grow.
    #[cfg(test)]
    pub(crate) fn purposes_moved(&self, other: &AskedByKind) -> std::vec::Vec<&'static str> {
        (0..blaze_engine::Ask::PURPOSES)
            .filter(|&at| self.purpose_distinct[at] != other.purpose_distinct[at])
            .map(|at| blaze_engine::Ask::WORDS[at])
            .collect()
    }
}

/// `Kind asks/distinct` for each kind asked, then the untold asks: the profile's `rows asked:`
/// words and the world test's message.
impl core::fmt::Display for AskedByKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (asks, distinct): (u32, u32) = (self.asks.iter().sum(), self.distinct.iter().sum());
        write!(f, "rows asked {asks} ({distinct} distinct):")?;
        for kind in blaze_drive::Kind::ALL {
            let at = kind.index();
            if self.asks[at] > 0 {
                write!(f, " {kind:?} {}/{}", self.asks[at], self.distinct[at])?;
                // Its asks by purpose, when it asked any row more often than it has rows.
                if self.asks[at] > self.distinct[at] {
                    let mut sep = " (";
                    for (purpose, &count) in self.kind_purpose[at].iter().enumerate() {
                        if count > 0 {
                            write!(f, "{sep}{} {count}", blaze_engine::Ask::WORDS[purpose])?;
                            sep = ", ";
                        }
                    }
                    write!(f, ")")?;
                }
            }
        }
        write!(f, "; by purpose (asks/distinct reads):")?;
        for at in 0..blaze_engine::Ask::PURPOSES {
            if self.by_purpose[at] > 0 {
                write!(f, " {} {}/{}", blaze_engine::Ask::WORDS[at], self.by_purpose[at], self.purpose_distinct[at])?;
            }
        }
        if self.untold > 0 {
            write!(f, "; {} past the cap not told", self.untold)?;
        }
        Ok(())
    }
}

/// What a request read of its stored answer's pages ([`Stored::pages_read_line`]): the profile's
/// `pages: N read, M bytes, K hashed` line, the one the engine's simulation prints for its cases.
/// Its floor on an edit is the pages the edited rows, their files' plans and the producer header
/// pages they name sit on, and `K` is 0 on the command's path.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct PagesRead {
    pub(crate) task: usize,
    pub(crate) header: usize,
    pub(crate) bytes: u64,
    pub(crate) hashed: u64,
}

impl fmt::Display for PagesRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pages: {} read ({} task, {} producer header), {} bytes, {} hashed", self.task + self.header, self.task, self.header, self.bytes, self.hashed)
    }
}

impl<'a> Stored<'a> {
    /// `check`: [`Check::Store`] on the command's path (each page's bytes with the
    /// store's proof, plain_place.rs `snapshot_get`), [`Check::Hashed`] for an explicit
    /// verify (every byte hashed, every entry walked: `VerifiedPage::open_whole`).
    pub(crate) fn new(root: &'a Root<'a>, snapshot: &'a Snapshot<SharedAlloc<'a>>, _headers: &Headers, _check: Check, alloc: SharedAlloc<'a>) -> Self {
        use bstd::sync::CachePadded;
        use core::sync::atomic::{AtomicU64, AtomicUsize};
        let metrics = blaze_own::Box::new_in(
            StoredMetrics {
                task_reads: CachePadded::new(AtomicUsize::new(0)),
                header_reads: CachePadded::new(AtomicUsize::new(0)),
                task_bytes: CachePadded::new(AtomicU64::new(0)),
                header_bytes: CachePadded::new(AtomicU64::new(0)),
                hashed_bytes: CachePadded::new(AtomicU64::new(0)),
            },
            alloc,
        );
        Self {
            root, snapshot, alloc, task_table: OnceLock::new(),
            metrics,
            rows: None,
            asked: blaze_own::Box::new_in(
                core::array::from_fn(|_| {
                    CachePadded::new(AskedShard {
                        asks: AtomicUsize::new(0),
                        entries: blaze_core::lock::Lock::new("engine.answer: the rows asked by name", blaze_own::Vec::with_capacity_in(0, alloc)),
                    })
                }),
                alloc,
            ),
        }
    }

    /// Attaches the rows (BAS1) form of this answer, loaded by the caller at open (D5 S3).
    pub(crate) fn with_rows(mut self, rows: Option<crate::engine_answer_rows::RowsAnswer<'a>>) -> Self {
        self.rows = rows.map(|rows| blaze_own::Box::new_in(rows, self.alloc));
        self
    }

    /// The rows (BAS1) form attached at open (D5 S2), when it read back.
    pub(crate) fn rows_view(&self) -> Option<&blaze_answer::AnswerView<'_>> {
        self.rows.as_deref().map(|rows| rows.view())
    }

    /// Selects a `CachePadded` ask shard directly from `name`'s hash bytes, eliminating shared
    /// global `asks.fetch_add(1)` cache-line contention across 128 workers.
    #[inline]
    fn ask_shard_index(name: Name) -> usize {
        let b0 = usize::from(name.subject.0[0]);
        let b1 = usize::from(name.subject.0[1]);
        let kind = name.kind.index();
        (b0 ^ b1.rotate_left(3) ^ kind) & (ASKED_SHARDS - 1)
    }

    /// One ask of `name`'s page for `ask`: counted in its hash-selected `CachePadded` shard and
    /// kept under the per-shard cap for [`Stored::asked`].
    fn note_ask(&self, name: Name, ask: blaze_engine::Ask) {
        let Some(shard) = self.asked.get(Self::ask_shard_index(name)) else { return };
        let slot = shard.asks.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if slot >= MOST_ASKS_PER_SHARD {
            return;
        }
        let mut asked = shard.entries.lock();
        // A refused growth leaves the name untold, counted by `shard.asks` (rule 3: the count
        // says so, `AskedByKind::untold`).
        let _ = asked.try_push((name, ask));
    }

    /// The rows asked so far by kind (repeats and distinct names apart) and by purpose (asks
    /// and distinct reads apart) ([`AskedByKind`]).
    pub(crate) fn asked(&self) -> AskedByKind {
        use core::sync::atomic::Ordering::Relaxed;
        let mut by = AskedByKind::default();
        let mut total_asks = 0usize;
        let mut kept_cap = 0usize;
        for shard in self.asked.iter() {
            let shard_asks = shard.asks.load(Relaxed);
            total_asks = total_asks.saturating_add(shard_asks);
            kept_cap = kept_cap.saturating_add(shard_asks.min(MOST_ASKS_PER_SHARD));
        }
        let mut sorted: blaze_own::Vec<(Name, blaze_engine::Ask), SharedAlloc<'a>> = blaze_own::Vec::with_capacity_in(kept_cap, self.alloc);
        let mut kept = 0usize;
        for shard in self.asked.iter() {
            let asked = shard.entries.lock();
            kept = kept.saturating_add(asked.len());
            for &(name, ask) in asked.iter() {
                if let Some(slot) = by.by_purpose.get_mut(ask.purpose()) {
                    *slot += 1;
                }
                // `Ask::Witness` passes a synthetic page coordinate (`pages::page_witness`, fabricated
                // under `Kind::Units`) to address a partitioned page slot in `0..(1 << bits)`, never a
                // real task row: count it in `by_purpose` / `purpose_distinct` only so per-kind row
                // counts reflect actual stored rows asked rather than BER6 page-directory growth.
                if ask != blaze_engine::Ask::Witness {
                    if let Some(slot) = by.asks.get_mut(name.kind.index()) {
                        *slot += 1;
                    }
                    if let Some(slot) = by.kind_purpose.get_mut(name.kind.index()).and_then(|row| row.get_mut(ask.purpose())) {
                        *slot += 1;
                    }
                }
                let _ = sorted.try_push((name, ask));
            }
        }
        by.untold = u32::try_from(total_asks.saturating_sub(kept)).unwrap_or(u32::MAX);
        sorted.sort_unstable();
        let mut last_name = None;
        let mut last_read = None;
        for &(name, ask) in sorted.iter() {
            if ask != blaze_engine::Ask::Witness && last_name != Some(name) {
                by.distinct[name.kind.index()] += 1;
                last_name = Some(name);
            }
            if last_read != Some((name, ask)) {
                by.purpose_distinct[ask.purpose()] += 1;
                last_read = Some((name, ask));
            }
        }
        by
    }

    /// How many times a reader asked this answer for a row by name ([`StoredPages::header`],
    /// [`StoredPages::page`]), repeats included: what a request's reads of the answer scale
    /// with, apart from the page packing (a page holds the rows its names' leading bits pick, so
    /// one set of names asked spans more pages in a larger answer: `pages_read` is not the measure).
    pub(crate) fn asks(&self) -> usize {
        use core::sync::atomic::Ordering::Relaxed;
        let mut total = 0usize;
        for shard in self.asked.iter() {
            total = total.saturating_add(shard.asks.load(Relaxed));
        }
        total
    }

    /// The record under `key` in this answer's snapshot, in place, under the store's proof (the
    /// one check of its segment, rule 74): what a row of the answer names, read for the request.
    /// Reads an auxiliary radix record from this snapshot under the store proof (the
    /// radix encoder tests' previous-answer source; D5 S5 deletes with the encoders).
    pub(crate) fn get_radix_record(&self, key: Key) -> Result<Got<'a>, blaze_cas::plain::SnapshotError> {
        let Some(held) = crate::store::plain_place::snapshot_get(self.snapshot, key)? else {
            return Ok(None);
        };
        Ok(Some(Ok(Sealed::by_store(key, held.bytes, held.proof))))
    }

    pub(crate) fn record_bytes(&self, key: Key) -> Result<Option<&'a [u8]>, blaze_cas::plain::SnapshotError> {
        Ok(crate::store::plain_place::snapshot_get(self.snapshot, key)?.map(|held| held.bytes))
    }

    /// The `pages:` line's counts so far.
    pub(crate) fn pages_read_line(&self) -> PagesRead {
        use core::sync::atomic::Ordering::Relaxed;
        let (task, header) = self.read_counts();
        PagesRead {
            task,
            header,
            bytes: self.metrics.task_bytes.load(Relaxed) + self.metrics.header_bytes.load(Relaxed),
            hashed: self.metrics.hashed_bytes.load(Relaxed),
        }
    }

    pub(crate) fn answer(&self) -> blaze_engine::Answer<'_> {
        // D5 S2: the rows form, when pinned and faithful (`Answer::from_rows`), is the
        // whole-answer source; the pages stay the fallback while both are written.
        if let Some(rows) = &self.rows
            && let Ok(Some(mut answer)) = blaze_engine::Answer::from_rows(rows.view(), self.alloc)
        {
            // The root's owed plans (kept even by a root-only root) cover owed tasks
            // the rows form keeps by id only (no row, no plan).
            answer.owed_tasks.extend(self.root.owed_tasks.iter().map(|(&name, &plan)| (name, plan)));
            answer.owed_cells.extend(self.root.owed_cells.iter().map(|(&id, &at)| (id, at)));
            return answer;
        }
        let mut answer = blaze_engine::Answer::from_pages(self, self.root.serial, self.alloc);
        answer.owed_tasks.extend(self.root.owed_tasks.iter().map(|(&name, &plan)| (name, plan)));
        answer.owed_cells.extend(self.root.owed_cells.iter().map(|(&id, &at)| (id, at)));
        answer.with_findings.extend(self.root.findings.keys().copied());
        answer
    }

    /// Lazily decodes and caches the global `BEXT` `TaskTable` for compact `BER7`/`BEP7` roots
    /// (`root.is_compact()`). Returns `Ok(None)` for self-contained roots.
    pub(crate) fn task_table(&self) -> Result<Option<&blaze_engine::TaskTable<'a>>, PagesError> {
        // D5 S3: the rows form's dictionary, in dense-id order (the ids the rows form
        // assigned are the table's slots, by construction in `from_names` order).
        if let Some(rows) = &self.rows {
            let cached = self.task_table.get_or_init(|| {
                let view = rows.view();
                let mut names = Vec::new_in(self.alloc);
                for id in 0..view.tasks() {
                    if let Some(name) = view.name(blaze_answer::TaskId(id)) {
                        names.push(name);
                    }
                }
                match blaze_engine::TaskTable::from_names(names, self.alloc) {
                    Ok(table) => Some(blaze_own::Box::new_in(table, self.alloc)),
                    Err(_) => None,
                }
            });
            return Ok(cached.as_deref());
        }
        Ok(None)
    }

    /// Fast bulk lookup of `name`'s `RowFacts` and stored record key from the rows
    /// form (D5 S5: no page fallback remains).
    pub(crate) fn row_facts_and_record(
        &self,
        name: Name,
    ) -> Result<Option<(blaze_engine::RowFacts, Option<Key>)>, PagesError> {
        if let Some(rows) = &self.rows {
            return Ok(crate::engine_answer_rows::header_of(rows.view(), name).map(|h| (h.facts, h.record)));
        }
        Ok(None)
    }

    /// Fast bulk lookup of `name`'s stored record key from the rows form
    /// (D5 S5: no page fallback remains).
    pub(crate) fn record_fast(&self, name: Name) -> Result<Option<Key>, PagesError> {
        if let Some(rows) = &self.rows {
            let view = rows.view();
            let record = view.task(&name).and_then(|task| view.row(task)).map(|rv| rv.record());
            return Ok(record.filter(|key| *key != Key::default()));
        }
        Ok(None)
    }

    /// The stored `ModBloom` for `(cell, reader)`: the rows form keeps no blooms
    /// (D5 S5), so this is always `Ok(None)` (a reader with no bloom filter is
    /// woken by every masked delta: the superset wake, never a lost wake).
    pub(crate) fn reader_bloom(
        &self,
        _cell: blaze_engine::CellId,
        _reader: Name,
    ) -> Result<Option<blaze_engine::ModBloom>, PagesError> {
        Ok(None)
    }

    /// Every reader of `cell` in this answer (D5 S3): from the rows form when attached,
    /// else from the cell's readers page, exactly as [`Stored::for_each_reader_on`] walks it.
    pub(crate) fn for_each_reader(
        &self,
        cell: &blaze_engine::CellId,
        visit: &mut dyn FnMut(Name),
    ) -> Result<(), PagesError> {
        if let Some(rows) = &self.rows {
            let view = rows.view();
            let Some(definer) = view.task(&cell.of) else { return Ok(()) };
            let Some(cellno) = view.cell_of(definer, &cell.cell) else { return Ok(()) };
            if let Ok(readers) = view.readers(cellno, blaze_own::Alloc::from(self.alloc)) {
                for reader in readers {
                    if let Some(name) = view.name(reader) {
                        visit(name);
                    }
                }
                return Ok(());
            }
        }
        Ok(())
    }

    /// Every reader of `delta.id` this answer wakes (D5 S3): the raw reader count and each live
    /// reader name, from the rows form when attached (which carries no `ModBloom`s: a masked
    /// `delta` wakes every reader, the superset `for_each_woken_reader_on` would bloom through;
    /// the cli forward wake's moved masks are `None`, and `forward` filters by digest anyway),
    /// else from the cell's readers page, exactly as [`Stored::for_each_woken_reader_on`] walks it.
    pub(crate) fn for_each_woken_reader(
        &self,
        delta: blaze_engine::CellDelta,
        visit: &mut dyn FnMut(Name),
    ) -> Result<usize, PagesError> {
        if let Some(rows) = &self.rows {
            let view = rows.view();
            let Some(definer) = view.task(&delta.id.of) else { return Ok(0) };
            let Some(cellno) = view.cell_of(definer, &delta.id.cell) else { return Ok(0) };
            if let Ok(readers) = view.readers(cellno, blaze_own::Alloc::from(self.alloc)) {
                let len = readers.len();
                for reader in readers {
                    if let Some(name) = view.name(reader) {
                        visit(name);
                    }
                }
                return Ok(len);
            }
        }
        Ok(0)
    }

    /// The units planner and script ordering consume these full prior results: from a current
    /// shard, or from the row's page when the index is absent (resolving `TaskId`s through the
    /// `BEXT` `TaskTable` on compact `BER7`/`BEP7` roots).
    pub(crate) fn planner_row<'r>(&self, name: Name, alloc: SharedAlloc<'r>) -> Result<Option<blaze_engine::Row<'r>>, PagesError> {
        // D5 S3: the rows form's row, when attached and faithful; the pages below
        // remain the fallback while both are written.
        if let Some(rows) = &self.rows {
            match blaze_engine::Answer::row_of(rows.view(), name, alloc) {
                Ok(Some(row)) => return Ok(Some(row)),
                // D5 S4b: attached rows form is authoritative on a faithful miss.
                Ok(None) => return Ok(None),
                Err(_) => {}
            }
        }
        Ok(None)
    }

    /// Lock-free read of a committed record from this answer's snapshot (for parallel standing
    /// outline read-backs in `engine_check::plan`).
    pub(crate) fn snapshot_record(&self, key: Key) -> Result<Option<&'a [u8]>, blaze_cas::plain::SnapshotError> {
        Ok(crate::store::plain_place::snapshot_get(self.snapshot, key)?.map(|held| held.bytes))
    }

    pub(crate) fn read_counts(&self) -> (usize, usize) {
        use core::sync::atomic::Ordering::Relaxed;
        (self.metrics.task_reads.load(Relaxed), self.metrics.header_reads.load(Relaxed))
    }

    #[cfg(test)]
    pub(crate) fn pages_read(&self) -> usize {
        let (tasks, headers) = self.read_counts();
        tasks + headers
    }

}

impl StoredPages for Stored<'_> {
    fn header(&self, name: Name) -> Result<Option<Header>, PagesError> {
        self.note_ask(name, blaze_engine::Ask::Header);
        // D5 S5: the rows form is the only header source (no shards/pages remain).
        Ok(match &self.rows {
            Some(rows) => crate::engine_answer_rows::header_of(rows.view(), name),
            None => None,
        })
    }
    fn refusal(&self) -> Option<PagesError> {
        None
    }

    fn finding(&self, name: Name) -> Option<u32> {
        self.root.findings.get(&name).copied()
    }

    fn visit_rows(&self, visit: &mut dyn FnMut(Name) -> Result<(), blaze_engine::LastError>) -> Result<(), blaze_engine::LastError> {
        // D5 S5: the rows form's dictionary, rows only (owed-without-row ids skipped).
        if let Some(rows) = &self.rows {
            let view = rows.view();
            for at in 0..view.tasks() {
                let task = blaze_answer::TaskId(at);
                if view.row(task).is_some()
                    && let Some(name) = view.name(task)
                {
                    visit(name)?;
                }
            }
        }
        Ok(())
    }
}

/// Exhaustive inspection for commands and tests which explicitly ask for all rows
/// (D5 S5: from the rows form the pointer names, over its directory root).
pub(crate) fn load_answer<'m, 'a, D: Driver, S: Sharing>(cx: &Cx, store: &mut CommandStore<'m, '_, D, S>, pointer: &Pointer<'_>, alloc: SharedAlloc<'a>) -> Result<Result<(Kept<'a>, Root<'a>), Unreadable>, CliError> {
    let root = match open_root(cx, store, pointer.root, alloc)? {
        Ok(root) => root,
        Err(why) => return Ok(Err(why)),
    };
    if pointer.bas1 == Key::default() {
        return Ok(Err(Unreadable::Pages(PagesError::Magic { page: pages::ROOT_PAGE })));
    }
    let Some(held) = store.get(cx, pointer.bas1)? else {
        return Ok(Err(Unreadable::Missing { key: pointer.bas1 }));
    };
    let rows_root = match crate::engine_answer_rows::RowsRoot::open(pointer.bas1, held.bytes) {
        Ok(root) => root,
        Err(_) => return Ok(Err(Unreadable::Pages(PagesError::Magic { page: pages::ROOT_PAGE }))),
    };
    let mut failed: Option<CliError> = None;
    let opened = crate::engine_answer_rows::RowsAnswer::open(
        &rows_root,
        |one: &blaze_answer::SegmentRef| match store.get(cx, Key(one.id)) {
            Ok(found) => found.map(|held| held.bytes),
            Err(error) => {
                keep_first(&mut failed, error);
                None
            }
        },
        blaze_answer::Plant::None,
        alloc,
    )
    .ok();
    if let Some(error) = failed {
        return Err(error);
    }
    let Some(rows) = opened else {
        return Ok(Err(Unreadable::Pages(PagesError::Magic { page: pages::ROOT_PAGE })));
    };
    let view = rows.view();
    let mut kept = Kept::new_in(alloc);
    kept.answer = match blaze_engine::Answer::from_rows(view, alloc) {
        Ok(Some(mut answer)) => {
            answer.owed_tasks.extend(root.owed_tasks.iter().map(|(&name, &plan)| (name, plan)));
            answer.owed_cells.extend(root.owed_cells.iter().map(|(&id, &at)| (id, at)));
            answer.with_findings.extend(root.findings.keys().copied());
            answer
        }
        Ok(None) => return Ok(Err(Unreadable::Pages(PagesError::Magic { page: pages::ROOT_PAGE }))),
        Err(why) => return Err(blaze_engine::EngineError::from(why).into()),
    };
    kept.places = root.places.clone_in(alloc);
    for at in 0..view.tasks() {
        let task = blaze_answer::TaskId(at);
        if let (Some(name), Some(rv)) = (view.name(task), view.row(task))
            && rv.record() != Key::default()
        {
            kept.records.insert(name, rv.record());
        }
    }
    Ok(Ok((kept, root)))
}

/// Opens an answer root directory directly from a lent store handle without creating a
/// [`CommandStore`] (used by pre-check warm selection lookup in `engine_check.rs`).
pub(crate) fn open_root_from_lent<'a, D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    key: Key,
    alloc: SharedAlloc<'a>,
) -> Result<Result<Root<'a>, Unreadable>, CliError> {
    let Some(held) = lent.get(&blaze_cas::Key(key.0)).map_err(crate::store::PlaceError::from)? else {
        return Ok(Err(Unreadable::Missing { key }));
    };
    let sealed_root = match Sealed::hashed(key, held.bytes) {
        Ok(s) => s,
        Err(why) => return Ok(Err(Unreadable::Pages(why.at(pages::ROOT_PAGE)))),
    };
    let mut store_err: Option<CliError> = None;
    let decoded = pages::decode_root_with(
        sealed_root,
        |sub_key| match lent.get(&blaze_cas::Key(sub_key.0)) {
            Ok(Some(h)) => Some(Sealed::hashed(sub_key, h.bytes)),
            Ok(None) => None,
            Err(err) => {
                keep_first(&mut store_err, crate::store::PlaceError::from(err).into());
                None
            }
        },
        alloc,
    );
    if let Some(err) = store_err {
        return Err(err);
    }
    Ok(decoded.map_err(Unreadable::Pages))
}

/// The pointer the root `name` names, read directly from a lent store handle without creating a
/// [`CommandStore`]: `None` when absent.
pub(crate) fn load_pointer_from_lent<'m, D: Driver>(
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
) -> Result<Option<Result<Pointer<'m>, Unreadable>>, CliError> {
    let Some(root_key) = lent.root_named(name) else { return Ok(None) };
    let Some(keys) = lent.get(&root_key).map_err(crate::store::PlaceError::from)? else { return Ok(None) };
    if keys.bytes.len() != 32 {
        return Ok(Some(Err(Unreadable::Names { bytes: keys.bytes.len() })));
    }
    let first = key_at(keys.bytes, 0);
    let Some(held) = lent.get(&blaze_cas::Key(first.0)).map_err(crate::store::PlaceError::from)? else {
        return Ok(Some(Err(Unreadable::Missing { key: first })));
    };
    decode_pointer_bytes(first, held.bytes).map(Some)
}

/// The pointer the root `name` names, read in place: `None` when there is none.
pub(crate) fn load_pointer<'m, D: Driver, S: Sharing>(cx: &Cx, store: &mut CommandStore<'m, '_, D, S>, name: &str) -> Result<Option<Result<Pointer<'m>, Unreadable>>, CliError> {
    let Some(keys) = store.named(name)? else { return Ok(None) };
    if keys.len() != 32 {
        return Ok(Some(Err(Unreadable::Names { bytes: keys.len() })));
    }
    pointer_at(cx, store, key_at(keys, 0)).map(Some)
}

/// The pointer record `first`, read in place (a root's one key, or a base's, [`load_base`]).
fn pointer_at<'m, D: Driver, S: Sharing>(cx: &Cx, store: &mut CommandStore<'m, '_, D, S>, first: Key) -> Result<Result<Pointer<'m>, Unreadable>, CliError> {
    let Some(held) = store.get(cx, first)? else { return Ok(Err(Unreadable::Missing { key: first })) };
    decode_pointer_bytes(first, held.bytes)
}

/// Decodes a sealed pointer record `sealed` at key `first` in place (shared by [`load_pointer`]
/// and `daemon_server.rs` when arming `KqueueVnode` directly from the open store mmap).
pub(crate) fn decode_pointer_bytes<'m>(first: Key, sealed: &'m [u8]) -> Result<Result<Pointer<'m>, Unreadable>, CliError> {
    if !sealed.starts_with(seal::SEAL_MAGIC) {
        return Ok(Err(Unreadable::Older));
    }
    let (pointer, leaves) = match seal::open(sealed, seal::Plant::None) {
        Ok(opened) => opened,
        Err(torn) => return Ok(Err(Unreadable::Torn(torn))),
    };
    // D5 S5: pointers written before the BAS1 key existed end at BAS1_AT (the
    // old POINTER_BYTES); their journal sits there and bas1 reads default
    // (name-based attach still finds their rows form; load_answer refuses).
    if pointer.len() < BAS1_AT || !pointer.starts_with(POINTER_MAGIC) {
        return Ok(Err(Unreadable::Older));
    }
    let journal_at = if pointer.len() >= POINTER_BYTES { POINTER_BYTES } else { BAS1_AT };
    let Some(journal) = crate::journal_sweep::Stored::of(&pointer[journal_at..]) else {
        return Ok(Err(Unreadable::Older));
    };
    let leaves_bytes = leaves;
    let (leaves, older) = Leaves::of(leaves)?;
    if older.is_some() {
        return Ok(Err(Unreadable::Older));
    }
    let facts = Facts { files: word(pointer, 68), printed: Printed::of_byte(pointer[72]), findings: word(pointer, 73), owed: word(pointer, 77) };
    if pointer[72] > 7 {
        return Ok(Err(Unreadable::Older));
    }
    let keys = HeaderPages { keys: core::array::from_fn(|i| key_at(pointer, SHARDS_AT + i * 32)) };
    let since = u64::from_le_bytes(pointer[HEADERS_AT + 1..SHARDS_AT].try_into().expect("eight bytes"));
    let headers = match pointer[HEADERS_AT] {
        HEADERS_CURRENT if since == 0 => Headers::Current(keys),
        HEADERS_ABSENT if keys.keys.iter().all(|key| *key == Key::default()) => Headers::Absent { since: blaze_engine::Gen(since) },
        tag => return Ok(Err(Unreadable::Headers { tag })),
    };
    let tools = key_at(pointer, TOOLS_AT).0;
    let bas1 = if pointer.len() >= POINTER_BYTES { key_at(pointer, BAS1_AT) } else { Key::default() };
    Ok(Ok(Pointer { key: first, root: key_at(pointer, 4), bas1, headers, lines: key_at(pointer, 36), facts, tools, leaves, leaves_bytes, journal }))
}

/// The printed lines' record the pointer names, every entry checked (engine_lines.rs
/// `decode_in_frame`), decompressing `BZR1`-enveloped lines into `frame` while leaving raw/small
/// records zero-copy.
pub(crate) fn load_lines_in<'m, 'f, 'b, 'a, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    key: Key,
    frame: &'f Frame,
    alloc: SharedAlloc<'a>,
) -> Result<Result<crate::engine_lines::Last<'b, 'a>, Unreadable>, CliError>
where
    'm: 'b,
    'f: 'b,
{
    let Some(held) = store.get(cx, key)? else { return Ok(Err(Unreadable::Missing { key })) };
    let bytes: &'m [u8] = held.bytes;
    Ok(crate::engine_lines::decode_in_frame(bytes, frame, alloc).map_err(Unreadable::Lines))
}

/// The printed lines' record the pointer names, every entry checked (engine_lines.rs `decode`).
pub(crate) fn load_lines<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    key: Key,
    alloc: SharedAlloc<'static>,
) -> Result<Result<crate::engine_lines::Last<'m, 'static>, Unreadable>, CliError> {
    let Some(held) = store.get(cx, key)? else { return Ok(Err(Unreadable::Missing { key })) };
    let bytes: &'m [u8] = held.bytes;
    Ok(crate::engine_lines::decode(bytes, alloc).map_err(Unreadable::Lines))
}

/// What one write put.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Saved {
    /// The new pages and their reach indexes, the root, the lines and the sealed pointer.
    pub(crate) puts: u32,
    /// Task pages in the new root and their total bytes.
    pub(crate) pages: u32,
    pub(crate) bytes: u64,
    /// Task pages this write put.
    pub(crate) new_pages: u32,
    /// The bytes of the task pages this write put, and of the largest: a commit costs these
    /// (each page is merged whole, keyed by its bytes, then put), so the profile names a page
    /// that is large for what moved on it (a hot cell's reader list, pages.rs `READERS`).
    pub(crate) new_page_bytes: u64,
    pub(crate) largest_new_page: u64,
    pub(crate) new_headers: u32,
    /// The new root's key (pages.rs `Root`): a function of every page's key, the owed sets and
    /// the findings, so two drivers' answers of one checkout are equal when their roots are.
    pub(crate) root: Key,
    /// The digest of the root's page keys in order, the zero key of an empty slot too
    /// ([`PAGES_DOMAIN`]): the world test names which side moved when two roots differ. Made in
    /// a test build alone: 2 MB hashed a commit on tempo's 65,536 pages (edit12 profile,
    /// c0340wave89), and the root's key already covers every page's.
    pub(crate) pages_digest: Option<ContentId>,
    /// The pages this commit keyed into the reach root, and why it was made whole if it was
    /// ([`page_indexes`]).
    pub(crate) rekeyed: Rekeyed,
    /// Of a commit folded into the last answer: the entries its delta wrote and the pages they
    /// fell on (blaze-engine pages.rs `Encoded::changed_entries`), each page read once as its
    /// witness; (0, 0) for a whole encode.
    pub(crate) changed: (u32, u32),
    /// What the save did with the home's bases ([`BASES_ROOT`]).
    pub(crate) base: BaseKept,
    /// The newly sealed pointer's key, lines key, and certificate facts (for the resident daemon
    /// to update `HotAnswer` and `CheckoutWatcher` without tearing down `kqueue`).
    pub(crate) pointer_key: Key,
    pub(crate) lines_key: Key,
    pub(crate) facts: Facts,
}

/// Which pages a commit keys into the answer's reach root ([`page_indexes`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Rekey {
    /// Only the pages whose key moved since the last answer: every other page's index is
    /// carried from the last commit's reach root, read in place.
    Changed,
    /// Every page, as a cold commit does: the planted control of the page edit test (a commit
    /// that re-keys what did not move).
    #[cfg(test)]
    All,
}

/// What [`page_indexes`] did: the pages it keyed (their index computed now: one digest for the
/// new key, one for the old a page replaced), and why the reach root was made whole if it was.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Rekeyed {
    pub(crate) pages: u32,
    pub(crate) whole: Option<WhyWhole>,
}

/// Why a commit's reach root was made from every page rather than carried: each a first commit
/// of its kind, said on the profile's line, never a quiet second route.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WhyWhole {
    /// No last answer: the first commit of this checkout's answer.
    NoLast,
    /// The last answer's paging differs (its `bits`): every page's index moved.
    Paging,
    /// No unexpired reach root or answer root under the checkout's names (`{name}.reach`,
    /// `{name}.answer`): the first commit of this form, or one past the roots' life.
    NoRoot,
    /// The answer root names another answer than the one this commit is made over: another
    /// command committed between this one's read and its write.
    NotLast,
    /// The planted control ([`Rekey::All`]).
    Planted,
}

impl fmt::Display for Rekeyed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.whole {
            None => write!(f, "{} page(s) re-keyed, the rest carried from the last reach root", self.pages),
            Some(why) => write!(f, "{} page(s) keyed, the reach root made whole ({why:?})", self.pages),
        }
    }
}

/// The checkout's reach root's version: the pages' indexes alone (the root, lines, header
/// shards and member rows under [`ANSWER_ROOT`]). The form before it (`{name}.pages`, the direct
/// index among the pages') is never read: it expires by its life.
pub(crate) const REACH_ROOT: &str = "reach";
pub(crate) const ANSWER_ROOT: &str = "answer";
/// Page slots per reach shard once an answer spans more than one shard (`> 512` pages):
/// at Tempo's 65,536 pages, 128 base shards (`{name}.reach.00`..`{name}.reach.7f`) plus one
/// bounded delta root (`{name}.reach.delta`, capped at [`REACH_DELTA_CAP`]) let incremental edits
/// renew all 128 base shards in O(1) (`Lent::renew_root`, 0 CAS probes) and probe only the delta's
/// changed page indexes (e.g. 4 probes for a 4-page edit, 82 for an 82-page edit) instead of
/// probing `touched_shards * 512` keys. Once the delta would exceed [`REACH_DELTA_CAP`], changed
/// shards are folded and `{name}.reach.delta` is reset to empty. Small answers (`<= 512` pages)
/// keep the single `{name}.reach` root.
pub(crate) const REACH_SHARD_PAGES: usize = 512;
pub(crate) const REACH_SHARDS_MOST: usize = (1usize << crate::engine_directory::MOST_BITS) / REACH_SHARD_PAGES;
/// Maximum page indexes accumulated in `{name}.reach.delta` before folding into changed base shards.
pub(crate) const REACH_DELTA_CAP: usize = 512;
const REACH_DELTA_SUFFIX: &str = "delta";

const PAGES_DOMAIN: &str = "blaze-cli engine-check page keys";

/// What a request wrote of the stored answer and read of the last (engine_check.rs
/// `Checked::stored`): the oracle of the drivers' world test (engine_ready_edit_tests.rs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct StoredKeys {
    /// The new root's key ([`Saved::root`]).
    pub(crate) root: Key,
    /// The digest of its page keys in order ([`Saved::pages_digest`], a test build's alone) and
    /// how many there are.
    pub(crate) pages: (Option<ContentId>, u32),
    /// What the commit keyed into its reach root ([`Saved::rekeyed`]).
    pub(crate) rekeyed: Rekeyed,
    /// Task pages of the last answer this request read (`Stored::read_counts`'s first).
    pub(crate) pages_read: usize,
    /// Producer header shards of the last answer this request read (its second): 0 under the
    /// ready driver, which answers every header from the row's page.
    pub(crate) header_shards_read: usize,
    /// Rows of the last answer this request asked by name, by kind, repeats and distinct names
    /// apart ([`Stored::asked`]).
    pub(crate) asked: AskedByKind,
    /// The commit's delta: entries written and the pages they fell on ([`Saved::changed`]).
    pub(crate) changed: (u32, u32),
}

/// The profile's `answer keys:` line: what two drivers' runs of one edit are compared by.
impl core::fmt::Display for StoredKeys {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (digest, count) = self.pages;
        write!(f, "answer keys: root {}, {count} page(s)", self.root)?;
        if let Some(digest) = digest {
            write!(f, " digest {}", Key(digest))?;
        }
        write!(f, "; read of the last: {} task page(s), {} producer header shard(s); reach: {}", self.pages_read, self.header_shards_read, self.rekeyed)
    }
}

impl StoredKeys {
    pub(crate) fn of(saved: &Saved, last: Option<&Stored<'_>>) -> StoredKeys {
        let (pages_read, header_shards_read) = last.map_or((0, 0), Stored::read_counts);
        StoredKeys { root: saved.root, pages: (saved.pages_digest, saved.pages), rekeyed: saved.rekeyed, pages_read, header_shards_read, asked: last.map_or_else(AskedByKind::default, Stored::asked), changed: saved.changed }
    }
}

/// `kept` and the leaf table of `rows` stored under the root `name` over `last` (its pages not
/// put again), by the phase path: the producer header shards its rows sit on rewritten when
/// current (blaze-engine headers.rs `Headers::after`); visible from the store's commit after
/// the answer.
/// Prior answer metadata passed into incremental [`save_changes`] so unchanged `Leaves` bytes
/// can be reused/patched in place and standing `kept_beside` index roots carried in O(1).
#[derive(Clone, Copy)]
pub(crate) struct LastSaveHint<'a> {
    pub(crate) pointer: Option<Key>,
    pub(crate) leaves: Option<(&'a Leaves<'a>, &'a [u8])>,
}

impl LastSaveHint<'_> {
    pub(crate) const NONE: LastSaveHint<'static> = LastSaveHint { pointer: None, leaves: None };
}

/// Maximum carried delta `kept_beside` index keys pinned beside `base_direct_index` under
/// `{name}.answer` on `Writer::Ready` before consolidating into a single merged index (Rule 18).
const BESIDE_DELTA_CAP: usize = 8;

/// Batch size for local page/header puts via `PlainPlace::put_local_batch_with_crc_par`.
const PUT_LOCAL_BATCH: usize = 512;

/// Produces encoded `Leaves` bytes for `rows`, reusing or patching `prev` in place when the leaf
/// set did not change (avoiding O(N log N) string-keyed sorting and path re-copying on incremental
/// edits), and otherwise falling back to [`Leaves::bytes_in`].
fn encode_leaves_fast<'g, 'p>(
    rows: &Rows<'_>,
    prev: Option<(&Leaves<'_>, &'p [u8])>,
    frame: &'g Frame,
) -> Result<blaze_own::Vec<u8, &'g Frame>, CliError> {
    let Some((prev_leaves, prev_bytes)) = prev else {
        return Leaves::bytes_in(rows, frame);
    };
    let n = prev_leaves.len();
    if n == 0 || rows.rows.len() != n || prev_bytes.len() < 16 {
        return Leaves::bytes_in(rows, frame);
    }
    let Ok(name_bytes) = usize::try_from(word(prev_bytes, 8)) else {
        return Leaves::bytes_in(rows, frame);
    };
    const STAMP_BYTES: usize = 40;
    let ends = 16usize.saturating_add(name_bytes);
    let row_at = ends.saturating_add(4usize.saturating_mul(n));
    let row_stride = 4usize.saturating_add(STAMP_BYTES).saturating_add(32);
    if prev_bytes.len() != row_at.saturating_add(row_stride.saturating_mul(n)) {
        return Leaves::bytes_in(rows, frame);
    }
    let mut seen: blaze_own::Vec<bool, &Frame> = blaze_own::Vec::with_capacity_in(n, frame);
    for _ in 0..n {
        seen.push(false);
    }
    let mut dirty: blaze_own::Vec<(usize, crate::sweep::Leaf), &Frame> = blaze_own::Vec::new_in(frame);
    let mut cursor = 0usize;
    for &leaf in rows.rows.iter() {
        let path = rows.path(&leaf);
        let found = if cursor < n && prev_leaves.row(cursor).kind == leaf.kind && prev_leaves.path(cursor) == path {
            let idx = cursor;
            cursor += 1;
            Some(idx)
        } else {
            let (mut lo, mut hi) = (0usize, n);
            let mut hit = None;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let prev_row = prev_leaves.row(mid);
                match (prev_row.kind, prev_leaves.path(mid)).cmp(&(leaf.kind, path)) {
                    core::cmp::Ordering::Less => lo = mid + 1,
                    core::cmp::Ordering::Greater => hi = mid,
                    core::cmp::Ordering::Equal => {
                        hit = Some(mid);
                        cursor = mid + 1;
                        break;
                    }
                }
            }
            hit
        };
        let Some(idx) = found else {
            return Leaves::bytes_in(rows, frame);
        };
        let Some(slot_seen) = seen.get_mut(idx) else {
            return Leaves::bytes_in(rows, frame);
        };
        if *slot_seen {
            return Leaves::bytes_in(rows, frame);
        }
        *slot_seen = true;
        let prev_row = prev_leaves.row(idx);
        if prev_row.flags != leaf.flags || prev_row.stamp != leaf.stamp || prev_row.id != leaf.id {
            dirty.push((idx, leaf));
        }
    }
    // Every previous slot matched once: copy `prev_bytes` once and patch only the `dirty` rows.
    let mut out = blaze_own::Vec::with_capacity_in(prev_bytes.len(), frame);
    out.extend_from_slice(prev_bytes);
    if !dirty.is_empty() {
        let mut stamp_buf: blaze_own::Vec<u8, &Frame> = blaze_own::Vec::with_capacity_in(STAMP_BYTES, frame);
        for (idx, leaf) in dirty {
            let at = row_at + row_stride * idx;
            let Some(row_slice) = out.get_mut(at..at + row_stride) else {
                return Leaves::bytes_in(rows, frame);
            };
            let Some((head, rest)) = row_slice.split_at_mut_checked(4) else {
                return Leaves::bytes_in(rows, frame);
            };
            if let Some(flags_bytes) = head.get_mut(1..4) {
                flags_bytes.copy_from_slice(&[leaf.flags, 0, 0]);
            }
            let Some((stamp_dst, id_dst)) = rest.split_at_mut_checked(STAMP_BYTES) else {
                return Leaves::bytes_in(rows, frame);
            };
            stamp_buf.clear();
            let stamp = leaf.stamp.unwrap_or(crate::sweep::Stamp { len: 0, mtime_ns: 0, ctime_ns: 0, ino: 0, dev: 0 });
            for part in [stamp.len, stamp.mtime_ns, stamp.ctime_ns, stamp.ino, stamp.dev] {
                stamp_buf.extend_from_slice(&part.to_le_bytes());
            }
            stamp_dst.copy_from_slice(stamp_buf.as_slice());
            id_dst.copy_from_slice(&leaf.id.0);
        }
    }
    Ok(out)
}

/// Wire profile for `BER7`/`BEP7` answer serialization in [`save`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EncodeMode {
    /// Self-contained per-page `names_dict` (`PAGE_FLAG_COMPACT == 0`), retained for compatibility
    /// with standalone self-contained `BEP7` callers.
    #[allow(dead_code, reason = "compact BEP7/BER7 is now the global default; standard mode retained for explicit non-compact tests")]
    Standard,
    /// Compact `BER7`/`BEP7` `TaskTable` SoA mode (`PAGE_FLAG_COMPACT`): eliminates per-page
    /// 33-byte `Name` duplication via global chunked `BEXT` `TaskTable` chunks persisted in CAS
    /// and rooted in `base_direct_index` alongside `encoded.root`.
    Compact,
}

/// Default encoding mode for [`save_edit`] / [`save_changes`] commits: compact `BER7`/`BEP7` +
/// global chunked `BEXT` `TaskTable` SoA mode globally.
const DEFAULT_ENCODE_MODE: EncodeMode = EncodeMode::Compact;

#[expect(clippy::too_many_arguments, reason = "the write's inputs, each one handle")]
pub(crate) fn save_edit<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    last: Option<&Stored<'_>>,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
    row_keys: &[Key],
    (last_root, workers): (Option<Key>, core::num::NonZeroU32),
    save_base: SaveBase,
) -> Result<Saved, CliError> {
    save(cx, store, lent, name, toolchain, tools, kept, printed, lines, last, Writer::Phases, rows, journal, alloc, frame, row_keys, (last_root, Rekey::Changed), workers, save_base, LastSaveHint::NONE, DEFAULT_ENCODE_MODE)
}

/// [`save_edit`] encoding in compact `BER7`/`BEP7` + `BEXT` `TaskTable` mode (`encode_compact` /
/// `encode_changes_compact`), persisting dirty `BEXT` chunks to CAS and pinning them under
/// `{name}.answer` (`base_direct_index`).
#[cfg_attr(not(test), allow(dead_code, reason = "compact BEP7/BER7 save entry wired for Phase 2 cutover"))]
#[expect(clippy::too_many_arguments, reason = "the write's inputs, each one handle")]
pub(crate) fn save_edit_compact<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    last: Option<&Stored<'_>>,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
    row_keys: &[Key],
    (last_root, workers): (Option<Key>, core::num::NonZeroU32),
    save_base: SaveBase,
) -> Result<Saved, CliError> {
    save(cx, store, lent, name, toolchain, tools, kept, printed, lines, last, Writer::Phases, rows, journal, alloc, frame, row_keys, (last_root, Rekey::Changed), workers, save_base, LastSaveHint::NONE, EncodeMode::Compact)
}

/// [`save_edit`] keying every page into the reach root: the page edit test's planted control.
#[cfg(test)]
#[expect(clippy::too_many_arguments, reason = "the write's inputs, each one handle")]
pub(crate) fn save_edit_rekeying_all<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    last: Option<&Stored<'_>>,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
    last_root: Option<Key>,
) -> Result<Saved, CliError> {
    save(cx, store, lent, name, toolchain, tools, kept, printed, lines, last, Writer::Phases, rows, journal, alloc, frame, &[], (last_root, Rekey::All), core::num::NonZeroU32::MIN, SaveBase::Keep, LastSaveHint::NONE, DEFAULT_ENCODE_MODE)
}

/// The `Ready` driver's commit of an edit (D187, engine_ready_check.rs): `kept`'s changed rows
/// merged into only the pages they sit on over `last` (pages.rs `encode_changes`), the lines,
/// then the sealed pointer last, in one store commit. No producer header shard is read or
/// written: the pointer names the index [`Headers::Absent`] (since this request, or since the
/// commit that first left it so), and every later header lookup reads the row's page.
#[expect(clippy::too_many_arguments, reason = "the write's inputs, each one handle")]
pub(crate) fn save_changes<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    last: &Stored<'_>,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
    row_keys: &[Key],
    (last_root, workers): (Option<Key>, core::num::NonZeroU32),
    save_base: SaveBase,
    hint: LastSaveHint<'_>,
) -> Result<Saved, CliError> {
    save(cx, store, lent, name, toolchain, tools, kept, printed, lines, Some(last), Writer::Ready, rows, journal, alloc, frame, row_keys, (last_root, Rekey::Changed), workers, save_base, hint, DEFAULT_ENCODE_MODE)
}

/// [`save_changes`] encoding in compact `BER7`/`BEP7` + `BEXT` `TaskTable` mode
/// (`encode_changes_compact`).
#[cfg_attr(not(test), allow(dead_code, reason = "compact BEP7/BER7 incremental save entry wired for Phase 2 cutover"))]
#[expect(clippy::too_many_arguments, reason = "the write's inputs, each one handle")]
pub(crate) fn save_changes_compact<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    last: &Stored<'_>,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
    row_keys: &[Key],
    (last_root, workers): (Option<Key>, core::num::NonZeroU32),
    save_base: SaveBase,
    hint: LastSaveHint<'_>,
) -> Result<Saved, CliError> {
    save(cx, store, lent, name, toolchain, tools, kept, printed, lines, Some(last), Writer::Ready, rows, journal, alloc, frame, row_keys, (last_root, Rekey::Changed), workers, save_base, hint, EncodeMode::Compact)
}

const SAVE_TASK_FRAME: usize = 64 << 10;
/// Reusable per-worker bump frame reserved for `BEP6` page dictionary & merge scratch.
/// Virtual reservation only; pages are committed lazily and trimmed back to [`PAGE_SCRATCH_KEEP`].
const PAGE_SCRATCH_FRAME: usize = 4 << 30;
/// Retained warm capacity for per-worker page encoding scratch frames after trimming (one 2 MiB
/// `blaze_mem` chunk so normal pages stay warm without triggering `madvise`/`mprotect`).
const PAGE_SCRATCH_KEEP: usize = 2 << 20;
/// High-water trim threshold for per-worker page encoding scratch frames (avoids per-page VM map
/// lock thrashing on 2–8 MiB pages while still bounding peak scratch per worker, Rule 18).
const PAGE_SCRATCH_TRIM: usize = 8 << 20;
/// Minimum changed/non-empty answer pages to fan out across workers (0..=3 run inline with zero
/// thread-spawn overhead on 1-line incremental edits).
const PAGE_PAR_MIN: usize = 4;
/// Minimum dirty producer header shards to fan out across workers (0..=1 run inline with zero
/// thread-spawn overhead on 1-line incremental edits).
const HEADER_PAR_MIN: usize = 2;

/// Recursive binary-tree work splitter (`bstd::par::cut` pattern): spawns left halves onto the
/// pool while recursing on right halves directly into disjoint `&mut [Option<R>]` slices.
///
/// Why binary-tree splitting instead of spawning `worker_count` long-lived `loop { fetch_add }`
/// tasks from `Here::Outside`: `bstd::task::idle::Idle::wake_one_bitmap` wakes at most one
/// searcher per outside spawn burst, and a worker woken via `Woke::Itself` (`searching == false`)
/// never calls `notify()` — so monolithic drain loops can starve 16 of 18 cores (observed on cold
/// ripgrep: main + 1 worker ran 1,073 + 975 = 2,048 pages). Binary splitting wakes all workers in
/// `O(log W)` hops as each worker spawns its own subtrees, balances skewed page/shard sizes via
/// bounded leaf chunks, and writes results directly into exact output indices (Rule 25).
/// Shared immutable dispatch parameters for bounded-depth binary-tree parallel job splitting.
struct SplitCtx<'a, 's, I, L> {
    cx: &'a Cx,
    scope: &'a bstd::task::Scope<'s>,
    workers: core::num::NonZeroU32,
    span: &'static str,
    grain: usize,
    init: &'a I,
    leaf: &'a L,
}

type SplitStep<J, R, S, E, I, L> = for<'a, 'b, 's, 'j, 'o, 'st> fn(
    &'a SplitCtx<'b, 's, I, L>,
    &'j [J],
    &'o mut [Option<R>],
    &'st mut S,
) -> Result<(), E>;

fn split_one_level<J, R, S, E, I, L>(
    ctx: &SplitCtx<'_, '_, I, L>,
    jobs: &[J],
    out: &mut [Option<R>],
    state: &mut S,
    next: SplitStep<J, R, S, E, I, L>,
) -> Result<(), E>
where
    J: Sync,
    R: Send,
    E: From<bstd::task::TaskError> + Send,
    I: Fn() -> S + Sync,
    L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync,
{
    if jobs.len() <= ctx.grain {
        return (ctx.leaf)(jobs, out, state);
    }
    let cx = ctx.cx;
    let scope = ctx.scope;
    let workers = ctx.workers;
    let span = ctx.span;
    let grain = ctx.grain;
    let init = ctx.init;
    let leaf = ctx.leaf;
    let mid = jobs.len() / 2;
    let (jobs_l, jobs_r) = jobs.split_at(mid);
    let (out_l, out_r) = out.split_at_mut(mid);
    let task = scope.may_overlap(
        span,
        SAVE_TASK_FRAME,
        move |wcx: &Cx| -> Result<Result<(), E>, core::convert::Infallible> {
            let inner = wcx.scope();
            inner.narrow_workers(workers, bstd::task::Class::Foreground);
            let sub_ctx = SplitCtx { cx: wcx, scope: &inner, workers, span, grain, init, leaf };
            let mut sub_state = init();
            let res = next(&sub_ctx, jobs_l, out_l, &mut sub_state);
            drop(sub_state);
            let join_res = inner.join(wcx).map_err(E::from);
            Ok(match (res, join_res) {
                (Err(error), _) => Err(error),
                (Ok(()), Err(error)) => Err(error),
                (Ok(()), Ok(())) => Ok(()),
            })
        },
    );
    let right_res = next(ctx, jobs_r, out_r, state);
    let left_res = match task.join(cx) {
        Ok(res) => res,
        Err(error) => Err(E::from(error)),
    };
    left_res?;
    right_res
}

fn split_d0<J, R, S, E, I, L>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E>
where
    J: Sync,
    R: Send,
    E: From<bstd::task::TaskError> + Send,
    I: Fn() -> S + Sync,
    L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync,
{
    (ctx.leaf)(jobs, out, state)
}

fn split_d1<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d0) }
fn split_d2<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d1) }
fn split_d3<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d2) }
fn split_d4<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d3) }
fn split_d5<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d4) }
fn split_d6<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d5) }
fn split_d7<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d6) }
fn split_d8<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d7) }
fn split_d9<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d8) }
fn split_d10<J: Sync, R: Send, S, E: From<bstd::task::TaskError> + Send, I: Fn() -> S + Sync, L: Fn(&[J], &mut [Option<R>], &mut S) -> Result<(), E> + Sync>(ctx: &SplitCtx<'_, '_, I, L>, jobs: &[J], out: &mut [Option<R>], state: &mut S) -> Result<(), E> { split_one_level(ctx, jobs, out, state, split_d9) }

#[expect(clippy::too_many_arguments, reason = "bounded-depth parallel job splitter: each argument one scheduling/slice handle")]
fn split_jobs<J, R, F>(
    cx: &Cx,
    scope: &bstd::task::Scope<'_>,
    workers: core::num::NonZeroU32,
    span: &'static str,
    jobs: &[J],
    out: &mut [Option<R>],
    grain: usize,
    run: &F,
) -> Result<(), bstd::task::TaskError>
where
    J: Sync,
    R: Send,
    F: Fn(&J) -> R + Sync,
{
    let init = || ();
    let leaf = |jobs: &[J], out: &mut [Option<R>], (): &mut ()| -> Result<(), bstd::task::TaskError> {
        for (job, slot) in jobs.iter().zip(out.iter_mut()) {
            *slot = Some(run(job));
        }
        Ok(())
    };
    let ctx = SplitCtx { cx, scope, workers, span, grain, init: &init, leaf: &leaf };
    split_d10(&ctx, jobs, out, &mut ())
}

/// Runs independent encoding jobs in parallel when `jobs.len() >= min_par` and more than one
/// worker is active, returning results in exact `jobs` index order (Rule 25). Below `min_par` or
/// on 1 worker, runs inline with zero thread-spawn or atomic overhead.
fn run_jobs_par<'a, J, R, F>(
    cx: &Cx,
    workers: core::num::NonZeroU32,
    min_par: usize,
    span: &'static str,
    jobs: &[J],
    alloc: SharedAlloc<'a>,
    run: F,
) -> Result<blaze_own::Vec<R, SharedAlloc<'a>>, CliError>
where
    J: Sync,
    R: Send,
    F: Fn(&J) -> R + Sync,
{
    let mut out = blaze_own::Vec::with_capacity_in(jobs.len(), alloc);
    let active_workers = workers.get().min(cx.workers());
    if jobs.len() < min_par || active_workers <= 1 {
        for job in jobs {
            out.push(run(job));
        }
        return Ok(out);
    }
    let n = jobs.len();
    let worker_count = usize::try_from(active_workers).unwrap_or(1).min(n);
    let grain = (n / worker_count.saturating_mul(8)).max(1);
    let mut slots: blaze_own::Vec<Option<R>, SharedAlloc<'a>> = blaze_own::Vec::with_capacity_in(n, alloc);
    for _ in 0..n {
        slots.push(None);
    }
    let scope = cx.scope();
    scope.narrow_workers(workers, bstd::task::Class::Foreground);
    let split_res = split_jobs(cx, &scope, workers, span, jobs, slots.as_mut_slice(), grain, &run);
    let join_res = scope.join(cx);
    split_res.map_err(CliError::Pool)?;
    join_res.map_err(CliError::Pool)?;
    for slot in slots {
        if let Some(item) = slot {
            out.push(item);
        }
    }
    Ok(out)
}

/// Maximum changed causes in an incremental `save()` that reuse `request_alloc` directly instead
/// of creating and dropping a fresh 64 GiB `PHASE_RESERVE` `blaze_mem::Root`.
const SAVE_SCOPED_ARENA_CAUSES: usize = 256;
/// Maximum changed tasks on a `Writer::Phases` incremental commit that transitions `Headers::Current`
/// to `Headers::Absent` (page-only commit, matching `Writer::Ready`) instead of reading and
/// rewriting producer header shards (must also be strictly under `1 / SMALL_PHASES_HEADER_ABSENT_DIV`
/// of total tasks/pages so full rebuilds still keep shards).
const SMALL_PHASES_HEADER_ABSENT_MAX_TASKS: usize = 2048;
/// Inverse ratio (`< 5%`) for small `Writer::Phases` edits skipping header-shard rewrites.
const SMALL_PHASES_HEADER_ABSENT_DIV: usize = 20;

enum FramedJobError {
    Pool(bstd::task::TaskError),
    Mem(blaze_mem::MemError),
}

impl From<bstd::task::TaskError> for FramedJobError {
    fn from(error: bstd::task::TaskError) -> Self {
        FramedJobError::Pool(error)
    }
}

impl From<FramedJobError> for CliError {
    fn from(error: FramedJobError) -> Self {
        match error {
            FramedJobError::Pool(error) => CliError::Pool(error),
            FramedJobError::Mem(error) => crate::engine_phase_mem::PhaseMemError::Request { error }.into(),
        }
    }
}

/// Framed twin of [`split_jobs`]: lazily initializes one reusable [`Frame`] per subtree thread
/// (backed by the thread-local shelf in `blaze-mem`, zero syscalls once warm) and resets/trims it
/// between leaf jobs.
#[expect(clippy::too_many_arguments, reason = "bounded-depth framed job splitter: each argument one scheduling/memory handle")]
fn split_jobs_framed<J, R, F>(
    cx: &Cx,
    scope: &bstd::task::Scope<'_>,
    workers: core::num::NonZeroU32,
    span: &'static str,
    jobs: &[J],
    out: &mut [Option<R>],
    grain: usize,
    scratch: &mut Option<Frame>,
    run: &F,
) -> Result<(), FramedJobError>
where
    J: Sync,
    R: Send,
    F: Fn(&J, &Frame) -> R + Sync,
{
    let init = || -> Option<Frame> { None };
    let leaf = |jobs: &[J], out: &mut [Option<R>], scratch: &mut Option<Frame>| -> Result<(), FramedJobError> {
        let frame = match scratch {
            Some(frame) => frame,
            None => {
                let created = Frame::with_reserve(PAGE_SCRATCH_FRAME, blaze_mem::Tag::Query)
                    .map_err(FramedJobError::Mem)?;
                scratch.insert(created)
            }
        };
        for (job, slot) in jobs.iter().zip(out.iter_mut()) {
            frame.reset();
            if frame.committed() > PAGE_SCRATCH_TRIM {
                frame.trim(PAGE_SCRATCH_KEEP);
            }
            *slot = Some(run(job, frame));
        }
        Ok(())
    };
    let ctx = SplitCtx { cx, scope, workers, span, grain, init: &init, leaf: &leaf };
    split_d10(&ctx, jobs, out, scratch)
}

/// [`run_jobs_par`] giving each worker subtree its own reusable bump [`Frame`] (reset between jobs
/// and trimmed above [`PAGE_SCRATCH_TRIM`]) so `BEP6` page dictionary & merge scratch never
/// contends on `save_mem` or allocates on `Global`.
///
/// When `reuse_frame` is `Some` and the jobs run inline (`jobs.len() < min_par || active_workers
/// <= 1`), uses the caller's frame directly so small 1-line incremental edits skip reserving a
/// separate scratch frame.
#[expect(clippy::too_many_arguments, reason = "parallel framed job runner: each argument one scheduling/memory handle")]
fn run_jobs_par_framed<'a, J, R, F>(
    cx: &Cx,
    workers: core::num::NonZeroU32,
    min_par: usize,
    span: &'static str,
    jobs: &[J],
    alloc: SharedAlloc<'a>,
    reuse_frame: Option<&Frame>,
    run: F,
) -> Result<blaze_own::Vec<R, SharedAlloc<'a>>, CliError>
where
    J: Sync,
    R: Send,
    F: Fn(&J, &Frame) -> R + Sync,
{
    let mut out = blaze_own::Vec::with_capacity_in(jobs.len(), alloc);
    if jobs.is_empty() {
        return Ok(out);
    }
    let active_workers = workers.get().min(cx.workers());
    if jobs.len() < min_par || active_workers <= 1 {
        if let Some(scratch) = reuse_frame {
            for job in jobs {
                out.push(run(job, scratch));
            }
            return Ok(out);
        }
        let mut scratch = Frame::with_reserve(PAGE_SCRATCH_FRAME, blaze_mem::Tag::Query)
            .map_err(|error| crate::engine_phase_mem::PhaseMemError::Request { error })?;
        for job in jobs {
            scratch.reset();
            if scratch.committed() > PAGE_SCRATCH_TRIM {
                scratch.trim(PAGE_SCRATCH_KEEP);
            }
            out.push(run(job, &scratch));
        }
        return Ok(out);
    }
    let n = jobs.len();
    let worker_count = usize::try_from(active_workers).unwrap_or(1).min(n);
    // Keep leaf chunks small (1..=16 pages) so skewed heavy pages (up to ~3.3 MB) cannot form tail
    // stragglers while bounding recursive task count on 65k-page monorepos.
    let grain = (n / worker_count.saturating_mul(16)).clamp(1, 16);
    let mut slots: blaze_own::Vec<Option<R>, SharedAlloc<'a>> = blaze_own::Vec::with_capacity_in(n, alloc);
    for _ in 0..n {
        slots.push(None);
    }
    let scope = cx.scope();
    scope.narrow_workers(workers, bstd::task::Class::Foreground);
    let mut main_scratch: Option<Frame> = None;
    let split_res = split_jobs_framed(cx, &scope, workers, span, jobs, slots.as_mut_slice(), grain, &mut main_scratch, &run);
    drop(main_scratch);
    let join_res = scope.join(cx);
    split_res.map_err(CliError::from)?;
    join_res.map_err(CliError::Pool)?;
    for slot in slots {
        if let Some(item) = slot {
            out.push(item);
        }
    }
    Ok(out)
}

/// Writes one local-namespace record on the answer-save path through
/// [`crate::store::PlainPlace::put_local_batch_with_crc_par`], honoring
/// [`crate::store::plain_place::ANSWER_BATCH_COMMIT_BYTES`] (128 MiB) so `lines`, `pointer`, and
/// `bases` do not trigger a premature 32 MiB mid-save commit right after the answer page batch;
/// any `TwoValues` conflict delegates to `store.put_local` for the full `Clash` diagnostic.
fn put_local_answer_one<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    key: Key,
    bytes: &[u8],
    batch_par: &crate::store::CxPar<'_>,
) -> Result<(), CliError> {
    let drive_tag = blaze_keyed::kind::ReservedTag::Drive.tag();
    let crc = blaze_cas::plain::record_crc(&key.0, drive_tag, bytes);
    let item = [(blaze_cas::Key(key.0), drive_tag, bytes, crc)];
    match crate::store::PlainPlace::put_local_batch_with_crc_par(lent, &item, batch_par) {
        Ok(_) => Ok(()),
        Err((_, crate::store::PlaceError::Lent(blaze_cas::plain::LentError::TwoValues { .. }))) => {
            store.put_local(cx, key, bytes)
        }
        Err((_, error)) => Err(error.into()),
    }
}


/// Inserts a task's `(cell, reader, bloom)` into `answer` ONLY when it differs from the
/// standing `stored` answer (or on a cold/whole build when `bloom != ModBloom::ALL`), so
/// unchanged `READERS` pages and wildcard `ModBloom::ALL` entries never dirty, re-encode, or
/// rewrite clean answer pages on incremental commits. Returns `Ok(true)` if an entry was inserted.
pub(crate) fn insert_changed_reader_bloom(
    answer: &mut blaze_engine::Answer<'_>,
    stored: Option<&Stored<'_>>,
    cell: blaze_engine::CellId,
    reader: Name,
    bloom: blaze_engine::ModBloom,
) -> Result<bool, PagesError> {
    let want = (bloom != blaze_engine::ModBloom::ALL).then_some(bloom);
    if (answer.work().is_some() || answer.stored().is_some())
        && let Some(last) = stored
    {
        let prev = last.reader_bloom(cell, reader)?;
        if prev == want && !answer.reader_blooms.contains_key(&(cell, reader)) {
            return Ok(false);
        }
        answer.insert_reader_bloom(cell, reader, bloom);
        return Ok(true);
    }
    if want.is_none() && !answer.reader_blooms.contains_key(&(cell, reader)) {
        return Ok(false);
    }
    answer.insert_reader_bloom(cell, reader, bloom);
    Ok(true)
}

#[inline(never)]
#[expect(clippy::too_many_arguments, reason = "the write's inputs, each one handle")]
fn save<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    last: Option<&Stored<'_>>,
    writer: Writer,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    request_alloc: SharedAlloc<'_>,
    frame: &Frame,
    row_keys: &[Key],
    (_last_root, _rekey): (Option<Key>, Rekey),
    workers: core::num::NonZeroU32,
    save_base: SaveBase,
    hint: LastSaveHint<'_>,
    mode: EncodeMode,
) -> Result<Saved, CliError> {
    // Incremental edits (`last.is_some()` with few changed causes) reuse `request_alloc` and the
    // caller's scratch frame directly, avoiding the cost of reserving and unmapping a brand-new
    // 64 GiB `PHASE_RESERVE` `blaze_mem::Root` + 1 GiB `PAGE_SCRATCH_FRAME` on every edit.
    // Cold or large rebuilds keep a scoped `blaze_mem::Root` so 100% of their serialization
    // buffers return to the OS before `after_answer` commit.
    let small_edit = last.is_some() && kept.causes.len() <= SAVE_SCOPED_ARENA_CAUSES;
    let save_mem = if small_edit {
        None
    } else {
        Some(
            blaze_mem::Root::new(blaze_mem::RootOpts {
                reserve: crate::engine_phase_mem::PHASE_RESERVE,
                tag: blaze_mem::Tag::Query,
                live_at_drop: blaze_mem::LiveAtDrop::Refused,
            })
            .map_err(|error| crate::engine_phase_mem::PhaseMemError::Request { error })?,
        )
    };
    let alloc = match save_mem.as_ref() {
        Some(mem) => mem.shared(),
        None => request_alloc,
    };
    let _inline_scratch = small_edit.then_some(frame);
    let result = (|| -> Result<Saved, CliError> {
    let drive_tag = blaze_keyed::kind::ReservedTag::Drive.tag();
    let drive_crc = |key: &[u8; 32], bytes: &[u8]| blaze_cas::plain::record_crc(&ContentId(*key), drive_tag, bytes);
    let encode_cx = cx.span("answer: encode");
    let is_delta = kept.answer.work().is_some();
    // D5 S4: the root record only is written in the page form (naming no pages); the
    // rows (BAS1) form dual-written below carries every row/cell/reader, and every
    // reader of the stored answer is BAS1-capable (S3) with the page/header forms as
    // fallbacks for pre-switch stores. A delta kept is materialized whole over the
    // last answer (its places merged under the delta's) so the root's directory is
    // the whole answer's, as a whole encode made it.
    let (mut encoded, page_crcs) = {
        let mut whole_storage: Option<Kept<'_>> = None;
        let root_kept = match (is_delta, last) {
            (true, Some(stored)) => {
                let mut whole = Kept::new_in(alloc);
                whole.answer = stored.answer();
                whole.answer.serial = kept.answer.serial;
                // Apply the delta's writes over the materialized base (rows, owed
                // sets, findings), and rebuild by_file from the standing rows, as
                // the toolchain base merge does: the root's directory is the whole
                // answer's, this request's rows included.
                if let Some(work) = kept.answer.work() {
                    for (&name, slot) in work.rows.iter() {
                        match slot {
                            Some(row) => {
                                whole.answer.rows.insert(name, copy_row(row, alloc));
                            }
                            None => {
                                whole.answer.rows.remove(&name);
                            }
                        }
                    }
                    whole.answer.owed_tasks = work.owed_tasks.clone_in(alloc);
                    whole.answer.owed_cells = work.owed_cells.clone_in(alloc);
                    for (&name, &with) in work.findings.iter() {
                        if with {
                            whole.answer.with_findings.insert(name);
                        } else {
                            whole.answer.with_findings.remove(&name);
                        }
                    }
                    whole.answer.by_file = blaze_engine::Answer::new_in(alloc).by_file;
                    for (&name, row) in whole.answer.rows.iter() {
                        if !row.inline {
                            whole.answer.by_file.entry(row.file).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(name);
                        }
                    }
                    for names in whole.answer.by_file.values_mut() {
                        names.sort_unstable();
                        names.dedup();
                    }
                }
                whole.places.extend(stored.root.places.iter().map(|(&file, &place)| (file, place)));
                whole.places.extend(kept.places.iter().map(|(&file, &place)| (file, place)));
                whole_storage = Some(whole);
                whole_storage.as_ref().expect("whole kept just stored")
            }
            (true, None) => {
                return Err(page_error(PagesError::Base { serial: kept.answer.serial }));
            }
            (false, _) => kept,
        };
        (pages::encode_root_only(root_kept, alloc), blaze_own::Vec::new_in(alloc))
    };
    drop(encode_cx);
    // The encoder's puts are task pages first (`..task_puts`), then radix/directory sub-records,
    // then the top root last (durable order: children before parent).
    let task_puts = usize::try_from(encoded.task_puts).unwrap_or(0);
    let mut saved = Saved {
        bytes: encoded.bytes,
        new_pages: encoded.task_puts,
        root: encoded.root,
        pages_digest: None,
        changed: (encoded.changed_entries, encoded.changed_pages),
        ..Saved::default()
    };
    // Drain `encoded.puts` in bounded chunks through `PlainPlace::put_local_batch_with_crc_par`
    // reusing worker-computed page CRCs (`page_crcs`) — and computing any missing CRCs (e.g.
    // warm `encode_changes_radix` pages) in parallel across workers — returning encoded page
    // buffers to `save_mem` as each chunk finishes while skipping redundant mid-loop flushes.
    // Any `TwoValues` error delegates to `store.put_local` for the full `Clash` diagnostic.
    let put_cx = cx.span("answer: put_pages");
    let puts = core::mem::replace(&mut encoded.puts, blaze_own::Vec::new_in(alloc));
    let put_par = crate::store::CxPar::new(&put_cx);
    let mut at = 0usize;
    let mut drain_iter = puts.into_iter();
    let mut chunk_buf: blaze_own::Vec<(Key, blaze_own::Vec<u8, SharedAlloc<'_>>), SharedAlloc<'_>> =
        blaze_own::Vec::with_capacity_in(PUT_LOCAL_BATCH, alloc);
    loop {
        chunk_buf.clear();
        for _ in 0..PUT_LOCAL_BATCH {
            let Some(item) = drain_iter.next() else { break };
            chunk_buf.push(item);
        }
        if chunk_buf.is_empty() {
            break;
        }
        let known = page_crcs.len().saturating_sub(at).min(chunk_buf.len());
        let tail_crcs = if chunk_buf.len().saturating_sub(known) >= PAGE_PAR_MIN {
            Some(run_jobs_par(
                &put_cx,
                workers,
                PAGE_PAR_MIN,
                "answer page crc",
                &chunk_buf[known..],
                alloc,
                |(key, bytes)| blaze_cas::plain::record_crc(&key.0, drive_tag, bytes.as_slice()),
            )?)
        } else {
            None
        };
        let mut batch: blaze_own::Vec<(blaze_cas::Key, blaze_cas::plain::Tag, &[u8], u32), SharedAlloc<'_>> =
            blaze_own::Vec::with_capacity_in(chunk_buf.len(), alloc);
        for (i, (key, bytes)) in chunk_buf.iter().enumerate() {
            let crc = if i < known {
                page_crcs
                    .get(at + i)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| blaze_cas::plain::record_crc(&key.0, drive_tag, bytes.as_slice()))
            } else if let Some(crc) = tail_crcs.as_ref().and_then(|crcs| crcs.get(i - known).copied()) {
                crc
            } else {
                blaze_cas::plain::record_crc(&key.0, drive_tag, bytes.as_slice())
            };
            batch.push((blaze_cas::Key(key.0), drive_tag, bytes.as_slice(), crc));
            if at + i < task_puts {
                let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                saved.new_page_bytes += len;
                saved.largest_new_page = saved.largest_new_page.max(len);
            }
        }
        at += chunk_buf.len();
        match crate::store::PlainPlace::put_local_batch_with_crc_par(lent, batch.as_slice(), &put_par) {
            Ok(written) => {
                saved.puts += u32::try_from(written).unwrap_or(u32::MAX);
            }
            Err((fail_idx, crate::store::PlaceError::Lent(blaze_cas::plain::LentError::TwoValues { .. }))) => {
                if let Some((key, bytes)) = chunk_buf.get(fail_idx) {
                    store.put_local(&put_cx, *key, bytes.as_slice())?;
                }
            }
            Err((_, error)) => return Err(error.into()),
        }
    }
    drop(chunk_buf);
    drop(page_crcs);
    drop(put_par);
    drop(put_cx);
    #[cfg(test)]
    {
        saved.pages_digest = Some(test_pages_digest(lent, &encoded, alloc, frame)?);
    }
    // D5 S4b: no header shards are written. The pointer names the index absent
    // since this serial (the Ready writer's outcome), and every header/planner
    // read answers from the rows form when attached (Stored header/planner_row),
    // falling back to the prior shards only for pre-switch stores whose pointer
    // still names them Current.
    let headers = Headers::Absent { since: kept.answer.serial };
    saved.new_headers = 0;
    let reach_cx = cx.span("answer: reach");
    let reach_par = crate::store::CxPar::new(&reach_cx);
    // The printed lines, under the key of their bytes: equal lines are one record.
    // Empty bytes signal that `ViewSlot::render` already proved `lines.0` is held in the store
    // and skipped re-encoding it; `direct` below still pins `lines.0` under `{name}.answer`.
    if !lines.1.is_empty() {
        put_local_answer_one(&reach_cx, store, lent, lines.0, lines.1, &reach_par)?;
        saved.puts += 1;
    }
    // D5 S5: the rows form is written before the pointer, so the pointer can
    // name its root key (BAS1_AT); a dual-write failure fails the save before
    // the pointer flips.
    let bas1_key = dual_write_rows(cx, store, lent, name, toolchain, tools, kept, printed, lines, frame, alloc)?;
    let leaves = encode_leaves_fast(rows, hint.leaves, frame)?;
    let mut pointer: blaze_own::Vec<u8, &Frame> = blaze_own::Vec::with_capacity_in(POINTER_BYTES, frame);
    pointer.extend_from_slice(POINTER_MAGIC);
    pointer.extend_from_slice(&encoded.root.0.0);
    pointer.extend_from_slice(&lines.0.0.0);
    let facts = Facts { files: encoded.files, printed, findings: encoded.findings, owed: encoded.owed };
    pointer.extend_from_slice(&facts.files.to_le_bytes());
    pointer.push(facts.printed.byte());
    pointer.extend_from_slice(&facts.findings.to_le_bytes());
    pointer.extend_from_slice(&facts.owed.to_le_bytes());
    pointer.extend_from_slice(&tools_digest(tools).0);
    match &headers {
        Headers::Current(keys) => {
            pointer.push(HEADERS_CURRENT);
            pointer.extend_from_slice(&0u64.to_le_bytes());
            for key in &keys.keys {
                pointer.extend_from_slice(&key.0.0);
            }
        }
        Headers::Absent { since } => {
            pointer.push(HEADERS_ABSENT);
            pointer.extend_from_slice(&since.0.to_le_bytes());
            // No shard key: the zero key in each of the index's slots.
            pointer.extend_from_slice(&[0u8; 32 * HeaderPages::COUNT]);
        }
    }
    pointer.extend_from_slice(&bas1_key.0.0);
    journal.encode(&mut pointer);
    let sealed = seal::seal(&pointer, &leaves, frame)?;
    let key = Key(ContentId::of(POINTER_DOMAIN, &sealed));
    put_local_answer_one(&reach_cx, store, lent, key, &sealed, &reach_par)?;
    saved.puts += 1;
    saved.pointer_key = key;
    saved.lines_key = lines.0;
    saved.facts = facts;
    // A page and the payloads of *every* row on it share one immutable reach index.
    // StoreSink also includes each names payload's expansion index and its children.
    // The store follows exactly one index level from an indexed root.
    // D5 S5d: no reach roots are published (root-only roots name no pages;
    // the rows form's segments carry their own beside indexes via the sink).
    saved.pages = encoded.live_pages;
    saved.rekeyed = Rekeyed { pages: 0, whole: None };
    let mut base_direct = blaze_own::Vec::with_capacity_in(2 + encoded.tree_keys().len() + HeaderPages::COUNT, alloc);
    base_direct.push(blaze_cas::Key(key.0));
    base_direct.push(blaze_cas::Key(encoded.root.0));
    base_direct.extend(encoded.tree_keys().iter().map(|k| blaze_cas::Key(k.0)));
    base_direct.push(blaze_cas::Key(lines.0.0));
    if let Some(keys) = headers.current() {
        base_direct.extend(keys.keys.iter().filter(|k| **k != Key::default()).map(|k| blaze_cas::Key(k.0)));
    }
    // Pure function of `key` (every entry is embedded in or content-addressed by the sealed
    // pointer): pinned under `BASES_KEPT_ROOT` and reused by cross-worktree `adopt_certified`.
    let base_direct_index = lent.index_beside(blaze_cas::Key(key.0), &base_direct).map_err(crate::store::PlaceError::from)?;
    // Two roots, one commit: the pages' reach roots (one `{name}.reach` up to 512 pages, or
    // 512-page shards `{name}.reach.00`..`{name}.reach.7f` above that, where unchanged shards
    // renew in O(1)), and the answer's own index(es), which name this answer's root key: the next
    // commit's proof that the reach roots are this answer's ([`prove_last_reach`]).
    //
    // `base_direct_index` already holds `[pointer, encoded.root, tree_keys..., lines, headers...]`.
    // Keeping `row_keys` in separate `beside` index(es) lets `Writer::Ready` carry forward standing
    // `kept_beside` indexes in O(1) without re-collecting/re-sorting all 6,436+ standing keys on
    // every 1-line edit, while empty `row_keys` reuses `base_direct_index` alone (32 bytes).
    let answer_name = bstd::mem::format_in!(frame, "{name}.{ANSWER_ROOT}");
    let mut answer_indexes: blaze_own::Vec<blaze_cas::Key, SharedAlloc<'_>> =
        blaze_own::Vec::with_capacity_in(BESIDE_DELTA_CAP + 2, alloc);
    answer_indexes.push(base_direct_index);
    if writer == Writer::Ready
        && let Some(prev_ptr) = hint.pointer
        && let Some(prev_answer) = held_root_bytes(lent, answer_name.as_str())?
    {
        let old_base = blaze_cas::plain::beside_key(blaze_cas::Key(prev_ptr.0));
        let prev_count = prev_answer.len() / 32;
        for i in 0..prev_count {
            let k = cas_key_at(prev_answer, i);
            if k != old_base && k != base_direct_index {
                answer_indexes.push(k);
            }
        }
    }
    if !row_keys.is_empty() {
        let mut beside_keys: blaze_own::Vec<blaze_cas::Key, SharedAlloc<'_>> =
            blaze_own::Vec::with_capacity_in(row_keys.len(), alloc);
        beside_keys.extend(row_keys.iter().map(|k| blaze_cas::Key(k.0)));
        if answer_indexes.len() > BESIDE_DELTA_CAP {
            // Consolidate carried delta beside indexes with `row_keys` once past the cap (Rule 18).
            let mut merged: blaze_own::Vec<blaze_cas::Key, SharedAlloc<'_>> =
                blaze_own::Vec::with_capacity_in(beside_keys.len(), alloc);
            for &idx_key in answer_indexes.iter().skip(1) {
                if let Some(held) = lent.get(&idx_key).map_err(crate::store::PlaceError::from)?
                    && blaze_keyed::kind::ReservedTag::Index.is(held.tag)
                    && held.bytes.len() % 32 == 0
                {
                    let count = held.bytes.len() / 32;
                    merged.reserve(count);
                    for i in 0..count {
                        merged.push(cas_key_at(held.bytes, i));
                    }
                }
            }
            merged.extend_from_slice(&beside_keys);
            merged.sort_unstable();
            merged.dedup();
            let consolidated = lent.index(&merged).map_err(crate::store::PlaceError::from)?;
            answer_indexes.truncate(1);
            answer_indexes.push(consolidated);
        } else {
            let delta = lent.index(&beside_keys).map_err(crate::store::PlaceError::from)?;
            if !answer_indexes.contains(&delta) {
                answer_indexes.push(delta);
            }
        }
    }
    lent.root_through(answer_name.as_str(), &answer_indexes, blaze_cas::plain::ROOT_LIFE_NS).map_err(crate::store::PlaceError::from)?;
    // This root accumulates indexes across commands. Unchanged pages' toolchain
    // payloads were admitted with the page and this renewal extends their lifetime.
    // (Toolchain keeping rides the rows sink's keep_toolchain on scopes, in
    // dual_write above; no page-derived toolchain records remain to collect.)
    drop(reach_par);
    drop(reach_cx);
    // Refresh the toolchain-only fallback base (`tool-base.<PINNED>.<TRIPLE>.<tools>`) whenever
    // this build holds non-failed closed toolchain rows, so any fresh project or git worktree
    // automatically reuses pre-warmed `core`/`alloc`/`std`/`bstd`.
    let tc_cx = cx.span("answer: toolchain_base");
    keep_toolchain_base(&tc_cx, store, lent, toolchain, tools, kept, workers, alloc, frame)?;
    drop(tc_cx);
    store.pin(name, &[key])?;
    // Reset `<name>.journal` to `[key]` (reusing the exact same 32-byte root record as `name`)
    // so subsequent runs do not probe older segments for a stale checkpoint of an earlier answer.
    store.pin(crate::journal_checkpoint::name(name, frame).as_str(), &[key])?;
    // (The rows form was dual-written before the pointer above, so the pointer
    // names its root key: D5 S5, load_answer reads it from there.)
    // This answer as its workspace's newest base: a checkout of it with none of its own starts
    // from it ([`BASES_ROOT`]). Scoped checks skip this so a partial answer never replaces a
    // workspace base. The control keeps the one home-wide pointer instead.
    let base_aux = match save_base {
        SaveBase::Skip => {
            saved.base = BaseKept::NotAsked;
            return Ok(saved);
        }
        SaveBase::Keep => BaseAux::default(),
        SaveBase::KeepWith(aux) => aux,
    };
    #[cfg(test)]
    if base_plant() == BasePlant::OnePointer {
        store.pin(LATEST_ROOT, &[key])?;
        return Ok(saved);
    }
    let base_cx = cx.span("answer: keep_base");
    saved.base = keep_base(
        &base_cx,
        store,
        lent,
        name,
        rows,
        key,
        base_direct_index,
        base_aux,
        alloc,
        frame,
    )?;
    drop(base_cx);
    Ok(saved)
    })();
    drop(save_mem);
    result
}

/// D5 S1: write this save's answer in the rows (BAS1) form beside the page form, under
/// the names derived from the page form's name (`engine_answer_rows::root_names_at`).
/// Whole answers re-base from empty (`put_whole`); delta answers commit over the last
/// rows answer when one is pinned and readable, and skip until the next whole save
/// re-bases when none is (the page form stays live throughout; S2 switches the read).
/// The last rows answer is loaded inline (`load_root`/`load_rows`): like
/// `put_local_answer_one`, this stays in this module so the store's generic boundary
/// is the one `save` already crosses. A failure here fails the save while the form is
/// shadowed: loud, not silent.
#[expect(clippy::too_many_arguments, reason = "the command's edge: each argument one handle of it")]
pub(crate) fn dual_write_rows<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut crate::store::CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    printed: Printed,
    lines: (Key, &[u8]),
    frame: &Frame,
    alloc: SharedAlloc<'_>,
) -> Result<Key, CliError> {
    use blaze_answer::LinesKey;
    use blaze_engine::last::NextAnswer;
    use crate::engine_answer_rows::{RowsAnswer, RowsNext, RowsRoot, StoreSink};
    let lines_key = LinesKey(lines.0.0.0);
    let tree = crate::engine_answer_rows::tree_digest(&lines_key, tools);
    let names = crate::engine_answer_rows::root_names_at(name, frame);
    // The last rows answer, loaded inline (load_root + load_rows): store errors
    // propagate; an absent or other-form root re-bases from empty on whole saves and
    // skips delta writes until then (shadow semantics, S1).
    let last_rows = match store.named(names.checkout.as_str())? {
        Some(keys) if keys.len() == 32 => {
            let mut id = [0u8; 32];
            id.copy_from_slice(keys);
            let key = Key(ContentId(id));
            match store.get(cx, key)? {
                Some(held) => match RowsRoot::open(key, held.bytes) {
                    Ok(root) => {
                        let mut failed: Option<CliError> = None;
                        let opened = RowsAnswer::open(
                            &root,
                            |one: &blaze_answer::SegmentRef| match store.get(cx, Key(one.id)) {
                                Ok(found) => found.map(|held| held.bytes),
                                Err(error) => {
                                    crate::engine_names::keep_first(&mut failed, error);
                                    None
                                }
                            },
                            blaze_answer::Plant::None,
                            alloc,
                        )
                        .ok();
                        match failed {
                            Some(error) => return Err(error),
                            None => opened,
                        }
                    }
                    Err(_) => None,
                },
                None => None,
            }
        }
        _ => None,
    };
    let alloc2 = blaze_own::Alloc::from(alloc);
    let effects = match kept.answer.work() {
        None => {
            let empty = RowsAnswer::empty(alloc);
            let mut next = RowsNext::new(empty.view(), empty.counts(), blaze_answer::Plant::None, alloc2);
            crate::engine_answer_rows::put_whole(&kept.answer, &|n: &Name| kept.records.get(n).copied(), &mut next)
                .map_err(|e| blaze_engine::EngineError::from(e))?;
            let counts = next.counts();
            let owed = u32::try_from(kept.answer.owed_tasks.len() + kept.answer.owed_cells.len()).unwrap_or(u32::MAX);
            let facts = Facts { files: counts.files, printed, findings: counts.findings, owed };
            NextAnswer::finish(next, &tree, &crate::engine_answer_rows::summary(&facts), &lines_key)
                .map_err(|e| blaze_engine::EngineError::from(e))?
        }
        Some(work) => {
            let Some(last_rows) = &last_rows else { return Ok(Key::default()) };
            let close = crate::engine_answer_rows::Close {
                tree,
                printed,
                lines: lines_key,
                records: &|n: &Name| kept.records.get(n).copied().map(crate::engine_answer_rows::RowPayload::Stored),
            };
            let (effects, _) = crate::engine_answer_rows::commit_delta(last_rows, work, &close, blaze_answer::Plant::None, alloc2)
                .map_err(|e| blaze_engine::EngineError::from(e))?;
            effects
        }
    };
    let mut sink = StoreSink { cx, store, lent, toolchain };
    let root_key = crate::engine_answer_rows::root_key(effects.root());
    crate::engine_answer_rows::write_effects(&mut sink, &names, &effects, alloc2).map_err(reach_error)?;
    Ok(root_key)
}



/// Prefix for a kept workspace base's own reach and answer roots:
/// `engine.bases.slot.<16 hex of workspace>.<16 hex of layout>`.
/// Each entry in [`BASES_ROOT`] has a unique `(workspace, layout)` pair (bounded by
/// [`BASES_MOST`] = 32), so incremental edits in the same layout reuse the sharded reach fast
/// path in O(1) while older kept layouts retain all of their pages across GC and `blaze clean`.
fn base_slot_prefix<'f>(workspace: ContentId, layout: ContentId, frame: &'f Frame) -> blaze_own::String<&'f Frame> {
    let mut name = blaze_own::String::new_in(frame);
    name.push_str("engine.bases.slot.");
    for byte in workspace.0.iter().take(8) {
        let _ = write!(name, "{byte:02x}");
    }
    name.push('.');
    for byte in layout.0.iter().take(8) {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// Unroots every GC reach root owned by an evicted or pruned workspace base slot.
fn unroot_base_slot<D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    workspace: ContentId,
    layout: ContentId,
    frame: &Frame,
) {
    let prefix = base_slot_prefix(workspace, layout, frame);
    let answer_name = bstd::mem::format_in!(frame, "{}.{ANSWER_ROOT}", prefix.as_str());
    let reach_name = bstd::mem::format_in!(frame, "{}.{REACH_ROOT}", prefix.as_str());
    let members_name = bstd::mem::format_in!(frame, "{}.members", prefix.as_str());
    let grains_name = bstd::mem::format_in!(frame, "{}.grains", prefix.as_str());
    if lent.has_root(answer_name.as_str()) {
        lent.unroot(answer_name.as_str());
    }
    if lent.has_root(reach_name.as_str()) {
        lent.unroot(reach_name.as_str());
    }
    if lent.has_root(members_name.as_str()) {
        lent.unroot(members_name.as_str());
    }
    if lent.has_root(grains_name.as_str()) {
        lent.unroot(grains_name.as_str());
    }
}

/// Renews an already-kept workspace base slot's answer, auxiliary (`.members`/`.grains`), and
/// reach roots in O(1) so surviving entries in [`BASES_ROOT`] do not expire while another checkout
/// keeps updating the list.
fn renew_base_slot<D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    workspace: ContentId,
    layout: ContentId,
    frame: &Frame,
) {
    let prefix = base_slot_prefix(workspace, layout, frame);
    let answer_name = bstd::mem::format_in!(frame, "{}.{ANSWER_ROOT}", prefix.as_str());
    let _ = lent.renew_root(answer_name.as_str(), blaze_cas::plain::ROOT_LIFE_NS);
    let members_name = bstd::mem::format_in!(frame, "{}.members", prefix.as_str());
    let _ = lent.renew_root(members_name.as_str(), blaze_cas::plain::ROOT_LIFE_NS);
    let grains_name = bstd::mem::format_in!(frame, "{}.grains", prefix.as_str());
    let _ = lent.renew_root(grains_name.as_str(), blaze_cas::plain::ROOT_LIFE_NS);
    let reach_name = bstd::mem::format_in!(frame, "{}.{REACH_ROOT}", prefix.as_str());
    if lent.renew_root(reach_name.as_str(), blaze_cas::plain::ROOT_LIFE_NS).is_live() {
        return;
    }
    let first = bstd::mem::format_in!(frame, "{}.{REACH_ROOT}.00", prefix.as_str());
    if !lent.renew_root(first.as_str(), blaze_cas::plain::ROOT_LIFE_NS).is_live() {
        return;
    }
    let mut shard_name = blaze_own::String::new_in(frame);
    for shard in 1..REACH_SHARDS_MOST {
        shard_name.clear();
        let _ = write!(shard_name, "{}.{REACH_ROOT}.{shard:02x}", prefix.as_str());
        if !lent.renew_root(shard_name.as_str(), blaze_cas::plain::ROOT_LIFE_NS).is_live() {
            break;
        }
    }
    let delta_name = bstd::mem::format_in!(frame, "{}.{REACH_ROOT}.{REACH_DELTA_SUFFIX}", prefix.as_str());
    let _ = lent.renew_root(delta_name.as_str(), blaze_cas::plain::ROOT_LIFE_NS);
}

/// Resolves the `Index` record to pin under [`BASES_KEPT_ROOT`] for `pointer`: uses the
/// deterministic `beside_key(pointer)` index holding `[pointer, root, tree_keys..., lines,
/// headers...]` when present in `lent`, else falls back to a single-key index `[pointer]`.
fn kept_index_for_base<D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    pointer: Key,
) -> Result<blaze_cas::Key, CliError> {
    let cas_ptr = blaze_cas::Key(pointer.0);
    let beside = blaze_cas::plain::beside_key(cas_ptr);
    if let Some(held) = lent.get(&beside).map_err(crate::store::PlaceError::from)?
        && blaze_keyed::kind::ReservedTag::Index.is(held.tag)
        && held.bytes.len() % 32 == 0
    {
        return Ok(beside);
    }
    Ok(lent.index(&[cas_ptr]).map_err(crate::store::PlaceError::from)?)
}

/// The bases with `pointer` as its workspace's newest ([`with_base`]), rewritten and pinned
/// alongside each base's answer root, lines, header shards, and page reach indexes so GC or
/// `blaze clean` in another worktree cannot leave any base in [`BASES_ROOT`] dangling.
#[expect(clippy::too_many_arguments, reason = "base publish edge: each argument one handle or reach input")]
fn keep_base<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    _published_from: &str,
    rows: &Rows<'_>,
    pointer: Key,
    base_direct_index: blaze_cas::Key,
    base_aux: BaseAux,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
) -> Result<BaseKept, CliError> {
    let Some(layout) = layout_of(rows, frame) else { return Ok(BaseKept::NoWorkspace) };
    let lock = rows.lock_id().unwrap_or(NO_LOCK);
    let (old_bases, replaced) = match read_bases(cx, store, frame)? {
        Some(Some(bases)) => (bases, false),
        Some(None) => (blaze_own::Vec::new_in(frame), true),
        None => (blaze_own::Vec::new_in(frame), false),
    };
    let Some(workspace) = workspace_of_rows(&old_bases, rows.workspace, layout, lock) else { return Ok(BaseKept::Unknown) };
    let now = Base { workspace: workspace.id, lock, layout, root: root_of(rows), pointer, seq: 0 };
    let bases = with_base(&old_bases, now, frame);
    let bytes = encode_bases(&bases, frame);
    let record = Key(ContentId::of(BASES_DOMAIN, &bytes));
    let base_par = crate::store::CxPar::new(cx);
    put_local_answer_one(cx, store, lent, record, &bytes, &base_par)?;
    store.pin(BASES_ROOT, &[record])?;

    let prefix = base_slot_prefix(now.workspace, now.layout, frame);
    let base_answer = bstd::mem::format_in!(frame, "{}.{ANSWER_ROOT}", prefix.as_str());
    lent.root_through(base_answer.as_str(), &[base_direct_index], blaze_cas::plain::ROOT_LIFE_NS)
        .map_err(crate::store::PlaceError::from)?;
    // Propagate standing `.members` and `.grains` keys under this `(workspace, layout)` base slot
    // (without changing `BEB2` layout) so cross-worktree `adopt_certified` and `OtherCheckout`
    // starts inherit member reach and `ReadGrains` directly.
    let base_members = bstd::mem::format_in!(frame, "{}.members", prefix.as_str());
    match base_aux.members {
        Some(key) => {
            if read_single_key(store, base_members.as_str())? != Some(key)
                || !lent.renew_root(base_members.as_str(), blaze_cas::plain::ROOT_LIFE_NS).is_live()
            {
                store.pin(base_members.as_str(), &[key])?;
            }
        }
        None => {
            if lent.has_root(base_members.as_str()) {
                lent.unroot(base_members.as_str());
            }
        }
    }
    let base_grains = bstd::mem::format_in!(frame, "{}.grains", prefix.as_str());
    match base_aux.grains {
        Some(key) => {
            if read_single_key(store, base_grains.as_str())? != Some(key)
                || !lent.renew_root(base_grains.as_str(), blaze_cas::plain::ROOT_LIFE_NS).is_live()
            {
                store.pin(base_grains.as_str(), &[key])?;
            }
        }
        None => {
            if lent.has_root(base_grains.as_str()) {
                lent.unroot(base_grains.as_str());
            }
        }
    }

    // Unroot evicted base slots and renew surviving base slots in O(1).
    for old in old_bases.iter() {
        if !bases.iter().any(|it| it.workspace == old.workspace && it.layout == old.layout) {
            unroot_base_slot(lent, old.workspace, old.layout, frame);
        }
    }
    let mut kept_indexes: blaze_own::Vec<blaze_cas::Key, &Frame> = blaze_own::Vec::with_capacity_in(bases.len(), frame);
    for base in bases.iter() {
        if base.workspace == now.workspace && base.layout == now.layout {
            kept_indexes.push(base_direct_index);
        } else {
            renew_base_slot(lent, base.workspace, base.layout, frame);
            kept_indexes.push(kept_index_for_base(lent, base.pointer)?);
        }
    }
    lent.root_through(BASES_KEPT_ROOT, &kept_indexes, blaze_cas::plain::ROOT_LIFE_NS)
        .map_err(crate::store::PlaceError::from)?;
    Ok(match replaced {
        true => BaseKept::Replaced,
        false => BaseKept::Kept { entries: u32::try_from(bases.len()).unwrap_or(u32::MAX) },
    })
}

/// Reads a single 32-byte key from a named store root, or `None` if absent or another length.
fn read_single_key<'m, D: Driver, S: Sharing>(
    store: &mut CommandStore<'m, '_, D, S>,
    root_name: &str,
) -> Result<Option<Key>, CliError> {
    Ok(store.named(root_name)?.filter(|keys| keys.len() == 32).map(|keys| key_at(keys, 0)))
}

/// Reads the optional `<prefix>.members` and `<prefix>.grains` auxiliary keys for a base or root.
fn read_base_aux<'m, D: Driver, S: Sharing>(
    store: &mut CommandStore<'m, '_, D, S>,
    prefix: &str,
    frame: &Frame,
) -> Result<BaseAux, CliError> {
    let members_root = bstd::mem::format_in!(frame, "{prefix}.members");
    let grains_root = bstd::mem::format_in!(frame, "{prefix}.grains");
    Ok(BaseAux {
        members: read_single_key(store, members_root.as_str())?,
        grains: read_single_key(store, grains_root.as_str())?,
    })
}

/// Adopts an identical stored answer from another checkout (`StoredBase::OtherCheckout`, zero
/// moved leaves, matching tools, replayable, 0 owed) under this checkout's own root `name`
/// without re-running the `Phases` driver.
///
/// Writes a fresh sealed pointer carrying this checkout's leaf stamps (`rows`) and journal cursor
/// (`journal`), and pins `{name}`, `{name}.journal`, `{name}.answer`, `{name}.reach` (or
/// sharded reach roots), and any standing `{name}.members` / `{name}.grains` auxiliary keys from
/// `aux` so this checkout's answer is completely independent of the source checkout under GC and
/// `blaze clean` and takes `Ready` on its very first edit with zero `ReadyRefused::Members` and
/// zero `ReadGrains` rebuild.
///
/// Returns `Ok(Some(new_pointer_key))` when adopted, or `Ok(None)` if a legacy radix base lacks
/// its `beside_key(pointer)` root-tree index (caller falls through to `Phases`).
#[expect(clippy::too_many_arguments, reason = "cross-worktree adoption edge: each argument one handle")]
pub(crate) fn adopt_certified<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    pointer: &Pointer<'_>,
    root_dir: &Root<'_>,
    aux: BaseAux,
    rows: &Rows<'_>,
    journal: &crate::journal_sweep::Taken<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
) -> Result<Option<Key>, CliError> {
    let old_cas_ptr = blaze_cas::Key(pointer.key.0);
    let old_beside = blaze_cas::plain::beside_key(old_cas_ptr);
    let mut direct: blaze_own::Vec<blaze_cas::Key, SharedAlloc<'_>> = blaze_own::Vec::new_in(alloc);
    if let Some(held) = lent.get(&old_beside).map_err(crate::store::PlaceError::from)?
        && blaze_keyed::kind::ReservedTag::Index.is(held.tag)
        && held.bytes.len() % 32 == 0
    {
        let count = held.bytes.len() / 32;
        direct.reserve(count);
        for i in 0..count {
            let k = cas_key_at(held.bytes, i);
            if k != old_cas_ptr {
                direct.push(k);
            }
        }
    } else if !root_dir.is_radix() {
        direct.push(blaze_cas::Key(pointer.root.0));
        direct.extend(root_dir.task_chunks.iter().filter(|k| **k != Key::default()).map(|k| blaze_cas::Key(k.0)));
        direct.push(blaze_cas::Key(pointer.lines.0));
        if let Some(keys) = pointer.headers.current() {
            direct.extend(keys.keys.iter().filter(|k| **k != Key::default()).map(|k| blaze_cas::Key(k.0)));
        }
    } else {
        return Ok(None);
    }

    let leaves = Leaves::bytes_in(rows, frame)?;
    let mut ptr_bytes: blaze_own::Vec<u8, &Frame> = blaze_own::Vec::with_capacity_in(POINTER_BYTES, frame);
    ptr_bytes.extend_from_slice(POINTER_MAGIC);
    ptr_bytes.extend_from_slice(&pointer.root.0.0);
    ptr_bytes.extend_from_slice(&pointer.lines.0.0);
    ptr_bytes.extend_from_slice(&pointer.facts.files.to_le_bytes());
    ptr_bytes.push(pointer.facts.printed.byte());
    ptr_bytes.extend_from_slice(&pointer.facts.findings.to_le_bytes());
    ptr_bytes.extend_from_slice(&pointer.facts.owed.to_le_bytes());
    ptr_bytes.extend_from_slice(&pointer.tools.0);
    match &pointer.headers {
        Headers::Current(keys) => {
            ptr_bytes.push(HEADERS_CURRENT);
            ptr_bytes.extend_from_slice(&0u64.to_le_bytes());
            for key in &keys.keys {
                ptr_bytes.extend_from_slice(&key.0.0);
            }
        }
        Headers::Absent { since } => {
            ptr_bytes.push(HEADERS_ABSENT);
            ptr_bytes.extend_from_slice(&since.0.to_le_bytes());
            ptr_bytes.extend_from_slice(&[0u8; 32 * HeaderPages::COUNT]);
        }
    }
    ptr_bytes.extend_from_slice(&pointer.bas1.0.0);
    journal.encode(&mut ptr_bytes);
    let sealed = seal::seal(&ptr_bytes, &leaves, frame)?;
    let new_key = Key(ContentId::of(POINTER_DOMAIN, &sealed));
    store.put_local(cx, new_key, &sealed)?;

    let answer_name = bstd::mem::format_in!(frame, "{name}.{ANSWER_ROOT}");
    let answer_index = lent.index(&direct).map_err(crate::store::PlaceError::from)?;
    lent.root_through(answer_name.as_str(), &[answer_index], blaze_cas::plain::ROOT_LIFE_NS)
        .map_err(crate::store::PlaceError::from)?;
    let mut base_direct: blaze_own::Vec<blaze_cas::Key, SharedAlloc<'_>> = blaze_own::Vec::with_capacity_in(direct.len() + 1, alloc);
    base_direct.push(blaze_cas::Key(new_key.0));
    base_direct.extend_from_slice(&direct);
    let _ = lent.index_beside(blaze_cas::Key(new_key.0), &base_direct).map_err(crate::store::PlaceError::from)?;
    store.pin(name, &[new_key])?;
    store.pin(crate::journal_checkpoint::name(name, frame).as_str(), &[new_key])?;
    let members_name = bstd::mem::format_in!(frame, "{name}.members");
    match aux.members {
        Some(key) => store.pin(members_name.as_str(), &[key])?,
        None if lent.has_root(members_name.as_str()) => lent.unroot(members_name.as_str()),
        None => {}
    }
    let grains_name = bstd::mem::format_in!(frame, "{name}.grains");
    match aux.grains {
        Some(key) => store.pin(grains_name.as_str(), &[key])?,
        None if lent.has_root(grains_name.as_str()) => lent.unroot(grains_name.as_str()),
        None => {}
    }
    Ok(Some(new_key))
}

/// The bases the home keeps: `None` with no [`BASES_ROOT`]; `Some(None)` for a root or record
/// not of this form (written anew by the next save).
fn read_bases<'m, 'f, D: Driver, S: Sharing>(cx: &Cx, store: &mut CommandStore<'m, '_, D, S>, frame: &'f Frame) -> Result<Option<Option<blaze_own::Vec<Base, &'f Frame>>>, CliError> {
    let Some(keys) = store.named(BASES_ROOT)? else { return Ok(None) };
    // The record alone ([`BASES_ROOT`]); a root of more keys is the one-root form before
    // 2026-11-21, not this one.
    if keys.len() != 32 {
        return Ok(Some(None));
    }
    let Some(held) = store.get(cx, key_at(keys, 0))? else { return Ok(Some(None)) };
    Ok(Some(decode_bases(held.bytes, frame)))
}

/// A fully validated fallback base answer: its sealed pointer, printed lines record, decoded
/// root directory, and optional standing auxiliary keys (`.members`/`.grains`) all opened cleanly
/// against `store`.
pub(crate) struct LoadedBase<'m, 'a> {
    pub(crate) pointer: Pointer<'m>,
    pub(crate) lines: crate::engine_lines::Last<'m, 'a>,
    pub(crate) root: Root<'a>,
    pub(crate) aux: BaseAux,
}




/// Opens a named root's pointer, lines record, root directory, and optional `.members`/`.grains`
/// auxiliary keys, verifying that its CAS reach roots (`reach`) are still live. Returns `Ok(None)`
/// if the root is absent, unreadable, missing reach roots, excluded, or (when
/// `require_current_tools`) written under other tools.
#[expect(clippy::too_many_arguments, reason = "base open helper: each argument one handle or constraint")]
pub(crate) fn open_named_base<'m, 'f: 'm, 'a, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    name: &str,
    tools: &Tools,
    exclude: Option<Key>,
    require_current_tools: bool,
    alloc: SharedAlloc<'a>,
    frame: &'f Frame,
) -> Result<Option<LoadedBase<'m, 'a>>, CliError> {
    let Some(Ok(pointer)) = load_pointer(cx, store, name)? else { return Ok(None) };
    if exclude == Some(pointer.key) {
        return Ok(None);
    }
    if require_current_tools && !pointer.certifies_under(tools) {
        return Ok(None);
    }
    let Ok(lines) = load_lines_in(cx, store, pointer.lines, frame, alloc)? else { return Ok(None) };
    let Ok(root) = open_root(cx, store, pointer.root, alloc)? else { return Ok(None) };
    let aux = read_base_aux(store, name, frame)?;
    Ok(Some(LoadedBase { pointer, lines, root, aux }))
}

/// Opens the best readable workspace base from [`BASES_ROOT`] for the checkout at `dir_root`:
/// iterates [`candidate_bases`] in priority order (same workspace + lock, then same workspace,
/// else same root manifest; newest first), skipping `exclude` and any unreadable or
/// partially-evicted base, and preferring a base written under `tools` (`certifies_under(tools)`)
/// before falling back to any readable base when `!require_current_tools`.
#[expect(clippy::too_many_arguments, reason = "workspace base open helper: each argument one handle or constraint")]
pub(crate) fn open_base_for_tools<'m, 'f: 'm, 'a, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    dir_root: &bstd::fs::Dir<bstd::fs::ReadWrite>,
    tools: &Tools,
    exclude: Option<Key>,
    require_current_tools: bool,
    alloc: SharedAlloc<'a>,
    frame: &'f Frame,
) -> Result<Option<LoadedBase<'m, 'a>>, CliError> {
    #[cfg(test)]
    if base_plant() == BasePlant::OnePointer {
        return open_named_base(cx, store, lent, LATEST_ROOT, tools, exclude, require_current_tools, alloc, frame);
    }
    let Some(Some(bases)) = read_bases(cx, store, frame)? else { return Ok(None) };
    let read = |name: &str, text: &mut bstd::mem::Bytes<'_>| -> Result<bool, CliError> {
        match dir_root.read_all(cx, &bstd::path::Path::new(name)?, text) {
            Ok(_) => Ok(true),
            Err(error) if matches!(error.kind, bstd::fs::FsKind::NotFound | bstd::fs::FsKind::IsADirectory) => Ok(false),
            Err(error) => Err(error.into()),
        }
    };
    let mut lock_text = bstd::mem::Bytes::new_in(frame, "the checkout's lock, for its workspace's base");
    let (workspace, lock_id) = match read(LOCK_FILE, &mut lock_text)? {
        true => (Workspace::of_lock(lock_text.as_slice(), frame), ContentId::of(crate::sweep::FILE_DOMAIN, lock_text.as_slice())),
        false => (None, NO_LOCK),
    };
    let mut candidates = candidate_bases(&bases, workspace, lock_id, NO_ROOT, frame);
    if candidates.is_empty() {
        let mut manifest = bstd::mem::Bytes::new_in(frame, "the checkout's root manifest, for its workspace's base");
        if read(ROOT_MANIFEST, &mut manifest)? {
            candidates = candidate_bases(&bases, None, NO_LOCK, ContentId::of(crate::sweep::FILE_DOMAIN, manifest.as_slice()), frame);
        }
    }
    let mut fallback: Option<LoadedBase<'m, 'a>> = None;
    for base in candidates.iter() {
        if exclude == Some(base.pointer) {
            continue;
        }
        let Ok(pointer) = pointer_at(cx, store, base.pointer)? else { continue };
        let current = pointer.certifies_under(tools);
        if require_current_tools && !current {
            continue;
        }
        if !current && fallback.is_some() {
            continue;
        }
        let Ok(lines) = load_lines_in(cx, store, pointer.lines, frame, alloc)? else { continue };
        let Ok(root) = open_root(cx, store, pointer.root, alloc)? else { continue };
        let prefix = base_slot_prefix(base.workspace, base.layout, frame);
        let aux = read_base_aux(store, prefix.as_str(), frame)?;
        let loaded = LoadedBase { pointer, lines, root, aux };
        if current {
            return Ok(Some(loaded));
        }
        fallback = Some(loaded);
    }
    Ok(fallback)
}

/// Opens the pre-warmed toolchain-only fallback base (`tool-base.<PINNED>.<TRIPLE>.<tools>`),
/// verifying its pointer, lines, root directory, reach roots, and non-empty `root.files` (so a
/// pre-fix `tool-base` written without `by_file` is never loaded to leak stale `CrateScope` rows).
pub(crate) fn open_toolchain_base<'m, 'f: 'm, 'a, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    alloc: SharedAlloc<'a>,
    frame: &'f Frame,
) -> Result<Option<LoadedBase<'m, 'a>>, CliError> {
    let name = toolchain_base_root(toolchain, tools, frame);
    let Some(loaded) = open_named_base(
        cx,
        store,
        lent,
        name.as_str(),
        tools,
        None,
        false,
        alloc,
        frame,
    )? else {
        return Ok(None);
    };
    if loaded.root.live_pages > 0 && loaded.root.files.is_empty() {
        return Ok(None);
    }
    Ok(Some(loaded))
}

/// The home-wide toolchain-only answer root: `tool-base.<PINNED>.<TRIPLE>.<tools>`.
/// Holds only closed toolchain crate rows (`CrateScope` and `ImplBucket`) with empty checkout
/// leaves so any fresh project or git worktree on the same `(toolchain, target, tools)` starts
/// with `core`/`alloc`/`std`/`bstd` already standing via [`StoredBase::OtherCheckout`].
pub(crate) fn toolchain_base_root<'f>(
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    frame: &'f Frame,
) -> blaze_own::String<&'f Frame> {
    let tc_hex = toolchain.hex();
    let tools_id = tools_digest(tools);
    let mut name = blaze_own::String::new_in(frame);
    name.push_str("tool-base.");
    name.push_str(&tc_hex.as_str()[..16]);
    name.push('.');
    name.push_str(crate::graph::TRIPLE);
    name.push('.');
    for byte in &tools_id.0[..8] {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// Fallback lookup for a fresh checkout that has neither its own answer nor a matching workspace
/// base: loads the pre-warmed toolchain-only `Answer` pointer under
/// `tool-base.<PINNED>.<TRIPLE>.<tools>`.
#[cfg(test)]
pub(crate) fn load_toolchain_base<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    frame: &Frame,
) -> Result<Option<Result<Pointer<'m>, Unreadable>>, CliError> {
    let name = toolchain_base_root(toolchain, tools, frame);
    load_pointer(cx, store, name.as_str())
}

/// Copies a single engine [`blaze_engine::Row`] into `alloc` without cloning via `Clone`.
fn copy_row<'a>(row: &blaze_engine::Row<'_>, alloc: SharedAlloc<'a>) -> blaze_engine::Row<'a> {
    blaze_engine::Row {
        key: row.key,
        phase: row.phase,
        file: row.file,
        source: row.source,
        out: row.out,
        serial: row.serial,
        defines: blaze_engine::SVec::from_slice_in(&row.defines, alloc),
        reads: blaze_engine::SVec::from_slice_in(&row.reads, alloc),
        by_cell: blaze_engine::SVec::from_slice_in(&row.by_cell, alloc),
        findings: row.findings,
        inline: row.inline,
        failed: row.failed,
    }
}

/// Writes or merges the toolchain-only fallback base (`tool-base.<PINNED>.<TRIPLE>.<tools>`)
/// whenever `kept` contains non-failed toolchain rows (`store.is_toolchain`). Unchanged bases
/// perform no writes; new toolchain sets (e.g. `bstd` added after `std`) are merged cleanly.
#[expect(clippy::too_many_arguments, reason = "toolchain base save edge: each argument one handle")]
fn keep_toolchain_base<'m, D: Driver, S: Sharing>(
    cx: &Cx,
    store: &mut CommandStore<'m, '_, D, S>,
    lent: &'m blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    toolchain: blaze_toolchain::ToolchainId,
    tools: &Tools,
    kept: &Kept<'_>,
    workers: core::num::NonZeroU32,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
) -> Result<(), CliError> {
    let row_of = |name: &Name| -> Option<&blaze_engine::Row<'_>> {
        if let Some(work) = kept.answer.work()
            && let Some(slot) = work.rows.get(name)
        {
            return slot.as_ref();
        }
        kept.answer.rows.get(name)
    };
    let mut fresh_names: blaze_own::Vec<Name, &Frame> = blaze_own::Vec::new_in(frame);
    if let Some(work) = kept.answer.work() {
        for (&name, slot) in work.rows.iter() {
            if let Some(row) = slot
                && !row.failed
                && store.is_toolchain(name)
                && kept.records.contains_key(&name)
            {
                fresh_names.push(name);
            }
        }
    } else {
        for (&name, row) in kept.answer.rows.iter() {
            if !row.failed && store.is_toolchain(name) && kept.records.contains_key(&name) {
                fresh_names.push(name);
            }
        }
    }
    fresh_names.sort_unstable();
    fresh_names.dedup();
    if fresh_names.is_empty() {
        return Ok(());
    }
    let tc_root = toolchain_base_root(toolchain, tools, frame);
    let existing_ptr = match load_pointer(cx, store, tc_root.as_str())? {
        Some(Ok(ptr)) => Some((ptr.root, ptr.headers)),
        _ => None,
    };
    // D5 S4: the toolchain base rows form (dual-written below on every tc save),
    // loaded inline like dual_write_rows loads its last rows answer; attached to
    // the fast-path Stored and reloaded for the merge's prev when the fast path
    // does not conclude unchanged (a root-only tc root names no pages to read).
    let tc_names = crate::engine_answer_rows::root_names_at(tc_root.as_str(), frame);
    let mut tc_failed: Option<CliError> = None;
    let tc_rows_fast = match store.named(tc_names.checkout.as_str())? {
        Some(keys) if keys.len() == 32 => {
            let mut id = [0u8; 32];
            id.copy_from_slice(keys);
            let key = Key(ContentId(id));
            match store.get(cx, key)? {
                Some(held) => match crate::engine_answer_rows::RowsRoot::open(key, held.bytes) {
                    Ok(root) => {
                        let opened = crate::engine_answer_rows::RowsAnswer::open(
                            &root,
                            |one: &blaze_answer::SegmentRef| match store.get(cx, Key(one.id)) {
                                Ok(found) => found.map(|held| held.bytes),
                                Err(error) => {
                                    keep_first(&mut tc_failed, error);
                                    None
                                }
                            },
                            blaze_answer::Plant::None,
                            alloc,
                        )
                        .ok();
                        match tc_failed {
                            Some(error) => return Err(error),
                            None => opened,
                        }
                    }
                    Err(_) => None,
                },
                None => None,
            }
        }
        _ => None,
    };
    // Fast unchanged check: inspect ONLY the pages holding `fresh_names` in place via `Stored`
    // without decoding the entire `tool-base` answer. Only fall through to `pages::decode` +
    // merge when at least one toolchain row is new or changed, reach roots are missing, or a
    // pre-fix `tool-base` lacks `root.files` ownership for its rows.
    if let Some((ptr_root, ref ptr_headers)) = existing_ptr
        && let Ok(root) = open_root(cx, store, ptr_root, alloc)?
        && !root.files.is_empty()
    {
        let snapshot = store.snapshot_in(alloc)?;
        let existing = Stored::new(&root, &snapshot, ptr_headers, Check::Store, alloc).with_rows(tc_rows_fast);
        let existing_answer = existing.answer();
        let unchanged = fresh_names.iter().all(|name| {
            let Some(new_row) = row_of(name) else { return false };
            if !new_row.inline && !root.files.contains_key(&new_row.file) {
                return false;
            }
            // D5 S3: the planner row (rows form when attached, else the page/header form),
            // its record, and the answer's cell contents carry what the page reads did.
            let Ok(Some(old_row)) = existing.planner_row(*name, alloc) else { return false };
            let Ok(old_record) = existing.record_fast(*name) else { return false };
            !old_row.failed
                && old_row.key == new_row.key
                && old_row.out == new_row.out
                && old_record == kept.records.get(name).copied()
                && new_row.defines.iter().all(|&(cell, digest)| {
                    let cid = blaze_engine::CellId { of: *name, cell };
                    blaze_engine::LastAnswer::content(&existing_answer, cid) == digest
                        && old_row.defines.iter().any(|&(c, d)| c == cell && d == digest)
                })
        });
        if unchanged {
            return Ok(());
        }
    }
    let prev = match existing_ptr {
        Some((ptr_root, _)) => {
            // D5 S4: the rows form first (a root-only tc root decodes no rows);
            // the page decode below remains for pre-switch tool-bases.
            let mut tc_failed2: Option<CliError> = None;
            let tc_rows_prev = match store.named(tc_names.checkout.as_str())? {
                Some(keys) if keys.len() == 32 => {
                    let mut id = [0u8; 32];
                    id.copy_from_slice(keys);
                    let key = Key(ContentId(id));
                    match store.get(cx, key)? {
                        Some(held) => match crate::engine_answer_rows::RowsRoot::open(key, held.bytes) {
                            Ok(root) => {
                                let opened = crate::engine_answer_rows::RowsAnswer::open(
                                    &root,
                                    |one: &blaze_answer::SegmentRef| match store.get(cx, Key(one.id)) {
                                        Ok(found) => found.map(|held| held.bytes),
                                        Err(error) => {
                                            keep_first(&mut tc_failed2, error);
                                            None
                                        }
                                    },
                                    blaze_answer::Plant::None,
                                    alloc,
                                )
                                .ok();
                                match tc_failed2 {
                                    Some(error) => return Err(error),
                                    None => opened,
                                }
                            }
                            Err(_) => None,
                        },
                        None => None,
                    }
                }
                _ => None,
            };
            let prev_bas1 = tc_rows_prev.and_then(|rows| {
                let view = rows.view();
                match blaze_engine::Answer::from_rows(view, alloc) {
                    Ok(Some(mut answer)) => {
                        let mut kept_bas1 = Kept::new_in(alloc);
                        kept_bas1.answer = answer;
                        for at in 0..view.tasks() {
                            let task = blaze_answer::TaskId(at);
                            if let (Some(name), Some(rv)) = (view.name(task), view.row(task))
                                && rv.record() != Key::default()
                            {
                                kept_bas1.records.insert(name, rv.record());
                            }
                        }
                        Some(kept_bas1)
                    }
                    _ => None,
                }
            });
            prev_bas1
        }
        None => None,
    };
    let mut tc_kept = match prev {
        Some(mut existing) => {
            existing.places.clear();
            existing
        }
        None => Kept::new_in(alloc),
    };
    if tc_kept.answer.serial.0 < kept.answer.serial.0 {
        tc_kept.answer.serial = kept.answer.serial;
    }
    for &name in fresh_names.iter() {
        if let Some(row) = row_of(&name) {
            tc_kept.answer.rows.insert(name, copy_row(row, alloc));
        }
        if let Some(&record) = kept.records.get(&name) {
            tc_kept.records.insert(name, record);
        }
        if let Some(&cause) = kept.causes.get(&name) {
            tc_kept.causes.insert(name, cause);
        }
    }
    // Rebuild `by_file`, `cells`, and `readers` from all standing toolchain rows so:
    // - every non-inline toolchain row is owned by its `row.file` in `Root.files` (and thus
    //   cleanly retired by `Edit.files` when another project's world does not plan that crate,
    //   never lingering as an unowned ghost row whose `READERS` edge wakes `MissingEntry`),
    // - downstream crates (`alloc` reading `core`, `std` reading `alloc`, `ImplBucket` reading
    //   `CrateScope`, etc.) see every toolchain cell's digest instead of `ABSENT`.
    tc_kept.answer.by_file = blaze_engine::Answer::new_in(alloc).by_file;
    tc_kept.answer.cells = blaze_engine::Answer::new_in(alloc).cells;
    for (&name, row) in tc_kept.answer.rows.iter() {
        if !row.inline {
            tc_kept.answer.by_file.entry(row.file).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(name);
        }
        for &(cell, digest) in row.defines.iter() {
            tc_kept.answer.cells.insert(blaze_engine::CellId { of: name, cell }, (digest, row.serial));
        }
    }
    for names in tc_kept.answer.by_file.values_mut() {
        names.sort_unstable();
        names.dedup();
    }
    tc_kept.answer.readers = blaze_engine::engine::Readers::from_rows(&tc_kept.answer.rows, alloc);
    let drive_tag = blaze_keyed::kind::ReservedTag::Drive.tag();
    let drive_crc = |key: &[u8; 32], bytes: &[u8]| blaze_cas::plain::record_crc(&ContentId(*key), drive_tag, bytes);
    // D5 S4: the toolchain base root names no pages; its BAS1 form is dual-written
    // below (under the tc root name) so fallback opens attach it like any answer.
    let encoded = pages::encode_root_only(&tc_kept, alloc);
    let tc_page_crcs: blaze_engine::SVec<'_, Option<u32>> = blaze_own::Vec::new_in(alloc);
    let tc_batch_par = crate::store::CxPar::new(cx);
    if !encoded.puts.is_empty() {
        let mut page_batch: blaze_own::Vec<(blaze_cas::Key, blaze_cas::plain::Tag, &[u8], u32), SharedAlloc<'_>> =
            blaze_own::Vec::with_capacity_in(encoded.puts.len(), alloc);
        for (idx, (key, bytes)) in encoded.puts.iter().enumerate() {
            let crc = tc_page_crcs
                .get(idx)
                .copied()
                .flatten()
                .unwrap_or_else(|| blaze_cas::plain::record_crc(&key.0, drive_tag, bytes.as_slice()));
            page_batch.push((blaze_cas::Key(key.0), drive_tag, bytes.as_slice(), crc));
        }
        match crate::store::PlainPlace::put_local_batch_with_crc_par(lent, page_batch.as_slice(), &tc_batch_par) {
            Ok(_) => {}
            Err((fail_idx, crate::store::PlaceError::Lent(blaze_cas::plain::LentError::TwoValues { .. }))) => {
                if let Some((key, bytes)) = encoded.puts.get(fail_idx) {
                    store.put_local(cx, *key, bytes.as_slice())?;
                }
            }
            Err((_, error)) => return Err(error.into()),
        }
    }
    drop(tc_page_crcs);
    // D5 S4b: no header shards for the toolchain base either (Absent since its
    // serial, as the answer save above); its rows form dual-written below is the
    // header source for fallback opens.
    let headers = Headers::Absent { since: tc_kept.answer.serial };
    let (empty_lines_key, empty_lines_bytes) = crate::engine_lines::Lines::new_in(alloc).record();
    put_local_answer_one(cx, store, lent, empty_lines_key, &empty_lines_bytes, &tc_batch_par)?;
    // D5 S5: dual-write the toolchain base rows form before its pointer, so the
    // pointer names its root key like every answer's.
    let printed = Printed { names: true, bodies_whole: false, replayable: false };
    let tc_bas1_key = dual_write_rows(cx, store, lent, tc_root.as_str(), toolchain, tools, &tc_kept, printed, (empty_lines_key, &empty_lines_bytes), frame, alloc)?;
    let empty_rows = Rows::new_in(frame);
    let leaves = Leaves::bytes_in(&empty_rows, frame)?;
    let mut pointer: blaze_own::Vec<u8, &Frame> = blaze_own::Vec::with_capacity_in(POINTER_BYTES, frame);
    pointer.extend_from_slice(POINTER_MAGIC);
    pointer.extend_from_slice(&encoded.root.0.0);
    pointer.extend_from_slice(&empty_lines_key.0.0);
    let facts = Facts { files: encoded.files, printed, findings: encoded.findings, owed: encoded.owed };
    pointer.extend_from_slice(&facts.files.to_le_bytes());
    pointer.push(facts.printed.byte());
    pointer.extend_from_slice(&facts.findings.to_le_bytes());
    pointer.extend_from_slice(&facts.owed.to_le_bytes());
    pointer.extend_from_slice(&tools_digest(tools).0);
    match &headers {
        Headers::Current(keys) => {
            pointer.push(HEADERS_CURRENT);
            pointer.extend_from_slice(&0u64.to_le_bytes());
            for key in &keys.keys {
                pointer.extend_from_slice(&key.0.0);
            }
        }
        Headers::Absent { since } => {
            pointer.push(HEADERS_ABSENT);
            pointer.extend_from_slice(&since.0.to_le_bytes());
            pointer.extend_from_slice(&[0u8; 32 * HeaderPages::COUNT]);
        }
    }
    pointer.extend_from_slice(&tc_bas1_key.0.0);
    crate::journal_sweep::Stored::encode_units(core::iter::empty(), None, &mut pointer);
    let sealed = seal::seal(&pointer, &leaves, frame)?;
    let ptr_key = Key(ContentId::of(POINTER_DOMAIN, &sealed));
    put_local_answer_one(cx, store, lent, ptr_key, &sealed, &tc_batch_par)?;
    let mut direct = blaze_own::Vec::new_in(alloc);
    direct.push(blaze_cas::Key(encoded.root.0));
    direct.extend(encoded.tree_keys().iter().map(|k| blaze_cas::Key(k.0)));
    direct.push(blaze_cas::Key(empty_lines_key.0));
    if let Some(keys) = headers.current() {
        direct.extend(keys.keys.iter().filter(|k| **k != Key::default()).map(|k| blaze_cas::Key(k.0)));
    }
    let answer_index = lent.index(&direct).map_err(crate::store::PlaceError::from)?;
    let answer_name = bstd::mem::format_in!(frame, "{}.{ANSWER_ROOT}", tc_root.as_str());
    let life = crate::store::roots::TOOLCHAIN_LIFE_NS;
    lent.root_through(answer_name.as_str(), &[answer_index], life).map_err(crate::store::PlaceError::from)?;
    lent.root_for(tc_root.as_str(), &[blaze_cas::Key(ptr_key.0)], life).map_err(crate::store::PlaceError::from)?;
    Ok(())
}

/// Reads the raw sorted key bytes of a named root record (`None` when absent/expired).
fn held_root_bytes<'l, D: Driver>(lent: &'l blaze_cas::plain::Lent<D, crate::store::StoreAlloc>, name: &str) -> Result<Option<&'l [u8]>, CliError> {
    let Some(key) = lent.root_named(name) else { return Ok(None) };
    let held = lent.get(&key).map_err(crate::store::PlaceError::from)?;
    let held = held.ok_or_else(|| page_error(PagesError::Reach { owner: Key(key.0), index: Key(key.0), what: "a named root's record is not held" }))?;
    if held.bytes.len() % 32 != 0 {
        return Err(page_error(PagesError::Reach { owner: Key(key.0), index: Key(key.0), what: "a root's record is not whole keys" }));
    }
    Ok(Some(held.bytes))
}

#[inline]
fn cas_key_at(bytes: &[u8], at: usize) -> blaze_cas::Key {
    blaze_cas::Key(ContentId(bytes[at * 32..at * 32 + 32].try_into().expect("a whole key")))
}

/// Cache of newly indexed pages' `beside_key` digests so reach-root construction avoids
/// recomputing BLAKE3 over pages just indexed in the same `save()` call.
type BesideCache<'a> = blaze_hash::Map<[u8; 32], blaze_cas::Key, blaze_hash::BuildKeyHasher, SharedAlloc<'a>>;

/// Decodes one radix leaf shard already stored (in arena or committed segment) in `lent` without
/// lending its bytes (never pins an uncommitted shared arena) or re-hashing store-proved bytes.
fn decode_lent_radix_shard<'a, D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    shard_key: Key,
    shard_idx: usize,
    bits: u8,
    alloc: SharedAlloc<'a>,
) -> Result<pages::RadixShard<'a>, CliError> {
    read_lent_radix_shard(lent, shard_key, shard_idx, bits, alloc)?.map_err(page_error)
}

/// [`decode_lent_radix_shard`] with the shard's own refusal apart from the store's: `Ok(Err(..))`
/// is a shard that is not there (`Missing`) or does not decode, an answer [`verify_reach_roots`]
/// reads as unreadable; `Err` is the store failing to read it, which no caller reads as absent.
fn read_lent_radix_shard<'a, D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    shard_key: Key,
    shard_idx: usize,
    bits: u8,
    alloc: SharedAlloc<'a>,
) -> Result<Result<pages::RadixShard<'a>, PagesError>, CliError> {
    let shard_u32 = u32::try_from(shard_idx).unwrap_or(u32::MAX);
    let read = crate::store::plain_place::lent_with_checked(lent, shard_key, |bytes, proof| {
        pages::decode_radix_shard(Sealed::by_store(shard_key, bytes, proof), shard_u32, bits, alloc)
    })?;
    Ok(match read {
        Some(decoded) => decoded,
        None => Err(PagesError::Missing { page: pages::ROOT_PAGE, key: shard_key }),
    })
}

#[cfg(test)]
fn test_pages_digest<D: Driver>(
    lent: &blaze_cas::plain::Lent<D, crate::store::StoreAlloc>,
    encoded: &pages::Encoded<'_>,
    alloc: SharedAlloc<'_>,
    frame: &Frame,
) -> Result<ContentId, CliError> {
    if !encoded.is_radix() {
        let mut page_keys: blaze_own::Vec<u8, &Frame> = blaze_own::Vec::with_capacity_in(encoded.pages.len() * 32, frame);
        for page in encoded.pages.iter() {
            page_keys.extend_from_slice(&page.0.0);
        }
        return Ok(ContentId::of(PAGES_DOMAIN, &page_keys));
    }
    let mut h = blaze_ids::Hasher::new(PAGES_DOMAIN);
    let zeros = [0u8; 32];
    for (shard_idx, &shard_key) in encoded.page_shards.iter().enumerate() {
        if shard_key == Key::default() {
            for _ in 0..pages::RADIX_LEAF_PAGES {
                h.update(&zeros);
            }
        } else {
            let shard = decode_lent_radix_shard(lent, shard_key, shard_idx, encoded.bits, alloc)?;
            for key in shard.keys.iter() {
                h.update(&key.0.0);
            }
        }
    }
    Ok(h.finish())
}








/// Appends any live sharded reach root names (`{name}.reach.00`..`{name}.reach.7f` and
/// `{name}.reach.delta`) to `out` so a certified no-op check renews every live reach root in O(1)
/// alongside the single `{name}.reach` root. Small answers (`<= 512` pages) check shard `00` once
/// (a manifest miss, 0 reads) and add nothing.
pub(crate) fn push_reach_shards<'f, D: Driver, S: Sharing>(
    store: &mut CommandStore<'_, '_, D, S>,
    name: &str,
    frame: &'f Frame,
    out: &mut blaze_own::Vec<blaze_own::String<&'f Frame>, &'f Frame>,
) -> Result<(), CliError> {
    let first = bstd::mem::format_in!(frame, "{name}.{REACH_ROOT}.00");
    if store.named(first.as_str())?.is_none() {
        return Ok(());
    }
    out.push(first);
    for shard in 1..REACH_SHARDS_MOST {
        out.push(bstd::mem::format_in!(frame, "{name}.{REACH_ROOT}.{shard:02x}"));
    }
    out.push(bstd::mem::format_in!(frame, "{name}.{REACH_ROOT}.{REACH_DELTA_SUFFIX}"));
    Ok(())
}

pub(crate) fn reach_error(error: crate::engine_answer_rows::PublishError) -> CliError {
    use crate::engine_answer_rows::PublishError;
    match error {
        PublishError::Command(error) => error,
        PublishError::Cas(error) => crate::store::PlaceError::from(error).into(),
        PublishError::ScopeRecord { record, why } => page_error(PagesError::Reach { owner: record, index: record, what: why.says() }),
        PublishError::RowsIndex { segment, index } => page_error(PagesError::Reach { owner: segment, index, what: "missing payload index" }),
        PublishError::RowsReach { segment, .. } => page_error(PagesError::Reach {
            owner: segment, index: Key(blaze_cas::plain::beside_key(blaze_cas::Key(segment.0)).0), what: "page payload reach exceeds the CAS index limit",
        }),
    }
}

#[cfg(test)]
#[path = "tests/engine_answer_page_edit.rs"]
mod page_edit;

#[cfg(test)]
#[path = "tests/engine_bases_tests.rs"]
mod bases_tests;

#[cfg(test)]
mod reach_shard_tests {
    use super::*;
    use blaze_cas::plain::Settings;
    use bstd::io::{Io, Limits, SimWorld};
    use bstd::mem::TASK_FRAME;
    use bstd::test::BUDGET;



    /// End-to-end 65,536-page (`bits = 16`) radix answer in `engine_answer`:
    /// - lazy `Stored` reads 0 leaf shards / 0 task pages at open, and only 1 leaf shard on lookup
    /// - 4-page incremental edit writes `<= 45 KiB` of root+leaf+dir metadata and probes only 4 delta keys
    /// - full `blaze gc` (`Liveness::Reached`) sweeps unpinned garbage while preserving 100% of
    ///   radix leaf shards, directory sub-records, top root, and task pages reachable via `{name}.answer`!
    #[test]
    fn radix_65536_page_answer_lazy_read_four_page_edit_and_gc_reachability() {
        use blaze_drive::{Kind, Tool};
        use blaze_engine::{Cause, Gen, Phase, Row, Stage};

        let io = Io::simulated(SimWorld::new(47, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let host = io.need_host().expect("host");
        let clock = io.need_clock().expect("clock");
        let mut rng = io.need_rng().expect("rng");
        let out = io.need_out().expect("out");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);

        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 47 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
        let tools = Tools([Tool(ContentId([9; 32])); blaze_drive::key::KINDS]);
        let phase = Phase::new(Stage::Bodies, 0);

        let payload_v1 = blaze_drive::key::content_key(b"radix-v1-payload");
        store.put(&cx, payload_v1, b"radix-v1-payload").expect("put payload v1");
        let mut cold = Kept::new_in(alloc);
        cold.answer.serial = Gen(1);
        let mut task_names: std::vec::Vec<Name> = std::vec::Vec::new();
        for i in 0..200u32 {
            let file = Name::new(Kind::FileItems, ContentId::of("radix e2e file", &(i % 12).to_le_bytes()));
            let name = Name::new(Kind::BodyCheck, ContentId::of("radix e2e task", &i.to_le_bytes()));
            let source = ContentId::of("radix e2e src", &i.to_le_bytes());
            cold.answer.by_file.entry(file).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(name);
            cold.places.insert(file, pages::FilePlace { unit: file, edition: 3, flags: 1 });
            cold.answer.rows.insert(name, Row {
                key: tools.key(name, &source), phase, file, source, out: payload_v1.0, serial: Gen(1),
                defines: blaze_own::Vec::new_in(alloc), reads: blaze_own::Vec::new_in(alloc), by_cell: blaze_own::Vec::new_in(alloc),
                findings: 0, inline: false, failed: false,
            });
            cold.causes.insert(name, (Gen(1), Cause::New));
            cold.records.insert(name, payload_v1);
            task_names.push(name);
        }
        for names in cold.answer.by_file.values_mut() {
            names.sort_unstable();
        }

        // D5 S5: published through save (root-only root + rows form) instead of
        // the radix page encoders, which the rows form replaced. The GC half of
        // the original test stands: pinned BAS1 segments survive a full gc sweep
        // while unpinned garbage is swept.
        let journal = crate::journal_sweep::take(&cx, &fs, home.dir(), home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
        let lines = crate::engine_lines::Lines::new_in(alloc).record();
        let leaves = Rows::new_in(frame);
        let toolchain = blaze_toolchain::ToolchainId([1; 32]);
        let saved_v1 = save_edit(&cx, &mut store, &lent, "big", toolchain, &tools, &cold, Printed::default(), (lines.0, &lines.1),
            None, &leaves, &journal, alloc, frame, &[], (None, core::num::NonZeroU32::MIN), crate::engine_answer::SaveBase::Keep).expect("save v1");
        assert_eq!(saved_v1.new_pages, 0, "root-only root writes no pages");
        lent.commit().expect("commit v1");
        let garbage_key = Key(ContentId::of("radix e2e garbage", b"dead"));
        store.put(&cx, garbage_key, &[0xAB; 8192]).expect("put garbage");

        let pointer_v1 = load_pointer(&cx, &mut store, "big").expect("store reads").expect("pointer").expect("valid pointer");
        let dir_v1 = open_root(&cx, &mut store, pointer_v1.root, alloc).expect("store reads").expect("valid directory");
        assert_eq!(dir_v1.bits, 1, "root-only directory");
        let snap_v1 = store.snapshot_in(alloc).expect("snapshot v1");
        let headers = Headers::Absent { since: Gen(1) };
        let rows_names_r = crate::engine_answer_rows::root_names_at("big", frame);
        let rows_root_r = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names_r.checkout.as_str())
            .expect("load_root")
            .expect("rows root pinned")
            .expect("rows root readable");
        let rows_r = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_r, alloc)
            .expect("load_rows")
            .expect("rows answer readable");
        let stored_v1 = Stored::new(&dir_v1, &snap_v1, &pointer_v1.headers, Check::Store, alloc).with_rows(Some(rows_r));
        assert_eq!(stored_v1.pages_read(), 0, "open_root + Stored::new reads 0 task pages");

        let edited_file = Name::new(Kind::FileItems, ContentId::of("radix e2e file", &0u32.to_le_bytes()));
        let picked: std::vec::Vec<Name> = cold.answer.by_file[&edited_file].iter().copied().take(3).collect();
        assert_eq!(picked.len(), 3);
        let first_row = stored_v1.planner_row(picked[0], alloc).expect("planner row").expect("stored row");
        assert_eq!(first_row.out, payload_v1.0, "unchanged picked row reads back through the rows form");
        assert_eq!(stored_v1.pages_read(), 0, "rows-form reads read no pages");

        let payload_v2 = blaze_drive::key::content_key(b"radix-v2-payload");
        store.put(&cx, payload_v2, b"radix-v2-payload").expect("put payload v2");
        let new_src = ContentId::of("radix e2e edited src", b"v2");
        let mut members: std::vec::Vec<blaze_engine::Planned> = std::vec::Vec::new();
        for &n in cold.answer.by_file[&edited_file].iter() {
            let src = if picked.contains(&n) { new_src } else { cold.answer.rows[&n].source };
            members.push(blaze_engine::Planned { name: n, phase, file: edited_file, source: src });
        }
        members.sort_unstable_by_key(|p| p.name);
        drop(cold);
        let edit = blaze_engine::Edit { files: &[(edited_file, &members)] };
        let mut eng = blaze_engine::Engine::new_in(tools, stored_v1.answer(), &edit, blaze_engine::Everything, blaze_engine::Plant::None, alloc).expect("engine");
        assert_eq!(eng.next_phase().expect("phase"), Some(phase));
        assert_eq!(eng.tasks().len(), 3);
        let mut batch = blaze_engine::Buffer::new_in(alloc);
        let mut records = blaze_own::BTreeMap::new_in(alloc);
        for task in eng.tasks() {
            batch.done.push(blaze_engine::Done {
                name: task.planned.name, key: task.key, out: payload_v2.0,
                defines: blaze_own::Vec::new_in(alloc), reads: blaze_own::Vec::new_in(alloc),
                findings: 0, failed: false,
            });
            records.insert(task.planned.name, payload_v2);
        }
        eng.merge(core::slice::from_mut(&mut batch)).expect("merge");
        assert_eq!(eng.next_phase().expect("settled"), None);
        let blaze_engine::Finished { answer: edit_answer, causes: edit_causes, .. } = eng.finish().expect("finish");
        let edit_kept = Kept::after(blaze_own::BTreeMap::new_in(alloc), edit_answer, &edit_causes, records);
        let saved_v2 = save_edit(&cx, &mut store, &lent, "big", toolchain, &tools, &edit_kept, Printed::default(), (lines.0, &lines.1),
            Some(&stored_v1), &leaves, &journal, alloc, frame, &[], (Some(pointer_v1.root), core::num::NonZeroU32::MIN), crate::engine_answer::SaveBase::Keep).expect("save v2 delta");
        assert_eq!(saved_v2.new_pages, 0, "root-only delta writes no pages");
        lent.commit().expect("commit v2");
        drop(edit_kept);
        drop(edit_causes);
        drop(stored_v1);
        drop(snap_v1);
        drop(store);
        drop(lent);

        // Run full `blaze gc` under `Liveness::Reached` (budget 16 MiB > live store size, so live
        // roots are NOT LRU-evicted while unpinned records are swept), and verify the pinned
        // rows-form segments survive while the unpinned garbage record is swept.
        let gc = crate::gc::run_with(
            &cx, &fs, &host, &clock, &mut rng, Some("/h"),
            crate::gc::GcOpts { max_store_bytes: Some(16 << 20), dry_run: false, all_formats: false, background: false },
            &out, &err, heap,
        ).expect("run gc");
        assert!(!gc.skipped_locked);

        // Reopen store after GC and verify every row of v2 through the rows form.
        let lent2 = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 48 }, heap.alloc()).expect("reopen after gc");
        let mut store2 = CommandStore::new(&cx, &lent2, false, 0, None, clock, &err, erased.handle()).expect("store2");
        let _ = lent2.get(&blaze_cas::Key(garbage_key.0)).expect("read garbage");
        let rows_root_r2 = crate::engine_answer_rows::load_root(&cx, &mut store2, rows_names_r.checkout.as_str())
            .expect("load_root after gc")
            .expect("rows root survives gc")
            .expect("rows root readable");
        let rows_r2 = crate::engine_answer_rows::load_rows(&cx, &mut store2, &rows_root_r2, alloc)
            .expect("load_rows after gc")
            .expect("rows answer readable");
        let decoded_v2 = blaze_engine::Answer::from_rows(rows_r2.view(), alloc).expect("materialize").expect("faithful");
        assert_eq!(decoded_v2.rows.len(), 200, "all 200 rows survived GC");
        for &n in &picked {
            assert_eq!(decoded_v2.rows[&n].out, payload_v2.0, "edited row {n:?} has v2 payload after GC");
        }
    }

    /// Rule 26 round-trip: saving a workspace base with `SaveBase::KeepWith(BaseAux { members,
    /// grains })` persists `.members`/`.grains` under the `(workspace, layout)` base slot without
    /// changing `BEB2`; another worktree opening that base via `open_base_for_tools` reads back
    /// the exact keys and `adopt_certified` pins them under Worktree B's own `<name>.members` and
    /// `<name>.grains` roots; evicting Worktree A cleans up the base slot's auxiliary roots while
    /// Worktree B's adopted roots remain live.
    #[test]
    fn base_aux_propagates_across_keep_base_and_adopt_certified() {
        use blaze_drive::{Kind, Tool};
        use blaze_engine::{Cause, Gen, Phase, Row, Stage};

        let io = Io::simulated(SimWorld::new(53, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let clock = io.need_clock().expect("clock");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let wt_a_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_a").expect("wt_a")).expect("open wt_a");
        let wt_b_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_b").expect("wt_b")).expect("open wt_b");
        let manifest_bytes = b"[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
        let lock_bytes = b"version = 4\n\n[[package]]\nname = \"demo\"\nversion = \"0.1.0\"\n";
        for dir in [&wt_a_dir, &wt_b_dir] {
            dir.publish(&cx, &bstd::path::Path::new("Cargo.toml").expect("manifest"), bstd::fs::Content::bytes(manifest_bytes), bstd::fs::Durable::No).expect("write Cargo.toml");
            dir.publish(&cx, &bstd::path::Path::new("Cargo.lock").expect("lock"), bstd::fs::Content::bytes(lock_bytes), bstd::fs::Durable::No).expect("write Cargo.lock");
        }
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 53 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
        let tools = Tools([Tool(ContentId([7; 32])); blaze_drive::key::KINDS]);
        let toolchain = blaze_toolchain::ToolchainId([2; 32]);
        let journal = crate::journal_sweep::take(&cx, &fs, &wt_a_dir, home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
        let lines = crate::engine_lines::Lines::new_in(alloc).record();

        let mut rows = Rows::new_in(frame);
        rows.workspace = Workspace::of_lock(lock_bytes, frame);
        let manifest_path = u32::try_from(rows.names.push("Cargo.toml")).expect("path idx");
        let lock_path = u32::try_from(rows.names.push("Cargo.lock")).expect("path idx");
        rows.rows.push(crate::sweep::Leaf {
            kind: crate::sweep::LeafKind::Manifest,
            flags: 0,
            path: manifest_path,
            stamp: None,
            id: ContentId::of(crate::sweep::FILE_DOMAIN, manifest_bytes),
        });
        rows.rows.push(crate::sweep::Leaf {
            kind: crate::sweep::LeafKind::Manifest,
            flags: 0,
            path: lock_path,
            stamp: None,
            id: ContentId::of(crate::sweep::FILE_DOMAIN, lock_bytes),
        });

        let payload = blaze_drive::key::content_key(b"row-payload");
        store.put(&cx, payload, b"row-payload").expect("put payload");
        let members_key = blaze_drive::key::content_key(b"members-record-bytes");
        store.put(&cx, members_key, b"members-record-bytes").expect("put members");
        let grains_key = blaze_drive::key::content_key(b"grains-record-bytes");
        store.put(&cx, grains_key, b"grains-record-bytes").expect("put grains");
        let aux = BaseAux { members: Some(members_key), grains: Some(grains_key) };

        let mut cold = Kept::new_in(alloc);
        cold.answer.serial = Gen(1);
        let file = Name::new(Kind::FileItems, ContentId::of("base aux test file", b"lib.rs"));
        let task = Name::new(Kind::BodyCheck, ContentId::of("base aux test body", b"f"));
        let src = ContentId::of("base aux test src", b"v1");
        cold.answer.by_file.entry(file).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(task);
        cold.answer.rows.insert(task, Row {
            key: tools.key(task, &src),
            phase: Phase::new(Stage::Bodies, 0),
            file,
            source: src,
            out: payload.0,
            serial: Gen(1),
            defines: blaze_own::Vec::new_in(alloc),
            reads: blaze_own::Vec::new_in(alloc),
            by_cell: blaze_own::Vec::new_in(alloc),
            findings: 0,
            inline: false,
            failed: false,
        });
        cold.causes.insert(task, (Gen(1), Cause::New));
        cold.records.insert(task, payload);

        let wt_a_root = root_name("/wt_a", frame);
        let wt_b_root = root_name("/wt_b", frame);
        let saved = save_edit(
            &cx, &mut store, &lent, wt_a_root.as_str(), toolchain, &tools, &cold,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1), None, &rows, &journal, alloc, frame, &[],
            (None, core::num::NonZeroU32::MIN), SaveBase::KeepWith(aux),
        ).expect("save wt_a");
        assert!(matches!(saved.base, BaseKept::Kept { entries: 1 }), "saved base: {:?}", saved.base);
        lent.commit().expect("commit wt_a");
        // Empty `row_keys` must reuse `beside_key(pointer_key)` for `{name}.answer` (zero redundant Index put).
        let wt_a_answer = bstd::mem::format_in!(frame, "{}.{ANSWER_ROOT}", wt_a_root.as_str());
        let expected_index = blaze_cas::plain::beside_key(blaze_cas::Key(saved.pointer_key.0));
        let answer_bytes = held_root_bytes(&lent, wt_a_answer.as_str()).expect("read answer root").expect("answer root");
        assert_eq!(answer_bytes, expected_index.0.0.as_slice(), "empty row_keys reuses base_direct_index");

        // Worktree B opens the workspace base from `BASES_ROOT` and recovers `BaseAux`.
        let loaded = open_base_for_tools(&cx, &mut store, &lent, &wt_b_dir, &tools, None, true, alloc, frame)
            .expect("open base")
            .expect("found base for wt_b");
        assert_eq!(loaded.aux, aux, "open_base_for_tools must return standing members/grains keys");

        // Worktree B adopts the certified answer: its own `<wt_b>.members` and `<wt_b>.grains` are pinned.
        let adopted = adopt_certified(
            &cx, &mut store, &lent, wt_b_root.as_str(), &loaded.pointer, &loaded.root,
            loaded.aux, &rows, &journal, alloc, frame,
        ).expect("adopt_certified");
        assert!(adopted.is_some(), "adopt_certified succeeded");
        lent.commit().expect("commit wt_b");

        let wt_b_aux = read_base_aux(&mut store, wt_b_root.as_str(), frame).expect("read wt_b aux");
        assert_eq!(wt_b_aux, aux, "adopted checkout owns its own .members and .grains roots");

        // Unrooting Worktree A removes the base slot's `.members`/`.grains` while Worktree B's stay live.
        let ws = rows.workspace.expect("workspace");
        let layout = layout_of(&rows, frame).expect("layout");
        let slot_prefix = base_slot_prefix(ws.id, layout, frame);
        drop(loaded);
        drop(store);
        unroot_checkout(&lent, "/wt_a", frame).expect("unroot wt_a");
        let mut store2 = CommandStore::new(&cx, &lent, false, 0, None, clock, &err, erased.handle()).expect("store2");
        assert_eq!(read_base_aux(&mut store2, slot_prefix.as_str(), frame).expect("slot aux"), BaseAux::default());
        assert_eq!(read_base_aux(&mut store2, wt_b_root.as_str(), frame).expect("wt_b aux after clean"), aux);
    }

    /// 128-core false-sharing elimination in `Stored`: `Stored` stays `<= 1 KiB` by value,
    /// `AskedShard` is 128-byte cache-line padded (`CachePadded`), `ask_shard_index` distributes
    /// across shards directly from `Name` bytes without a shared global `asks` atomic, and
    /// `note_ask` / `asks` / `asked` accurately count repeats, distinct names, purposes, and
    /// per-shard cap overflow (`untold`).
    #[test]
    fn stored_sharded_asks_record_accurately_and_stay_cache_padded() {
        use blaze_drive::Kind;
        use blaze_engine::{Ask, Gen};

        assert!(core::mem::size_of::<Stored<'static>>() <= 1 << 10, "Stored must stay <= 1 KiB by value");
        assert!(
            core::mem::align_of::<bstd::sync::CachePadded<AskedShard<'static>>>() >= 64,
            "AskedShard must be cache-line aligned"
        );

        let io = Io::simulated(SimWorld::new(71, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let clock = io.need_clock().expect("clock");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 71 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock, &err, erased.handle()).expect("command store");
        let empty = Kept::new_in(alloc);
        let enc = pages::encode_root_only(&empty, alloc);
        for (k, b) in enc.puts.iter() {
            store.put(&cx, *k, b).expect("put empty root");
        }
        lent.commit().expect("commit empty root");
        let root_dir = open_root(&cx, &mut store, enc.root, alloc).expect("open").expect("valid root");
        let snap = store.snapshot_in(alloc).expect("snapshot");
        let headers = Headers::Absent { since: Gen(1) };
        let stored = Stored::new(&root_dir, &snap, &headers, Check::Store, alloc);

        // Spread 256 distinct BodyCheck names + repeated asks across shards.
        let mut shards_hit = [false; ASKED_SHARDS];
        for i in 0u32..256 {
            let name = Name::new(Kind::BodyCheck, ContentId::of("stored shard test", &i.to_le_bytes()));
            shards_hit[Stored::ask_shard_index(name)] = true;
            stored.note_ask(name, Ask::Header);
            if i % 4 == 0 {
                stored.note_ask(name, Ask::Header);
            }
        }
        let distinct_shards = shards_hit.iter().filter(|&&hit| hit).count();
        assert!(distinct_shards >= ASKED_SHARDS / 2, "hash-based shard selection must spread across shards, hit {distinct_shards}/{ASKED_SHARDS}");
        assert_eq!(stored.asks(), 256 + 64, "total sharded ask count matches exact calls");
        let by = stored.asked();
        assert_eq!(by.asks[Kind::BodyCheck.index()], 320);
        assert_eq!(by.distinct[Kind::BodyCheck.index()], 256);
        assert_eq!(by.by_purpose[Ask::Header.purpose()], 320);
        assert_eq!(by.purpose_distinct[Ask::Header.purpose()], 256);
        assert_eq!(by.untold, 0, "no asks past per-shard cap");

        // Exceed MOST_ASKS_PER_SHARD on one hot name and verify untold counts exact overflow.
        let hot = Name::new(Kind::FileItems, ContentId::of("stored shard hot", b"hot"));
        let overflow = MOST_ASKS_PER_SHARD + 17;
        for _ in 0..overflow {
            stored.note_ask(hot, Ask::Header);
        }
        assert_eq!(stored.asks(), 320 + overflow);
        let after = stored.asked();
        assert!(after.untold >= 17, "asks past per-shard cap must be counted in untold, got {}", after.untold);
    }

    #[test]
    fn encode_leaves_fast_matches_full_encode_across_unchanged_edited_and_reordered_rows() {
        let frame = Frame::with_reserve(256 << 10, blaze_mem::Tag::Query).expect("frame");
        let id_a = ContentId::of("leaf-fast", b"a");
        let id_b = ContentId::of("leaf-fast", b"b");
        let id_b2 = ContentId::of("leaf-fast", b"b-edited");
        let id_c = ContentId::of("leaf-fast", b"c");
        let stamp_1 = Some(crate::sweep::Stamp { len: 100, mtime_ns: 1_700_000_001, ctime_ns: 11, ino: 1, dev: 1 });
        let stamp_2 = Some(crate::sweep::Stamp { len: 104, mtime_ns: 1_700_000_002, ctime_ns: 22, ino: 2, dev: 1 });
        let stamp_3 = Some(crate::sweep::Stamp { len: 256, mtime_ns: 1_700_000_003, ctime_ns: 33, ino: 3, dev: 1 });

        let mut prev_rows = Rows::new_in(&frame);
        prev_rows.push(crate::sweep::LeafKind::Manifest, 0, "Cargo.toml", stamp_1, id_a);
        prev_rows.push(crate::sweep::LeafKind::Slot, crate::sweep::MODULE, "src/lib.rs", stamp_1, id_b);
        prev_rows.push(crate::sweep::LeafKind::Slot, 0, "src/main.rs", stamp_3, id_c);
        let prev_bytes = Leaves::bytes_in(&prev_rows, &frame).expect("prev leaves");
        let (prev_leaves, _) = Leaves::of(&prev_bytes).expect("open prev");

        // Case 1: completely unchanged rows.
        let fast_same = encode_leaves_fast(&prev_rows, Some((&prev_leaves, &prev_bytes)), &frame).expect("fast same");
        assert_eq!(fast_same.as_slice(), prev_bytes.as_slice(), "unchanged rows must match verbatim");

        // Case 2: 1 edited file (new stamp + new digest + toggled flags), in different push order.
        let mut edited_rows = Rows::new_in(&frame);
        edited_rows.push(crate::sweep::LeafKind::Slot, 0, "src/main.rs", stamp_3, id_c);
        edited_rows.push(crate::sweep::LeafKind::Slot, crate::sweep::MODULE | crate::sweep::AT_MOD_RS, "src/lib.rs", stamp_2, id_b2);
        edited_rows.push(crate::sweep::LeafKind::Manifest, 0, "Cargo.toml", stamp_1, id_a);
        let full_edited = Leaves::bytes_in(&edited_rows, &frame).expect("full edited");
        let fast_edited = encode_leaves_fast(&edited_rows, Some((&prev_leaves, &prev_bytes)), &frame).expect("fast edited");
        assert_eq!(fast_edited.as_slice(), full_edited.as_slice(), "1-file edited rows must match Leaves::bytes_in byte-for-byte");

        // Case 3: extra row (leaf set changed) falls back cleanly to full encode.
        let mut grown_rows = Rows::new_in(&frame);
        grown_rows.push(crate::sweep::LeafKind::Manifest, 0, "Cargo.toml", stamp_1, id_a);
        grown_rows.push(crate::sweep::LeafKind::Slot, crate::sweep::MODULE, "src/lib.rs", stamp_1, id_b);
        grown_rows.push(crate::sweep::LeafKind::Slot, 0, "src/main.rs", stamp_3, id_c);
        grown_rows.push(crate::sweep::LeafKind::Slot, 0, "src/new.rs", stamp_2, id_b2);
        let full_grown = Leaves::bytes_in(&grown_rows, &frame).expect("full grown");
        let fast_grown = encode_leaves_fast(&grown_rows, Some((&prev_leaves, &prev_bytes)), &frame).expect("fast grown");
        assert_eq!(fast_grown.as_slice(), full_grown.as_slice(), "grown leaf set must match Leaves::bytes_in byte-for-byte");
    }

    /// Pillar #4 `BER7`/`BEP7` compact codec + `BEXT` `TaskTable`: cold `save_edit_compact` and
    /// incremental `save_changes_compact` persist `BEXT` chunks into CAS rooted under
    /// `base_direct_index`, verify cleanly under both `Check::Store` and `Check::Hashed`
    /// (`open_whole_compact`), pass `verify_reach_roots`, and answer `Stored::header`,
    /// `Stored::planner_row`, `Stored::visit_rows`, and `load_answer` with exact round-trip parity.
    #[test]
    fn compact_bep7_ber7_save_edit_and_incremental_changes_roundtrip_with_bext_chunks() {
        use blaze_drive::cells::Cell;
        use blaze_drive::key::Tool;
        use blaze_drive::Kind;
        use blaze_engine::{Answer, Cause, Done, Edit, Engine, Everything, Gen, Phase, Planned, Row, Stage};

        let io = Io::simulated(SimWorld::new(88, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let clock = io.need_clock().expect("clock");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let wt_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_compact").expect("wt_compact")).expect("wt dir");
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 88 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
        let toolchain = blaze_toolchain::ToolchainId([2; 32]);
        let tools = Tools([Tool(ContentId([7; 32])); blaze_drive::key::KINDS]);
        let rows = Rows::new_in(frame);
        let journal = crate::journal_sweep::take(&cx, &fs, &wt_dir, home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
        let lines = crate::engine_lines::Lines::new_in(alloc).record();

        let file_a = Name::new(Kind::FileItems, ContentId::of("compact-file", b"a.rs"));
        let file_b = Name::new(Kind::FileItems, ContentId::of("compact-file", b"b.rs"));
        let task_a = Name::new(Kind::BodyCheck, ContentId::of("compact-task", b"a"));
        let task_b = Name::new(Kind::BodyCheck, ContentId::of("compact-task", b"b"));
        let src_a = ContentId::of("compact-src", b"a");
        let src_b = ContentId::of("compact-src", b"b");
        let cell_a = Cell([0x21; 16]);
        let phase = Phase::new(Stage::Bodies, 0);
        let rec_a = blaze_drive::key::content_key(b"compact-payload-a");
        let rec_b = blaze_drive::key::content_key(b"compact-payload-b");
        store.put(&cx, rec_a, b"compact-payload-a").expect("put rec_a");
        store.put(&cx, rec_b, b"compact-payload-b").expect("put rec_b");

        // 1. Cold compact commit via `save_edit_compact`.
        let mut cold = Kept::new_in(alloc);
        cold.answer = Answer::new_in(alloc);
        cold.answer.serial = Gen(1);
        cold.answer.by_file.entry(file_a).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(task_a);
        let mut defines_a = blaze_own::Vec::new_in(alloc);
        defines_a.push((cell_a, ContentId::of("val", b"a1")));
        cold.answer.rows.insert(task_a, Row {
            key: tools.key(task_a, &src_a),
            phase,
            file: file_a,
            source: src_a,
            out: rec_a.0,
            serial: Gen(1),
            defines: defines_a,
            reads: blaze_own::Vec::new_in(alloc),
            by_cell: blaze_own::Vec::new_in(alloc),
            findings: 0,
            inline: false,
            failed: false,
        });
        cold.causes.insert(task_a, (Gen(1), Cause::New));
        cold.records.insert(task_a, rec_a);

        let saved_cold = save_edit_compact(
            &cx,
            &mut store,
            &lent,
            "compact.test",
            toolchain,
            &tools,
            &cold,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1),
            None,
            &rows,
            &journal,
            alloc,
            frame,
            &[],
            (None, core::num::NonZeroU32::MIN),
            SaveBase::Skip,
        )
        .expect("save_edit_compact");
        lent.commit().expect("commit cold compact");

        let root_cold = open_root(&cx, &mut store, saved_cold.root, alloc).expect("store").expect("valid compact root");
        // D5 S4: the cold save writes a root-only root naming no pages; the rows
        // (BAS1) form carries the rows (asserted below through the attached rows).
        assert_eq!(root_cold.bits, 1, "root-only root");
        assert!(!root_cold.is_compact(), "root-only root is not compact");
        assert!(root_cold.task_chunks.is_empty(), "root-only root has no BEXT chunks");
        assert_eq!(root_cold.live_pages, 0, "root-only root names no live pages");
        let snap_cold = store.snapshot_in(alloc).expect("snap_cold");
        let headers_absent = Headers::Absent { since: Gen(1) };
        let rows_names = crate::engine_answer_rows::root_names_at("compact.test", frame);
        let rows_root_cold = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names.checkout.as_str())
            .expect("load_root")
            .expect("rows root pinned by the dual-write")
            .expect("rows root readable");
        let rows_cold = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_cold, alloc)
            .expect("load_rows")
            .expect("rows answer readable");
        let stored_hashed = Stored::new(&root_cold, &snap_cold, &headers_absent, Check::Hashed, alloc).with_rows(Some(rows_cold));
        let tasks_loaded = stored_hashed.task_table().expect("task_table").expect("compact task table");
        assert!(tasks_loaded.id_of(task_a).is_some(), "TaskTable must contain task_a");
        let hdr_a = stored_hashed.header(task_a).expect("header").expect("task_a header");
        assert_eq!(hdr_a.record, Some(rec_a));
        let pr_a = stored_hashed.planner_row(task_a, alloc).expect("planner_row").expect("task_a row");
        assert_eq!(pr_a.out, rec_a.0);

        let ans_cold = stored_hashed.answer();
        assert_eq!(ans_cold.rows.len(), 1, "the rows-materialized cold answer");
        assert!(ans_cold.rows.get(&task_a).is_some(), "task_a materialized");

        let ptr_cold = load_pointer(&cx, &mut store, "compact.test").expect("store reads").expect("pointer").expect("valid pointer");
        let (decoded_cold, decoded_root_cold) = load_answer(&cx, &mut store, &ptr_cold, alloc).expect("store").expect("decode cold");
        assert_eq!(decoded_cold.answer.rows.len(), 1, "the rows form carries the cold row");
        assert!(decoded_root_cold.files.contains_key(&file_a), "the root keeps the file plan");
        assert_eq!(decoded_cold.records.get(&task_a).copied(), Some(rec_a), "the rows form keeps the record");

        // 2. Incremental compact commit via `save_changes_compact` adding a new file + task_b.
        let rows_root_cold2 = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names.checkout.as_str())
            .expect("load_root again")
            .expect("rows root pinned")
            .expect("rows root readable");
        let rows_cold2 = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_cold2, alloc)
            .expect("load_rows again")
            .expect("rows answer readable");
        let stored_store = Stored::new(&root_cold, &snap_cold, &headers_absent, Check::Store, alloc).with_rows(Some(rows_cold2));
        let planned_b = [Planned { name: task_b, phase, file: file_b, source: src_b }];
        let edit = Edit { files: &[(file_b, &planned_b)] };
        let mut eng = Engine::new_in(tools, stored_store.answer(), &edit, Everything, blaze_engine::Plant::None, alloc).expect("engine");
        assert_eq!(eng.next_phase().expect("phase"), Some(phase));
        let mut batch = blaze_engine::Buffer::new_in(alloc);
        let mut inc_records = blaze_own::BTreeMap::new_in(alloc);
        for task in eng.tasks() {
            batch.done.push(Done {
                name: task.planned.name,
                key: task.key,
                out: rec_b.0,
                defines: blaze_own::Vec::new_in(alloc),
                reads: blaze_own::Vec::new_in(alloc),
                findings: 0,
                failed: false,
            });
            inc_records.insert(task.planned.name, rec_b);
        }
        eng.merge(core::slice::from_mut(&mut batch)).expect("merge");
        assert_eq!(eng.next_phase().expect("settled"), None);
        let blaze_engine::Finished { answer: edit_answer, causes: edit_causes, .. } = eng.finish().expect("finish");

        let inc = Kept::after(blaze_own::BTreeMap::new_in(alloc), edit_answer, &edit_causes, inc_records);
        let saved_inc = save_changes_compact(
            &cx,
            &mut store,
            &lent,
            "compact.test",
            toolchain,
            &tools,
            &inc,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1),
            &stored_store,
            &rows,
            &journal,
            alloc,
            frame,
            &[],
            (Some(saved_cold.root), core::num::NonZeroU32::MIN),
            SaveBase::Skip,
            LastSaveHint::NONE,
        )
        .expect("save_changes_compact");
        lent.commit().expect("commit incremental compact");

        let root_inc = open_root(&cx, &mut store, saved_inc.root, alloc).expect("store").expect("valid incremental compact root");
        assert_eq!(root_inc.bits, 1, "delta root-only root");
        assert_eq!(root_inc.live_pages, 0, "delta root names no pages");
        let snap_inc = store.snapshot_in(alloc).expect("snap_inc");
        let rows_root_inc = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names.checkout.as_str())
            .expect("load_root inc")
            .expect("rows root pinned")
            .expect("rows root readable");
        let rows_inc = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_inc, alloc)
            .expect("load_rows inc")
            .expect("rows answer readable");
        let stored_inc = Stored::new(&root_inc, &snap_inc, &headers_absent, Check::Hashed, alloc).with_rows(Some(rows_inc));
        let ans_inc = stored_inc.answer();
        assert_eq!(ans_inc.rows.len(), 2, "both rows materialized from the rows form");
        assert_eq!(ans_inc.rows.get(&task_a).expect("task_a row").out, rec_a.0);
        assert_eq!(ans_inc.rows.get(&task_b).expect("task_b row").out, rec_b.0);

        let ptr_inc = load_pointer(&cx, &mut store, "compact.test").expect("store reads").expect("pointer").expect("valid pointer");
        let (decoded_inc, decoded_root_inc) = load_answer(&cx, &mut store, &ptr_inc, alloc).expect("store").expect("decode inc");
        assert_eq!(decoded_inc.answer.rows.len(), 2, "the rows form carries both rows after the delta");
        assert!(decoded_root_inc.files.contains_key(&file_a), "root keeps file_a plan");
        assert!(decoded_root_inc.files.contains_key(&file_b), "root keeps file_b plan");
        assert_eq!(decoded_inc.records.get(&task_a).copied(), Some(rec_a));
        assert_eq!(decoded_inc.records.get(&task_b).copied(), Some(rec_b));
    }

    /// D5 S1 oracle: `save` dual-writes the rows (BAS1) form beside the page form, and
    /// the rows form re-reads whole (cold) and delta (incremental) answers with the same
    /// rows and records the page form kept.
    #[test]
    fn rows_form_dual_write_roundtrips_whole_and_delta() {
        use blaze_drive::cells::Cell;
        use blaze_drive::key::Tool;
        use blaze_drive::Kind;
        use blaze_engine::{Answer, Cause, Done, Edit, Engine, Everything, Gen, Phase, Planned, Row, Stage};

        let io = Io::simulated(SimWorld::new(77, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let clock = io.need_clock().expect("clock");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let wt_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_rows").expect("wt_rows")).expect("wt dir");
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 77 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
        let toolchain = blaze_toolchain::ToolchainId([2; 32]);
        let tools = Tools([Tool(ContentId([7; 32])); blaze_drive::key::KINDS]);
        let rows = Rows::new_in(frame);
        let journal = crate::journal_sweep::take(&cx, &fs, &wt_dir, home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
        let lines = crate::engine_lines::Lines::new_in(alloc).record();

        let file_a = Name::new(Kind::FileItems, ContentId::of("rows-file", b"a.rs"));
        let file_b = Name::new(Kind::FileItems, ContentId::of("rows-file", b"b.rs"));
        let task_a = Name::new(Kind::BodyCheck, ContentId::of("rows-task", b"a"));
        let task_b = Name::new(Kind::BodyCheck, ContentId::of("rows-task", b"b"));
        let src_a = ContentId::of("rows-src", b"a");
        let src_b = ContentId::of("rows-src", b"b");
        let cell_a = Cell([0x21; 16]);
        let phase = Phase::new(Stage::Bodies, 0);
        let rec_a = blaze_drive::key::content_key(b"rows-payload-a");
        let rec_b = blaze_drive::key::content_key(b"rows-payload-b");
        store.put(&cx, rec_a, b"rows-payload-a").expect("put rec_a");
        store.put(&cx, rec_b, b"rows-payload-b").expect("put rec_b");

        let mut cold = Kept::new_in(alloc);
        cold.answer = Answer::new_in(alloc);
        cold.answer.serial = Gen(1);
        cold.answer.by_file.entry(file_a).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(task_a);
        let mut defines_a = blaze_own::Vec::new_in(alloc);
        defines_a.push((cell_a, ContentId::of("val", b"a1")));
        cold.answer.rows.insert(task_a, Row {
            key: tools.key(task_a, &src_a),
            phase,
            file: file_a,
            source: src_a,
            out: rec_a.0,
            serial: Gen(1),
            defines: defines_a,
            reads: blaze_own::Vec::new_in(alloc),
            by_cell: blaze_own::Vec::new_in(alloc),
            findings: 0,
            inline: false,
            failed: false,
        });
        cold.causes.insert(task_a, (Gen(1), Cause::New));
        cold.records.insert(task_a, rec_a);

        let saved_cold = save_edit_compact(
            &cx, &mut store, &lent, "compact.test", toolchain, &tools, &cold,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1), None, &rows, &journal, alloc, frame, &[],
            (None, core::num::NonZeroU32::MIN), SaveBase::Skip,
        )
        .expect("save_edit_compact");
        lent.commit().expect("commit cold");

        let names = crate::engine_answer_rows::root_names_at("compact.test", frame);
        let root_cold_rows = crate::engine_answer_rows::load_root(&cx, &mut store, names.checkout.as_str())
            .expect("load_root")
            .expect("rows root pinned by the dual-write")
            .expect("rows root readable");
        let rows_cold = crate::engine_answer_rows::load_rows(&cx, &mut store, &root_cold_rows, alloc)
            .expect("load_rows")
            .expect("rows answer readable");
        let task_a_id = rows_cold.view().task(&task_a).expect("task_a in the rows answer");
        let row_a = rows_cold.view().row(task_a_id).expect("task_a row");
        assert_eq!(row_a.record(), rec_a, "the rows form kept task_a's record");
        assert_eq!(row_a.serial().0, 1, "the cold rows answer stands at serial 1");

        let root_cold = open_root(&cx, &mut store, saved_cold.root, alloc).expect("store").expect("valid compact root");
        let snap_cold = store.snapshot_in(alloc).expect("snap_cold");
        let headers_absent = Headers::Absent { since: Gen(1) };
        // D5 S4: the cold save wrote a root-only root (no pages); the rows form,
        // attached as a production open attaches it, is the stored source.
        assert_eq!(root_cold.bits, 1, "root-only root");
        assert_eq!(root_cold.live_pages, 0, "root-only root names no live pages");
        let stored_store = Stored::new(&root_cold, &snap_cold, &headers_absent, Check::Store, alloc).with_rows(Some(rows_cold));
        let planned_b = [Planned { name: task_b, phase, file: file_b, source: src_b }];
        let edit = Edit { files: &[(file_b, &planned_b)] };
        let mut eng = Engine::new_in(tools, stored_store.answer(), &edit, Everything, blaze_engine::Plant::None, alloc).expect("engine");
        assert_eq!(eng.next_phase().expect("phase"), Some(phase));
        let mut batch = blaze_engine::Buffer::new_in(alloc);
        let mut inc_records = blaze_own::BTreeMap::new_in(alloc);
        for task in eng.tasks() {
            batch.done.push(Done {
                name: task.planned.name,
                key: task.key,
                out: rec_b.0,
                defines: blaze_own::Vec::new_in(alloc),
                reads: blaze_own::Vec::new_in(alloc),
                findings: 0,
                failed: false,
            });
            inc_records.insert(task.planned.name, rec_b);
        }
        eng.merge(core::slice::from_mut(&mut batch)).expect("merge");
        assert_eq!(eng.next_phase().expect("settled"), None);
        let blaze_engine::Finished { answer: edit_answer, causes: edit_causes, .. } = eng.finish().expect("finish");

        let inc = Kept::after(blaze_own::BTreeMap::new_in(alloc), edit_answer, &edit_causes, inc_records);
        let saved_inc = save_changes_compact(
            &cx, &mut store, &lent, "compact.test", toolchain, &tools, &inc,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1), &stored_store, &rows, &journal, alloc, frame, &[],
            (Some(saved_cold.root), core::num::NonZeroU32::MIN), SaveBase::Skip, LastSaveHint::NONE,
        )
        .expect("save_changes_compact");
        let _ = saved_inc;
        lent.commit().expect("commit incremental");

        let root_inc_rows = crate::engine_answer_rows::load_root(&cx, &mut store, names.checkout.as_str())
            .expect("load_root")
            .expect("rows root pinned by the dual-write")
            .expect("rows root readable");
        let rows_inc = crate::engine_answer_rows::load_rows(&cx, &mut store, &root_inc_rows, alloc)
            .expect("load_rows")
            .expect("rows answer readable");
        let task_b_id = rows_inc.view().task(&task_b).expect("task_b in the rows answer after the delta");
        let row_b = rows_inc.view().row(task_b_id).expect("task_b row");
        assert_eq!(row_b.record(), rec_b, "the delta put task_b's record");
        assert!(row_b.serial().0 > 1, "the delta row stands from a later serial than the cold base");
        let task_a_id = rows_inc.view().task(&task_a).expect("task_a carried in the rows answer");
        assert_eq!(rows_inc.view().row(task_a_id).expect("task_a row").record(), rec_a, "the delta carried task_a's record");
        // S2: `Stored::answer` materializes from the rows form when attached. The page
        // form's answer is lazy (rows on demand), so compare the materialized rows
        // against the fixture's known rows instead of the paged map.
        let ans_rows = blaze_engine::Answer::from_rows(rows_inc.view(), alloc)
            .expect("materialize the rows answer")
            .expect("faithful (no rowless owed task)");
        assert_eq!(ans_rows.serial, Gen(2), "the rows-materialized serial is the delta's serial");
        assert_eq!(ans_rows.rows.len(), 2, "both fixture rows materialized");
        let row_a = ans_rows.rows.get(&task_a).expect("task_a materialized");
        assert_eq!(row_a.key, tools.key(task_a, &src_a), "task_a key");
        assert_eq!(row_a.out, rec_a.0, "task_a out");
        assert_eq!(row_a.file, file_a, "task_a file");
        assert_eq!(row_a.source, src_a, "task_a source");
        assert!(row_a.reads.is_empty(), "task_a reads");
        assert_eq!(row_a.defines.len(), 1, "task_a defines");
        assert_eq!(row_a.defines[0].0, cell_a, "task_a define cell");
        let row_b = ans_rows.rows.get(&task_b).expect("task_b materialized");
        assert_eq!(row_b.out, rec_b.0, "task_b out");
        assert_eq!(row_b.file, file_b, "task_b file");
        assert_eq!(row_b.source, src_b, "task_b source");
        assert_eq!(ans_rows.by_file.get(&file_a).map(|v| &v[..]), Some(&[task_a][..]), "file_a plan");
        assert_eq!(ans_rows.by_file.get(&file_b).map(|v| &v[..]), Some(&[task_b][..]), "file_b plan");
        assert!(ans_rows.owed_tasks.is_empty() && ans_rows.owed_cells.is_empty(), "nothing owed");
        // S3 Stored-level reads: header and planner row from the rows form.
        let root_inc = open_root(&cx, &mut store, saved_inc.root, alloc).expect("store").expect("valid root");
        let snap_inc = store.snapshot_in(alloc).expect("snap_inc");
        let stored_bas1 = Stored::new(&root_inc, &snap_inc, &headers_absent, Check::Store, alloc).with_rows(Some(rows_inc));
        use blaze_engine::StoredPages as _;
        let hdr = stored_bas1.header(task_a).expect("header").expect("task_a header");
        assert_eq!(hdr.record, Some(rec_a), "rows header record");
        assert_eq!(hdr.reads, 0, "rows header reads");
        assert_eq!(hdr.defines, 1, "rows header defines");
        assert_eq!(hdr.facts.key, row_a.key, "rows header facts key");
        assert_eq!(root_inc.bits, 1, "delta root-only root");
        assert_eq!(root_inc.live_pages, 0, "delta root names no pages");
        let prow = stored_bas1.planner_row(task_a, alloc).expect("planner row").expect("task_a planner row");
        assert_eq!(prow.out, rec_a.0, "planner row out");
        assert_eq!(prow.file, file_a, "planner row file");
        assert_eq!(prow.defines.len(), 1, "planner row defines");
    }
    /// Guards Rule 21 on `adopt_certified`: when adopting a flat compact (`BER7` + `BEXT`) root
    /// whose source pointer's `beside_key` is absent, `adopt_certified` must still include
    /// `root_dir.task_chunks` in `base_direct`, producing byte-identical `beside_key(new_key)` to
    /// `save_edit` (no `TwoValues` conflict and no unpinned `BEXT` task chunks).
    #[test]
    fn adopt_certified_flat_compact_without_old_beside_preserves_task_chunks() {
        use blaze_drive::{Kind, Tool};
        use blaze_engine::{Cause, Gen, Phase, Row, Stage};

        let io = Io::simulated(SimWorld::new(59, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let clock = io.need_clock().expect("clock");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let wt_a_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_a").expect("wt_a")).expect("open wt_a");
        let wt_b_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_b").expect("wt_b")).expect("open wt_b");
        let manifest_bytes = b"[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
        let lock_bytes = b"version = 4\n\n[[package]]\nname = \"demo\"\nversion = \"0.1.0\"\n";
        for dir in [&wt_a_dir, &wt_b_dir] {
            dir.publish(&cx, &bstd::path::Path::new("Cargo.toml").expect("manifest"), bstd::fs::Content::bytes(manifest_bytes), bstd::fs::Durable::No).expect("write Cargo.toml");
            dir.publish(&cx, &bstd::path::Path::new("Cargo.lock").expect("lock"), bstd::fs::Content::bytes(lock_bytes), bstd::fs::Durable::No).expect("write Cargo.lock");
        }
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 59 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
        let tools = Tools([Tool(ContentId([9; 32])); blaze_drive::key::KINDS]);
        let toolchain = blaze_toolchain::ToolchainId([3; 32]);
        let journal = crate::journal_sweep::take(&cx, &fs, &wt_a_dir, home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
        let lines = crate::engine_lines::Lines::new_in(alloc).record();

        let mut rows = Rows::new_in(frame);
        rows.workspace = Workspace::of_lock(lock_bytes, frame);
        let manifest_path = u32::try_from(rows.names.push("Cargo.toml")).expect("path idx");
        let lock_path = u32::try_from(rows.names.push("Cargo.lock")).expect("path idx");
        rows.rows.push(crate::sweep::Leaf {
            kind: crate::sweep::LeafKind::Manifest,
            flags: 0,
            path: manifest_path,
            stamp: None,
            id: ContentId::of(crate::sweep::FILE_DOMAIN, manifest_bytes),
        });
        rows.rows.push(crate::sweep::Leaf {
            kind: crate::sweep::LeafKind::Manifest,
            flags: 0,
            path: lock_path,
            stamp: None,
            id: ContentId::of(crate::sweep::FILE_DOMAIN, lock_bytes),
        });

        let payload = blaze_drive::key::content_key(b"compact-adopt-payload");
        store.put(&cx, payload, b"compact-adopt-payload").expect("put payload");
        let mut cold = Kept::new_in(alloc);
        cold.answer.serial = Gen(1);
        let file = Name::new(Kind::FileItems, ContentId::of("adopt compact file", b"lib.rs"));
        let task = Name::new(Kind::BodyCheck, ContentId::of("adopt compact body", b"f"));
        let src = ContentId::of("adopt compact src", b"v1");
        cold.answer.by_file.entry(file).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(task);
        cold.answer.rows.insert(task, Row {
            key: tools.key(task, &src),
            phase: Phase::new(Stage::Bodies, 0),
            file,
            source: src,
            out: payload.0,
            serial: Gen(1),
            defines: blaze_own::Vec::new_in(alloc),
            reads: blaze_own::Vec::new_in(alloc),
            by_cell: blaze_own::Vec::new_in(alloc),
            findings: 0,
            inline: false,
            failed: false,
        });
        cold.causes.insert(task, (Gen(1), Cause::New));
        cold.records.insert(task, payload);

        let wt_a_root = root_name("/wt_a_compact", frame);
        let wt_b_root = root_name("/wt_b_compact", frame);
        let saved = save_edit(
            &cx, &mut store, &lent, wt_a_root.as_str(), toolchain, &tools, &cold,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1), None, &rows, &journal, alloc, frame, &[],
            (None, core::num::NonZeroU32::MIN), SaveBase::Keep,
        ).expect("save wt_a compact");
        lent.commit().expect("commit wt_a compact");

        let mut loaded = open_base_for_tools(&cx, &mut store, &lent, &wt_b_dir, &tools, None, true, alloc, frame)
            .expect("open base")
            .expect("found base");
        // D5 S4: the saved base is a root-only root (no pages, no BEXT chunks);
        // adopt must still rebuild save's base_direct beside index byte-identically.
        assert_eq!(loaded.root.bits, 1, "root-only adopted root");
        assert!(loaded.root.task_chunks.is_empty(), "root-only root has no BEXT chunks");
        // Force the `else if !root_dir.is_radix()` branch where `old_beside` is absent while
        // `new_key == saved.pointer_key` collides with `wt_a`'s committed `beside_key`.
        loaded.pointer.key = Key(ContentId([0xaa; 32]));
        let adopted = adopt_certified(
            &cx, &mut store, &lent, wt_b_root.as_str(), &loaded.pointer, &loaded.root,
            loaded.aux, &rows, &journal, alloc, frame,
        ).expect("adopt_certified without old_beside must match save's base_direct_index");
        assert_eq!(adopted, Some(saved.pointer_key));
    }

    /// Rule 21: `scoped_root_name` produces strictly disjoint roots for `--lib`, `--test <name>`,
    /// `--bin <name>`, combined target filters, and unfiltered `-p <pkg>` test scopes so target-
    /// scoped checks never collide or pollute each other's stored answers.
    #[test]
    fn scoped_root_name_separates_lib_test_and_bin_target_scopes() {
        use crate::engine_check::CheckScope;
        let frame = Frame::with_reserve(128 << 10, blaze_mem::Tag::Query).expect("frame");
        let whole = scoped_root_name("/ws", CheckScope::Whole, &frame);
        let all_pkg = scoped_root_name(
            "/ws",
            CheckScope::Test { packages: &["blaze-ladder"], bin: None, bin_roots: &[] },
            &frame,
        );
        let only_lib = scoped_root_name(
            "/ws",
            CheckScope::Test { packages: &["blaze-ladder"], bin: None, bin_roots: &["crates/blaze-ladder/src/lib.rs"] },
            &frame,
        );
        let only_test_a = scoped_root_name(
            "/ws",
            CheckScope::Test { packages: &["blaze-ladder"], bin: None, bin_roots: &["crates/blaze-ladder/tests/a.rs"] },
            &frame,
        );
        let only_test_b = scoped_root_name(
            "/ws",
            CheckScope::Test { packages: &["blaze-ladder"], bin: None, bin_roots: &["crates/blaze-ladder/tests/b.rs"] },
            &frame,
        );
        let lib_and_a = scoped_root_name(
            "/ws",
            CheckScope::Test {
                packages: &["blaze-ladder"],
                bin: None,
                bin_roots: &["crates/blaze-ladder/src/lib.rs", "crates/blaze-ladder/tests/a.rs"],
            },
            &frame,
        );
        let only_bin = scoped_root_name(
            "/ws",
            CheckScope::Test {
                packages: &["blaze-ladder"],
                bin: Some("tool"),
                bin_roots: &["crates/blaze-ladder/src/bin/tool.rs"],
            },
            &frame,
        );
        let roots = [
            whole.as_str(),
            all_pkg.as_str(),
            only_lib.as_str(),
            only_test_a.as_str(),
            only_test_b.as_str(),
            lib_and_a.as_str(),
            only_bin.as_str(),
        ];
        for (i, a) in roots.iter().enumerate() {
            assert!(is_checkout_root(a, whole.as_str()), "scoped root `{a}` must stay under checkout prefix");
            for (j, b) in roots.iter().enumerate() {
                if i != j {
                    assert_ne!(a, b, "target scopes {i} and {j} must not collide");
                }
            }
        }
    }

    /// Dirty-only answer pages (with planted control): on a multi-cell compact `BER7`/`BEP7`
    /// answer, re-running one task whose read blooms did not change (including `ModBloom::ALL`
    /// wildcard reads) via `insert_changed_reader_bloom` writes ONLY the task's own dirty content
    /// page(s) and zero clean reader pages; the planted control (unconditional
    /// `insert_reader_bloom`) dirties and rewrites the clean reader pages.
    #[test]
    fn dirty_only_answer_pages_skip_unchanged_and_wildcard_reader_blooms() {
        use blaze_drive::cells::Cell;
        use blaze_drive::key::Tool;
        use blaze_drive::Kind;
        use blaze_engine::{Answer, Cause, CellId, Done, Edit, Engine, Everything, Gen, ModBloom, Phase, Planned, Row, Stage};

        let io = Io::simulated(SimWorld::new(91, Limits::USUAL));
        let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
        let fs = io.need_fs().expect("fs");
        let clock = io.need_clock().expect("clock");
        let err = io.need_err().expect("err");
        let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
        let wt_dir = fs.open_dir(&cx, &bstd::path::Path::new("wt_dirty_pages").expect("wt_dirty_pages")).expect("wt dir");
        let heap = blaze_own::testing::heap();
        let alloc = heap.shared();
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 91 }, heap.alloc()).expect("store");
        let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
        let toolchain = blaze_toolchain::ToolchainId([4; 32]);
        let tools = Tools([Tool(ContentId([5; 32])); blaze_drive::key::KINDS]);
        let rows = Rows::new_in(frame);
        let journal = crate::journal_sweep::take(&cx, &fs, &wt_dir, home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
        let lines = crate::engine_lines::Lines::new_in(alloc).record();

        let file_a = Name::new(Kind::FileItems, ContentId::of("dp-file", b"a.rs"));
        let task_reader = Name::new(Kind::BodyCheck, ContentId::of("dp-task", b"reader"));
        let src_v1 = ContentId::of("dp-src", b"v1");
        let src_v2 = ContentId::of("dp-src", b"v2");
        let rec_v1 = blaze_drive::key::content_key(b"dp-payload-v1");
        let rec_v2 = blaze_drive::key::content_key(b"dp-payload-v2");
        store.put(&cx, rec_v1, b"dp-payload-v1").expect("put rec_v1");
        store.put(&cx, rec_v2, b"dp-payload-v2").expect("put rec_v2");

        // Create 16 distinct producer cells: half narrowed with a non-ALL bloom, half wildcard
        // (`ModBloom::ALL`, omitted on disk).
        let mut cell_ids: blaze_own::Vec<CellId, &Frame> = blaze_own::Vec::new_in(frame);
        let mut reader_pairs: blaze_engine::SVec<'_, (CellId, Name)> = blaze_own::Vec::new_in(alloc);
        let mut cold = Kept::new_in(alloc);
        cold.answer = Answer::new_in(alloc);
        cold.answer.serial = Gen(1);
        let mut reads_v1 = blaze_own::Vec::new_in(alloc);
        for i in 0u8..16 {
            let prod_file = Name::new(Kind::FileItems, ContentId::of("dp-pfile", &[i]));
            let prod = Name::new(Kind::CrateScope, ContentId::of("dp-prod", &[i]));
            let psrc = ContentId::of("dp-psrc", &[i]);
            let pval = ContentId::of("dp-pval", &[i]);
            let cell = Cell([i.wrapping_add(1); 16]);
            let cid = CellId { of: prod, cell };
            cell_ids.push(cid);
            cold.answer.by_file.entry(prod_file).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(prod);
            let mut defs = blaze_own::Vec::new_in(alloc);
            defs.push((cell, pval));
            cold.answer.cells.insert(cid, (pval, Gen(1)));
            cold.answer.rows.insert(prod, Row {
                key: tools.key(prod, &psrc),
                phase: Phase::new(Stage::Names, 0),
                file: prod_file,
                source: psrc,
                out: pval,
                serial: Gen(1),
                defines: defs,
                reads: blaze_own::Vec::new_in(alloc),
                by_cell: blaze_own::Vec::new_in(alloc),
                findings: 0,
                inline: false,
                failed: false,
            });
            cold.causes.insert(prod, (Gen(1), Cause::New));
            reader_pairs.push((cid, task_reader));
            reads_v1.push((cid, pval));
            if i < 8 {
                let bloom = ModBloom(1u128 << u32::from(i));
                assert!(insert_changed_reader_bloom(&mut cold.answer, None, cid, task_reader, bloom).expect("cold bloom"));
            } else {
                assert!(!insert_changed_reader_bloom(&mut cold.answer, None, cid, task_reader, ModBloom::ALL).expect("cold all"));
            }
        }
        cold.answer.readers = blaze_engine::engine::Readers::from_pairs(reader_pairs, alloc);
        cold.answer.by_file.entry(file_a).or_insert_with(|| blaze_own::Vec::new_in(alloc)).push(task_reader);
        cold.answer.rows.insert(task_reader, Row {
            key: tools.key(task_reader, &src_v1),
            phase: Phase::new(Stage::Bodies, 0),
            file: file_a,
            source: src_v1,
            out: rec_v1.0,
            serial: Gen(1),
            defines: blaze_own::Vec::new_in(alloc),
            reads: reads_v1,
            by_cell: blaze_own::Vec::new_in(alloc),
            findings: 0,
            inline: false,
            failed: false,
        });
        cold.causes.insert(task_reader, (Gen(1), Cause::New));
        cold.records.insert(task_reader, rec_v1);

        let saved_cold = save_edit_compact(
            &cx, &mut store, &lent, "dirty.pages.test", toolchain, &tools, &cold,
            Printed { names: true, bodies_whole: true, replayable: true },
            (lines.0, &lines.1), None, &rows, &journal, alloc, frame, &[],
            (None, core::num::NonZeroU32::MIN), SaveBase::Skip,
        ).expect("save cold");
        lent.commit().expect("commit cold");

        let root_cold = open_root(&cx, &mut store, saved_cold.root, alloc).expect("store").expect("root_cold");
        let snap_cold = store.snapshot_in(alloc).expect("snap_cold");
        let headers_absent = Headers::Absent { since: Gen(1) };
        // D5 S5: the rows form keeps no blooms; reader_bloom is always None (the
        // superset wake), and bloom change detection against the stored answer
        // narrows to the cold rule below.
        let rows_names_dirty = crate::engine_answer_rows::root_names_at("dirty.pages.test", frame);
        let rows_root_dirty = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names_dirty.checkout.as_str())
            .expect("load_root")
            .expect("rows root pinned")
            .expect("rows root readable");
        let rows_dirty = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_dirty, alloc)
            .expect("load_rows")
            .expect("rows answer readable");
        let stored = Stored::new(&root_cold, &snap_cold, &headers_absent, Check::Store, alloc).with_rows(Some(rows_dirty));
        assert_eq!(stored.reader_bloom(cell_ids[0], task_reader).expect("read narrow"), None, "rows form keeps no blooms");
        assert_eq!(stored.reader_bloom(cell_ids[8], task_reader).expect("read wildcard"), None);
        // Changed-bloom detection against a rows-form stored answer (prev always
        // None): narrow blooms always insert, ALL never does (cold rule).
        {
            let mut probe = stored.answer();
            assert!(insert_changed_reader_bloom(&mut probe, Some(&stored), cell_ids[0], task_reader, ModBloom(1u128)).expect("narrow recorded"));
            assert!(!insert_changed_reader_bloom(&mut probe, Some(&stored), cell_ids[8], task_reader, ModBloom::ALL).expect("same wildcard"));
            assert!(insert_changed_reader_bloom(&mut probe, Some(&stored), cell_ids[0], task_reader, ModBloom(1u128 << 5)).expect("changed narrow"));
            assert!(!insert_changed_reader_bloom(&mut probe, Some(&stored), cell_ids[1], task_reader, ModBloom::ALL).expect("widen to wildcard"));
            assert!(insert_changed_reader_bloom(&mut probe, Some(&stored), cell_ids[8], task_reader, ModBloom(1u128 << 9)).expect("narrow from wildcard"));
        }
    }
}

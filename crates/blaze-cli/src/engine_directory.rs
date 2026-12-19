//! The stored answer's directory record (D5 S5: moved from blaze-engine
//! `pages.rs`, whose page form is deleted): the root record the pointer names,
//! its flat/radix decode, and the root-only encode. The rows (BAS1) form
//! carries every row/cell/reader; this record keeps the directory (files with
//! plan digests, places, units, findings, owed plans, serial).

use core::fmt;

use blaze_drive::cells::Cell;
use blaze_drive::key::{Key, Kind, Name, content_key};
use blaze_id::ContentId;
use blaze_own::{BTreeMap, BTreeSet, SharedAlloc, Vec};

use blaze_engine::{Answer, Cause, CellId, Check, Entered, Gen, Got, Kept, PagesError, Phase, Planned, Row, SMap, SVec, Sealed, Stage, StoreProof, Tools, Torn};

pub const PAGE_BYTES: u64 = 32 << 10;
pub use blaze_engine::MOST_BITS;

/// Which page of a root of `bits` holds `name`: its subject's leading bits.

pub use blaze_engine::page_of;

/// The bit count for a table of `bytes` of pages.

pub fn readers_slot(id: &CellId) -> Name {
    let word = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
    let mut subject = id.of.subject.0;
    let mut h = word(&subject[..8]) ^ (id.of.kind as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= word(&id.cell.0[..8]).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= word(&id.cell.0[8..]).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    subject[..8].copy_from_slice(&h.to_be_bytes());
    Name::new(id.of.kind, ContentId(subject))
}

/// Number of pages in each half of a `BER6` root (`1 << (bits - 1)` for `bits >= 1`).
#[inline]
pub const fn half_pages(bits: u8) -> u32 {
    if bits == 0 {
        1
    } else {
        1u32 << (bits - 1)
    }
}

/// Which page of a `BER6` root of `bits` (`>= 1`) holds a content entry (`ROWS`, `CELLS`,
/// `OWED_CELLS`, `OWED_TASKS`, `FILES`, `CAUSES`, `RECORDS`) for `name`: always in the lower
/// half `0 .. (1 << (bits - 1))`.
#[inline]
pub fn content_page_of(name: Name, bits: u8) -> u32 {
    page_of(name, bits.saturating_sub(1))
}

/// Which page of a `BER6` root of `bits` (`>= 1`) holds a `READERS` entry for `slot` (computed
/// via [`readers_slot`]): always in the upper half `(1 << (bits - 1)) .. (1 << bits)`.
#[inline]
pub fn readers_slot_page_of(slot: Name, bits: u8) -> u32 {
    let half_bits = bits.saturating_sub(1).min(MOST_BITS - 1);
    (1u32 << half_bits) + page_of(slot, half_bits)
}

/// Which page of a `BER6` root of `bits` (`>= 1`) holds `id`'s `READERS` entry: always in the
/// upper half `(1 << (bits - 1)) .. (1 << bits)`.
#[inline]
pub fn readers_page_of(id: &CellId, bits: u8) -> u32 {
    readers_slot_page_of(readers_slot(id), bits)
}

/// Which page of a `BER6` root of `bits` (`>= 1`) answers `ask` for `name`:
/// - [`Ask::Readers`](blaze_engine::Ask::Readers): upper half via [`readers_slot_page_of`] (`name` is
///   `readers_slot(&id)`);
/// - [`Ask::Witness`](blaze_engine::Ask::Witness): full `0 .. (1 << bits)` space via [`page_of`]
///   (`name` is a synthetic page witness);
/// - every other ask: lower half via [`content_page_of`].
#[inline]
pub fn page_for_ask(name: Name, ask: blaze_engine::Ask, bits: u8) -> u32 {
    match ask {
        blaze_engine::Ask::Readers => readers_slot_page_of(name, bits),
        blaze_engine::Ask::Witness => page_of(name, bits),
        _ => content_page_of(name, bits),
    }
}

/// Partitioned `BER6` bit count for `total` estimated `BEP6` bytes (always in `1..=MOST_BITS`):
/// keeps `old` while its per-half bit count stays in `bits_kept`'s hysteresis band, giving
/// The bit count for a table of `bytes` of pages.
pub fn bits_for(bytes: u64) -> u8 {
    let mut bits = 0;
    while bits < MOST_BITS && bytes > PAGE_BYTES << bits {
        bits += 1;
    }
    bits
}

/// The bits a table of about `bytes` is paged by, given the bits it was paged by: kept while
/// they are within two of what its size asks (each page between a quarter of and
/// [`PAGE_BYTES`] on average), so a table near a boundary is not paged again whole each command.
pub fn bits_kept(bytes: u64, old: Option<u8>) -> u8 {
    let need = bits_for(bytes);
    match old {
        Some(old) if old >= need && old <= need.saturating_add(2) => old,
        _ => need,
    }
}

/// content `1 << (bits - 1)` pages and `READERS` `1 << (bits - 1)` pages.
#[inline]
pub fn bits_kept_partitioned(total: u64, old: Option<u8>) -> u8 {
    let old_half = old.map(|b| b.saturating_sub(1));
    let half = bits_kept(total, old_half).min(MOST_BITS - 1);
    half + 1
}

/// The root's form. `BER6` partitioned `BEP6` pages into lower-half content and upper-half
/// `READERS`; `BER7` adds global chunked [`TaskTable`] (`BEXT`) chunk keys and the compact SoA
/// `BEP7` page format (with `ROOT_FLAG_COMPACT`) alongside lazy radix directory overlays. A `BER6`
/// (or older) root is a [`PagesError::Magic`], reported at `open_root` and rebuilt cleanly
/// (Rule 3, Rule 24, Rule 26).

pub const ROOT_MAGIC: &[u8; 4] = b"BER7";
/// Leaf-shard form of a 2-level radix answer root: 256 page keys (8,192 bytes + 9-byte header).
pub const RADIX_SHARD_MAGIC: &[u8; 4] = b"BEX1";
/// File-directory shard form of a radix answer root (16 shards by subject's leading nibble).
pub const FILE_SHARD_MAGIC: &[u8; 4] = b"BEF1";
/// File-places sub-record form of a radix answer root.
pub const PLACES_MAGIC: &[u8; 4] = b"BEPL";
/// Units-and-findings summary sub-record form of a radix answer root.
pub const SUMMARY_MAGIC: &[u8; 4] = b"BES1";

/// Bits addressed inside one radix leaf shard (`1 << 8 = 256` page keys = 8 KiB).
pub const RADIX_LEAF_BITS: u8 = 8;
/// Number of page slots per radix leaf shard (`256`).
pub const RADIX_LEAF_PAGES: usize = 1 << RADIX_LEAF_BITS;
/// Maximum `bits` kept inline as a flat root (`<= 512` pages = `<= 16 KiB`); above this
/// (`bits >= 10`, `1,024..=65,536` pages), the root uses the 2-level 256-way radix tree.
pub const RADIX_FLAT_MAX_BITS: u8 = 9;
/// Number of file-directory shards in a radix root (`file.subject.0[0] >> 4`).
pub const FILE_SHARDS: usize = 16;

pub(super) const ROOT_FLAG_FLAT: u8 = 0;
pub(super) const ROOT_FLAG_RADIX: u8 = 1;
pub(super) const ROOT_FLAG_COMPACT: u8 = 2;
const RADIX_SHARD_HEAD: usize = 4 + 1 + 4;
const RADIX_SHARD_BYTES: usize = RADIX_SHARD_HEAD + RADIX_LEAF_PAGES * ID;

pub use blaze_engine::FilePlace;

const FILE_PLACE: usize = NAME + NAME + 2;

const NAME: usize = 1 + 32;
const ID: usize = 32;
const CELL: usize = 16;
const CELL_ID: usize = NAME + CELL;
const SECTIONS: usize = 8;
const ROWS: usize = 0;
const CELLS: usize = 1;
const OWED_CELLS: usize = 2;
const OWED_TASKS: usize = 3;
const FILES: usize = 4;
const CAUSES: usize = 5;
const RECORDS: usize = 6;
const READERS: usize = 7;
const SECTION_NAMES: [&str; SECTIONS] = ["rows", "cells", "owed cells", "owed tasks", "files", "causes", "records", "readers"];
const ROW_FIXED: usize = NAME + ID + 1 + 2 + NAME + ID + ID + 8 + 4 + 1 + 4 + 4;
const DEFINE: usize = CELL + ID;
const READ: usize = CELL_ID + ID;
const OWED_CELL: usize = CELL_ID + 8;
const OWED_TASK: usize = NAME + 1 + 2 + ID + NAME;
const FILE_MEMBER: usize = NAME + 1 + ID + 3 + ID;
const ROOT_HEAD: usize = 4 + 8 + 1 + 8 + 1 + 4 + 4;
/// The page index a root's own errors name.

pub const ROOT_PAGE: u32 = u32::MAX;

const INLINE: u8 = 1;
const FAILED: u8 = 2;
const INDEXED: u8 = 4;

/// What a store's read returns beside a record's bytes as its proof that they are the bytes put
/// under the key asked, whole (rule 74, rule 76): earned once a boot for the segment holding
/// them, never per read (the module docs, "Checked once"). Implemented by the one store proof a
/// driver holds (blaze-cli plain_place.rs `Checked`, made only there) and by the simulations'.
/// Its meaning is the implementor's promise: nothing here can check it, so nothing else
/// implements it.

pub struct PageDelta {
    pub index: u32,
    pub old: Key,
    pub new: Key,
}

/// One decoded 256-page leaf shard of a 2-level radix answer root (`BEX1`).
pub struct RadixShard<'a> {
    pub keys: blaze_own::Box<[Key; RADIX_LEAF_PAGES], SharedAlloc<'a>>,
}

/// A [`Kept`] as records: what to put, in order, and what the checkout's root names.
pub struct Encoded<'a> {
    pub serial: Gen,
    pub bits: u8,
    /// The pages' bytes in all.
    pub bytes: u64,
    pub root: Key,
    /// Flat page keys when `bits <= RADIX_FLAT_MAX_BITS` (`1 << bits` entries); empty in radix mode.
    pub pages: SVec<'a, Key>,
    /// Leaf-shard keys when `bits > RADIX_FLAT_MAX_BITS` (`1 << (bits - RADIX_LEAF_BITS)` entries); empty in flat mode.
    pub page_shards: SVec<'a, Key>,
    /// Global chunked [`TaskTable`] (`BEXT`) chunk keys when encoded in compact `BEP7` mode; empty
    /// in self-contained mode.
    pub task_chunks: SVec<'a, Key>,
    /// Number of non-zero task pages in this answer.
    pub live_pages: u32,
    /// The records not under the last root, ordered durably: task pages first (`puts[..task_puts]`),
    /// then radix leaf shards and directory sub-records, then the top root last.
    pub puts: SVec<'a, (Key, SVec<'a, u8>)>,
    /// Prefix length of [`Encoded::puts`] that are new task pages (excluding radix shards, directory
    /// sub-records, and the top root).
    pub task_puts: u32,
    /// Non-zero auxiliary records owned by the root (radix page leaf shards, file directory shards,
    /// places record, and summary record) that GC reachability MUST pin alongside [`Encoded::root`].
    pub tree_keys: SVec<'a, Key>,
    /// On an incremental commit without repaging: the exact `(index, old, new)` page transitions.
    /// `None` on a cold encode or repage.
    pub page_deltas: Option<SVec<'a, PageDelta>>,
    pub files: u32,
    pub findings: u32,
    pub owed: u32,
    /// Of a commit folded into the last directory ([`encode_changes`]): the entries its delta
    /// wrote (rows, records, causes, cells, readers, obligations and file plans, each one key
    /// of one section), and the pages they fell on, each read once as its witness
    /// (`Ask::Witness`). The pages touched are at most the entries: as the directory grows by
    /// the world (`bits_kept`), the same entries spread over more pages, never past their
    /// count, so the witness reads are bounded by the edit's own writes. 0 for a whole encode.
    pub changed_entries: u32,
    pub changed_pages: u32,
    records: SVec<'a, (Key, SVec<'a, (Name, Key)>)>,
    plant: PagesPlant,
}

impl<'a> Encoded<'a> {
    /// Whether this answer root uses the 2-level 256-way radix tree (`bits > RADIX_FLAT_MAX_BITS`).
    pub fn is_radix(&self) -> bool {
        self.bits > RADIX_FLAT_MAX_BITS
    }

    /// Total page slots (`1 << bits`).
    pub fn page_count(&self) -> usize {
        1usize << self.bits
    }

    /// The complete payload index of each newly written page, for CAS reach.
    pub fn page_records(&self) -> impl Iterator<Item = (Key, &[(Name, Key)])> {
        self.records.iter().map(|(key, rows)| (*key, rows.as_slice()))
    }

    /// All non-zero auxiliary sub-records referenced by the root (leaf shards, file shards,
    /// places, summary), to be pinned in `{name}.answer` alongside [`Encoded::root`].
    pub fn tree_keys(&self) -> &[Key] {
        &self.tree_keys
    }

    /// The keys the checkout's root names after the puts: the root, then its auxiliary tree
    /// records and (for flat roots) every non-zero page, so compaction keeps the whole answer.
    pub fn pins(&self, alloc: SharedAlloc<'a>) -> SVec<'a, Key> {
        let mut pins = Vec::with_capacity_in(1 + self.tree_keys.len() + self.pages.len(), alloc);
        pins.push(self.root);
        if self.plant == PagesPlant::PagesNotPinned {
            return pins;
        }
        pins.extend(self.tree_keys.iter().copied());
        pins.extend(self.pages.iter().copied().filter(|key| *key != Key::default()));
        pins
    }
}

/// The root as stored: its serial, its paging, and either inline page keys (flat, `bits <= 9`) or
/// 256-way radix leaf-shard keys (`bits > 9`).

pub struct Root<'a> {
    pub serial: Gen,
    pub bits: u8,
    pub bytes: u64,
    /// Flat page keys when `bits <= RADIX_FLAT_MAX_BITS`; empty in radix mode (`bits > RADIX_FLAT_MAX_BITS`).
    pub pages: SVec<'a, Key>,
    /// Leaf-shard keys when `bits > RADIX_FLAT_MAX_BITS` (`1 << (bits - RADIX_LEAF_BITS)` entries); empty in flat mode.
    pub page_shards: SVec<'a, Key>,
    /// Exact count of non-zero pages across this root.
    pub live_pages: u32,
    /// File membership and the digest of its standing plan, when every member has a row.
    pub files: SMap<'a, Name, Option<ContentId>>,
    /// The place of each source file of `files` the driver planned ([`FilePlace`]).
    pub places: SMap<'a, Name, FilePlace>,
    pub units: SVec<'a, Name>,
    pub findings: SMap<'a, Name, u32>,
    pub owed_tasks: SMap<'a, Name, Planned>,
    pub owed_cells: SMap<'a, CellId, Gen>,
    pub outlines: u32,
    /// Global chunked [`TaskTable`] (`BEXT`) chunk keys when [`Root::compact`] is true.
    pub task_chunks: SVec<'a, Key>,
    /// Whether this root's pages use compact `TaskTable` SoA `BEP7` encoding (`PAGE_FLAG_COMPACT`).
    pub compact: bool,
    /// Cached radix directory sub-record keys so incremental edits skip serializing unchanged sub-records.
    pub(crate) file_shards: [Key; FILE_SHARDS],
    pub(crate) places_key: Key,
    pub(crate) summary_key: Key,
}

impl Root<'_> {
    /// Whether this root uses the 2-level 256-way radix tree (`bits > RADIX_FLAT_MAX_BITS`).
    pub fn is_radix(&self) -> bool {
        self.bits > RADIX_FLAT_MAX_BITS
    }

    /// Whether this root uses compact `TaskTable` SoA `BEP7` pages (`PAGE_FLAG_COMPACT`).
    pub fn is_compact(&self) -> bool {
        self.compact
    }

    /// Total page slots (`1 << bits`).
    pub fn page_count(&self) -> usize {
        1usize << self.bits
    }

    /// The `(shard_index, slot_in_shard)` pair for page index `index` in radix mode.
    pub fn shard_of(index: usize) -> (usize, usize) {
        (index >> RADIX_LEAF_BITS, index & (RADIX_LEAF_PAGES - 1))
    }
}


fn put_id(out: &mut SVec<'_, u8>, id: &ContentId) {
    out.extend_from_slice(&id.0);
}

fn put_name(out: &mut SVec<'_, u8>, name: Name) {
    out.push(name.kind as u8);
    put_id(out, &name.subject);
}

fn put_cell_id(out: &mut SVec<'_, u8>, id: &CellId) {
    put_name(out, id.of);
    out.extend_from_slice(&id.cell.0);
}

fn put_phase(out: &mut SVec<'_, u8>, phase: Phase) {
    out.push(phase.stage as u8);
    out.extend_from_slice(&phase.wave.to_le_bytes());
}

fn put_u32(out: &mut SVec<'_, u8>, value: usize) {
    out.extend_from_slice(&u32::try_from(value).expect("a page's counts fit u32 (a page holds about PAGE_BYTES)").to_le_bytes());
}

fn row_is_indexed(row: &Row<'_>) -> bool {
    row.by_cell.iter().enumerate().any(|(i, &at)| i != usize::try_from(at).unwrap_or(usize::MAX))
}

fn put_row(out: &mut SVec<'_, u8>, name: Name, row: &Row<'_>) {
    put_row_indexed(out, name, row, row_is_indexed(row));
}

fn put_row_indexed(out: &mut SVec<'_, u8>, name: Name, row: &Row<'_>, indexed: bool) {
    put_name(out, name);
    put_id(out, &row.key.0);
    put_phase(out, row.phase);
    put_name(out, row.file);
    put_id(out, &row.source);
    put_id(out, &row.out);
    out.extend_from_slice(&row.serial.0.to_le_bytes());
    out.extend_from_slice(&row.findings.to_le_bytes());
    // Preserve observation order. Canonically sorted reads are their own index.
    out.push(u8::from(row.inline) * INLINE | u8::from(row.failed) * FAILED | u8::from(indexed) * INDEXED);
    put_u32(out, row.defines.len());
    put_u32(out, row.reads.len());
    for (cell, digest) in row.defines.iter() {
        out.extend_from_slice(&cell.0);
        put_id(out, digest);
    }
    for (id, digest) in row.reads.iter() {
        put_cell_id(out, id);
        put_id(out, digest);
    }
    if indexed {
        for at in &row.by_cell { out.extend_from_slice(&at.to_le_bytes()); }
    }
}

/// A page being written during re-paging: zero-copy borrowed [`bep7::EntrySource`] entries plus
/// merged reader slices. Finished via [`PageBuf::finish_in`] into canonical `BEP7` bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PagesPlant {
    None,
    /// Each file's planned tasks are not stored: a task an edit removes from its file keeps its
    /// row after a restore.
    FilesDropped,
    /// The checkout's root names the answer's root and not its pages: compaction takes them.
    PagesNotPinned,
}

/// One non-empty page of a whole-answer encode ([`encode_par`], [`encode_compact`]), holding only
/// borrowed slices into its eight already-sorted sections so serialization, per-file plan digests,
/// and page BLAKE3 hashing run independently across worker threads with zero intermediate `PageBuf`
/// copies.

struct Rd<'b> {
    bytes: &'b [u8],
    at: usize,
    page: u32,
}

impl<'b> Rd<'b> {
    fn take(&mut self, n: usize) -> Result<&'b [u8], PagesError> {
        let taken = self.at.checked_add(n).and_then(|end| self.bytes.get(self.at..end)).ok_or(PagesError::Short {
            page: self.page,
            at: u32::try_from(self.bytes.len()).unwrap_or(u32::MAX),
        })?;
        self.at += n;
        Ok(taken)
    }

    fn u8(&mut self) -> Result<u8, PagesError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PagesError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, PagesError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, PagesError> {
        let b = self.take(8)?;
        let mut word = [0; 8];
        word.copy_from_slice(b);
        Ok(u64::from_le_bytes(word))
    }

    fn id(&mut self) -> Result<ContentId, PagesError> {
        let mut id = [0; 32];
        id.copy_from_slice(self.take(ID)?);
        Ok(ContentId(id))
    }

    fn tag(&self, byte: u8) -> PagesError {
        PagesError::Tag { page: self.page, at: self.at.saturating_sub(1) as u32, byte }
    }

    fn name(&mut self) -> Result<Name, PagesError> {
        let byte = self.u8()?;
        let kind = Kind::from_u8(byte).ok_or(self.tag(byte))?;
        Ok(Name::new(kind, self.id()?))
    }

    fn cell(&mut self) -> Result<Cell, PagesError> {
        let mut cell = [0; CELL];
        cell.copy_from_slice(self.take(CELL)?);
        Ok(Cell(cell))
    }

    fn cell_id(&mut self) -> Result<CellId, PagesError> {
        Ok(CellId { of: self.name()?, cell: self.cell()? })
    }

    fn phase(&mut self) -> Result<Phase, PagesError> {
        let byte = self.u8()?;
        let stage = *Stage::ALL.get(usize::from(byte)).ok_or(self.tag(byte))?;
        Ok(Phase::new(stage, self.u16()?))
    }

    /// A count of entries of `width` bytes each that the page still holds.
    fn count(&mut self, width: usize) -> Result<usize, PagesError> {
        let n = self.u32()? as usize;
        match n.checked_mul(width) {
            Some(need) if need <= self.bytes.len() - self.at => Ok(n),
            _ => Err(PagesError::Short { page: self.page, at: self.bytes.len() as u32 }),
        }
    }
}

/// Decodes one 256-page radix leaf shard (`BEX1`) whose bytes are proved by `sealed`.
pub fn decode_radix_shard<'a>(sealed: Sealed<'_>, shard: u32, bits: u8, alloc: SharedAlloc<'a>) -> Result<RadixShard<'a>, PagesError> {
    let bytes = sealed.bytes();
    let mut r = Rd { bytes, at: 0, page: ROOT_PAGE };
    if r.take(4)? != RADIX_SHARD_MAGIC || r.u8()? != bits || r.u32()? != shard {
        return Err(PagesError::Magic { page: ROOT_PAGE });
    }
    if bytes.len() != RADIX_SHARD_BYTES {
        return Err(if bytes.len() < RADIX_SHARD_BYTES {
            PagesError::Short { page: ROOT_PAGE, at: bytes.len() as u32 }
        } else {
            PagesError::Trailing { page: ROOT_PAGE, at: RADIX_SHARD_BYTES as u32 }
        });
    }
    let mut keys = blaze_own::Box::new_in([Key::default(); RADIX_LEAF_PAGES], alloc);
    for slot in keys.iter_mut() {
        *slot = Key(r.id()?);
    }
    Ok(RadixShard { keys })
}

/// The root's bytes, known to be its key's ([`Sealed`]), read whole for inline flat roots
/// (`bits <= RADIX_FLAT_MAX_BITS`). Radix roots (`bits > RADIX_FLAT_MAX_BITS`) require
/// [`decode_root_with`] so their directory sub-records can be read from the store.

pub fn decode_root<'a>(root: Sealed<'_>, alloc: SharedAlloc<'a>) -> Result<Root<'a>, PagesError> {
    decode_root_with(root, |_| None, alloc)
}

/// Decodes a flat (`(flags & 1) == 0`) or 2-level radix (`(flags & 1) == 1`) `BER7` answer root
/// (supporting both self-contained and compact `TaskTable` roots). In radix mode, reads only the
/// top root and its directory sub-records (`places`, `summary`, non-empty `file_shards`) through
/// `get` — ZERO page leaf shards are fetched upfront.
pub fn decode_root_with<'a, 'g>(root: Sealed<'_>, get: impl FnMut(Key) -> Got<'g>, alloc: SharedAlloc<'a>) -> Result<Root<'a>, PagesError> {
    let mut r = Rd { bytes: root.bytes(), at: 0, page: ROOT_PAGE };
    if r.take(4)? != ROOT_MAGIC {
        return Err(PagesError::Magic { page: ROOT_PAGE });
    }
    let serial = Gen(r.u64()?);
    let bits = r.u8()?;
    let total = r.u64()?;
    let flags = r.u8()?;
    if flags & !(ROOT_FLAG_RADIX | ROOT_FLAG_COMPACT) != 0 {
        return Err(PagesError::Tag { page: ROOT_PAGE, at: 21, byte: flags });
    }
    let is_radix = (flags & ROOT_FLAG_RADIX) != 0;
    let compact = (flags & ROOT_FLAG_COMPACT) != 0;
    let live_pages = r.u32()?;
    let outlines = r.u32()?;
    if bits == 0 || bits > MOST_BITS {
        return Err(PagesError::Count { page: ROOT_PAGE, count: u32::from(bits) });
    }
    let max_pages = 1u32 << bits;
    if live_pages > max_pages {
        return Err(PagesError::Count { page: ROOT_PAGE, count: live_pages });
    }
    let task_chunk_count = r.count(ID)?;
    if !compact && task_chunk_count != 0 {
        return Err(PagesError::Count {
            page: ROOT_PAGE,
            count: u32::try_from(task_chunk_count).unwrap_or(u32::MAX),
        });
    }
    let mut task_chunks = Vec::with_capacity_in(task_chunk_count, alloc);
    for _ in 0..task_chunk_count {
        task_chunks.push(Key(r.id()?));
    }
    if !is_radix {
        if bits > RADIX_FLAT_MAX_BITS {
            return Err(PagesError::Tag { page: ROOT_PAGE, at: 21, byte: flags });
        }
        let count = r.count(ID)?;
        if count != 1usize << bits {
            return Err(PagesError::Count {
                page: ROOT_PAGE,
                count: u32::try_from(count).unwrap_or(u32::MAX),
            });
        }
        let mut pages = Vec::with_capacity_in(count, alloc);
        let mut nonzero = 0u32;
        for _ in 0..count {
            let key = Key(r.id()?);
            if key != Key::default() {
                nonzero = nonzero.saturating_add(1);
            }
            pages.push(key);
        }
        if live_pages != nonzero {
            return Err(PagesError::Count { page: ROOT_PAGE, count: live_pages });
        }
        read_flat_directory(r, serial, bits, total, live_pages, outlines, compact, task_chunks, pages, alloc)
    } else {
        if bits <= RADIX_FLAT_MAX_BITS {
            return Err(PagesError::Tag { page: ROOT_PAGE, at: 21, byte: flags });
        }
        let expected_shards = 1usize << (bits - RADIX_LEAF_BITS);
        let shard_count = r.count(ID)?;
        if shard_count != expected_shards {
            return Err(PagesError::Count {
                page: ROOT_PAGE,
                count: u32::try_from(shard_count).unwrap_or(u32::MAX),
            });
        }
        let mut page_shards = Vec::with_capacity_in(shard_count, alloc);
        let mut nonempty_shards = 0u32;
        for _ in 0..shard_count {
            let key = Key(r.id()?);
            if key != Key::default() {
                nonempty_shards = nonempty_shards.saturating_add(1);
            }
            page_shards.push(key);
        }
        let radix_cap = nonempty_shards.saturating_mul(u32::try_from(RADIX_LEAF_PAGES).unwrap_or(u32::MAX));
        if live_pages > radix_cap {
            return Err(PagesError::Count { page: ROOT_PAGE, count: live_pages });
        }
        read_radix_directory(r, serial, bits, total, live_pages, outlines, compact, task_chunks, page_shards, get, alloc)
    }
}


/// What [`decode`] asks for a key: `None` when the store has no record of it; else the record
/// as [`Sealed`], or the [`Torn`] that [`Sealed::hashed`] found.

fn put_plan(out: &mut SVec<'_, u8>, plan: &Planned) {
    put_name(out, plan.name);
    put_phase(out, plan.phase);
    put_id(out, &plan.source);
    put_name(out, plan.file);
}

/// The standing key and plan fields certified by a member's actual last row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Claim {
    pub(super) key: Key,
    pub(super) phase: Phase,
    pub(super) source: ContentId,
}

pub(super) fn claim(row: &Row<'_>, file: Name, owed: bool) -> Option<Claim> {
    (!owed && row.file == file).then_some(Claim { key: row.key, phase: row.phase, source: row.source })
}

pub(super) fn put_member(bytes: &mut SVec<'_, u8>, name: Name, claim: Option<Claim>) {
    put_name(bytes, name);
    bytes.push(u8::from(claim.is_some()));
    match claim {
        Some(claim) => {
            put_id(bytes, &claim.key.0);
            put_phase(bytes, claim.phase);
            put_id(bytes, &claim.source);
        }
        None => bytes.extend_from_slice(&[0; ID + 3 + ID]),
    }
}

pub(super) fn file_digest(bytes: &[u8]) -> ContentId {
    ContentId::of("blaze-engine stored file plan 2", bytes)
}

/// Fingerprint of today's sorted plans, compared to the digest made from the stored
/// members' actual keys. A hand-built row under a different key cannot certify a plan.
pub fn plan_digest(file: Name, plans: &[Planned], tools: &Tools, alloc: SharedAlloc<'_>) -> ContentId {
    let mut bytes = Vec::with_capacity_in(NAME + 4 + FILE_MEMBER * plans.len(), alloc);
    put_name(&mut bytes, file);
    put_u32(&mut bytes, plans.len());
    for plan in plans {
        put_member(
            &mut bytes,
            plan.name,
            Some(Claim { key: tools.key(plan.name, &plan.source), phase: plan.phase, source: plan.source }),
        );
    }
    file_digest(&bytes)
}

fn file_shard_of(file: Name) -> usize {
    usize::from(file.subject.0[0] >> 4)
}


pub(super) fn empty_directory(alloc: SharedAlloc<'_>) -> Root<'_> {
    Root {
        serial: Gen(0),
        bits: 0,
        bytes: 0,
        pages: SVec::new_in(alloc),
        page_shards: SVec::new_in(alloc),
        live_pages: 0,
        files: SMap::new_in(alloc),
        places: SMap::new_in(alloc),
        units: SVec::new_in(alloc),
        findings: SMap::new_in(alloc),
        owed_tasks: SMap::new_in(alloc),
        owed_cells: SMap::new_in(alloc),
        outlines: 0,
        task_chunks: SVec::new_in(alloc),
        compact: false,
        file_shards: [Key::default(); FILE_SHARDS],
        places_key: Key::default(),
        summary_key: Key::default(),
    }
}

pub(super) fn directory<'a>(kept: &Kept<'_>, alloc: SharedAlloc<'a>) -> Root<'a> {
    let answer = &kept.answer;
    let mut root = empty_directory(alloc);
    root.owed_cells.extend(answer.owed_cells.iter().map(|(&id, &at)| (id, at)));
    root.owed_tasks.extend(answer.owed_tasks.iter().map(|(&name, &plan)| (name, plan)));
    for (&name, row) in answer.rows.iter() {
        if row.phase.stage == Stage::Units {
            root.units.push(name);
        }
        root.outlines += u32::from(row.phase.stage == Stage::Outlines);
        if row.failed || row.findings > 0 {
            root.findings.insert(name, row.findings);
        }
    }
    root
}

/// D5 S4: the root record alone, naming no pages (zero-key slots at bits = 1;
/// decode rejects bits = 0).
/// The rows (BAS1) form carries every row/cell/reader; this root keeps the directory
/// the pointer opens (files with their plan digests made from the members actual
/// keys, places, units, findings, owed plans, serial) exactly as a whole encode root
/// would, so decode_root and Root consumers are unchanged. kept must be whole
/// (a delta last answer materialized by the caller).
pub fn encode_root_only<'a>(kept: &Kept<'_>, alloc: SharedAlloc<'a>) -> Encoded<'a> {
    let answer = &kept.answer;
    let mut directory = directory(kept, alloc);
    let mut files_bytes: Vec<u8, SharedAlloc<'a>> = Vec::new_in(alloc);
    for (&file, names) in answer.by_file.iter() {
        files_bytes.clear();
        put_name(&mut files_bytes, file);
        put_u32(&mut files_bytes, names.len());
        let mut standing = true;
        for &name in names.iter() {
            let claim = answer
                .rows
                .get(&name)
                .and_then(|row| claim(row, file, answer.owed_tasks.contains_key(&name)));
            standing &= claim.is_some();
            put_member(&mut files_bytes, name, claim);
        }
        let digest = standing.then(|| file_digest(&files_bytes));
        directory.files.insert(file, digest);
    }
    directory.places.extend(kept.places.iter().filter(|(file, _)| directory.files.contains_key(*file)).map(|(&file, &place)| (file, place)));
    directory.serial = answer.serial;
    directory.bits = 1;
    let pages: SVec<'a, Key> = Vec::from_elem_in(Key::default(), 2, alloc);
    let puts: SVec<'a, (Key, SVec<'a, u8>)> = Vec::new_in(alloc);
    let records: SVec<'a, (Key, SVec<'a, (Name, Key)>)> = Vec::new_in(alloc);
    directory.finish_whole(pages, None, puts, 0, records, PagesPlant::None, alloc)
}
impl<'a> Root<'a> {
    fn write_header(&self, is_radix: bool, bytes: &mut SVec<'a, u8>) {
        let flags = u8::from(is_radix) * ROOT_FLAG_RADIX | u8::from(self.compact) * ROOT_FLAG_COMPACT;
        bytes.extend_from_slice(ROOT_MAGIC);
        bytes.extend_from_slice(&self.serial.0.to_le_bytes());
        bytes.push(self.bits);
        bytes.extend_from_slice(&self.bytes.to_le_bytes());
        bytes.push(flags);
        bytes.extend_from_slice(&self.live_pages.to_le_bytes());
        bytes.extend_from_slice(&self.outlines.to_le_bytes());
        put_u32(bytes, self.task_chunks.len());
        for key in self.task_chunks.iter() {
            put_id(bytes, &key.0);
        }
    }

    fn write_owed(&self, bytes: &mut SVec<'a, u8>) {
        put_u32(bytes, self.owed_tasks.len());
        for plan in self.owed_tasks.values() {
            put_plan(bytes, plan);
        }
        put_u32(bytes, self.owed_cells.len());
        for (id, &at) in self.owed_cells.iter() {
            put_cell_id(bytes, id);
            bytes.extend_from_slice(&at.0.to_le_bytes());
        }
    }

    fn finish_flat(
        self,
        mut puts: SVec<'a, (Key, SVec<'a, u8>)>,
        task_puts: u32,
        records: SVec<'a, (Key, SVec<'a, (Name, Key)>)>,
        page_deltas: Option<SVec<'a, PageDelta>>,
        plant: PagesPlant,
        alloc: SharedAlloc<'a>,
    ) -> Encoded<'a> {
        let file_bytes: usize = self.files.values().map(|d| NAME + 1 + usize::from(d.is_some()) * ID).sum();
        let cap = ROOT_HEAD
            .saturating_add(4 + ID * self.task_chunks.len())
            .saturating_add(4 + ID * self.pages.len())
            .saturating_add(4 + file_bytes)
            .saturating_add(4 + FILE_PLACE * self.places.len())
            .saturating_add(4 + NAME * self.units.len())
            .saturating_add(4 + (NAME + 4) * self.findings.len())
            .saturating_add(4 + OWED_TASK * self.owed_tasks.len())
            .saturating_add(4 + OWED_CELL * self.owed_cells.len());
        let mut bytes = SVec::with_capacity_in(cap, alloc);
        self.write_header(false, &mut bytes);
        put_u32(&mut bytes, self.pages.len());
        for key in self.pages.iter() {
            put_id(&mut bytes, &key.0);
        }
        put_u32(&mut bytes, self.files.len());
        for (&name, digest) in self.files.iter() {
            put_name(&mut bytes, name);
            bytes.push(u8::from(digest.is_some()));
            if let Some(digest) = digest {
                put_id(&mut bytes, digest);
            }
        }
        put_u32(&mut bytes, self.places.len());
        for (&file, place) in self.places.iter() {
            put_name(&mut bytes, file);
            put_name(&mut bytes, place.unit);
            bytes.push(place.edition);
            bytes.push(place.flags);
        }
        put_u32(&mut bytes, self.units.len());
        for &name in self.units.iter() {
            put_name(&mut bytes, name);
        }
        put_u32(&mut bytes, self.findings.len());
        for (&name, &count) in self.findings.iter() {
            put_name(&mut bytes, name);
            bytes.extend_from_slice(&count.to_le_bytes());
        }
        self.write_owed(&mut bytes);
        let root = content_key(&bytes);
        puts.push((root, bytes));
        let mut tree_keys = SVec::with_capacity_in(self.task_chunks.len(), alloc);
        for &k in self.task_chunks.iter() {
            if k != Key::default() {
                tree_keys.push(k);
            }
        }
        Encoded {
            serial: self.serial,
            bits: self.bits,
            bytes: self.bytes,
            root,
            pages: self.pages,
            page_shards: SVec::new_in(alloc),
            task_chunks: self.task_chunks,
            live_pages: self.live_pages,
            puts,
            task_puts,
            tree_keys,
            page_deltas,
            plant,
            records,
            files: self.outlines,
            findings: u32::try_from(self.findings.len()).unwrap_or(u32::MAX),
            owed: u32::try_from(self.owed_tasks.len() + self.owed_cells.len()).unwrap_or(u32::MAX),
            changed_entries: 0,
            changed_pages: 0,
        }
    }

    pub(super) fn finish_whole(
        mut self,
        flat_pages: SVec<'a, Key>,
        _same_paging: Option<&Root<'_>>,
        mut puts: SVec<'a, (Key, SVec<'a, u8>)>,
        task_puts: u32,
        records: SVec<'a, (Key, SVec<'a, (Name, Key)>)>,
        plant: PagesPlant,
        alloc: SharedAlloc<'a>,
    ) -> Encoded<'a> {
        if self.bits <= RADIX_FLAT_MAX_BITS {
            self.pages = flat_pages;
            return self.finish_flat(puts, task_puts, records, None, plant, alloc);
        }
        // Radix finishes died with the page encoders (D5 S5); root-only
        // directories are flat. This fallthrough is never taken (root-only
        // sets bits=1): a flat finish over zero pages keeps the type whole.
        self.pages = Vec::from_elem_in(Key::default(), 1usize << self.bits, alloc);
        self.finish_flat(puts, task_puts, records, None, plant, alloc)
    }
}


fn ordered<T: Copy + Ord>(prev: &mut Option<T>, value: T, at: usize, section: &'static str) -> Result<(), PagesError> {
    if prev.is_some_and(|last| last >= value) {
        return Err(PagesError::Unsorted {
            page: ROOT_PAGE,
            section,
            at: u32::try_from(at).unwrap_or(u32::MAX),
        });
    }
    *prev = Some(value);
    Ok(())
}

fn read_owed(r: &mut Rd<'_>, root: &mut Root<'_>) -> Result<(), PagesError> {
    let mut prev = None;
    for _ in 0..r.count(OWED_TASK)? {
        let name = r.name()?;
        ordered(&mut prev, name, r.at - NAME, "owed tasks directory")?;
        root.owed_tasks.insert(name, Planned { name, phase: r.phase()?, source: r.id()?, file: r.name()? });
    }
    let mut prev = None;
    for _ in 0..r.count(OWED_CELL)? {
        let id = r.cell_id()?;
        ordered(&mut prev, id, r.at - CELL_ID, "owed cells directory")?;
        root.owed_cells.insert(id, Gen(r.u64()?));
    }
    if r.at != r.bytes.len() {
        return Err(PagesError::Trailing {
            page: ROOT_PAGE,
            at: u32::try_from(r.at).unwrap_or(u32::MAX),
        });
    }
    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "flat root decode: each argument one parsed header field")]
pub(super) fn read_flat_directory<'a>(
    mut r: Rd<'_>,
    serial: Gen,
    bits: u8,
    total: u64,
    live_pages: u32,
    outlines: u32,
    compact: bool,
    task_chunks: SVec<'a, Key>,
    pages: SVec<'a, Key>,
    alloc: SharedAlloc<'a>,
) -> Result<Root<'a>, PagesError> {
    let mut root = empty_directory(alloc);
    root.serial = serial;
    root.bits = bits;
    root.bytes = total;
    root.live_pages = live_pages;
    root.pages = pages;
    root.outlines = outlines;
    root.compact = compact;
    root.task_chunks = task_chunks;
    let mut prev = None;
    for _ in 0..r.count(NAME + 1)? {
        let at = r.at;
        let name = r.name()?;
        ordered(&mut prev, name, at, "file directory")?;
        let value = match r.u8()? {
            0 => None,
            1 => Some(r.id()?),
            tag => return Err(r.tag(tag)),
        };
        root.files.insert(name, value);
    }
    prev = None;
    for _ in 0..r.count(FILE_PLACE)? {
        let at = r.at;
        let file = r.name()?;
        ordered(&mut prev, file, at, "file places directory")?;
        let place = FilePlace { unit: r.name()?, edition: r.u8()?, flags: r.u8()? };
        if !root.files.contains_key(&file) {
            return Err(PagesError::Unsorted {
                page: ROOT_PAGE,
                section: "file places directory (a place of no planned file)",
                at: u32::try_from(at).unwrap_or(u32::MAX),
            });
        }
        root.places.insert(file, place);
    }
    prev = None;
    for _ in 0..r.count(NAME)? {
        let n = r.name()?;
        ordered(&mut prev, n, r.at - NAME, "units directory")?;
        root.units.push(n);
    }
    prev = None;
    for _ in 0..r.count(NAME + 4)? {
        let n = r.name()?;
        ordered(&mut prev, n, r.at - NAME, "findings directory")?;
        root.findings.insert(n, r.u32()?);
    }
    read_owed(&mut r, &mut root)?;
    Ok(root)
}

#[expect(clippy::too_many_arguments, reason = "radix root decode: each argument one parsed header field")]
pub(super) fn read_radix_directory<'a, 'g>(
    mut r: Rd<'_>,
    serial: Gen,
    bits: u8,
    total: u64,
    live_pages: u32,
    outlines: u32,
    compact: bool,
    task_chunks: SVec<'a, Key>,
    page_shards: SVec<'a, Key>,
    mut get: impl FnMut(Key) -> Got<'g>,
    alloc: SharedAlloc<'a>,
) -> Result<Root<'a>, PagesError> {
    let mut root = empty_directory(alloc);
    root.serial = serial;
    root.bits = bits;
    root.bytes = total;
    root.live_pages = live_pages;
    root.page_shards = page_shards;
    root.outlines = outlines;
    root.compact = compact;
    root.task_chunks = task_chunks;
    for slot in root.file_shards.iter_mut() {
        *slot = Key(r.id()?);
    }
    root.places_key = Key(r.id()?);
    root.summary_key = Key(r.id()?);
    read_owed(&mut r, &mut root)?;

    for (shard, &key) in root.file_shards.iter().enumerate() {
        if key == Key::default() {
            continue;
        }
        let sealed = get(key)
            .ok_or(PagesError::Missing { page: ROOT_PAGE, key })?
            .map_err(|torn| torn.at(ROOT_PAGE))?;
        let mut sr = Rd { bytes: sealed.bytes(), at: 0, page: ROOT_PAGE };
        if sr.take(4)? != FILE_SHARD_MAGIC || usize::from(sr.u8()?) != shard {
            return Err(PagesError::Magic { page: ROOT_PAGE });
        }
        let mut prev = None;
        for _ in 0..sr.count(NAME + 1)? {
            let at = sr.at;
            let name = sr.name()?;
            if file_shard_of(name) != shard {
                return Err(PagesError::Misplaced { page: ROOT_PAGE, section: "file directory shard", name });
            }
            ordered(&mut prev, name, at, "file directory")?;
            let value = match sr.u8()? {
                0 => None,
                1 => Some(sr.id()?),
                tag => return Err(sr.tag(tag)),
            };
            root.files.insert(name, value);
        }
        if sr.at != sr.bytes.len() {
            return Err(PagesError::Trailing {
                page: ROOT_PAGE,
                at: u32::try_from(sr.at).unwrap_or(u32::MAX),
            });
        }
    }

    if root.places_key != Key::default() {
        let key = root.places_key;
        let sealed = get(key)
            .ok_or(PagesError::Missing { page: ROOT_PAGE, key })?
            .map_err(|torn| torn.at(ROOT_PAGE))?;
        let mut pr = Rd { bytes: sealed.bytes(), at: 0, page: ROOT_PAGE };
        if pr.take(4)? != PLACES_MAGIC {
            return Err(PagesError::Magic { page: ROOT_PAGE });
        }
        let mut prev = None;
        for _ in 0..pr.count(FILE_PLACE)? {
            let at = pr.at;
            let file = pr.name()?;
            ordered(&mut prev, file, at, "file places directory")?;
            let place = FilePlace { unit: pr.name()?, edition: pr.u8()?, flags: pr.u8()? };
            if !root.files.contains_key(&file) {
                return Err(PagesError::Unsorted {
                    page: ROOT_PAGE,
                    section: "file places directory (a place of no planned file)",
                    at: u32::try_from(at).unwrap_or(u32::MAX),
                });
            }
            root.places.insert(file, place);
        }
        if pr.at != pr.bytes.len() {
            return Err(PagesError::Trailing {
                page: ROOT_PAGE,
                at: u32::try_from(pr.at).unwrap_or(u32::MAX),
            });
        }
    }

    if root.summary_key != Key::default() {
        let key = root.summary_key;
        let sealed = get(key)
            .ok_or(PagesError::Missing { page: ROOT_PAGE, key })?
            .map_err(|torn| torn.at(ROOT_PAGE))?;
        let mut sr = Rd { bytes: sealed.bytes(), at: 0, page: ROOT_PAGE };
        if sr.take(4)? != SUMMARY_MAGIC {
            return Err(PagesError::Magic { page: ROOT_PAGE });
        }
        let mut prev = None;
        for _ in 0..sr.count(NAME)? {
            let n = sr.name()?;
            ordered(&mut prev, n, sr.at - NAME, "units directory")?;
            root.units.push(n);
        }
        prev = None;
        for _ in 0..sr.count(NAME + 4)? {
            let n = sr.name()?;
            ordered(&mut prev, n, sr.at - NAME, "findings directory")?;
            root.findings.insert(n, sr.u32()?);
        }
        if sr.at != sr.bytes.len() {
            return Err(PagesError::Trailing {
                page: ROOT_PAGE,
                at: u32::try_from(sr.at).unwrap_or(u32::MAX),
            });
        }
    }

    Ok(root)
}


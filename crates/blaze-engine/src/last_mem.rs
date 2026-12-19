//! The engine's [`Answer`] behind [`LastAnswer`]. On a restart each point read borrows its
//! fields from a verified page. The finished request keeps its writes and tombstones above
//! those pages. A fresh request builds its tables in memory.
//!
//! Handles are the engine's own `Name` and `CellId`. A row of an owed task carries the plan's
//! phase, file and source and [`Flags::OWED`]; an owed task with no row is a row of the plan
//! alone with [`Flags::UNMADE`] (last.rs), as the page form's (blaze-cli `PagesAnswer`).
//! The driver counts reads where its page source opens each record.

use core::fmt;

use blaze_answer::{AnswerView, CellDigest, CellNo, Flags, Serial, TaskId, TreeDigest};
use blaze_drive::cells::Cell;
use blaze_drive::key::{ABSENT, Key, Kind, Name, content_key};
use blaze_id::ContentId;
use blaze_own::{AVec, Alloc, BTreeMap, SharedAlloc, Vec};

use crate::engine::{Answer, Cause, CellId, Entered, Gen, Phase, Planned, Readers, Row, SMap, Stage};
use crate::last::{Found, LastAnswer, LastError, LastRow, ReadOf, Touched};
use crate::overlay::{RowFacts, Work};

pub trait StoreProof: Copy {}

/// How a [`Sealed`] record's bytes are known to be its key's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Check {
    /// The store's proof ([`Sealed::by_store`]): no byte read.
    Store,
    /// Every byte hashed here ([`Sealed::hashed`]).
    Hashed,
}

/// A record's bytes that are the ones put under `key`, and how that is known: the one input of
/// [`decode_root`], [`VerifiedPage::open`] and [`IndexedHeaders::open`]. Made only by
/// [`Sealed::by_store`] (a store's proof) or [`Sealed::hashed`] (a hash of every byte).
#[derive(Clone, Copy, Debug)]
pub struct Sealed<'b> {
    key: Key,
    bytes: &'b [u8],
    check: Check,
}

/// Bytes that are not their key's: a write a crash cut short or a disk's flipped bit, found by
/// [`Sealed::hashed`]. [`Torn::at`] names the page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Torn {
    pub want: Key,
    pub got: Key,
}

impl Torn {
    /// The refusal of page `page` ([`ROOT_PAGE`] for the root).
    pub fn at(self, page: u32) -> PagesError {
        PagesError::Digest { page, want: self.want, got: self.got }
    }
}

impl<'b> Sealed<'b> {
    /// `bytes` as a store's read returned them for `key`, with its proof: nothing is hashed.
    pub fn by_store<P: StoreProof>(key: Key, bytes: &'b [u8], _proof: P) -> Sealed<'b> {
        Sealed { key, bytes, check: Check::Store }
    }

    /// `bytes` hashed whole against `key` (BLAKE3, the key's own form): for bytes no store
    /// proves, and for an explicit verify.
    pub fn hashed(key: Key, bytes: &'b [u8]) -> Result<Sealed<'b>, Torn> {
        let got = content_key(bytes);
        if got != key {
            return Err(Torn { want: key, got });
        }
        Ok(Sealed { key, bytes, check: Check::Hashed })
    }

    pub fn key(&self) -> Key {
        self.key
    }

    pub fn bytes(&self) -> &'b [u8] {
        self.bytes
    }

    pub fn check(&self) -> Check {
        self.check
    }

    /// The bytes this record's making hashed: all of them for [`Sealed::hashed`], none for the
    /// store's proof (the profile's `pages: N read, M bytes, K hashed`).
    pub fn hashed_bytes(&self) -> usize {
        match self.check {
            Check::Store => 0,
            Check::Hashed => self.bytes.len(),
        }
    }
}

/// What a request keeps: the engine's answer, and why each row's task was last entered and in
/// which request (`blaze why` walks these back to the edit).
/// What [`decode`] asks for a key: `None` when the store has no record of it; else the record
/// as [`Sealed`], or the [`Torn`] that [`Sealed::hashed`] found.
pub type Got<'g> = Option<Result<Sealed<'g>, Torn>>;

/// The answer the root `key` names, every record through `get`, each known once to be its
/// key's ([`Sealed`]), then walked whole (the module docs, "Checked once"). Works on both
/// self-contained and compact `TaskTable` `BER7` roots.
/// The root record's page number in refusals (the directory record itself).
pub(crate) const ROOT_PAGE: u32 = u32::MAX;

/// The most bits a directory pages by (65,536 at [`PAGE_BYTES`]).
pub const MOST_BITS: u8 = 16;

/// Which page of a root of `bits` holds `name`: its subject's leading bits.
pub fn page_of(name: Name, bits: u8) -> u32 {
    let lead = u32::from(name.subject.0[0]) << 8 | u32::from(name.subject.0[1]);
    match bits {
        0 => 0,
        bits => lead >> (16 - u32::from(bits.min(MOST_BITS))),
    }
}

/// Fixed fields needed to plan a producer (D5 S5: answered from the rows form;
/// no header shards remain to group them).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    pub facts: crate::RowFacts,
    pub reads: u32,
    pub defines: u32,
    pub record: Option<Key>,
}

/// The producer header index as a stored answer names it (D5 S5: data only,
/// no shards are read or written; `Absent` since the first rows-form save).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HeaderPages {
    pub keys: [Key; HeaderPages::COUNT],
}

impl Default for HeaderPages {
    fn default() -> Self { Self { keys: [Key::default(); Self::COUNT] } }
}

impl HeaderPages {
    pub const COUNT: usize = 128;

    pub fn slot(name: Name) -> Option<usize> {
        let (base, bits) = match name.kind {
            Kind::BodyCheck | Kind::Lint => return None,
            Kind::Units | Kind::UnitGraph | Kind::Fetch => (0, 3),
            Kind::FileItems => (8, 3),
            Kind::Script => (16, 3),
            Kind::Signature => (32, 6),
            Kind::ImplBucket => (96, 5),
            _ => (24, 3),
        };
        Some(base + page_of(name, bits) as usize)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Headers {
    Current(HeaderPages),
    Absent { since: Gen },
}

/// The place of one source file of the planned files: its crate root, edition and driver flags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FilePlace {
    /// The root file of the crate target whose module tree reached it first.
    pub unit: Name,
    /// The edition byte its crate's part gave it.
    pub edition: u8,
    /// The driver's own flags of it.
    pub flags: u8,
}

/// Which driver wrote an answer (the pointer's index word).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Writer {
    Phases,
    Ready,
}

impl Headers {
    pub fn current(&self) -> Option<&HeaderPages> {
        match self {
            Headers::Current(keys) => Some(keys),
            Headers::Absent { .. } => None,
        }
    }
}

/// The bytes a page aims to hold; the root's bit count is the fewest that keep every page at or
/// under it on average. Sized by bytes, not rows: a command reads whole pages to reach the few
/// rows it needs, and a row's lists (its reads and the reverse index) vary from none to
/// thousands. At 512 rows a page, tempo's table was 128 pages of about 20 MB each (2.6 GB in
/// all), and a one-statement edit read all 128: 2.7 GB of footprint and about 3.7 ms of step a
/// page (check-g044908-body, 2026-11-17). At 16 KiB a page, incremental edits rewrite only
/// ~20–40 KiB per touched page instead of hundreds of KiB while preserving >=3x BEP6 dictionary sharing.
pub struct Kept<'a> {
    pub answer: Answer<'a>,
    pub causes: SMap<'a, Name, (Gen, Cause)>,
    /// Each row's record in the store, by the key the driver put it under (one a row that
    /// stands is read by); the engine never reads it. One whose row went is not stored.
    pub records: SMap<'a, Name, Key>,
    /// The places of the source files this request planned ([`FilePlace`]): every one the
    /// phase path walked, or only the edited ones on the ready path. A file not here keeps the
    /// last root's place ([`encode_changes`]); a file the root no longer plans keeps none.
    pub places: SMap<'a, Name, FilePlace>,
}

impl<'a> Kept<'a> {
    pub fn new_in(alloc: SharedAlloc<'a>) -> Kept<'a> {
        Kept {
            answer: Answer::new_in(alloc),
            causes: BTreeMap::new_in(alloc),
            records: BTreeMap::new_in(alloc),
            places: BTreeMap::new_in(alloc),
        }
    }

    /// The request's answer kept with its causes over the last ones: each entered task's cause
    /// at the answer's serial. A cause whose row went is not stored ([`encode`] skips it).
    pub fn after(mut causes: SMap<'a, Name, (Gen, Cause)>, answer: Answer<'a>, entered: &[Entered], records: SMap<'a, Name, Key>) -> Kept<'a> {
        for one in entered.iter() {
            causes.insert(one.name, (answer.serial, one.cause));
        }
        let places = BTreeMap::new_in(*causes.allocator());
        Kept {
            answer,
            causes,
            records,
            places,
        }
    }
}

/// Why stored pages are not an answer of this form. Each names the page (its index;
/// [`ROOT_PAGE`] for the root) and what in it (rule 19); nothing past a refusal is read (rule 3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PagesError {
    /// The store has no record of the key the root names.
    Missing { page: u32, key: Key },
    /// The page key selected a CAS pointer instead of a record.
    PageRecord { page: u32, key: Key },
    Base { serial: Gen },
    Reach { owner: Key, index: Key, what: &'static str },
    /// The bytes are not the key's: a flipped bit, or a write a crash cut short.
    Digest { page: u32, want: Key, got: Key },
    /// Another form's magic, or a page another root's (its bits or index not the root's).
    Magic { page: u32 },
    /// Fewer bytes than its counts need.
    Short { page: u32, at: u32 },
    /// Bytes past its last section.
    Trailing { page: u32, at: u32 },
    /// A kind, stage, flag or cause byte no value has.
    Tag { page: u32, at: u32, byte: u8 },
    /// A section not strictly sorted by its first field.
    Unsorted { page: u32, section: &'static str, at: u32 },
    /// An entry on a page its name's bits do not choose.
    Misplaced { page: u32, section: &'static str, name: Name },
    /// A root whose page count is not `1 << bits`, or whose bits pass the most.
    Count { page: u32, count: u32 },
    /// A row's observations exceed the engine's supported limit.
    Reads { page: u32, at: u32, count: u32 },
    /// Applying a page edit would overflow or underflow the claimed directory total.
    Total { page: u32, field: &'static str },
    /// A page's start table does not delimit its entries: entry `entry`'s start is not where
    /// the one before it ends (or the table does not begin after itself or end at the page's
    /// length).
    Starts { page: u32, entry: u32 },
    /// Producer header shard `page` was asked of an answer whose index is
    /// [`Headers::Absent`] (headers.rs): a lookup that should have read the row's page.
    HeadersAbsent { page: u32, since: Gen },
}

impl fmt::Display for PagesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let page = |f: &mut fmt::Formatter<'_>, page: u32| match page {
            ROOT_PAGE => write!(f, "the stored answer's root"),
            page => write!(f, "the stored answer's page {page}"),
        };
        match self {
            PagesError::Base { serial } => write!(f, "answer {:?} needs its stored base and request changes for incremental publication", serial),
            PagesError::Reach { owner, index, what } => write!(f, "answer record {owner:?}, reach index {index:?}: {what}"),
            PagesError::PageRecord { page: p, key } => {
                page(f, *p)?;
                write!(f, " ({key:?}) names a store pointer where a page record is required")
            }
            PagesError::Missing { page: p, key } => {
                page(f, *p)?;
                write!(f, " ({key:?}) is not in the store (blaze-engine pages.rs `decode`)")
            }
            PagesError::Digest { page: p, want, got } => {
                page(f, *p)?;
                write!(f, " is not the bytes its key names: want {want:?}, got {got:?}: a flipped bit or a cut write (pages.rs `decode`)")
            }
            PagesError::Magic { page: p } => {
                page(f, *p)?;
                write!(f, " is of another form or another root (pages.rs `decode`)")
            }
            PagesError::Short { page: p, at } => {
                page(f, *p)?;
                write!(f, " ends at byte {at} before its counts do (pages.rs `decode`)")
            }
            PagesError::Trailing { page: p, at } => {
                page(f, *p)?;
                write!(f, " has bytes past its last section, from {at} (pages.rs `decode`)")
            }
            PagesError::Tag { page: p, at, byte } => {
                page(f, *p)?;
                write!(f, ": byte {at} is {byte}, which no value has (pages.rs `decode`)")
            }
            PagesError::Unsorted { page: p, section, at } => {
                page(f, *p)?;
                write!(f, ": its {section} are not sorted at byte {at} (pages.rs `decode`)")
            }
            PagesError::Misplaced { page: p, section, name } => {
                page(f, *p)?;
                write!(f, ": {name:?} in its {section} belongs on another page (pages.rs `decode`)")
            }
            PagesError::Count { page: p, count } => {
                page(f, *p)?;
                write!(f, " names {count} pages, not 1 << its bits (pages.rs `decode`)")
            }
            PagesError::Reads { page: p, at, count } => {
                page(f, *p)?;
                write!(f, " has a row at {at} with {count} reads, past the limit {}", crate::READS_CAP)
            }
            PagesError::Total { page: p, field } => {
                page(f, *p)?;
                write!(f, " contradicts the answer directory's {field}")
            }
            PagesError::Starts { page: p, entry } => {
                page(f, *p)?;
                write!(f, ": its start table does not delimit entry {entry} (pages.rs `VerifiedPage::open`)")
            }
            PagesError::HeadersAbsent { page, since } => {
                write!(f, "producer header shard {page} was asked, and the answer has no current shards since request {} (headers.rs `Headers::Absent`): the row's page answers it", since.0)
            }
        }
    }
}

/// The driver's immutable, request-local stored directory (D5 S5: the rows
/// (BAS1) form behind it; no pages remain to retain).
pub trait StoredPages: Sync {
    /// Fixed fields needed to plan a producer, from the rows form.
    fn header(&self, name: Name) -> Result<Option<Header>, PagesError>;
    /// The root's findings column, including failed rows which have zero findings.
    fn finding(&self, name: Name) -> Option<u32>;
    /// Exhaustive inspection, used only when the caller explicitly requests a full audit.
    fn visit_rows(&self, visit: &mut dyn FnMut(Name) -> Result<(), LastError>) -> Result<(), LastError>;
    /// The first failed page lookup, including one made by a worker's infallible query.
    fn refusal(&self) -> Option<PagesError>;
}

/// Why a reader asked the stored answer for a page by name ([`StoredPages::page_for`]). Asks of
/// one name for different purposes are different reads of its page (a row's facts, one of its
/// cells, its file's plan), so a count by name alone calls them repeats.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Ask {
    /// The row's facts, reads or defines (`Answer::entry`; the delta's `previous`).
    Row,
    /// One cell of the row, by its cell ([`CellId::cell`]).
    Cell(Cell),
    /// The row's header: its facts and counts ([`StoredPages::header`]).
    Header,
    /// A file's tasks or members (`file_tasks`; the delta's file plan).
    File,
    /// A task's planned key in its file's plan (`planned_key`).
    PlannedKey,
    /// A cell's reader list, on its slot's page (pages.rs `readers_slot`: the name is the cell's).
    Readers,
    /// A changed page's witness row (the delta's page rewrite).
    Witness,
    /// A reader that did not say ([`StoredPages::page`]).
    Unsaid,
}

impl Ask {
    /// How many purposes there are, and their words, by [`Ask::purpose`].
    pub const PURPOSES: usize = 8;
    pub const WORDS: [&'static str; Ask::PURPOSES] = ["row", "cell", "header", "file", "planned key", "readers", "witness", "unsaid"];

    /// The purpose's index, the cell set aside.
    pub fn purpose(self) -> usize {
        match self {
            Ask::Row => 0,
            Ask::Cell(_) => 1,
            Ask::Header => 2,
            Ask::File => 3,
            Ask::PlannedKey => 4,
            Ask::Readers => 5,
            Ask::Witness => 6,
            Ask::Unsaid => 7,
        }
    }
}

#[derive(Clone, Copy)]
enum Entry<'r, 'a> {
    Owned(&'r Row<'a>),
}

impl<'r, 'a> Entry<'r, 'a> {
    fn defines(&self) -> Defines<'r> {
        match *self {
            Self::Owned(row) => Defines::Owned(row.defines.iter()),
        }
    }
}

impl<'a> Answer<'a> {
    /// Open a request over a stored directory. The caller supplies the root's sparse
    /// findings and owed columns in the corresponding tables before handing it to the engine.
    pub fn from_pages(stored: &'a dyn StoredPages, serial: Gen, alloc: SharedAlloc<'a>) -> Self {
        let mut answer = Self::new_in(alloc);
        answer.stored = Some(stored);
        answer.serial = serial;
        answer
    }

    /// The whole answer materialized from the rows (BAS1) form's view: every row, cell,
    /// reader, file plan, owed task/cell and finding the segments name, in this
    /// request's tables. An owed task with no row is omitted from `owed_tasks` (the
    /// segments keep its id only, no plan; a caller holding the root's owed plans
    /// extends them over this answer). Reader blooms are not kept by the rows form and stay
    /// empty here (a filter absent is a filter that may match: never a lost wake).
    pub fn from_rows(view: &AnswerView<'_>, alloc: SharedAlloc<'a>) -> Result<Option<Self>, LastError> {
        let mut answer = Self::new_in(alloc);
        answer.serial = Gen(view.serial().0);
        for id in 0..view.tasks() {
            let task = TaskId(id);
            let Some(name) = view.name(task) else {
                return Err(LastError::NoName { what: "a task", id });
            };
            if let Some(row) = Self::row_of(view, name, alloc)? {
                answer.rows.insert(name, row);
            }
        }
        for at in 0..view.cells() {
            let cellno = CellNo(at);
            let id = Self::cell_id_of(view, cellno)?;
            answer.cells.insert(id, (ContentId(view.digest(cellno).0), Gen(view.moved(cellno).0)));
        }
        answer.readers = Readers::from_rows(&answer.rows, alloc);
        for (&name, row) in answer.rows.iter() {
            answer.by_file.entry(row.file).or_insert_with(|| Vec::new_in(alloc)).push(name);
        }
        for tasks in answer.by_file.values_mut() {
            tasks.sort_unstable();
        }
        for task in view.owed() {
            let name = view.name(task).ok_or(LastError::NoName { what: "a task", id: task.0 })?;
            let Some(rv) = view.row(task) else { continue };
            let file = view.name(rv.file()).ok_or(LastError::NoName { what: "a file", id: rv.file().0 })?;
            answer.owed_tasks.insert(name, Planned {
                name,
                phase: Phase::new(Self::stage_of(rv.stage())?, rv.wave()),
                file,
                source: rv.source(),
            });
        }
        for (cellno, serial) in view.owed_cells() {
            answer.owed_cells.insert(Self::cell_id_of(view, cellno)?, Gen(serial.0));
        }
        if let Ok(findings) = view.with_findings(Alloc::from(alloc)) {
            for task in findings {
                if let Some(name) = view.name(task) {
                    answer.with_findings.insert(name);
                }
            }
        }
        Ok(Some(answer))
    }

    fn stage_of(byte: u8) -> Result<Stage, LastError> {
        Stage::ALL.get(usize::from(byte)).copied().ok_or(LastError::Stage { found: byte })
    }

    fn cell_id_of(view: &AnswerView<'_>, cell: CellNo) -> Result<CellId, LastError> {
        let (definer, cell) = view.cell_key(cell).ok_or(LastError::NoName { what: "a cell", id: cell.0 })?;
        let of = view.name(definer).ok_or(LastError::NoName { what: "a cell definer", id: definer.0 })?;
        Ok(CellId { of, cell })
    }

    /// One row of `view` materialized by name, `None` when the task or its row is absent.
    pub fn row_of(view: &AnswerView<'_>, name: Name, alloc: SharedAlloc<'a>) -> Result<Option<Row<'a>>, LastError> {
        let Some(task) = view.task(&name) else { return Ok(None) };
        let Some(rv) = view.row(task) else { return Ok(None) };
        let file = view.name(rv.file()).ok_or(LastError::NoName { what: "a file", id: rv.file().0 })?;
        let mut reads = Vec::new_in(alloc);
        for cellno in rv.reads() {
            reads.push((Self::cell_id_of(view, cellno)?, ContentId(view.digest(cellno).0)));
        }
        let mut by_cell = Vec::new_in(alloc);
        for at in 0..reads.len() {
            by_cell.push(at as u32);
        }
        by_cell.sort_unstable_by_key(|&at| reads[at as usize].0);
        let mut defines = Vec::new_in(alloc);
        for (cellno, digest) in rv.defines() {
            let (_, cell) = view.cell_key(cellno).ok_or(LastError::NoName { what: "a cell", id: cellno.0 })?;
            defines.push((cell, ContentId(digest.0)));
        }
        let flags = rv.flags();
        Ok(Some(Row {
            key: rv.key(),
            phase: Phase::new(Self::stage_of(rv.stage())?, rv.wave()),
            file,
            source: rv.source(),
            out: rv.out(),
            serial: Gen(rv.serial().0),
            defines,
            reads,
            by_cell,
            findings: rv.findings(),
            inline: flags.0 & Flags::INLINE != 0,
            failed: flags.0 & Flags::FAILED != 0,
        }))
    }
    pub fn stored(&self) -> Option<&dyn StoredPages> {
        self.stored
    }

    /// The net changes on top of the immutable base, including row and cell tombstones.
    pub fn work(&self) -> Option<&Work<'a>> {
        self.work.as_ref()
    }

    fn entry(&self, name: Name) -> Result<Option<Entry<'_, 'a>>, LastError> {
        // D5 S5: rows are owned (materialized) or absent; the page form's lazy
        // stored rows are gone, so an unmaterialized name has no entry here.
        if let Some(slot) = self.work.as_ref().and_then(|work| work.rows.get(&name)) {
            return Ok(slot.as_ref().map(Entry::Owned));
        }
        if let Some(row) = self.rows.get(&name) {
            return Ok(Some(Entry::Owned(row)));
        }
        Ok(None)
    }

    fn row_header(&self, name: Name) -> Result<Option<(RowFacts, u32, u32)>, LastError> {
        let owned = |row: &Row<'_>| (
            RowFacts::of(row),
            u32::try_from(row.reads.len()).unwrap_or(u32::MAX),
            u32::try_from(row.defines.len()).unwrap_or(u32::MAX),
        );
        if let Some(slot) = self.work.as_ref().and_then(|work| work.rows.get(&name)) {
            return Ok(slot.as_ref().map(owned));
        }
        if let Some(row) = self.rows.get(&name) {
            return Ok(Some(owned(row)));
        }
        let Some(source) = self.stored else { return Ok(None) };
        Ok(source.header(name).map_err(LastError::Pages)?.map(|header| (header.facts, header.reads, header.defines)))
    }

    /// A point read after applying the request's changes. An owed plan alone has no row.
    pub fn row_facts(&self, name: Name) -> Result<Option<RowFacts>, LastError> {
        Ok(self.row_header(name)?.map(|(facts, _, _)| facts))
    }

    pub fn observations(&self, name: Name) -> Result<Option<MemSeen<'_>>, LastError> {
        Ok(match self.entry(name)? {
            Some(Entry::Owned(row)) => Some(MemSeen::Owned(row.reads.iter())),
            None => None,
        })
    }

    /// The cell ids read by `name`'s row (works on both seen-digest and compact generation-checked
    /// rows).
    pub fn read_cells(&self, name: Name) -> Result<Option<MemReads<'_>>, LastError> {
        Ok(match self.entry(name)? {
            Some(Entry::Owned(row)) => Some(MemReads { inner: ReadsInner::Seen(MemSeen::Owned(row.reads.iter())) }),
            None => None,
        })
    }

    /// Visit the current rows once, including inserted rows and excluding retired ones.
    /// This operation explicitly requests the whole answer.
    pub fn visit_rows(&self, mut visit: impl FnMut(Name) -> Result<(), LastError>) -> Result<(), LastError> {
        let shadowed = |name: &Name| self.work.as_ref().is_some_and(|work| work.rows.contains_key(name));
        if let Some(stored) = self.stored {
            stored.visit_rows(&mut |name| {
                if !shadowed(&name) && !self.rows.contains_key(&name) {
                    visit(name)?;
                }
                Ok(())
            })?;
        }
        for &name in self.rows.keys() {
            if !shadowed(&name) {
                visit(name)?;
            }
        }
        if let Some(work) = &self.work {
            for (&name, row) in work.rows.iter() {
                if row.is_some() {
                    visit(name)?;
                }
            }
        }
        Ok(())
    }

    fn cell_moved_at(&self, id: &CellId) -> Result<Option<Gen>, LastError> {
        if let Some(slot) = self.work.as_ref().and_then(|work| work.cells.get(id)) {
            return Ok(slot.map(|(_, at)| at));
        }
        if let Some(&(_, at)) = self.cells.get(id) {
            return Ok(Some(at));
        }
        Ok(None)
    }

    fn cell_entry(&self, id: &CellId) -> Result<Option<(ContentId, Gen)>, LastError> {
        if let Some(slot) = self.work.as_ref().and_then(|work| work.cells.get(id)) {
            return Ok(*slot);
        }
        if let Some(cell) = self.cells.get(id) {
            return Ok(Some(*cell));
        }
        Ok(None)
    }

    /// Presence in the cell table, including an explicitly stored absent digest.
    pub fn has_cell(&self, id: &CellId) -> Result<bool, LastError> {
        Ok(self.cell_moved_at(id)?.is_some())
    }

    pub fn current_owed_tasks(&self) -> &SMap<'a, Name, Planned> {
        self.work.as_ref().map_or(&self.owed_tasks, |work| &work.owed_tasks)
    }

    pub fn current_owed_cells(&self) -> &SMap<'a, CellId, Gen> {
        self.work.as_ref().map_or(&self.owed_cells, |work| &work.owed_cells)
    }

    pub fn print_rows_in<'m>(&self, alloc: Alloc<'m>) -> Result<AVec<'m, (Name, u32)>, LastError> {
        let mut rows = Vec::with_capacity_in(self.with_findings.len(), alloc);
        for &name in self.with_findings.iter() {
            let count = match self.work.as_ref().and_then(|work| work.rows.get(&name)) {
                Some(slot) => slot.as_ref().map(|row| row.findings),
                None => match self.stored {
                    Some(stored) => stored.finding(name),
                    None => self.rows.get(&name).map(|row| row.findings),
                },
            };
            let count = count.ok_or(LastError::FindingRow { task: name })?;
            rows.push((name, count));
        }
        Ok(rows)
    }
}

enum ReadsInner<'r> {
    Seen(MemSeen<'r>),
}

/// A row's reads as the seam's cells, in read order (or canonical cell order for compact
/// generation-checked rows).
pub struct MemReads<'r> {
    inner: ReadsInner<'r>,
}

impl MemReads<'_> {
    /// Number of remaining raw read entries.
    #[inline]
    pub fn len(&self) -> usize {
        match &self.inner {
            ReadsInner::Seen(seen) => seen.len(),
        }
    }

    /// Whether no raw read entries remain.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Iterator for MemReads<'_> {
    type Item = CellId;

    fn next(&mut self) -> Option<CellId> {
        match &mut self.inner {
            ReadsInner::Seen(seen) => seen.next().map(|(id, _)| id),
        }
    }
}

/// A row's defines as the seam's cells and their kept digests, by cell.
pub struct MemDefines<'r> {
    of: Name,
    inner: Defines<'r>,
}

enum Defines<'r> {
    Owned(core::slice::Iter<'r, (Cell, ContentId)>),
}

impl Iterator for MemDefines<'_> {
    type Item = (CellId, CellDigest);

    fn next(&mut self) -> Option<(CellId, CellDigest)> {
        let (cell, digest) = match &mut self.inner {
            Defines::Owned(items) => items.next().copied(),
        }?;
        Some((CellId { of: self.of, cell }, CellDigest::of(&digest)))
    }
}

/// A row's reads with the digest it saw of each, in read order.
pub enum MemSeen<'r> {
    Owned(core::slice::Iter<'r, (CellId, ContentId)>),
}

impl Iterator for MemSeen<'_> {
    type Item = (CellId, ContentId);

    fn next(&mut self) -> Option<(CellId, ContentId)> {
        match self { Self::Owned(items) => items.next().copied() }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self { Self::Owned(items) => items.size_hint() }
    }
}

impl ExactSizeIterator for MemSeen<'_> {}

impl<'a> LastAnswer for Answer<'a> {
    type Task = Name;
    type Cell = CellId;
    type Reads<'r>
        = MemReads<'r>
    where
        Self: 'r;
    type Defines<'r>
        = MemDefines<'r>
    where
        Self: 'r;
    type Seen<'r>
        = MemSeen<'r>
    where
        Self: 'r;

    fn refusal(&self) -> Option<LastError> {
        self.stored.and_then(StoredPages::refusal).map(LastError::Pages)
    }

    fn serial(&self) -> Serial {
        Serial(self.serial.0)
    }

    /// The in-memory form keeps no tree digest: it is never the certificate (the command's
    /// stored forms are).
    fn certificate(&self, _tree: &TreeDigest) -> bool {
        false
    }

    fn task(&self, name: &Name) -> Option<Name> {
        Some(*name)
    }

    fn name(&self, task: Name) -> Option<Name> {
        Some(task)
    }

    fn cell(&self, id: &CellId) -> Option<CellId> {
        Some(*id)
    }

    fn cell_id(&self, cell: CellId) -> Option<CellId> {
        Some(cell)
    }

    fn row(&self, task: Name) -> Result<Option<LastRow>, LastError> {
        let owed = self.current_owed_tasks().get(&task);
        let Some((row, reads, defines)) = self.row_header(task)? else {
            return Ok(owed.map(|planned| LastRow {
                key: Key::default(),
                out: ABSENT,
                serial: Serial(self.serial.0),
                phase: planned.phase,
                file: planned.file,
                source: planned.source,
                flags: Flags(Flags::OWED | Flags::UNMADE),
                findings: 0,
                reads: 0,
                defines: 0,
            }));
        };
        let mut flags = 0u8;
        if row.failed {
            flags |= Flags::FAILED;
        }
        if row.inline {
            flags |= Flags::INLINE;
        }
        if owed.is_some() {
            flags |= Flags::OWED;
        }
        let (phase, file, source) = owed.map_or((row.phase, row.file, row.source), |planned: &Planned| (planned.phase, planned.file, planned.source));
        Ok(Some(LastRow {
            key: row.key,
            out: row.out,
            serial: Serial(row.serial.0),
            phase,
            file,
            source,
            flags: Flags(flags),
            findings: row.findings,
            reads,
            defines,
        }))
    }

    fn reads(&self, task: Name) -> Option<MemReads<'_>> {
        match self.entry(task).ok()? {
            Some(Entry::Owned(row)) => Some(MemReads { inner: ReadsInner::Seen(MemSeen::Owned(row.reads.iter())) }),
            None if self.current_owed_tasks().contains_key(&task) => {
                Some(MemReads { inner: ReadsInner::Seen(MemSeen::Owned([].iter())) })
            }
            None => None,
        }
    }

    fn defines(&self, task: Name) -> Option<MemDefines<'_>> {
        // A failed lookup is held by StoredPages::refusal and stops the merge.
        let inner = match self.entry(task).ok()? {
            Some(entry) => entry.defines(),
            None if self.current_owed_tasks().contains_key(&task) => Defines::Owned([].iter()),
            None => return None,
        };
        Some(MemDefines { of: task, inner })
    }

    fn seen(&self, task: Name) -> Option<MemSeen<'_>> {
        match self.entry(task).ok()? {
            Some(Entry::Owned(row)) => Some(MemSeen::Owned(row.reads.iter())),
            None if self.current_owed_tasks().contains_key(&task) => Some(MemSeen::Owned([].iter())),
            None => None,
        }
    }

    fn stands(&self, task: Name) -> Option<bool> {
        // D5 S5: generation-checked (compact page) rows are gone with the pages;
        // a row stands by its seen digests or not at all here.
        if let Some(mut reads) = self.seen(task) {
            return Some(reads.all(|(id, seen)| self.cell(&id) == seen));
        }
        None
    }

    /// A read list is in read order (engine.rs invariant 9), or canonical cell order on compact
    /// generation-checked rows: the cell is found by a binary search, O(log reads).
    fn read_of(&self, task: Name, cell: CellId) -> Result<ReadOf, LastError> {
        match self.entry(task)? {
            Some(Entry::Owned(row)) => {
                let (seen, compared) = row.read_of(&cell);
                Ok(ReadOf { found: seen.map_or(Found::NotRead, Found::Saw), compared })
            }
            None => Ok(ReadOf { found: Found::NotRead, compared: 0 }),
        }
    }

    fn digest(&self, cell: CellId) -> CellDigest {
        CellDigest::of(&self.content(cell))
    }

    fn content(&self, cell: CellId) -> ContentId {
        // Worker reads are infallible. A refused page invalidates the batch before merge.
        self.cell_entry(&cell).ok().flatten().map_or(ABSENT, |(digest, _)| digest)
    }

    fn moved(&self, cell: CellId) -> Serial {
        match self.cell_moved_at(&cell).ok().flatten() {
            Some(at) => Serial(at.0),
            None => Serial(self.current_owed_cells().get(&cell).map_or(0, |at| at.0)),
        }
    }

    fn readers<'m>(&self, cell: CellId, alloc: Alloc<'m>) -> Result<AVec<'m, Name>, LastError> {
        let mut out = Vec::new_in(alloc);
        // A page-backed answer can also carry an eager in-memory index from an earlier fold.
        // Both describe the same base, so combine them before applying the request's delta.
        if let Some(readers) = self.readers.get(&cell) {
            out.extend(readers.iter().copied());
        }
        if let Some(work) = &self.work
            && let Some(delta) = work.readers.edits_of(cell)
        {
            out.retain(|name| delta.get(name).is_none());
            out.extend(delta.iter().filter_map(|(reader, added)| added.then_some(reader)));
            out.sort_unstable();
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    fn reader_bloom(&self, cell: CellId, task: Name) -> Option<crate::overlay::ModBloom> {
        if let Some(slot) = self.work.as_ref().and_then(|work| work.reader_blooms.get(&(cell, task))) {
            return *slot;
        }
        if let Some(&bloom) = self.reader_blooms.get(&(cell, task)) {
            return Some(bloom);
        }
        None
    }

    fn file_tasks<'m>(&self, file: Name, alloc: Alloc<'m>) -> Result<AVec<'m, Name>, LastError> {
        let mut out = Vec::new_in(alloc);
        if let Some(slot) = self.work.as_ref().and_then(|work| work.by_file.get(&file)) {
            if let Some(names) = slot {
                out.extend(names.iter().copied());
            }
        } else if let Some(names) = self.by_file.get(&file) {
            out.extend(names.iter().copied());
        }
        Ok(out)
    }

    fn file_member_keys<'m>(&self, file: Name, alloc: Alloc<'m>) -> Result<Option<AVec<'m, (Name, Option<Key>)>>, LastError> {
        let row_key = |name: Name| -> Option<Option<Key>> {
            if let Some(slot) = self.work.as_ref().and_then(|work| work.rows.get(&name)) {
                return Some(slot.as_ref().map(|row| row.key));
            }
            if let Some(row) = self.rows.get(&name) {
                return Some(Some(row.key));
            }
            None
        };
        if let Some(slot) = self.work.as_ref().and_then(|work| work.by_file.get(&file)) {
            let mut out = Vec::new_in(alloc);
            if let Some(names) = slot {
                out.reserve(names.len());
                for &name in names.iter() {
                    out.push((name, row_key(name).flatten()));
                }
            }
            return Ok(Some(out));
        }
        if let Some(names) = self.by_file.get(&file) {
            let mut out = Vec::with_capacity_in(names.len(), alloc);
            for &name in names.iter() {
                out.push((name, row_key(name).flatten()));
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn planned_key(&self, file: Name, name: Name) -> Result<Option<Key>, LastError> {
        if let Some(slot) = self.work.as_ref().and_then(|work| work.rows.get(&name)) {
            return Ok(slot.as_ref().map(|row| row.key));
        }
        if let Some(row) = self.rows.get(&name) {
            return Ok(Some(row.key));
        }
        Ok(None)
    }

    fn owed<'m>(&self, alloc: Alloc<'m>) -> Result<AVec<'m, Planned>, LastError> {
        Ok(Vec::from_iter_in(self.current_owed_tasks().values().copied(), alloc))
    }

    fn owed_cells<'m>(&self, alloc: Alloc<'m>) -> Result<AVec<'m, (CellId, Serial)>, LastError> {
        Ok(Vec::from_iter_in(self.current_owed_cells().iter().map(|(id, at)| (*id, Serial(at.0))), alloc))
    }

    fn with_findings<'m>(&self, alloc: Alloc<'m>) -> Result<AVec<'m, (Name, u32)>, LastError> {
        self.print_rows_in(alloc)
    }

    fn touched(&self) -> Touched {
        Touched::default()
    }
}

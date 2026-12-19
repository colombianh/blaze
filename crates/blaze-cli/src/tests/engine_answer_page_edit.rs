use super::*;
use blaze_cas::plain::Settings;
use blaze_drive::{Kind, Tool};
use blaze_engine::{Buffer, Cause, CellId, Done, Edit, Engine, Everything, Gen, Phase, Planned, Plant, Row, Stage};
use blaze_own::{BTreeMap, Vec};
use bstd::io::{Io, Limits, SimWorld};
use bstd::mem::TASK_FRAME;
use bstd::test::BUDGET;

const ROWS: u32 = 50_000;
const MEMBERS: u32 = 256;

fn task(i: u32) -> Name {
    if i == ROWS - 1 {
        return Name::unit_graph();
    }
    let mut subject = ContentId::of("answer page edit task", &i.to_le_bytes());
    // Keep a second row on the edited page whatever the encoder's page size.
    if i == 1 {
        subject.0[..2].copy_from_slice(&task(0).subject.0[..2]);
    }
    Name::new(Kind::BodyCheck, subject)
}

fn file(group: u32) -> Name {
    Name::new(Kind::FileItems, ContentId::of("answer page edit file", &group.to_le_bytes()))
}

#[test]
fn editing_one_of_fifty_thousand_rows_reads_only_its_file_and_row_pages() {
    let io = Io::simulated(SimWorld::new(31, Limits::USUAL));
    let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
    let fs = io.need_fs().expect("filesystem");
    let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
    let heap = blaze_own::testing::heap();
    let alloc = heap.shared();
    let frame = cx.frame();
    let erased = blaze_own::Erased::new(frame);
    let clock = io.need_clock().expect("clock");
    let err = io.need_err().expect("stderr");
    let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 31 }, heap.alloc()).expect("store");
    let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
    let journal = crate::journal_sweep::take(&cx, &fs, home.dir(), home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
    let lines = crate::engine_lines::Lines::new_in(alloc).record();
    let leaves = Rows::new_in(frame);
    let tools = Tools([Tool(ContentId([3; 32])); blaze_drive::key::KINDS]);
    let toolchain = blaze_toolchain::ToolchainId([1; 32]);
    let phase = Phase::new(Stage::Bodies, 0);
    let first = Gen(1);
    let old_source = ContentId([1; 32]);
    let old_payload = blaze_drive::key::content_key(b"before");
    store.put(&cx, old_payload, b"before").expect("old task payload");
    let mut cold = Kept::new_in(alloc);
    cold.answer.serial = first;
    let page_of = crate::engine_directory::content_page_of;
    let edited_file = (0..ROWS).map(|n| file(ROWS + n)).find(|f| page_of(*f, 2) != page_of(task(0), 2)).expect("file and row on distinct pages");
    let observed = CellId { of: task(ROWS - 2), cell: crate::engine_tasks::WHOLE };
    for i in 0..ROWS {
        let name = task(i);
        let file = if i < MEMBERS { edited_file } else { file(i / 128) };
        let mut reads = Vec::new_in(alloc);
        let mut by_cell = Vec::new_in(alloc);
        let phase = if i == ROWS - 1 {
            reads.push((observed, blaze_drive::key::ABSENT));
            by_cell.push(0);
            cold.answer.readers.insert(observed, name);
            Phase::new(Stage::Units, 1)
        } else {
            phase
        };
        cold.answer.by_file.entry(file).or_insert_with(|| Vec::new_in(alloc)).push(name);
        cold.answer.rows.insert(name, Row {
            key: tools.key(name, &old_source), phase, file, source: old_source, out: old_payload.0, serial: first,
            defines: Vec::new_in(alloc), reads, by_cell,
            findings: 0, inline: false, failed: false,
        });
        cold.causes.insert(name, (first, Cause::New));
        cold.records.insert(name, old_payload);
    }
    for (_, names) in cold.answer.by_file.iter_mut() {
        names.sort_unstable();
    }
    let saved = save_edit(&cx, &mut store, &lent, "answer", toolchain, &tools, &cold, Printed::default(), (lines.0, &lines.1),
        None, &leaves, &journal, alloc, frame, &[], (None, core::num::NonZeroU32::MIN), crate::engine_answer::SaveBase::Keep).expect("save all rows");
    // D5 S4: a root-only root is written, naming no pages; the rows form carries
    // every row (below, attached as a production open attaches it).
    assert_eq!(saved.new_pages, 0, "root-only root writes no pages");
    lent.commit().expect("commit original answer");
    drop(cold);

    let pointer = load_pointer(&cx, &mut store, "answer").expect("store reads").expect("pointer").expect("valid pointer");
    let directory = open_root(&cx, &mut store, pointer.root, alloc).expect("store reads").expect("valid directory");
    let snapshot = store.snapshot_in(alloc).expect("snapshot");
    let rows_names_t1 = crate::engine_answer_rows::root_names_at("answer", frame);
    let rows_root_t1 = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names_t1.checkout.as_str())
        .expect("load_root")
        .expect("rows root pinned by the dual-write")
        .expect("rows root readable");
    let rows_t1 = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_t1, alloc)
        .expect("load_rows")
        .expect("rows answer readable");
    let stored = Stored::new(&directory, &snapshot, &pointer.headers, Check::Store, alloc).with_rows(Some(rows_t1));
    assert_eq!(stored.pages_read(), 0, "opening the directory reads no task pages");
    let plan = Planned { name: task(0), source: ContentId([2; 32]), file: edited_file, phase };
    let mut members = Vec::new_in(alloc);
    members.extend((0..MEMBERS).map(|i| Planned { name: task(i), source: if i == 0 { plan.source } else { old_source }, ..plan }));
    members.sort_unstable_by_key(|one| one.name);
    assert_eq!(directory.bits, 1, "root-only directory");
    let start = stored.answer();
    let edit = Edit { files: &[(plan.file, &members)] };
    let mut engine = Engine::new_in(tools, start, &edit, Everything, Plant::None, alloc).expect("start edit");
    assert_eq!(engine.next_phase().expect("open phase"), Some(phase));
    assert_eq!(engine.tasks().len(), 1);
    let run = engine.tasks()[0];
    assert_eq!(run.planned, plan);
    let after = blaze_drive::key::content_key(b"after");
    store.put(&cx, after, b"after").expect("changed task payload");
    let mut batch = Buffer::new_in(alloc);
    batch.done.push(Done {
        name: plan.name, key: run.key, out: after.0, defines: Vec::new_in(alloc), reads: Vec::new_in(alloc), findings: 0, failed: false,
    });
    engine.merge(core::slice::from_mut(&mut batch)).expect("file changed task");
    assert_eq!(engine.next_phase().expect("all tasks settled"), None);
    let finished = engine.finish().expect("finish edit");
    let mut payloads = BTreeMap::new_in(alloc);
    payloads.insert(plan.name, after);
    let changed = Kept::after(BTreeMap::new_in(alloc), finished.answer, &finished.causes, payloads);
    let saved = save_edit(&cx, &mut store, &lent, "answer", toolchain, &tools, &changed, Printed::default(), (lines.0, &lines.1),
        Some(&stored), &leaves, &journal, alloc, frame, &[], (Some(pointer.root), core::num::NonZeroU32::MIN), crate::engine_answer::SaveBase::Keep).expect("publish edit");
    assert_eq!(stored.pages_read(), 0, "planning, merging and publication read no pages: the rows form is in memory");
    assert_eq!(saved.new_pages, 0, "root-only root writes no pages");
    lent.commit().expect("commit edited answer");

    let pointer = load_pointer(&cx, &mut store, "answer").expect("store reads").expect("updated pointer").expect("valid pointer");
    let next = open_root(&cx, &mut store, pointer.root, alloc).expect("store reads").expect("updated directory");
    // D5 S4: both roots are root-only (no pages); the rows form carries the rows,
    // attached here as a production open attaches it. The edited row and its
    // unchanged siblings read back through the rows form with the same values
    // the page form's rows held, and no page is ever read.
    assert_eq!(directory.bits, 1, "cold root-only directory");
    assert_eq!(next.bits, 1, "edited root-only directory");
    let rows_root_t1_inc = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names_t1.checkout.as_str())
        .expect("load_root inc")
        .expect("rows root pinned by the delta dual-write")
        .expect("rows root readable");
    let rows_t1_inc = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_t1_inc, alloc)
        .expect("load_rows inc")
        .expect("rows answer readable");
    let reopened = store.snapshot_in(alloc).expect("snapshot after commit");
    let answer = Stored::new(&next, &reopened, &pointer.headers, Check::Store, alloc).with_rows(Some(rows_t1_inc));
    let other = task(2);
    for (name, payload, source, entered) in [
        (plan.name, after, plan.source, Gen(first.0 + 1)),
        (task(1), old_payload, old_source, first),
        (other, old_payload, old_source, first),
    ] {
        let row = answer.planner_row(name, alloc).expect("planner row").expect("stored task");
        assert_eq!((row.key, row.source, row.out, row.serial), (tools.key(name, &source), source, payload.0, entered));
        assert_eq!(answer.record_fast(name).expect("record read"), Some(payload));
        let header = answer.header(name).expect("header read").expect("stored header");
        assert_eq!(header.record, Some(payload));
        assert_eq!(header.facts.key, tools.key(name, &source));
    }
    assert_eq!(answer.pages_read(), 0, "rows-form reads read no pages");
    let graph = Name::unit_graph();
    let header = answer.header(graph).expect("read producer header").expect("the graph stands");
    assert_eq!(header.record, Some(old_payload));
    let row = answer.planner_row(graph, alloc).expect("read producer inputs").expect("stored graph");
    assert_eq!(row.reads.as_slice(), &[(observed, blaze_drive::key::ABSENT)]);
    assert_eq!(answer.read_counts(), (0, 0), "the graph's payload key and inputs read no pages");
    let line = answer.pages_read_line();
    assert_eq!((line.task, line.header, line.hashed, line.bytes), (0, 0, 0, 0), "rows-form reads count no page bytes: {line}");
    println!("50,000 rows, one edited in a 256-task file: zero pages at open, publication and reads (rows form)");
}

/// THE STORED ANSWER'S HANDLE IS SMALL ON THE STACK: `Stored` lives by value in the command's
/// top-level check frame (engine_check.rs) and is moved there more than once; its 128 producer
/// header slots held inline made it some 12 KiB, copied at each move in a debug build, and
/// `a_changed_archive_checksum_enters_the_body_through_the_graph` overflowed the test thread's
/// stack (wave-1119 t26; it passed on a 64 MiB stack). The slots are in the request's memory
/// now (engine_answer.rs `HeaderSlots`). CONTROL: with the slots inline again this is 12 KiB.
#[test]
fn the_stored_answer_handle_keeps_its_header_slots_off_the_stack() {
    let size = core::mem::size_of::<crate::engine_answer::Stored<'static>>();
    assert!(size <= 1 << 10, "`Stored` is {size} bytes by value, more than 1 KiB: a slot table is held inline again");
}

#[test]
fn small_one_chunk_phases_edit_keeps_current_headers_without_inflating_task_count() {
    let io = Io::simulated(SimWorld::new(37, Limits::USUAL));
    let cx = io.cx(BUDGET, TASK_FRAME).expect("root context");
    let fs = io.need_fs().expect("filesystem");
    let home = crate::store::Home::of(&cx, &fs, Some("/h")).expect("home");
    let heap = blaze_own::testing::heap();
    let alloc = heap.shared();
    let frame = cx.frame();
    let erased = blaze_own::Erased::new(frame);
    let clock = io.need_clock().expect("clock");
    let err = io.need_err().expect("stderr");
    let lent = home.open_store(&Settings::default(), crate::store::Facts { boot: Some(1), nonce: 37 }, heap.alloc()).expect("store");
    let mut store = CommandStore::new(&cx, &lent, false, 0, None, clock.clone(), &err, erased.handle()).expect("command store");
    let journal = crate::journal_sweep::take(&cx, &fs, home.dir(), home.dir(), &clock, crate::journal_sweep::Stored::NONE, frame).expect("journal");
    let lines = crate::engine_lines::Lines::new_in(alloc).record();
    let leaves = Rows::new_in(frame);
    let tools = Tools([Tool(ContentId([3; 32])); blaze_drive::key::KINDS]);
    let toolchain = blaze_toolchain::ToolchainId([1; 32]);

    let graph = Name::unit_graph();
    let graph_file = file(0);
    let body_file = file(1);
    let graph_phase = Phase::new(Stage::Units, 1);
    let body_phase = Phase::new(Stage::Bodies, 0);
    let old_source = ContentId([1; 32]);
    let old_payload = blaze_drive::key::content_key(b"small-before");
    store.put(&cx, old_payload, b"small-before").expect("old payload");

    let mut cold = Kept::new_in(alloc);
    cold.answer.serial = Gen(1);
    cold.answer.by_file.entry(graph_file).or_insert_with(|| Vec::new_in(alloc)).push(graph);
    cold.answer.rows.insert(graph, Row {
        key: tools.key(graph, &old_source), phase: graph_phase, file: graph_file, source: old_source,
        out: old_payload.0, serial: Gen(1), defines: Vec::new_in(alloc), reads: Vec::new_in(alloc),
        by_cell: Vec::new_in(alloc), findings: 0, inline: false, failed: false,
    });
    cold.causes.insert(graph, (Gen(1), Cause::New));
    cold.records.insert(graph, old_payload);

    for i in 0..7u32 {
        let name = Name::new(Kind::BodyCheck, ContentId::of("small one-chunk body", &i.to_le_bytes()));
        cold.answer.by_file.entry(body_file).or_insert_with(|| Vec::new_in(alloc)).push(name);
        cold.answer.rows.insert(name, Row {
            key: tools.key(name, &old_source), phase: body_phase, file: body_file, source: old_source,
            out: old_payload.0, serial: Gen(1), defines: Vec::new_in(alloc), reads: Vec::new_in(alloc),
            by_cell: Vec::new_in(alloc), findings: 0, inline: false, failed: false,
        });
        cold.causes.insert(name, (Gen(1), Cause::New));
        cold.records.insert(name, old_payload);
    }
    for (_, names) in cold.answer.by_file.iter_mut() {
        names.sort_unstable();
    }

    let _ = save_edit(&cx, &mut store, &lent, "small-answer", toolchain, &tools, &cold, Printed::default(), (lines.0, &lines.1),
        None, &leaves, &journal, alloc, frame, &[], (None, core::num::NonZeroU32::MIN), crate::engine_answer::SaveBase::Keep).expect("save cold");
    lent.commit().expect("commit cold");
    drop(cold);

    let pointer = load_pointer(&cx, &mut store, "small-answer").expect("store reads").expect("pointer").expect("valid pointer");
    // D5 S4b: no header shards are written; the pointer names the index absent.
    assert!(matches!(pointer.headers, Headers::Absent { .. }), "cold save names headers absent");
    let directory = open_root(&cx, &mut store, pointer.root, alloc).expect("store reads").expect("valid root");
    assert_eq!(directory.bits, 1, "root-only directory");
    assert!(!directory.is_compact() && directory.task_chunks.is_empty(), "root-only directory has no BEXT chunks");
    let snapshot = store.snapshot_in(alloc).expect("snapshot");
    let rows_names_t2 = crate::engine_answer_rows::root_names_at("small-answer", frame);
    let rows_root_t2 = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names_t2.checkout.as_str())
        .expect("load_root")
        .expect("rows root pinned")
        .expect("rows root readable");
    let rows_t2 = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_t2, alloc)
        .expect("load_rows")
        .expect("rows answer readable");
    let stored = Stored::new(&directory, &snapshot, &pointer.headers, Check::Store, alloc).with_rows(Some(rows_t2));

    let new_source = ContentId([2; 32]);
    let plan = Planned { name: graph, source: new_source, file: graph_file, phase: graph_phase };
    let members = [plan];
    let edit = Edit { files: &[(graph_file, &members)] };
    let mut engine = Engine::new_in(tools, stored.answer(), &edit, Everything, Plant::None, alloc).expect("start edit");
    assert_eq!(engine.next_phase().expect("open phase"), Some(graph_phase));
    assert_eq!(engine.tasks().len(), 1);
    let run = engine.tasks()[0];
    let after = blaze_drive::key::content_key(b"small-after");
    store.put(&cx, after, b"small-after").expect("new payload");
    let mut batch = Buffer::new_in(alloc);
    batch.done.push(Done {
        name: graph, key: run.key, out: after.0, defines: Vec::new_in(alloc), reads: Vec::new_in(alloc), findings: 0, failed: false,
    });
    engine.merge(core::slice::from_mut(&mut batch)).expect("merge");
    assert_eq!(engine.next_phase().expect("settled"), None);
    let finished = engine.finish().expect("finish");
    let mut payloads = BTreeMap::new_in(alloc);
    payloads.insert(graph, after);
    let changed = Kept::after(BTreeMap::new_in(alloc), finished.answer, &finished.causes, payloads);

    let _ = save_edit(&cx, &mut store, &lent, "small-answer", toolchain, &tools, &changed, Printed::default(), (lines.0, &lines.1),
        Some(&stored), &leaves, &journal, alloc, frame, &[], (Some(pointer.root), core::num::NonZeroU32::MIN), crate::engine_answer::SaveBase::Keep).expect("publish edit");
    lent.commit().expect("commit edit");

    let pointer2 = load_pointer(&cx, &mut store, "small-answer").expect("store reads").expect("updated pointer").expect("valid pointer");
    // D5 S4b: every save names the index absent; the rows form is the header source.
    assert!(
        matches!(pointer2.headers, Headers::Absent { .. }),
        "editing 1 producer row names headers absent (no shards written)",
    );
    let next = open_root(&cx, &mut store, pointer2.root, alloc).expect("store reads").expect("updated root");
    let reopened = store.snapshot_in(alloc).expect("snapshot after commit");
    let rows_root_t2_inc = crate::engine_answer_rows::load_root(&cx, &mut store, rows_names_t2.checkout.as_str())
        .expect("load_root inc")
        .expect("rows root pinned")
        .expect("rows root readable");
    let rows_t2_inc = crate::engine_answer_rows::load_rows(&cx, &mut store, &rows_root_t2_inc, alloc)
        .expect("load_rows inc")
        .expect("rows answer readable");
    let answer = Stored::new(&next, &reopened, &pointer2.headers, Check::Store, alloc).with_rows(Some(rows_t2_inc));
    let header = answer.header(graph).expect("read producer header").expect("updated graph stands");
    assert_eq!(header.record, Some(after));
    assert_eq!(answer.read_counts(), (0, 0), "updated producer header is answered from the rows form, reading no pages");
}

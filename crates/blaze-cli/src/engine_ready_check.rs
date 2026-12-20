//! The `check` edit path's kinds on `Ready` (blaze-engine ready.rs, shell.rs), D187: the drive
//! of `check --driver=ready` (engine_check.rs `ready_drive` is its coordinator). Its seams: the
//! read seam `blaze_engine::CellDigests` (engine.rs; `View` and [`HostCells`] answer it), the
//! host's unrecorded `Recorded::peek`/`row` and its `placed` (kinds.rs), `BodyRunner::run_body`
//! (engine_bodies.rs: the `Sync` part of a setup a run reads, the phase path's `Shared` but for
//! today's digests) and `Prepared::join_ready` (THE ONE JOIN both drivers call),
//! `LintsStage::lint_one`/`keep` (engine_lints.rs) and `engine_answer::save_changes` (the ready
//! commit: pages alone, the header index left `Headers::Absent`, no shard read or written).
//!
//! Here: the six kinds an edit can enter (`FileItems`, `Given`, `Signature`, `ImplBucket`, `Lint`,
//! `BodyCheck`; the precondition engine_ready_edit.rs `admit` refuses any other), the request-wide
//! [`Sink`] (the lint units kept by `Lint` runs on workers, the body rows the bodies' setup
//! decided at the plan, each body's lines and findings, each kind's typed error), the pool
//! ([`Workers`]), the drive itself ([`drive_edit`]) and the drive's stop as the command's error
//! ([`stopped`]). The commit's planted bug is engine_ready_edit.rs `CommitPlant`.
//!
//! What a kind holds is `Sync` by construction: the sink behind its one lock holds only `Send`
//! parts (a kind's failure as [`KindError`], owned and `Copy`, never the command's `CliError`),
//! and the `BodyCheck` kind holds the setup's [`BodyRunner`], never the bodies' stage, whose
//! frame-held findings are the coordinator's alone.
//!
//! What still scales with the checkout on this path (engine_check.rs `checking` runs it before
//! the drive, as the phase path does): the layout, `discover`'s read back, the whole `plan`
//! (every file's outline read back or made) and the bodies' setup (`BodiesStage::prepare`:
//! every member's group from every outline). The floor needs those per member at need, from
//! records a body edit does not move: a member's setup keyed by its files' entry digests, its
//! files' heads from their stored `FileItems` rows' cells, the uncovered note a member's own, and
//! the names world's inputs from the `CrateScope` rows' pages.

use blaze_drive::key::Name;
use blaze_drive::{Kind, Locate};
// `Ran` here is the engine's (kinds.rs); engine_bodies.rs `Ran` is a body's row.
use blaze_engine::kinds::{Ask, Defines, Failure, KindFacts, Out, Outcome, Owed, ROW_CELL, Ran, Recorded, Refusal, TaskKind};
use blaze_engine::{CellDigests, CellId, Done, Planned, RowFacts, SVec, Stage, Stands, Task};
use blaze_ids::ContentId;
use blaze_own::SharedAlloc;
use bstd::cx::Cx;
use bstd::fs::{Dir, ReadWrite};

use crate::CliError;
use crate::engine_bodies::{BodyRun, BodyRunner};
use crate::engine_check::EngineCheckError;
use crate::engine_lints::{LintsStage, UnitKept};
use crate::engine_tasks::Outlined;

/// How a run's result stands beside its kind's: `owed` when the stage said the result is right
/// for this request only (engine_bodies.rs `Buffer::owed`, a stopped slice), else `stands`.
#[derive(Clone, Copy)]
enum Standing {
    As(Stands),
    Owed,
}

/// The one conversion from a stage's `Done` to the engine's result: its read list placed with
/// the host (`Recorded::placed`: each read final for the reader and at today's digest, K1, K2),
/// then a refused read ending the run in `Need`, then its defines checked sorted and once (K3).
/// Its findings count goes on `out`, the one place the engine's row takes it from (a row's
/// count is the phase path's `Done::findings`: one number, both drivers).
fn ran_of<'a>(src: &Recorded<'_, 'a>, done: Done<'a>, standing: Standing, out: &mut Out<'a>) -> Ran<'a> {
    if let Err(refusal) = src.placed(&done.reads) {
        return Ran::Failed(refusal);
    }
    if let Some(needs) = src.need() {
        return Ran::Need(needs);
    }
    out.set_findings(done.findings);
    let reads = match src.reads() {
        Ok(reads) => reads,
        Err(refusal) => return Ran::Failed(refusal),
    };
    match (done.failed, standing) {
        // A stopped run is no refusal of its reads: the machine stopped it (the stage's frame,
        // its deadline), so it is entered again by the next request.
        (true, Standing::Owed) => Ran::Done(Outcome::failed(done.out, Failure::Owed(Owed::Machine), reads)),
        // A kind that stands by its key fails by its key (a refusal of its own text).
        (true, Standing::As(Stands::ByKey)) => Ran::Done(Outcome::failed(done.out, Failure::ByKey, reads)),
        (true, Standing::As(_)) => Ran::Done(Outcome::failed(done.out, Failure::ByReads, reads)),
        (false, standing) => match Defines::sorted(done.name, done.defines) {
            Ok(defines) => {
                let stands = match standing {
                    Standing::As(stands) => stands,
                    Standing::Owed => Stands::OwedNextRequest,
                };
                Ran::Done(Outcome::made(done.out, defines, stands, reads))
            }
            Err(refusal) => Ran::Failed(refusal),
        },
    }
}

/// The task's file's place in the planner's outlines and its outline.
fn outline_of<'o, 'h>(outlined: &'o [Outlined<'h>], file: Name) -> Option<(usize, &'o Outlined<'h>)> {
    outlined.binary_search_by(|one| one.name.cmp(&file)).ok().and_then(|at| outlined.get(at).map(|one| (at, one)))
}

/// The source of the unit `name` as its file's outline lists it.
fn unit_of(one: &Outlined<'_>, name: Name) -> Option<ContentId> {
    one.made.as_ref().ok().and_then(|record| {
        record.parts.iter().find_map(|part| match (part.name == name, part.locate) {
            (true, Locate::Source(source)) => Some(source),
            _ => None,
        })
    })
}

/// What the kinds' runs hand the coordinator beside their rows, behind one named lock (rule
/// 12): made before the drive, read whole after it by [`Sink::into_sunk`], and DROPPED AT THE
/// REQUEST'S END. It is a memo within one request, nothing of it is kept or read by the next
/// (rule 70); a row is the engine's alone, so the next request reuses rows, never this.
pub(crate) struct Sink<'a, 'f> {
    alloc: SharedAlloc<'a>,
    sunk: blaze_core::lock::Lock<Sunk<'a, 'f>>,
    /// The `BodyCheck` rows the bodies' setup decided before any check (engine_bodies.rs
    /// `prepare`: a refusal at the plan, a body no unit holds, a file no member holds), read only:
    /// a run of such a task answers this row, its read list read again through the host (a `Need`
    /// leaves it here for the run after).
    decided: blaze_engine::Buffer<'a>,
}

/// The sink's contents, taken whole after the drive.
pub(crate) struct Sunk<'a, 'f> {
    /// Each entered lint task's kept result, pushed when its `Lint` task finishes on a worker and
    /// sorted by name in [`Sunk::keep_lints`] (rule 25).
    lints: SVec<'a, (Name, UnitKept)>,
    /// Each body run's lines, findings and frozen-head counts, its row given to the engine.
    pub(crate) bodies: SVec<'a, BodyRun<'a, 'f>>,
    /// Each run's typed error, by its task (rule 19): the engine is told [`Refusal::Host`].
    failed: SVec<'a, (Name, KindError)>,
    /// Each recomputed outline the cold Outlines drive made (D157 endgame slice 1), by name
    /// after the drive: the request's outline table, assembled by the coordinator.
    pub(crate) outlines: SVec<'a, Outlined<'a>>,
    /// Lint tasks the FileItems growth planned during a drive (D157 endgame slice 2): the
    /// coordinator inserts them into the phased engine after the Outlines merge.
    pub(crate) grown_lints: SVec<'a, Planned>,
    /// FileItems files merged this drive (D157 slice 3): completion witnesses for Names
    /// growth planning at the coordinator's Outlines hook.
    pub(crate) grown_files: SVec<'a, Name>,
    /// Names answers computed in-kind (D157 Names Step A), drained by the coordinator
    /// through `NamesStage::file_answer` in entered order.
    pub(crate) names: SVec<'a, (Name, crate::engine_names::WorkerAnswer<'a>)>,
    /// Names typed stops (D157 Names Step A): the first is the command's error when the
    /// drive stops on one (`stopped` prefers it over the Host marker).
    pub(crate) stops: SVec<'a, (Name, crate::engine_names::WorkerError)>,
    /// Each in-kind names run's task-frame committed bytes (the wave accounting's scratch).
    pub(crate) names_committed: SVec<'a, (Name, u64)>,
    /// Heads answers computed in-kind (D157 Heads H1b), drained into the stage by
    /// `HeadsStage::absorb_head_answers` in name order.
    pub(crate) heads: SVec<'a, (Name, crate::engine_heads::HeadAnswer<'a>)>,
    /// Tables answers computed in-kind (D157 Heads H2), drained by the coordinator through
    /// `HeadsStage::absorb_tables` in entered order.
    pub(crate) tables: SVec<'a, (Name, crate::engine_heads::TablesAnswer<'a>)>,
    /// Scripts answers computed in-kind (D157 Script Step A), drained by the coordinator
    /// through `ScriptsStage::file_parts` in entered order.
    pub(crate) scripts: SVec<'a, (Name, crate::engine_scripts::ScriptOutcome<'a>)>,
    /// Script typed stops (D157 Script Step A): the first is the command's error when the
    /// drive stops on one (`stopped` prefers it, as for names stops).
    pub(crate) scripts_stops: SVec<'a, (Name, std::string::String)>,
}

/// What a kind's run could not do (rule 19), as a worker hands it to the coordinator: owned,
/// `Copy` and `Send` (a run is on any thread, and the command's `CliError` is not `Send`), made
/// the command's `EngineCheckError` when the drive stops ([`stopped`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum KindError {
    /// The ready path's own inconsistency: `EngineCheckError::ReadyHost`.
    Host { task: Name, what: &'static str },
    /// A body its setup did not leave to check: `EngineCheckError::Unplaced`.
    NotInSetup(crate::engine_bodies::NotInSetup),
}

impl From<KindError> for EngineCheckError {
    fn from(error: KindError) -> EngineCheckError {
        match error {
            KindError::Host { task, what } => EngineCheckError::ReadyHost { task, what },
            KindError::NotInSetup(error) => error.into(),
        }
    }
}

impl<'a, 'f> Sink<'a, 'f> {
    /// A request's sink over the body rows `prepare` decided.
    pub(crate) fn new(decided: blaze_engine::Buffer<'a>, alloc: SharedAlloc<'a>) -> Sink<'a, 'f> {
        Sink {
            alloc,
            sunk: blaze_core::lock::Lock::new(
                "engine.ready.sink",
                Sunk { lints: SVec::new_in(alloc), bodies: SVec::new_in(alloc), failed: SVec::new_in(alloc), outlines: SVec::new_in(alloc), grown_lints: SVec::new_in(alloc), grown_files: SVec::new_in(alloc), names: SVec::new_in(alloc), stops: SVec::new_in(alloc), names_committed: SVec::new_in(alloc), heads: SVec::new_in(alloc), tables: SVec::new_in(alloc), scripts: SVec::new_in(alloc), scripts_stops: SVec::new_in(alloc) },
            ),
            decided,
        }
    }

    /// `task`'s row as the bodies' setup decided it, copied into `out`'s allocator with each read
    /// digest read again through the host: `None` when the setup left the body to check. The
    /// setup read its digests before the drive, through the engine's view of the last answer; the
    /// host holds each placed read to today's digest (K1), so the list is the setup's, its digests
    /// today's (a definer not final yet ends the run in `Need`, `ran_of`). How it stands is the
    /// phase merge's: owed when the setup listed it owed, else on its reads.
    fn decided(&self, src: &Recorded<'_, 'a>, task: &Task, alloc: SharedAlloc<'a>) -> Option<(Done<'a>, Standing)> {
        let name = task.planned.name;
        let row = self.decided.done.iter().find(|done| done.name == name)?;
        let mut defines = SVec::with_capacity_in(row.defines.len(), alloc);
        defines.extend_from_slice(&row.defines);
        let mut reads = SVec::with_capacity_in(row.reads.len(), alloc);
        reads.extend(row.reads.iter().map(|(id, _)| (*id, src.peek(id).unwrap_or(blaze_drive::key::ABSENT))));
        let done = Done { name, key: row.key, out: row.out, defines, reads, findings: row.findings, failed: row.failed };
        let standing = match self.decided.owed.contains(&name) {
            true => Standing::Owed,
            false => Standing::As(Stands::ByReads),
        };
        Some((done, standing))
    }

    /// One in-kind names answer for the coordinator's drain (D157 Names Step A).
    pub(crate) fn names_answer(&self, name: Name, answer: crate::engine_names::WorkerAnswer<'a>) {
        self.sunk.lock().names.push((name, answer));
    }

    pub(crate) fn names_committed(&self, name: Name, committed: u64) {
        self.sunk.lock().names_committed.push((name, committed));
    }

    /// One in-kind heads answer for the coordinator's drain (D157 Heads H1b).
    pub(crate) fn heads_answer(&self, name: Name, answer: crate::engine_heads::HeadAnswer<'a>) {
        self.sunk.lock().heads.push((name, answer));
    }

    /// One in-kind tables answer for the coordinator's drain (D157 Heads H2).
    pub(crate) fn tables_answer(&self, name: Name, answer: crate::engine_heads::TablesAnswer<'a>) {
        self.sunk.lock().tables.push((name, answer));
    }

    /// One in-kind scripts answer for the coordinator's drain (D157 Script Step A).
    pub(crate) fn scripts_answer(&self, name: Name, answer: crate::engine_scripts::ScriptOutcome<'a>) {
        self.sunk.lock().scripts.push((name, answer));
    }

    /// A scripts typed stop for `name` (D157 Script Step A): kept whole for `stopped`, and
    /// the refusal that stops the drive naming it.
    pub(crate) fn script_stop(&self, name: Name, words: std::string::String) -> Ran<'a> {
        self.sunk.lock().scripts_stops.push((name, words));
        Ran::Failed(Refusal::Host { name })
    }

    /// `name`'s script answer payload bytes, copied into `frame` (D157 Script Step A): a
    /// dependent run handed its producer's record as the phased job handed it from the store.
    pub(crate) fn script_payload<'t>(&self, name: Name, frame: &'t bstd::mem::Frame) -> Option<&'t [u8]> {
        let sunk = self.sunk.lock();
        let (_, answer) = sunk.scripts.iter().find(|(one, _)| *one == name)?;
        let made = answer.made.as_ref().ok()?;
        Some(frame.alloc_slice_copy(&made.payload))
    }

    /// A names typed stop for `name` (D157 Names Step A): kept whole for `stopped`, and
    /// the refusal that stops the drive naming it.
    pub(crate) fn names_stop(&self, name: Name, error: crate::engine_names::WorkerError) -> Ran<'a> {
        self.sunk.lock().stops.push((name, error));
        Ran::Failed(Refusal::Host { name })
    }

    /// `error` kept for `name`, and the refusal that stops the drive naming it.
    fn fail(&self, name: Name, error: KindError) -> Ran<'a> {
        self.sunk.lock().failed.push((name, error));
        Ran::Failed(Refusal::Host { name })
    }

    pub(crate) fn alloc(&self) -> SharedAlloc<'a> {
        self.alloc
    }

    pub(crate) fn into_sunk(self) -> Sunk<'a, 'f> {
        self.sunk.into_inner()
    }
}

impl<'a, 'f> Sunk<'a, 'f> {
    /// The typed error a run kept for `name`, taken.
    pub(crate) fn failure(&mut self, name: Name) -> Option<KindError> {
        let at = self.failed.iter().position(|(one, _)| *one == name)?;
        Some(self.failed.remove_swap(at).1)
    }

    /// The lint units whose tasks ran, into the stage (`LintsStage::keep`), in name order (rule 25).
    pub(crate) fn keep_lints(&mut self, lints: &mut LintsStage) {
        self.lints.sort_unstable_by_key(|(name, _)| *name);
        for (_, kept) in self.lints.drain(..) {
            lints.keep(kept);
        }
    }
}

/// The drive's stop as the command's error: a kind's [`Refusal::Host`] is the typed error that
/// kind kept (rule 19), any other the driver's own, copied into the command's heap.
pub(crate) fn stopped(error: blaze_engine::ready::Error<'_>, sunk: &mut Sunk<'_, '_>, heap: SharedAlloc<'static>) -> CliError {
    // A scripts typed stop (D157 Script Step A) is the command's error whole, ahead of the
    // Host marker its run returned to stop the drive.
    if !sunk.scripts_stops.is_empty() {
        let (_, words) = sunk.scripts_stops.remove_swap(0);
        return CliError::Text { what: crate::engine_head_notes::leak(blaze_own::Alloc::from(heap), format_args!("{words}")) };
    }
    // A names typed stop (D157 Names Step A) is the command's error whole, ahead of the
    // Host marker its run returned to stop the drive.
    if !sunk.stops.is_empty() {
        let (_, error) = sunk.stops.remove_swap(0);
        return error.into();
    }
    if let blaze_engine::ready::Error::Refused { name, refusal: Refusal::Host { .. } } = &error
        && let Some(kept) = sunk.failure(*name)
    {
        return EngineCheckError::from(kept).into();
    }
    EngineCheckError::Ready(error.detach_in(heap)).into()
}

/// `FileItems`: an edited file's outline, made by the planner and published here as the phase
/// path's `Tasks::outline` does: the same function, so the two drivers' rows are one code's.
///
/// None of the three kinds plans: an edited file's tasks are planned whole by
/// engine_ready_edit.rs `file_tasks`, the one plan of a file both drivers make (its heads too,
/// which no kind here runs: the precondition keeps a moved head on the phase path). Since D157
/// slice 2 this kind grows: a merged FileItems owes a growth, asked of THIS kind (the shell
/// asks the grower's kind), sunk for the coordinator; Ask::File is never asked by the shell.
pub(crate) struct FileItemsKind<'p, 'h, 'a, 'f> {
    pub(crate) outlined: &'p [Outlined<'h>],
    pub(crate) external: &'p [Name],
    pub(crate) rules: blaze_lint::RuleSet,
    pub(crate) sink: Option<&'p Sink<'a, 'f>>,
}

/// Sink one grown file's Lint tasks (D157 slice 2 correction: the shell asks the GROWER's
/// kind, so FileItemsKind/OutlineComputeKind answer here, not LintKind).
fn grow_lints_into(outlined: &[Outlined<'_>], external: &[Name], rules: &blaze_lint::RuleSet, sink: &Sink<'_, '_>, by: Name) {
    if let Ok(at) = outlined.binary_search_by_key(&by, |one| one.name)
        && let Some(one) = outlined.get(at)
    {
        let planned = crate::engine_lints::plan(core::slice::from_ref(one), external, rules, sink.alloc());
        sink.sunk.lock().grown_lints.extend(planned.into_iter());
    }
}

impl<'a> TaskKind<'a, Cx> for FileItemsKind<'_, '_, 'a, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: Kind::FileItems, stage: Stage::Outlines, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: Kind::FileItems, ask })
    }

    /// Reads nothing: it stands by its key (the file's text and edition, the module form).
    fn run(&self, _cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let done = crate::engine_tasks::Tasks { outlined: self.outlined }.outline(task, out.alloc());
        // D157 slice 2 (corrected): growth rides the run, not a Grow action — engine.grow
        // refuses a grower whose name is its file (FileItems), so the merged task itself
        // sinks its file's Lint tasks for the coordinator's post-merge insertion.
        if let Some(sink) = self.sink {
            grow_lints_into(self.outlined, self.external, &self.rules, sink, task.planned.name);
            sink.sunk.lock().grown_files.push(task.planned.name);
        }
        ran_of(src, done, Standing::As(Stands::ByKey), out)
    }
}

/// FileItems with the outline recomputed in the run (D157 endgame slice 1): the parse
/// (work::outline_file) runs on the worker from the plan-retained job, the made record is
/// sunk for the coordinator's outline table, and the row is Tasks::outline over that one
/// record (the one code both drivers share). The plan-time table still plans Names;
/// replacing it is the next slice.
pub(crate) struct OutlineComputeKind<'p, 'h, 'a, 'f> {
    pub(crate) jobs: &'p [crate::engine_check::OutlineJob<'h>],
    /// The plan-time outlines for lint growth (a discovered file's record is planned on its own
    /// next iteration; its base fields come from its job).
    pub(crate) outlined: &'p [Outlined<'h>],
    pub(crate) external: &'p [Name],
    pub(crate) rules: blaze_lint::RuleSet,
    pub(crate) root: &'p Dir<ReadWrite>,
    pub(crate) sink: &'p Sink<'a, 'f>,
}

impl<'a> TaskKind<'a, Cx> for OutlineComputeKind<'_, '_, 'a, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: Kind::FileItems, stage: Stage::Outlines, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: Kind::FileItems, ask })
    }

    fn run(&self, cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        let alloc = out.alloc();
        let Some(job_at) = self.jobs.binary_search_by_key(&name, |one| one.name).ok() else {
            return self.sink.fail(name, KindError::Host { task: name, what: "a FileItems task with no plan-retained outline job (engine_ready_check.rs OutlineComputeKind)" });
        };
        let job = &self.jobs[job_at];
        let Some(slot) = core::str::from_utf8(&job.slot).ok() else {
            return self.sink.fail(name, KindError::Host { task: name, what: "a FileItems task whose slot is not UTF-8 (engine_ready_check.rs OutlineComputeKind)" });
        };
        let made = if job.flags & crate::sweep::ABSENT != 0 && !crate::data_include::is_data(job.edition) {
            let mut made = crate::work::Record::new_in(name, alloc);
            made.out = crate::engine_check::absent_module_out();
            Ok(made)
        } else {
            let work_job = crate::work::Job { name, slot, flags: job.flags, edition: job.edition, expect: job.expect, lints: job.lints };
            match crate::work::outline_file(cx, self.root, &work_job, cx.frame(), alloc) {
                Ok(made) => made,
                Err(_) => return self.sink.fail(name, KindError::Host { task: name, what: "a FileItems task whose file could not be read in its run (engine_ready_check.rs OutlineComputeKind)" }),
            }
        };
        let path = crate::sweep::real_path_in(slot, job.flags, alloc);
        let local = Outlined { name, path, source: job.source, outline_source: job.outline_source, edition: job.edition, made };
        let done = crate::engine_tasks::Tasks { outlined: core::slice::from_ref(&local) }.outline(task, alloc);
        // The plan-time table holds placeholders for files this drive outlines; the run's own
        // record is the one lints plan from. A discovered file is not in that table: its plan
        // (outline, lints, heads, bodies) is given whole when it is filed after the merge.
        if self.outlined.binary_search_by_key(&name, |one| one.name).is_ok() {
            grow_lints_into(core::slice::from_ref(&local), self.external, &self.rules, self.sink, name);
        }
        self.sink.sunk.lock().grown_files.push(name);
        self.sink.sunk.lock().outlines.push(local);
        ran_of(src, done, Standing::As(Stands::ByKey), out)
    }
}
/// `Given`: one checkout read (planned by `engine_script_reads::plan` from today's leaf rows,
/// e.g. a data file read by a body via `include_str!`). Defines its `WHOLE` cell as today's
/// answer digest, reading nothing: stands by its key, identical to the phase path's `ScriptsStage`.
pub(crate) struct GivenKind<'p, 'a, 'f> {
    pub(crate) given: &'p [(Name, ContentId)],
    pub(crate) sink: &'p Sink<'a, 'f>,
}

impl<'a> TaskKind<'a, Cx> for GivenKind<'_, 'a, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: Kind::Given, stage: Stage::Scripts, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: Kind::Given, ask })
    }

    fn run(&self, _cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        let Some(&(_, answer)) = self.given.binary_search_by_key(&name, |(one, _)| *one).ok().and_then(|at| self.given.get(at)) else {
            return self.sink.fail(name, KindError::Host { task: name, what: "a `Given` task whose answer is not in today's planned checkout reads (engine_ready_check.rs `GivenKind`)" });
        };
        let done = crate::engine_script_reads::given_done(task, answer, out.alloc());
        ran_of(src, done, Standing::As(Stands::ByKey), out)
    }
}

/// One precomputed `Signature` or `ImplBucket` row from the coordinator's pre-heads wave
/// (`engine_check.rs::ready_pre_heads`), published through `Ready`'s [`HeadKind`] so its row,
/// defines, reads, and findings pass through `Ready`'s `Recorded::placed` (K1, K2, K3) and commit
/// identically to the phase path.
pub(crate) struct PreHead<'a> {
    pub(crate) done: Done<'a>,
    pub(crate) owed: bool,
}

/// `Signature` or `ImplBucket` on `Ready`: waits until its file (for `Signature`) and every
/// definer in its precomputed read list are final, then publishes the precomputed row through
/// [`ran_of`] so `Recorded::placed` verifies every read against today's host digests.
pub(crate) struct HeadKind<'p, 'a, 'f, 'r, 's, 'l, 'h, 'o, 'v, 'e> {
    pub(crate) kind: Kind,
    pub(crate) pre: &'p [PreHead<'a>],
    pub(crate) sink: &'p Sink<'a, 'f>,
    /// In-kind execution (D157 Heads H1b): retained prep over which one `Signature` task's
    /// heads run here; `None` on the ImplBucket and ready arms, which publish precomputed rows.
    pub(crate) inputs: Option<&'p crate::engine_heads::HeadKindInputs<'p, 'r, 's, 'l, 'h, 'o, 'v, 'e>>,
    /// In-kind `ImplBucket` execution (D157 Heads H2); `None` on the Signature and ready arms.
    pub(crate) tables: Option<&'p crate::engine_heads::TablesKindInputs<'p, 'r, 's, 'l, 'h, 'o, 'v, 'e>>,
}

impl<'a> TaskKind<'a, Cx> for HeadKind<'_, 'a, '_, '_, '_, '_, '_, '_, '_, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: self.kind, stage: Stage::Heads, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: self.kind, ask })
    }

    fn run(&self, _cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        if self.kind == Kind::Signature {
            let _ = src.row(task.planned.file);
        }
        let signature_inputs = self.inputs;
        let mut outcome_and_meta: Option<(crate::engine_heads::HeadOutcome<'a>, Option<(blaze_id::CrateItemKey, bool)>)> = None;
        if let Some(inputs) = signature_inputs
            && inputs.has_task(name)
        {
            outcome_and_meta = inputs.run_task(_cx, task, out.alloc()).map(|outcome| (outcome, None));
        } else if let Some(tables) = self.tables
            && tables.has_task(name)
        {
            outcome_and_meta = tables.run_task(_cx, task, out.alloc()).map(|run| { let meta = (run.krate, run.shelved); (run.outcome, Some(meta)) });
        }
        if let Some((mut outcome, tables_run)) = outcome_and_meta {
            // D157 Heads H1b/H2: execute this task in-kind over the retained prep, then
            // publish through `ran_of` exactly as a precomputed row publishes.
            let alloc = out.alloc();
            let mut reads: SVec<'a, (CellId, ContentId)> = SVec::with_capacity_in(outcome.reads.len(), alloc);
            for id in outcome.reads.iter() {
                reads.push((*id, src.peek(id).unwrap_or(blaze_drive::key::ABSENT)));
            }
            if let Some(needs) = src.need() {
                return Ran::Need(needs);
            }
            // `require_producers`, in kind: a read of a `Signature`/`FileItems` cell no final
            // row defines (an absent digest once every definer is final) refuses the task whole.
            if tables_run.is_none() && outcome.refusal.is_none() {
                for (id, digest) in reads.iter() {
                    if matches!(id.of.kind, Kind::Signature | Kind::FileItems) && *digest == blaze_drive::key::ABSENT {
                        let why = crate::engine_head_notes::leak(signature_inputs.expect("a signature run checked above").words(), format_args!("head {:?} read {:?}, which its producer did not define", name, id));
                        outcome.refusal = Some((why, false));
                        break;
                    }
                }
            }
            let mut record_reads: std::vec::Vec<(Name, ContentId), std::alloc::Global> = std::vec::Vec::with_capacity_in(reads.len(), std::alloc::Global);
            for group in reads.chunk_by(|a, b| a.0.of == b.0.of) {
                if let Some((id, digest)) = group.first() {
                    record_reads.push((id.of, *digest));
                }
            }
            let (done, standing) = match outcome.refusal {
                Some((_why, owed)) => {
                    let done = Done { name, key: task.key, out: crate::work::failed_out(), defines: SVec::new_in(alloc), reads, findings: 1, failed: true };
                    let standing = if owed { Standing::Owed } else { Standing::As(Stands::ByReads) };
                    (done, standing)
                }
                None => {
                    let mut defines = SVec::with_capacity_in(outcome.defines.len(), alloc);
                    defines.extend_from_slice(&outcome.defines);
                    let done = Done { name, key: task.key, out: outcome.out, defines, reads, findings: outcome.findings, failed: false };
                    (done, Standing::As(Stands::ByReads))
                }
            };
            match tables_run {
                Some((krate, shelved)) => self.sink.tables_answer(name, crate::engine_heads::TablesAnswer { outcome, record_reads, krate, shelved }),
                None => self.sink.heads_answer(name, crate::engine_heads::HeadAnswer { file: task.planned.file, outcome, record_reads }),
            }
            return ran_of(src, done, standing, out);
        }
        let Some(pre) = self.pre.binary_search_by_key(&name, |one| one.done.name).ok().and_then(|at| self.pre.get(at)) else {
            return self.sink.fail(name, KindError::Host { task: name, what: "a `Signature`/`ImplBucket` task with no precomputed row (engine_ready_check.rs `HeadKind`)" });
        };
        let alloc = out.alloc();
        let mut reads = SVec::with_capacity_in(pre.done.reads.len(), alloc);
        for &(id, _) in pre.done.reads.iter() {
            reads.push((id, src.peek(&id).unwrap_or(blaze_drive::key::ABSENT)));
        }
        if let Some(needs) = src.need() {
            return Ran::Need(needs);
        }
        let mut defines = SVec::with_capacity_in(pre.done.defines.len(), alloc);
        defines.extend_from_slice(&pre.done.defines);
        let done = Done {
            name,
            key: task.key,
            out: pre.done.out,
            defines,
            reads,
            findings: pre.done.findings,
            failed: pre.done.failed,
        };
        let standing = if pre.owed { Standing::Owed } else { Standing::As(Stands::ByReads) };
        ran_of(src, done, standing, out)
    }
}

/// `Script` / `MacroModule` / `Given` on `Ready` (D157 S5, slice 7): `Script`/`MacroModule`
/// publish one precomputed row (the Scripts stage computed it into a temp buffer,
/// `Pipeline::collect`'s finish) through the shell so its row, defines, reads and findings
/// pass `Recorded::placed` verification against the seeded host, as `HeadKind` does for
/// heads; `Given` computes its row here from the planned given table (a pure lookup).
pub(crate) struct ScriptKind<'p, 'a, 'f, 'j, 'h> {
    pub(crate) kind: Kind,
    pub(crate) given: &'p [(Name, ContentId, crate::engine_script_reads::ReadKind)],
    pub(crate) sink: &'p Sink<'a, 'f>,
    /// In-kind execution (D157 Script Step A): retained prep over which one task's job runs
    /// here; `None` on the Pipeline arm, which still publishes precomputed rows.
    pub(crate) inputs: Option<&'p crate::engine_scripts::ScriptKindInputs<'f, 'j, 'h>>,
}

impl<'a> TaskKind<'a, Cx> for ScriptKind<'_, 'a, '_, '_, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: self.kind, stage: Stage::Scripts, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: self.kind, ask })
    }

    fn run(&self, _cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        if self.kind == Kind::Given {
            let Some(entry) = self.given.binary_search_by_key(&name, |(name, _, _)| *name).ok().and_then(|at| self.given.get(at)) else {
                return self.sink.fail(name, KindError::Host { task: name, what: "a `Given` task with no planned given cell (engine_ready_check.rs `ScriptKind`)" });
            };
            let done = crate::engine_script_reads::given_done(task, entry.1, out.alloc());
            if let Some(needs) = src.need() {
                return Ran::Need(needs);
            }
            return ran_of(src, done, Standing::As(Stands::ByReads), out);
        }
        if let Some(inputs) = self.inputs
            && inputs.has_task(name)
        {
            let prep = inputs.prep_for(name).expect("has_task checked the prep table");
            let alloc = out.alloc();
            let heap_alloc = inputs.heap.alloc();
            let mut heap_inputs: blaze_own::Vec<blaze_drive::Input, blaze_own::Alloc<'static>> = blaze_own::Vec::new_in(heap_alloc);
            let mut heap_failed: blaze_own::Vec<Name, blaze_own::Alloc<'static>> = blaze_own::Vec::new_in(heap_alloc);
            let mut producer_bytes: blaze_own::Vec<(Name, &[u8]), &bstd::mem::Frame> = blaze_own::Vec::new_in(_cx.frame());
            for read in prep.reads.iter() {
                if inputs.entered_contains(*read) {
                    match src.row(*read) {
                        Ok(Some(facts)) if !facts.failed => {
                            heap_inputs.push(blaze_drive::Input { name: *read, at: facts.key, out: facts.out });
                            if let Some(bytes) = self.sink.script_payload(*read, _cx.frame()) {
                                producer_bytes.push((*read, bytes));
                            }
                        }
                        Ok(Some(_)) | Ok(None) => heap_failed.push(*read),
                        Err(_) => {}
                    }
                } else if let Some((_, key, out, bytes)) = prep.standing.iter().find(|(one, _, _, _)| one == read) {
                    heap_inputs.push(blaze_drive::Input { name: *read, at: *key, out: *out });
                    if !bytes.is_empty() {
                        producer_bytes.push((*read, bytes));
                    }
                } else {
                    heap_failed.push(*read);
                }
            }
            producer_bytes.sort_unstable_by_key(|(one, _)| *one);
            if let Some(needs) = src.need() {
                return Ran::Need(needs);
            }
            let drive = crate::engine_units::drive_task(name, task.key, task.planned.source, heap_inputs, heap_failed, heap_alloc);
            let shown = inputs.board.show_kind(Stage::Scripts, prep.work_kind, prep.label, 0, inputs.board.now(inputs.clock));
            let slot = if name.kind == Kind::MacroModule { Some(shown.handle()) } else { None };
            let ran = inputs.run_task(_cx, task, drive, &producer_bytes, slot, alloc);
            shown.end(inputs.board.now(inputs.clock));
            let outcome = match ran {
                Ok(Some(outcome)) => outcome,
                Ok(None) => return self.sink.fail(name, KindError::Host { task: name, what: "a `Script`/`MacroModule` task with prep but no outcome (engine_ready_check.rs `ScriptKind`)" }),
                Err(words) => return self.sink.script_stop(name, words),
            };
            let done = match &outcome.made {
                Ok(made) => {
                    let mut reads: SVec<'a, (CellId, ContentId)> = SVec::with_capacity_in(made.reads.len() + outcome.drive_inputs.len(), alloc);
                    for (read, _) in made.reads.iter() {
                        let id = CellId { of: *read, cell: crate::engine_tasks::WHOLE };
                        reads.push((id, src.peek(&id).unwrap_or(blaze_drive::key::ABSENT)));
                    }
                    for (input, _) in outcome.drive_inputs.iter() {
                        let id = CellId { of: *input, cell: crate::engine_tasks::WHOLE };
                        reads.push((id, src.peek(&id).unwrap_or(blaze_drive::key::ABSENT)));
                    }
                    reads.sort_unstable_by_key(|(id, _)| *id);
                    reads.dedup_by_key(|(id, _)| *id);
                    let mut defines = SVec::with_capacity_in(1, alloc);
                    defines.push((crate::engine_tasks::WHOLE, made.out));
                    Done { name, key: task.key, out: made.out, defines, reads, findings: made.findings, failed: false }
                }
                Err(_) if outcome.owed => crate::engine_tasks::failed(task, alloc),
                Err(_) => {
                    let mut reads: SVec<'a, (CellId, ContentId)> = SVec::with_capacity_in(outcome.drive_inputs.len() + outcome.drive_failed.len(), alloc);
                    for (input, _) in outcome.drive_inputs.iter() {
                        let id = CellId { of: *input, cell: crate::engine_tasks::WHOLE };
                        reads.push((id, src.peek(&id).unwrap_or(blaze_drive::key::ABSENT)));
                    }
                    for read in outcome.drive_failed.iter() {
                        reads.push((CellId { of: *read, cell: crate::engine_tasks::WHOLE }, blaze_drive::key::ABSENT));
                    }
                    crate::engine_tasks::failed_with(task, reads, alloc)
                }
            };
            if let Some(needs) = src.need() {
                return Ran::Need(needs);
            }
            let standing = if outcome.owed || (outcome.made.is_ok() && outcome.worker.as_ref().is_some_and(|worker| worker.unkept.is_some())) {
                Standing::Owed
            } else {
                Standing::As(Stands::ByReads)
            };
            self.sink.scripts_answer(name, outcome);
            return ran_of(src, done, standing, out);
        }
        self.sink.fail(name, KindError::Host { task: name, what: "a `Script`/`MacroModule` task with no in-kind prep (engine_ready_check.rs `ScriptKind`)" })
    }
}

/// `CrateScope` on `Ready` (D157 S6): publishes one precomputed names row (the Names stage
/// computed it into a temp buffer, `Pipeline::collect`'s finish) through the shell so its row,
/// defines, reads and findings pass `Recorded::placed` verification against the seeded host,
/// as `HeadKind` does for heads.
pub(crate) struct NamesKind<'p, 'a, 'f, 'h> {
    /// In-kind compute (D157 Names Step A): retained prep + frozen inputs; `None` on the
    /// Pipeline arm, which still publishes precomputed rows.
    pub(crate) inputs: Option<&'p crate::engine_names::NamesKindInputs<'p, 'f, 'h>>,
    pub(crate) prep: &'p [crate::engine_names::NamesPrep<'p, 'f>],
    pub(crate) sink: &'p Sink<'a, 'f>,
}

impl<'a> TaskKind<'a, Cx> for NamesKind<'_, 'a, '_, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: Kind::CrateScope, stage: Stage::Names, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: Kind::CrateScope, ask })
    }

    fn run(&self, _cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        if let Some(inputs) = self.inputs {
            let Some(prep) = self.prep.binary_search_by_key(&name, |one| one.name).ok().and_then(|at| self.prep.get(at)) else {
                return self.sink.fail(name, KindError::Host { task: name, what: "a `CrateScope` task with no retained names prep (engine_ready_check.rs `NamesKind`)" });
            };
            let alloc = out.alloc();
            return match inputs.run_kind(prep, _cx, task, alloc) {
                Ok(answer) => {
                    let mut reads = SVec::with_capacity_in(answer.done.reads.len(), alloc);
                    for &(id, _) in answer.done.reads.iter() {
                        reads.push((id, src.peek(&id).unwrap_or(blaze_drive::key::ABSENT)));
                    }
                    if let Some(needs) = src.need() {
                        return Ran::Need(needs);
                    }
                    let mut defines = SVec::with_capacity_in(answer.done.defines.len(), alloc);
                    defines.extend_from_slice(&answer.done.defines);
                    let done = Done {
                        name,
                        key: task.key,
                        out: answer.done.out,
                        defines,
                        reads,
                        findings: answer.done.findings,
                        failed: answer.done.failed,
                    };
                    self.sink.names_committed(name, _cx.frame().committed() as u64);
                    self.sink.names_answer(name, answer);
                    ran_of(src, done, Standing::As(Stands::ByReads), out)
                }
                Err(error) => self.sink.names_stop(name, error),
            };
        }
        self.sink.fail(name, KindError::Host { task: name, what: "a `CrateScope` task with no in-kind prep (engine_ready_check.rs `NamesKind`)" })
    }
}

/// `Units` / `UnitGraph` / `Fetch` on `Ready` (D157 S7): one discovered record published
/// through the shell — the run is publish() itself (a pure function of the discovered table),
/// standing as the phased arm stands it (owed outside the checkout, else by its reads).
pub(crate) struct UnitKind<'p, 'h> {
    pub(crate) kind: Kind,
    pub(crate) discovered: &'p crate::engine_units::Discovered<'h>,
}

impl<'a> TaskKind<'a, Cx> for UnitKind<'_, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: self.kind, stage: Stage::Units, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: self.kind, ask })
    }

    fn run(&self, _cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let done = crate::engine_check::publish(self.discovered, task, out.alloc());
        let standing = match self.discovered.stands(task.planned.name) {
            Stands::OwedNextRequest => Standing::Owed,
            _ => Standing::As(Stands::ByReads),
        };
        ran_of(src, done, standing, out)
    }
}

/// `Lint`: one file's lint task (planned by `file_tasks`, engine_lints.rs `plan`).
/// Runs [`LintsStage::lint_one`] directly on the ready pool concurrently with `BodyCheck` once
/// its file's `FileItems` row is final (`Stage::Lints` depends only on `Stage::Units` and
/// `Stage::Outlines` in `blaze-engine` kinds.rs / ready.rs). Reads nothing in its recorded read
/// list: it stands by its key.
pub(crate) struct LintKind<'p, 'h, 'a, 'f> {
    pub(crate) lints: &'p LintsStage,
    pub(crate) root: &'p Dir<ReadWrite>,
    pub(crate) outlined: &'p [Outlined<'h>],
    pub(crate) sink: &'p Sink<'a, 'f>,
}

impl<'a> TaskKind<'a, Cx> for LintKind<'_, '_, 'a, '_> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: Kind::Lint, stage: Stage::Lints, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: Kind::Lint, ask })
    }

    fn run(&self, cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        // Wait until this file's `FileItems` row is final (unrecorded peek): in Tick 1 `FileItems`
        // runs and merges in sub-millisecond time while `Lint` and `BodyCheck` park in O(1); in
        // Tick 2 `Lint` and `BodyCheck` wake together and execute concurrently across all workers.
        let _ = src.row(task.planned.file);
        if let Some(needs) = src.need() {
            return Ran::Need(needs);
        }
        let Some((file, outline)) = outline_of(self.outlined, task.planned.file) else {
            return self.sink.fail(name, KindError::Host { task: name, what: "a `Lint` task whose file is none of the request's outlines" });
        };
        if unit_of(outline, name).is_none() {
            return self.sink.fail(name, KindError::Host { task: name, what: "a `Lint` task its file's outline lists no unit of" });
        }
        let (done, kept) = self.lints.lint_one(cx, self.root, file, outline, task, out.alloc());
        let ran = ran_of(src, done, Standing::As(Stands::ByKey), out);
        if let Ran::Done(_) = &ran {
            self.sink.sunk.lock().lints.push((name, kept));
        }
        ran
    }
}

/// The host as the body's read seam (`blaze_engine::CellDigests`): each digest PEEKED, not
/// recorded (a body places its own read list after reading, engine_bodies.rs `row_of`, and
/// [`ran_of`] hands that list to `Recorded::placed`, which holds each to today's digest). A read
/// the host refuses (its definer not final, K2) is remembered by the host and answered here as
/// ABSENT; [`ran_of`] asks the host's need before taking any result, so a result computed over
/// such a placeholder is never kept: the run is dropped whole and run again when the definer is
/// final.
struct HostCells<'s, 'r, 'a> {
    src: &'s Recorded<'r, 'a>,
}

impl CellDigests for HostCells<'_, '_, '_> {
    fn cell(&self, id: &CellId) -> ContentId {
        self.src.peek(id).unwrap_or(blaze_drive::key::ABSENT)
    }

    fn row_failed(&self, name: Name) -> Option<bool> {
        self.src.row(name).ok().flatten().map(|row| row.failed)
    }

    fn hit(&self, name: Name, key: blaze_drive::Key) -> Option<RowFacts> {
        self.src.hit(&CellId { of: name, cell: ROW_CELL }, key).ok().flatten()
    }
}

/// `BodyCheck`: one body, entered by the forward wake, run by `run_body` over the request's one
/// setup (the coordinator's `prepare`, its `Sync` part [`BodyRunner`]: `None` when the setup
/// stopped, every row then decided), every cell read through the host: a cell whose definer is
/// not final ends the run in `Need`, and `Ready` runs it again when it is (K2). Its lines and
/// findings go to the [`Sink`] once its result is the engine's (a `Need` drops them with the
/// run's `Out`); its typed error is kept there too (rule 19).
pub(crate) struct BodyKind<'p, 'f, 'r, 'a> {
    pub(crate) runner: Option<BodyRunner<'p, 'f, 'r>>,
    pub(crate) sink: &'p Sink<'a, 'f>,
    pub(crate) given_entering: &'p [Name],
    pub(crate) head_entering: &'p [Name],
}

impl<'a> TaskKind<'a, Cx> for BodyKind<'_, '_, '_, 'a> {
    fn facts(&self) -> KindFacts {
        KindFacts { kind: Kind::BodyCheck, stage: Stage::Bodies, grows_into: None }
    }

    fn plan(&self, ask: Ask, _out: &mut SVec<'a, Planned>) -> Result<(), Refusal> {
        Err(Refusal::CannotPlan { kind: Kind::BodyCheck, ask })
    }

    fn run(&self, cx: &Cx, src: &Recorded<'_, 'a>, task: &Task, out: &mut Out<'a>) -> Ran<'a> {
        let name = task.planned.name;
        // A row the setup decided (no check to run): the phase path's same row.
        if let Some((done, standing)) = self.sink.decided(src, task, out.alloc()) {
            return ran_of(src, done, standing, out);
        }
        let Some(runner) = self.runner.as_ref() else {
            return self.sink.fail(name, KindError::Host { task: name, what: "a body to check, but its setup stopped before any crate was read and decided every row (engine_bodies.rs `groups`)" });
        };
        // Check whether the body's own `FileItems` (`task.planned.file`), any entering `Given`
        // cells, and the member's `CrateScope` are final before opening scope crates or
        // typechecking: when an edited file's `FileItems` or `Given` is still running in Tick 1,
        // every `BodyCheck` would otherwise open its scope crates, typecheck, and discard all work
        // with `Ran::Need` at `ran_of`. Peeking finality up front fails in O(1) and parks the body
        // until Tick 1 merges so each body runs once.
        let _ = src.row(task.planned.file);
        for &given in self.given_entering {
            let _ = src.peek(&CellId { of: given, cell: crate::engine_tasks::WHOLE });
        }
        for &head in self.head_entering {
            let _ = src.row(head);
        }
        if let Some(own) = runner.own_scope_cell(name) {
            let _ = src.peek(&own);
        }
        if let Some(needs) = src.need() {
            return Ran::Need(needs);
        }
        let cells = HostCells { src };
        let mut run = match runner.run_body(cx, &cells, task, out.alloc()) {
            Ok(run) => run,
            Err(error) => return self.sink.fail(name, KindError::NotInSetup(error)),
        };
        // No body makes a record inline today (engine_script_reads.rs is the one maker); one
        // that did would need `Out::make` and its maker's read (invariant 12): refused, named.
        if !run.out.made.is_empty() {
            return self.sink.fail(name, KindError::Host { task: name, what: "a body made a record inline; the ready path carries none yet" });
        }
        let Some(at) = run.out.done.iter().position(|done| done.name == name) else {
            return self.sink.fail(name, KindError::Host { task: name, what: "its body run filed no row of it" });
        };
        let done = run.out.done.remove_swap(at);
        let standing = match run.out.owed.contains(&name) {
            true => Standing::Owed,
            false => Standing::As(Stands::ByReads),
        };
        let ran = ran_of(src, done, standing, out);
        if let Ran::Done(_) = &ran {
            self.sink.sunk.lock().bodies.push(run);
        }
        ran
    }
}

/// What the ready drive of one edit gives the coordinator: the engine's finished answer (its
/// `causes` the tasks entered), what the kinds sank (the lint units to keep, the bodies' lines
/// and findings) and the tasks whose run panicked, each answered by the shell's fault.
pub(crate) struct Driven<'a, 'f> {
    pub(crate) finished: blaze_engine::Finished<'a>,
    pub(crate) sunk: Sunk<'a, 'f>,
    pub(crate) panicked: SVec<'a, Name>,
}

/// The stages a ready edit reads, made by the coordinator before the drive: the read-only lint
/// stage (with priors loaded, run concurrently with `BodyCheck` inside the drive) and checkout
/// root, and the bodies' one setup (`BodiesStage::prepare` over the ready engine's view before
/// the drive, which takes any `CellDigests`) as its runs read it (`Prepared::runner` over
/// `BodiesStage::reads_view`) with the rows that setup decided with no check to run (its buffer).
pub(crate) struct Stages<'p, 'f, 'r, 'a> {
    pub(crate) lints: &'p LintsStage,
    pub(crate) root: &'p Dir<ReadWrite>,
    pub(crate) runner: Option<BodyRunner<'p, 'f, 'r>>,
    pub(crate) decided: blaze_engine::Buffer<'a>,
    pub(crate) pre_heads: &'p [PreHead<'a>],
    pub(crate) head_entering: &'p [Name],
    pub(crate) external: &'p [Name],
    pub(crate) rules: blaze_lint::RuleSet,
}

/// One edit on `Ready` (D187): `engine` (made by the coordinator over the last answer with the
/// edited files' plans, each from engine_ready_edit.rs `file_tasks`, and scoped to the forward
/// wake's entering names, which the precondition `admit` let through: every one a `FileItems`,
/// `Given`, `Signature`, `ImplBucket`, `Lint` or `BodyCheck` task) driven on `pool` by its six
/// kinds, and finished. A stop is the command's typed error: a kind's own (rule 19) or the
/// driver's ([`stopped`]), copied into `heap`. Nothing here reads a header shard or a page beyond
/// what the host reads for a woken task's row and its reads' definers.
#[expect(clippy::too_many_arguments, reason = "the request's edge: each argument one handle of it")]
pub(crate) fn drive_edit<'a, 'f>(
    engine: blaze_engine::Engine<'a, crate::engine_ready_edit::Entering<'_>>,
    given_answers: &[(Name, ContentId)],
    given_entering: &[Name],
    outlined: &[Outlined<'_>],
    stages: Stages<'_, 'f, '_, 'a>,
    pool: &mut Workers<'_>,
    alloc: SharedAlloc<'a>,
    heap: SharedAlloc<'static>,
) -> Result<Driven<'a, 'f>, CliError> {
    let sink: Sink<'a, 'f> = Sink::new(stages.decided, alloc);
    // The kinds borrow the sink for the drive alone: it is taken whole after it.
    let drove = {
        let outlines = FileItemsKind { outlined, external: stages.external, rules: stages.rules, sink: Some(&sink) };
        let given = GivenKind { given: given_answers, sink: &sink };
        let signatures = HeadKind { kind: Kind::Signature, pre: stages.pre_heads, sink: &sink, inputs: None, tables: None };
        let impl_buckets = HeadKind { kind: Kind::ImplBucket, pre: stages.pre_heads, sink: &sink, inputs: None, tables: None };
        let lint = LintKind { lints: stages.lints, root: stages.root, outlined, sink: &sink };
        let body = BodyKind { runner: stages.runner, sink: &sink, given_entering, head_entering: stages.head_entering };
        let list: [&dyn TaskKind<'a, Cx>; 6] = [&outlines, &given, &signatures, &impl_buckets, &lint, &body];
        let kinds = blaze_engine::kinds::Kinds::new(&list).map_err(EngineCheckError::ReadyKinds)?;
        // Every other kind is the plan's and stood (kinds.rs `KindTable::stood`): its rows served
        // as stored, and a name of it with no row that nothing plans or owes read as absent, as
        // the phase path reads a body's read of a head entry no head task is named for, or of the
        // impl bucket of a crate with no impl. A stood task that would move is entered by the wake
        // and refused by its kind before any run (engine_ready_edit.rs `admit`).
        let table = kinds.table().map_err(EngineCheckError::ReadyKinds)?.stood(&blaze_drive::Kind::ALL);
        // On threads the core's workers are the tick (ready.rs `Options::workers`): every task of
        // a tick starts at its opening and a tick is one batch of the pool, which narrows it to
        // the command's threads (`Workers::run`).
        let limits = blaze_engine::ready::Limits::SHIPPED;
        let options = blaze_engine::ready::Options { alloc, workers: limits.tick, kinds: table, limits };
        match blaze_engine::ready::Ready::new(engine, options, blaze_own::planted::NoPlant) {
            Ok(ready) => blaze_engine::shell::drive(ready, &kinds, pool, alloc),
            Err(error) => Err(error),
        }
    };
    let mut sunk = sink.into_sunk();
    let blaze_engine::shell::Drove { quiet, panicked } = drove.map_err(|error| stopped(error, &mut sunk, heap))?;
    let finished = quiet.finish()?;
    Ok(Driven { finished, sunk, panicked })
}

/// A ready engine task's frame: `FileItems` and `Given` use almost none, `Lint` runs in-frame for
/// small edits and reserves `LINTS_FRAME` only when needed, and `BodyCheck` reserves its own
/// stretch/scratch frames (`BODIES_FRAME`/`BODY_SCRATCH`), so a 4 MiB reserve avoids 256 MiB
/// mmap/munmap churn on every tick's jobs.
pub(crate) const READY_TASK_FRAME: usize = 4 << 20;

/// The command's workers as the shell's pool (blaze-engine shell.rs `Pool`): each job of a
/// batch spawned on the request's scope with its own frame, its run timed on the command's
/// clock (rule 75: the clock is handed in), a run that unwinds caught at its edge
/// (`work::unwinding`, rule 20) and its job marked panicked. The clock is in nanoseconds from
/// `start`, the units the request's deadline is given in.
pub(crate) struct Workers<'c> {
    pub(crate) cx: &'c Cx,
    pub(crate) clock: &'c bstd::clock::Clock,
    pub(crate) start: bstd::clock::Instant,
    pub(crate) workers: core::num::NonZeroU32,
    /// The frame one job's run may use (`cx.frame()` on its worker context).
    pub(crate) frame_bytes: usize,
}

/// `now` on the request's clock: nanoseconds from `start`.
fn at(start: bstd::clock::Instant, now: bstd::clock::Instant) -> blaze_engine::code_pool::Time {
    blaze_engine::code_pool::Time(now.since(start).map_or(0, crate::engine_times::ns))
}

impl<'a> blaze_engine::shell::Pool<'a> for Workers<'_> {
    type Cx = Cx;

    fn now(&self) -> blaze_engine::code_pool::Time {
        at(self.start, self.clock.now())
    }

    fn run(&mut self, jobs: &mut [blaze_engine::shell::Job<'a>], until: blaze_engine::code_pool::Time, work: &(dyn Fn(&Cx, &mut blaze_engine::shell::Job<'a>) + Sync)) {
        let start = self.start;
        let frame_bytes = self.frame_bytes;
        if jobs.len() <= 1 || self.workers.get() <= 1 {
            for job in jobs.iter_mut() {
                let began = at(start, self.clock.now());
                if began.0 > until.0 {
                    continue;
                }
                // Run in the job's own frame: the coordinator's context frame belongs to its
                // caller (the main frame or a phase engine's root), not to a Names/Scripts task's
                // SCOPE_FRAME/SCRIPT_FRAME budget.
                let ran = crate::work::unwinding(|| self.cx.scratch(frame_bytes, |cx| work(cx, job)));
                if matches!(ran, Ok(Ok(()))) {
                    job.timed(began, at(start, self.clock.now()));
                } else {
                    job.panicked();
                }
            }
            return;
        }
        let clock = self.clock;
        let workers = self.workers;
        // One job per leaf for small batches so every task overlaps cleanly; balanced grain for
        // large batches so frame reserves stay bounded by `O(workers)`. Any spawn/join failure
        // leaves its job unrun or untimed, which the shell names (`Error::Unrun`, rule 3).
        let grain = if jobs.len() <= usize::try_from(self.workers.get()).unwrap_or(1).saturating_mul(2) {
            1
        } else {
            crate::par_split::balanced_grain(jobs.len(), self.workers, 1)
        };
        // The calling thread runs the rightmost inline leaf of `for_each_mut`. Give that leaf its
        // own `frame_bytes` scratch frame too (the same budget each spawned task gets), not the
        // coordinator's frame: a Names/Scripts/Heads job on the inline leaf otherwise runs under
        // the smaller root frame and exhausts its child shares.
        let ran = crate::work::unwinding(|| {
            self.cx.scratch(frame_bytes, |cx| {
                let cx = cx.span("engine: a ready batch");
                let _ = crate::par_split::for_each_mut::<_, bstd::task::TaskError, _>(
                    &cx,
                    workers,
                    jobs,
                    grain,
                    "engine ready task",
                    frame_bytes,
                    |cx: &Cx, _base: usize, slice: &mut [blaze_engine::shell::Job<'a>]| {
                        for job in slice.iter_mut() {
                            let began = at(start, clock.now());
                            // A job not started by the deadline is left unrun (shell.rs `Pool::run`).
                            if began.0 > until.0 {
                                continue;
                            }
                            if crate::work::unwinding(|| work(cx, job)).is_err() {
                                job.panicked();
                            }
                            job.timed(began, at(start, clock.now()));
                        }
                        Ok(())
                    },
                );
            })
        });
        if !matches!(ran, Ok(Ok(()))) {
            for job in jobs.iter_mut() {
                job.panicked();
            }
        }
    }
}

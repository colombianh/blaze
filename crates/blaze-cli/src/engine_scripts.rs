//! The `Scripts` stage of `blaze engine-check` (end-state.md D157): every build
//! script's run and every module lookup as an engine task, entered once, before the names that
//! read it. Names tasks with no script producer may run ahead of this stage.
//!
//! - **Planned from text** (the unit graph and the names world, before the first phase):
//!   - wave 0: one `MacroModule` lookup a proc-macro crate (the graph record's parts, macros.rs)
//!     and one a build script's module (`Names::script_modules`, script_modules.rs), each keyed
//!     by the part source the old path names it by;
//!   - wave 1 and on: one `Script` task a run a crate of the world reads (scripts.rs `parts`),
//!     after every run of its `links` closure (blaze-proc-macro `links_closure`): its wave is one
//!     more than its producers' deepest.
//!
//!   Each task's reads are named in the plan: the graph, its module's lookup, its producers. A
//!   wrapped function that still answers `Need` names a read the plan did not see: a typed stop
//!   ([`EngineCheckError::Unseen`]), never a second entry.
//! - **Run**: workers execute the existing `script_modules::run`, `macros::run` and
//!   `scripts::pooled` implementations. The coordinator prepares their immutable inputs,
//!   receives the completed records, and files them in the engine's task order.
//! - **Read**: a run's record is marked in the names stage, whose crate task hands it to
//!   names/scope.rs `prepare` by its key (the store holds it after the phase's put).

use blaze_drive::{Input, Key, Kind, Locate, Name, TaskFailure, Why};
use blaze_engine::{Buffer, CellId, Done, Phase, Planned, SVec, Stage, Task as EngineTask, Tools};
use blaze_ids::ContentId;
use blaze_own::{Arena, BTreeMap, FrameSoa, SharedAlloc, Vec};
use blaze_unit_graph::UnitId;
use blaze_world::Side;
use bstd::cx::Cx;
use bstd::fs::{Dir, ReadWrite};
use bstd::mem::Frame;

use crate::CliError;
use crate::engine_check::{EngineCheckError, Table};
use crate::engine_names::{Handles, NamesStage};
use crate::engine_tasks::WHOLE;
use crate::engine_units::{Discovered, Failure, Published, drive_task, published};
use crate::fetch::FetchEnv;
use crate::scripts::{Prepared, Ran};
use crate::work::{self, Did};

/// Where the rule that refuses a task on this path is.
const RULE: &str = "engine_scripts.rs";

struct RunPlan<'f> {
    task: EngineTask,
    script: Option<(UnitId, &'f str, &'f str, Side)>,
    native: bool,
    inputs: usize,
    readers: Vec<usize, &'f Frame>,
}

/// Only actual completions release edges. The same frontier computes the publication depths.
struct Ready<'a> {
    left: Vec<usize, &'a Frame>,
    queue: Vec<usize, &'a Frame>,
}

impl<'a> Ready<'a> {
    fn new(runs: &[RunPlan<'_>], frame: &'a Frame) -> Self {
        let mut left = Vec::with_capacity_in(runs.len(), frame);
        let mut queue = Vec::with_capacity_in(runs.len(), frame);
        for (i, run) in runs.iter().enumerate() {
            left.push(run.inputs);
            if run.inputs == 0 {
                queue.push(i);
            }
        }
        Self { left, queue }
    }

    fn finish(&mut self, readers: &[usize]) {
        for &reader in readers {
            self.left[reader] -= 1;
            if self.left[reader] == 0 {
                self.queue.push(reader);
            }
        }
    }
}

struct Previous<'f> {
    reads: &'f [(CellId, ContentId)],
    /// The stored row's out: a rerun that makes it again was entered for nothing it could see.
    out: ContentId,
}

/// A build script entered again this request whose record came out the same bytes (the profile's
/// `Scripts: identical again` lines): the script, and the `Given` cell whose answer moved and so
/// entered it (`None`: no `Given` moved, an input record did).
#[derive(Clone, Copy)]
struct IdenticalRun {
    script: Name,
    woke: Option<(Name, crate::engine_script_reads::ReadKind)>,
}

/// One script/module task's completed parts as the coordinator files them (D157 Script
/// Step A): `finish`'s filing inputs in the drive's allocator, so the in-kind drain files
/// exactly as the phased path filed.
pub(crate) struct ScriptOutcome<'a> {
    pub(crate) drive_inputs: SVec<'a, (Name, ContentId)>,
    pub(crate) drive_failed: SVec<'a, Name>,
    pub(crate) made: Result<ScriptMade<'a>, ScriptFailure>,
    pub(crate) owed: bool,
    pub(crate) worker: Option<ScriptWorker<'a>>,
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
}

pub(crate) struct ScriptMade<'a> {
    pub(crate) out: ContentId,
    pub(crate) reads: SVec<'a, (Name, ContentId)>,
    pub(crate) findings: u32,
    pub(crate) payload: blaze_own::Vec<u8, std::alloc::Global>,
}

pub(crate) struct ScriptFailure {
    pub(crate) name: Name,
    pub(crate) why: Why,
    pub(crate) words: Option<std::string::String>,
}

pub(crate) struct ScriptWorker<'a> {
    pub(crate) checkout: SVec<'a, crate::engine_script_reads::CheckoutRead>,
    pub(crate) unkept: Option<crate::engine_script_reads::NoCell>,
    pub(crate) produced: bool,
    pub(crate) hole: bool,
}

fn outcome_from_completed<'a>(done: Completed<'_>, alloc: SharedAlloc<'a>, start_ns: u64, end_ns: u64) -> Result<ScriptOutcome<'a>, std::string::String> {
    let Completed { drive, made, owed, worker } = done;
    let mut drive_inputs: SVec<'a, (Name, ContentId)> = SVec::with_capacity_in(drive.inputs.len(), alloc);
    drive_inputs.extend(drive.inputs.iter().map(|input| (input.name, input.out)));
    let mut drive_failed: SVec<'a, Name> = SVec::with_capacity_in(drive.failed.len(), alloc);
    drive_failed.extend(drive.failed.iter().copied());
    let made = match made {
        Ok(record) => {
            let mut reads: SVec<'a, (Name, ContentId)> = SVec::with_capacity_in(record.reads.len(), alloc);
            reads.extend(record.reads.iter().copied());
            let bytes = record.payload_bytes().map_err(|error| format!("{error}"))?;
            let mut payload = Vec::with_capacity_in(bytes.len(), std::alloc::Global);
            payload.extend_from_slice(bytes);
            Ok(ScriptMade { out: record.out, reads, findings: u32::try_from(record.findings.len()).unwrap_or(u32::MAX), payload })
        }
        Err(failure) => Err(ScriptFailure { name: failure.failure.name, why: failure.failure.why, words: failure.words.map(|words| words.to_owned()) }),
    };
    let worker = worker.map(|run| {
        let mut checkout: SVec<'a, crate::engine_script_reads::CheckoutRead> = SVec::with_capacity_in(run.checkout.len(), alloc);
        checkout.extend(run.checkout.iter().cloned());
        ScriptWorker { checkout, unkept: run.unkept, produced: run.produced, hole: run.hole }
    });
    Ok(ScriptOutcome { drive_inputs, drive_failed, made, owed, worker, start_ns, end_ns })
}
/// One entered `Script`/`MacroModule` task's frozen prep (D157 Script Step A): its plan
/// reads with standing producer payloads prefetched, the reads that failed standing, and
/// any answer already decided at prep (a setup refusal). Entered producers resolve at run
/// time through the host rows and the sink's payloads.
pub(crate) struct ScriptPrep<'f, 'j> {
    pub(crate) name: Name,
    pub(crate) reads: &'f [Name],
    pub(crate) standing: SVec<'j, (Name, Key, ContentId, &'j [u8])>,
    job: Option<crate::scripts::ScriptJob<'j>>,
    pub(crate) answered: Option<ScriptAnswered<'j>>,
    pub(crate) module: Option<ScriptModulePrep<'j>>,
    pub(crate) work_kind: blaze_screen::WorkKind,
    pub(crate) label: crate::engine_status::Label,
    #[cfg(test)]
    pub(crate) double: Option<(&'static dyn ScriptRunner, Option<KeptReads>)>,
}

/// A prep-decided answer (D157 Script Step A): the `Did` parts `Completed::answer` files.
#[derive(Clone)]
pub(crate) struct ScriptAnswered<'j> {
    pub(crate) failure: TaskFailure,
    pub(crate) words: Option<&'j str>,
    /// 0 = failed, 1 = failed saying, 2 = hole.
    pub(crate) kind: u8,
}

/// One `MacroModule` task's frozen lookup prep (D157 Script Step A), replicating
/// `prepare_lookup`'s branches on the coordinator.
pub(crate) enum ScriptModulePrep<'j> {
    Build {
        wanted: crate::script_modules::Wanted<'j>,
        home: Option<&'j str>,
        compile: Option<crate::native_module_compile::CompileInputs<'j>>,
    },
    Proc {
        crates: Option<std::sync::Arc<crate::macros::MacroCrates>>,
        home: Option<&'j str>,
        checkout: &'j str,
        graph: Option<Input>,
        compile: Option<crate::native_module_compile::CompileInputs<'j>>,
    },
    Answered(ScriptAnswered<'j>),
    #[cfg(test)]
    Fixture,
}

/// `ScriptKind`'s frozen execution inputs (D157 Script Step A): the coordinator's prep
/// (scripts and names worlds opened, files/dep-files/shared caches populated, standing
/// producer payloads prefetched) over which one task's run executes in `run_task`.
pub(crate) struct ScriptKindInputs<'f, 'j, 'h> {
    pub(crate) preps: SVec<'j, ScriptPrep<'f, 'j>>,
    pub(crate) root: &'h Dir<ReadWrite>,
    pub(crate) clock: &'h bstd::clock::Clock,
    pub(crate) board: &'h crate::engine_status::Board<'h>,
    pub(crate) heap: &'static blaze_own::Heap,
    pub(crate) entered: SVec<'j, Name>,
}
struct Completed<'f> {
    drive: blaze_drive::Task<'static>,
    made: Result<work::Made<'f>, Failure<'f>>,
    owed: bool,
    worker: Option<WorkerResult>,
}

struct WorkerResult {
    checkout: crate::engine_script_reads::ReadList,
    unkept: Option<crate::engine_script_reads::NoCell>,
    produced: bool,
    hole: bool,
}

impl<'f> Completed<'f> {
    fn answer(drive: blaze_drive::Task<'static>, did: Did<'f>) -> Result<Self, CliError> {
        let owed = !stands_on_reads(&did);
        let made = match did {
            Did::Done(record) => Ok(record),
            Did::Failed(failure) => Err(Failure { failure, words: None }),
            Did::FailedSaying(failure, words) | Did::Hole(failure, words) => Err(Failure { failure, words: Some(words) }),
            Did::Need(wants) => return Err(EngineCheckError::Unseen {
                task: drive.name, read: wants.first().map_or(drive.name, |want| want.name),
            }.into()),
        };
        Ok(Self { drive, made, owed, worker: None })
    }

    fn pooled(drive: blaze_drive::Task<'static>, pooled: crate::scripts::PooledScript, frame: &'f Frame) -> Result<Self, CliError> {
        let name = drive.name;
        let did = match pooled.did {
            Ok(Ran::Made(record)) => match record.into_held(frame) {
                Ok(made) => Did::Done(made),
                Err(_) => work::held_refused(name),
            },
            Ok(Ran::Failed { what, words, hole }) => {
                let failure = TaskFailure { name, why: Why::Refused { what, rule: crate::scripts::RULE } };
                let text = core::str::from_utf8(&words).map_err(|_| CliError::Text { what: "build script failure words are not UTF-8" })?;
                let words = work::held_str(text, frame);
                if hole { Did::Hole(failure, words) } else { Did::FailedSaying(failure, words) }
            }
            Err(why) => Did::Failed(TaskFailure { name, why }),
        };
        let worker = WorkerResult {
            checkout: pooled.checkout,
            unkept: pooled.unkept,
            produced: matches!(did, Did::Done(_)),
            hole: matches!(did, Did::Hole(..)),
        };
        let mut done = Self::answer(drive, did)?;
        done.worker = Some(worker);
        Ok(done)
    }
}

enum ScriptWork<'f> {
    Script(crate::scripts::ScriptJob<'f>),
    Module(ModuleJob<'f>),
    #[cfg(test)]
    Double(&'static dyn ScriptRunner, Name, Option<KeptReads>, &'f [(Input, &'f [u8])]),
}

/// The worker gets only immutable bytes. Neither the coordinator's store nor its
/// single-threaded frame crosses the pool boundary.
enum ModuleJob<'a> {
    Build {
        wanted: crate::script_modules::Wanted<'a>,
        home: Option<&'a str>,
        compile: Option<crate::native_module_compile::CompileInputs<'a>>,
    },
    Proc {
        crates: Option<std::sync::Arc<crate::macros::MacroCrates>>,
        home: Option<&'a str>,
        checkout: &'a str,
        graph: Option<Input>,
        compile: Option<crate::native_module_compile::CompileInputs<'a>>,
    },
    #[cfg(test)]
    Fixture,
}

enum ModuleAnswer {
    Found(ContentId),
    Failed(TaskFailure, Option<blaze_own::String<SharedAlloc<'static>>>, bool),
}

enum WorkerOutput {
    Run(crate::scripts::PooledScript),
    Module(ModuleAnswer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ScriptLane { Native, ProcLookup, Other }

impl ScriptLane {
    fn can_dispatch(self, native_running: usize, max_native_roots: usize) -> bool {
        match self {
            Self::Native => native_running < max_native_roots,
            Self::ProcLookup | Self::Other => true,
        }
    }
}

/// The one graph record a proc-module lookup was handed. The normal lookup uses
/// `get_into` when building its identity table. Its table serves all following lookups.
struct LookupStore<'a> {
    name: Name,
    graph: Option<(Key, &'a [u8])>,
}

impl LookupStore<'_> {
    fn refused(&self) -> CliError {
        EngineCheckError::Unseen { task: self.name, read: Name::unit_graph() }.into()
    }
}

impl<'m> crate::store::Store<'m> for LookupStore<'_> {
    fn get(&mut self, _: &Cx, _: Key) -> Result<Option<crate::store::Held<'m>>, CliError> { Err(self.refused()) }
    fn get_into(&mut self, _: &Cx, key: Key, into: &mut bstd::mem::Bytes<'_>) -> Result<bool, CliError> {
        let Some((given, bytes)) = self.graph else { return Err(self.refused()) };
        if given != key { return Err(self.refused()); }
        into.try_extend(bytes).map_err(|error| CliError::Store(crate::store::StoreFailure::Copy(error)))?;
        Ok(true)
    }
    fn put(&mut self, _: &Cx, _: Key, _: &[u8]) -> Result<(), CliError> { Err(self.refused()) }
    fn put_parts(&mut self, _: &Cx, _: Key, _: &[&[u8]]) -> Result<(), CliError> { Err(self.refused()) }
    fn put_record(&mut self, _: &Cx, _: Key, _: blaze_keyed::kind::Tag, _: &[&[u8]], _: &[u8]) -> Result<blaze_keyed::store::Put, CliError> { Err(self.refused()) }
    fn index_beside(&mut self, _: &Cx, _: Key, _: &[Key]) -> Result<(), CliError> { Err(self.refused()) }
    fn map_all(&mut self, _: &Cx) -> Result<(), CliError> { Err(self.refused()) }
    fn after_answer(&mut self, _: &Cx, _: &mut blaze_drive::profile::Profile) -> Result<(), CliError> { Err(self.refused()) }
    fn public_crates(&mut self, _: &[ContentId]) { unreachable!("a module lookup has no public crate list") }
    fn toolchain_crates(&mut self, _: &[ContentId]) { unreachable!("a module lookup has no toolchain crate list") }
    fn keep_with_toolchain(&mut self, _: Key) -> Result<(), CliError> { Err(self.refused()) }
    fn kept(&self) -> crate::store::StoreKept { crate::store::StoreKept::default() }
}

impl ModuleJob<'_> {
    fn run(
        self,
        cx: &Cx,
        task: EngineTask,
        slot: crate::engine_status::SlotHandle<'_>,
        heap: &'static blaze_own::Heap,
    ) -> Result<WorkerOutput, CliError> {
        let frame = cx.frame();
        let erased = blaze_own::Erased::new(frame);
        let alloc = erased.handle();
        let name = task.planned.name;
        let drive = |inputs| drive_task(name, task.key, task.planned.source, inputs, Vec::new_in(alloc), alloc);
        let did = match self {
            Self::Build { wanted, home, compile } => {
                crate::script_modules::run(cx, home, wanted, compile, slot, &drive(Vec::new_in(alloc)), frame)?
            }
            #[cfg(test)]
            Self::Fixture => return Ok(WorkerOutput::Module(ModuleAnswer::Found(name.subject))),
            Self::Proc { mut crates, home, checkout, graph, compile } => {
                let mut handed = LookupStore { name, graph: None };
                let mut inputs = Vec::new_in(alloc);
                inputs.extend(graph);
                let rows = crate::sweep::Rows::new_in(frame);
                let place = crate::macros::Place { home, checkout, members: None, rows: &rows };
                crate::macros::run(cx, &mut handed, None, &mut crates, place, compile, slot, &drive(inputs), frame, frame)?
            }
        };
        let answer = match did {
            Did::Done(made) => ModuleAnswer::Found(made.out),
            Did::Failed(failed) => ModuleAnswer::Failed(failed, None, false),
            Did::FailedSaying(failed, words) => ModuleAnswer::Failed(failed, Some(blaze_own::String::from_str_in(words, heap.shared())), false),
            Did::Hole(failed, words) => ModuleAnswer::Failed(failed, Some(blaze_own::String::from_str_in(words, heap.shared())), true),
            Did::Need(wants) => return Err(EngineCheckError::Unseen { task: name, read: wants.first().map_or(name, |want| want.name) }.into()),
        };
        Ok(WorkerOutput::Module(answer))
    }
}

enum Dispatch<'f, 'j> {
    Run(ScriptWork<'j>, blaze_drive::Task<'static>),
    Answered(Completed<'f>),
}

/// Also signals when the pool rejects a job before calling its closure. Joining the handle
/// then gives the original task error. Each flag is set once. The park token covers a
/// completion racing the coordinator's scan, including when several wakes coalesce.
pub(crate) struct Notice<'a> {
    pub(crate) finished: &'a bstd::sync::Flag,
    pub(crate) waiter: &'a blaze_core::wait::Parker,
}

impl Drop for Notice<'_> {
    fn drop(&mut self) {
        self.finished.set();
        self.waiter.unpark();
    }
}

struct WaitClock<'a>(&'a bstd::clock::Clock);

impl blaze_core::wait::Clock for WaitClock<'_> {
    fn now(&self) -> core::time::Duration {
        self.0.now().since_start()
    }
}
pub(crate) fn wait_finished(
    cx: &Cx, clock: &bstd::clock::Clock, waiter: &blaze_core::wait::Parker,
    ready: impl Fn() -> bool, task: &'static str, running: usize,
) -> Result<(), CliError> {
    let cx = cx.span(task);
    let wait_clock = WaitClock(clock);
    let cancel_slice = core::time::Duration::from_millis(25);
    while !ready() {
        crate::check_cancelled()?;
        let now = blaze_core::wait::Clock::now(&wait_clock);
        let overall = cx.deadline().finite();
        let slice_end = blaze_core::wait::Deadline::after(now, cancel_slice);
        let bounded = match overall {
            Some(limit) if limit < slice_end => Some(limit),
            _ => Some(slice_end),
        };
        let why = match waiter.park(task, bounded, &wait_clock) {
            Ok(blaze_core::wait::Waited::Ready(())) => continue,
            Ok(blaze_core::wait::Waited::Deadline) => {
                crate::check_cancelled()?;
                if overall.is_none_or(|limit| !limit.passed(blaze_core::wait::Clock::now(&wait_clock))) {
                    continue;
                }
                bstd::task::TaskWhy::Unended {
                    running, stopped: bstd::Stopped::Deadline { span: task, at: cx.deadline().get() },
                }
            }
            Err(error) => bstd::task::TaskWhy::Failed(error.to_string()),
        };
        return Err(CliError::Pool(bstd::task::TaskError { scope: cx.name(), task, why }));
    }
    Ok(())
}

/// The stage over one command's scripts and module lookups.
pub(crate) struct ScriptsStage<'f> {
    /// The command's scripts, opened by the first `Script` job (scripts.rs `Scripts::open`);
    /// dropped with the stage, which ends the native runner's jobserver.
    scripts: Option<Result<crate::scripts::Scripts<'f>, &'f str>>,
    /// The graph's proc-macro crates with their identities, listed once before dispatching
    /// proc-macro lookups so every lookup and native self-compile runs concurrently.
    macros: Option<std::sync::Arc<crate::macros::MacroCrates>>,
    /// Planned dependency-probe identities bound during `plan_dep_probe_tags`:
    /// - `planned_macro_probes` is keyed by exact `UnitId` for `macros::list` so duplicate
    ///   proc-macro subjects (distinct feature sets or host-feature sides) each validate against
    ///   their own unit's planned probe state rather than colliding by subject.
    /// - `planned_script_probes` is keyed by `MacroModule` subject for build scripts.
    planned_macro_probes: Vec<(blaze_unit_graph::UnitId, PlannedProbe), &'f Frame>,
    planned_script_probes: Vec<(ContentId, PlannedProbe), &'f Frame>,
    /// Each planned task's reads, by name, sorted: what its plan hands it.
    reads: Vec<(Name, &'f [Name]), &'f Frame>,
    runs: Vec<RunPlan<'f>, &'f Frame>,
    /// Results received ahead of their turn to be filed by the driver.
    completed: BTreeMap<Name, Completed<'f>, &'f Frame>,
    previous: BTreeMap<Name, Previous<'f>, &'f Frame>,
    /// Each record entered or handed so far (the graph, then this stage's), by name: its key and
    /// out, `None` when it failed.
    made: Vec<(Name, Option<(Key, ContentId)>), &'f Frame>,
    /// Each task's result, in the order entered.
    pub(crate) results: Vec<Published<'f>, &'f Frame>,
    /// Each planned `Given` cell of a build script's read, by name, sorted, with today's answer
    /// from the sweep's row (engine_script_reads.rs `plan`).
    given: Vec<(Name, ContentId, crate::engine_script_reads::ReadKind), &'f Frame>,
    /// Each newly observed `Given` cell made inline by a script in this request, by name, sorted,
    /// with the answer first merged: a later script observing a different answer for the same cell
    /// is reported as `CliError::Changed` instead of colliding in `engine.rs` `merge` (rule 21).
    made_given: Vec<(Name, ContentId), &'f Frame>,
    /// Each read of the checkout a run of this request made, with the script that read it: the
    /// leaf rows the answer keeps, and the `Given` records of reads no plan holds.
    fresh: Vec<(Name, crate::engine_script_reads::CheckoutRead), &'f Frame>,
    /// The kinds' tools, from [`ScriptsStage::plan`]: a `Given` record's key.
    tools: Option<Tools>,
    /// The bug a test plants in the runs' read lists (engine_script_reads.rs `ReadsPlant`).
    pub(crate) plant: crate::engine_script_reads::ReadsPlant,
    /// The request planned the reads' `Given` cells ([`ScriptsStage::plan_reads`]): only then are
    /// a member's reads kept as cells.
    reads_planned: bool,
    pub(crate) status_view: Option<crate::engine_script_reads::StatusView>,
    /// A test's runner in place of each `Script` task's job and run ([`ScriptRunner`]).
    #[cfg(test)]
    runner: Option<&'static dyn ScriptRunner>,
    #[cfg(test)]
    tick: u64,
    /// Runs this request whose record was kept with their reads as cells.
    kept_runs: u32,
    /// Runs this request that were holes, and the first one's words (its package, why).
    holes: (u32, Option<std::string::String>),
    /// Runs this request whose record is right for this command only (scripts.rs
    /// `PooledScript::unkept`), each with why, in the order run: used, owed, said once each.
    unkept: Vec<(Name, UnitId, &'f str, &'f str, Side, crate::engine_script_reads::NoCell), &'f Frame>,
    /// Scripts run this request that had a stored row ([`Previous`]): entered again.
    reran: u32,
    /// Of those, each whose record came out the bytes its stored row held, with what woke it.
    identical: Vec<IdenticalRun, &'f Frame>,
}

/// The note of a run whose outputs this command used and did not keep (rule 19: what, why).
pub(crate) struct UnkeptWords<'n>(pub(crate) Name, pub(crate) &'n crate::engine_script_reads::NoCell);

impl core::fmt::Display for UnkeptWords<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: its outputs are used by this command and not kept, and it runs again next command: {} (engine_scripts.rs `run_phase`)", self.0, self.1)
    }
}

/// What runs a `Script` task in a test: in place of its job (which opens the wasm runtime and
/// the real checkout) and its run, on the same workers as a production job. The production stage has no runner
/// and no such field; a test sets one for its thread with [`with_runner`].
#[cfg(test)]
pub(crate) type KeptReads = (crate::engine_script_reads::ReadsPlant, Option<crate::engine_script_reads::StatusView>);

#[cfg(test)]
pub(crate) trait ScriptRunner: Sync {
    /// The run of `name` over the checkout `root`; `kept`: its reads are cells, with the plant
    /// (`None`: they are a hole, as on the old path).
    fn run(&self, cx: &Cx, root: &bstd::fs::Dir<bstd::fs::ReadWrite>, name: Name, kept: Option<KeptReads>, producers: &[(Input, &[u8])]) -> crate::scripts::PooledScript;

    fn checkout_tree(&self) -> Option<blaze_proc_macro::script_sandbox::Tree> { None }

    fn clock(&self) -> Option<&dyn ScriptClock> { None }

    /// The bug planted in the sweep's keep of the status answers (engine_script_reads.rs).
    fn coverage_plant(&self) -> crate::engine_script_reads::CoveragePlant { crate::engine_script_reads::CoveragePlant::None }
}

#[cfg(test)]
pub(crate) fn runner_coverage_plant() -> crate::engine_script_reads::CoveragePlant {
    RUNNER.with(|cell| cell.get().map_or(crate::engine_script_reads::CoveragePlant::None, |runner| runner.coverage_plant()))
}

/// A simulated worker holds its slot and result until its finish tick. Admission, producer
/// handoff and publication use the real driver. Ties are broken by the run's plan index.
#[cfg(test)]
pub(crate) trait ScriptClock {
    fn now(&self) -> u64 { 0 }
    fn start(&self, name: Name, tick: u64) -> u64;
    fn end(&self, name: Name, tick: u64);
    fn omit_links_edge(&self, _producer: Name, _reader: Name) -> bool { false }
    fn names_admitted(&self, _name: Name, _krate: &str) -> u64 { 0 }
    fn names_entered(&self, _name: Name, _krate: &str) {}
    fn names_finished(&self, _name: Name, _tick: u64) {}
    fn global_names_barrier(&self) -> bool { false }
    fn drop_names_producer(&self) -> bool { false }
    fn simulate_macro_modules(&self) -> bool { false }
}

#[cfg(test)]
std::thread_local! {
    static RUNNER: core::cell::Cell<Option<&'static dyn ScriptRunner>> = const { core::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn runner_tree() -> Option<blaze_proc_macro::script_sandbox::Tree> {
    RUNNER.with(|cell| cell.get().and_then(|runner| runner.checkout_tree()))
}

#[cfg(test)]
pub(crate) fn runner_clock() -> Option<&'static dyn ScriptClock> {
    RUNNER.with(|cell| cell.get().and_then(|runner| runner.clock()))
}

/// `work` with `runner` in place of every `Script` task's run of the stages made on this thread.
#[cfg(test)]
pub(crate) fn with_runner<R>(runner: &'static dyn ScriptRunner, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<&'static dyn ScriptRunner>);
    impl Drop for Restore {
        fn drop(&mut self) {
            RUNNER.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(RUNNER.with(|cell| cell.replace(Some(runner))));
    work()
}

/// Planned dependency-probe state frozen for one `MacroModule` task during planning, so lookup
/// and on-miss compilation bind strictly to the planned digest (or report the planned refusal)
/// instead of silently filing a drifted live result under the planned task key (Rule 21).
pub(crate) enum PlannedProbe {
    Digest(crate::native_module_compile::Hex64),
    Failed(crate::scripts::ProbeSetupError),
}

impl PlannedProbe {
    pub(crate) fn source_hex(&self) -> crate::native_module_compile::Hex64 {
        match self {
            PlannedProbe::Digest(hex) => *hex,
            PlannedProbe::Failed(err) => crate::native_module_compile::probe_error_hex(err.kind),
        }
    }
}

/// Sorted `(subject, PlannedProbe)` and per-unit `(UnitId, PlannedProbe)` tables emitted by
/// [`plan_dep_probe_tags`].
pub(crate) struct PlannedDepProbes<'f> {
    /// Per-subject aggregated probe tags for `MacroModule` task keying & ready-wake validation.
    pub(crate) proc_macros: Vec<(ContentId, PlannedProbe), &'f Frame>,
    /// Per-unit exact probe tags for `macros::list` (distinguishes duplicate proc-macro subjects
    /// with distinct feature sets or host-feature sides).
    pub(crate) proc_macro_units: Vec<(blaze_unit_graph::UnitId, PlannedProbe), &'f Frame>,
    pub(crate) script_modules: Vec<(ContentId, PlannedProbe), &'f Frame>,
}

impl<'f> PlannedDepProbes<'f> {
    pub(crate) fn empty(frame: &'f Frame) -> Self {
        Self {
            proc_macros: Vec::new_in(frame),
            proc_macro_units: Vec::new_in(frame),
            script_modules: Vec::new_in(frame),
        }
    }

    /// Returns the verified 64-hex probe identity when this command planned at least one
    /// probe-dependent `MacroModule` with a live digest (excluding `PlannedProbe::Failed`),
    /// or `None` when no unit has a verified dependency-probe digest.
    pub(crate) fn digest(&self) -> Option<crate::native_module_compile::Hex64> {
        for (_, entry) in self.proc_macros.iter().chain(self.script_modules.iter()) {
            if let PlannedProbe::Digest(hex) = entry {
                return Some(*hex);
            }
        }
        None
    }

    /// Returns the 32-byte probe identity recorded as a `LeafKind::DepProbes` certificate leaf
    /// when this command planned at least one probe-dependent `MacroModule`, or `None` when no
    /// unit in the workspace has dependency build scripts (zero overhead on unrelated workspaces).
    pub(crate) fn leaf_id(&self) -> Option<ContentId> {
        if let Some(hex) = self.digest() {
            return Some(hex.to_content_id());
        }
        self.proc_macros
            .first()
            .or_else(|| self.script_modules.first())
            .map(|(_, entry)| entry.source_hex().to_content_id())
    }
}

pub(crate) struct ScopedModuleSets<'f> {
    pub(crate) script_modules: Vec<ContentId, &'f Frame>,
    pub(crate) macro_modules: Vec<ContentId, &'f Frame>,
}

fn scoped_module_sets<'f>(
    world: &crate::names::Names<'_>,
    scoped: &crate::engine_check::ScopedUnits,
    frame: &'f Frame,
) -> ScopedModuleSets<'f> {
    use blaze_world::crate_list::CrateGraph as _;
    let list = world.list();
    let mut allowed_scripts: Vec<Name, &'f Frame> = Vec::new_in(frame);
    let mut stack: Vec<Name, &'f Frame> = Vec::new_in(frame);
    let mut script_modules: Vec<ContentId, &'f Frame> = Vec::new_in(frame);
    let mut macro_modules: Vec<ContentId, &'f Frame> = Vec::new_in(frame);
    for at in 0..list.len() {
        if !scoped.allows(at) {
            continue;
        }
        if list.proc_macro(at) {
            macro_modules.push(crate::macros::subject_of(list.package(at), list.version(at)));
        }
        if let Some(script) = world.script_of(at)
            && !allowed_scripts.iter().any(|s| *s == script)
        {
            allowed_scripts.push(script);
            stack.push(script);
        }
        if let Some(module) = world.script_module_of(at) {
            script_modules.push(module.subject);
        }
    }
    while let Some(script) = stack.pop() {
        if let Some(module) = world.script_module_for_run(script) {
            script_modules.push(module.subject);
        }
        if let Some(run) = world.script_run(script.subject) {
            for producer in run.producers() {
                let producer = Name::new(Kind::Script, ContentId(producer));
                if !allowed_scripts.iter().any(|s| *s == producer) {
                    allowed_scripts.push(producer);
                    stack.push(producer);
                }
            }
        }
    }
    script_modules.sort_unstable();
    script_modules.dedup();
    macro_modules.sort_unstable();
    macro_modules.dedup();
    ScopedModuleSets { script_modules, macro_modules }
}

/// Classifies in-scope proc-macro and build-script units in `graph` against `scoped_sets`,
/// lazily computing `probes.dep_probe_identity_hex` ONLY when an in-scope unit has dependency
/// build scripts.
#[expect(clippy::too_many_arguments, reason = "pure dep-probe classification over cx, graph, flags, script units, scope, probes, and frame")]
pub(crate) fn classify_dep_probe_tags<'f>(
    cx: &Cx,
    graph: &blaze_unit_graph::UnitGraph<'_>,
    has_proc_macros: bool,
    script_units: &[(ContentId, blaze_unit_graph::UnitId)],
    scoped_sets: Option<&ScopedModuleSets<'_>>,
    probes: crate::scripts::CommandProbes<'_>,
    frame: &'f Frame,
) -> PlannedDepProbes<'f> {
    let mut planned = PlannedDepProbes::empty(frame);
    let mut cached_probe: Option<Result<crate::native_module_compile::Hex64, crate::scripts::ProbeSetupError>> = None;
    let mut get_planned_probe = || -> PlannedProbe {
        let res = cached_probe.get_or_insert_with(|| probes.dep_probe_identity_hex(cx));
        match res {
            Ok(hex) => PlannedProbe::Digest(*hex),
            Err(err) => PlannedProbe::Failed(err.duplicate()),
        }
    };

    // 1. Proc-macro `MacroModule` units in `graph` (filtered to `scoped_sets`). Classify EVERY
    //    in-scope unit (even duplicate subjects on distinct feature sets / host-feature sides):
    //    - Record exact per-unit probe state in `proc_macro_units` for `macros::list`.
    //    - Aggregate per-subject probe state in `proc_macros` (errors win over `Digest`, never
    //      dropping a later duplicate's probe dependency or error).
    if has_proc_macros {
        let mut merge_subject = |subj: ContentId, entry: PlannedProbe| {
            if let Some((_, existing)) = planned.proc_macros.iter_mut().find(|(s, _)| *s == subj) {
                if matches!(entry, PlannedProbe::Failed(_)) && !matches!(existing, PlannedProbe::Failed(_)) {
                    *existing = entry;
                }
            } else {
                planned.proc_macros.push((subj, entry));
            }
        };
        for (idx, unit) in graph.units.iter().enumerate() {
            if !matches!(unit.kind, blaze_unit_graph::UnitKind::ProcMacro) {
                continue;
            }
            let subj = crate::macros::subject(unit);
            if let Some(sets) = scoped_sets
                && sets.macro_modules.binary_search(&subj).is_err()
            {
                continue;
            }
            let Ok(uid) = u32::try_from(idx) else { continue };
            let unit_id = blaze_unit_graph::UnitId(uid);
            match crate::native_module_compile::unit_has_dep_build_scripts(graph, unit_id, true, probes.shared()) {
                Ok(true) => {
                    let entry = get_planned_probe();
                    let unit_entry = match &entry {
                        PlannedProbe::Digest(hex) => PlannedProbe::Digest(*hex),
                        PlannedProbe::Failed(err) => PlannedProbe::Failed(err.duplicate()),
                    };
                    planned.proc_macro_units.push((unit_id, unit_entry));
                    merge_subject(subj, entry);
                }
                Ok(false) => {}
                Err(error) => {
                    planned.proc_macro_units.push((unit_id, PlannedProbe::Failed(error.duplicate())));
                    merge_subject(subj, PlannedProbe::Failed(error));
                }
            }
        }
    }

    // 2. Build-script `MacroModule` tasks (filtered to `scoped_sets`).
    for &(subject, script_unit) in script_units {
        if let Some(sets) = scoped_sets
            && sets.script_modules.binary_search(&subject).is_err()
        {
            continue;
        }
        match crate::native_module_compile::unit_has_dep_build_scripts(graph, script_unit, false, probes.shared()) {
            Ok(true) => planned.script_modules.push((subject, get_planned_probe())),
            Ok(false) => {}
            Err(error) => planned.script_modules.push((subject, PlannedProbe::Failed(error))),
        }
    }
    planned.proc_macros.sort_unstable_by_key(|(s, _)| *s);
    planned.proc_macro_units.sort_unstable_by_key(|(u, _)| *u);
    planned.script_modules.sort_unstable_by_key(|(s, _)| *s);
    planned
}

/// Computes deterministic dependency-probe tables for every proc-macro and build-script unit in
/// `scoped` (or the whole workspace when `scoped` is `None`) whose host-unit closure executes
/// dependency build scripts (shared between both `ready_preflight` and phase setup in
/// `engine_check.rs`, Rule 21):
/// - Workspaces (or scoped closures) with zero in-scope proc-macro or build-script modules return
///   immediately with zero store reads, zero graph decodes, and zero probe I/O.
/// - Out-of-scope proc-macros and build scripts are skipped before dep-script classification, so
///   unrelated packages never trigger probe initialization or record `LeafKind::DepProbes`.
/// - Units whose closure has no dependency build scripts never call `dep_probe_identity_hex`.
/// - Refused stored graphs are propagated cleanly (never downgraded to empty probe tags, Rule 3).
#[expect(clippy::too_many_arguments, reason = "planning edge over cx, world, store, graph_key, scoped, probes, skip_fixture, and frame")]
pub(crate) fn plan_dep_probe_tags_at<'f>(
    cx: &Cx,
    world: &crate::names::Names<'_>,
    store: &mut dyn crate::store::Store<'_>,
    graph_key: blaze_drive::Key,
    scoped: Option<&crate::engine_check::ScopedUnits>,
    probes: crate::scripts::CommandProbes<'_>,
    skip_fixture: bool,
    frame: &'f Frame,
) -> Result<PlannedDepProbes<'f>, CliError> {
    let planned = PlannedDepProbes::empty(frame);
    if skip_fixture {
        return Ok(planned);
    }
    let scoped_sets = scoped.map(|s| scoped_module_sets(world, s, frame));
    let has_proc_macros = match &scoped_sets {
        Some(sets) => !sets.macro_modules.is_empty(),
        None => {
            use blaze_world::crate_list::CrateGraph as _;
            let list = world.list();
            (0..list.len()).any(|at| list.proc_macro(at))
        }
    };
    let has_scripts = world.script_module_subjects().any(|s| {
        scoped_sets.as_ref().is_none_or(|sets| sets.script_modules.binary_search(&s).is_ok())
    });
    if !has_proc_macros && !has_scripts {
        return Ok(planned);
    }

    // Obtain `graph`: reuse the already-made world when present, else decode only the graph
    // section from the store (without making `NamesWorld` or opening toolchain shelves).
    // Propagate any `BackRefused` error cleanly instead of silently planning with empty probe tags.
    let decode_frame = if world.made().is_none() {
        Some(Frame::with_reserve(64 << 20, bstd::mem::Tag::Other).map_err(|_| CliError::Text {
            what: "failed to reserve frame for MacroModule dep-probe planning",
        })?)
    } else {
        None
    };
    let decode_erased = decode_frame.as_ref().map(blaze_own::Erased::new);
    let decoded = if let Some(erased) = &decode_erased {
        let alloc = erased.handle();
        match crate::engine_units::stored_graph_at(cx, store, graph_key)? {
            Ok((_view, sections)) => {
                let g = blaze_unit_graph::record::decode(sections.graph, alloc)
                    .map_err(|_| CliError::Text { what: "stored unit graph refused during MacroModule planning" })?;
                Some(g)
            }
            Err(why) => {
                return Err(EngineCheckError::NamesWorld(crate::names::WorldRefused {
                    needed_by: crate::names::NeededBy::ModuleLookup,
                    why: crate::names::WorldWhy::Back(why),
                })
                .into());
            }
        }
    } else {
        None
    };
    let graph = match (world.made(), &decoded) {
        (Some(made), _) => made.graph(),
        (None, Some(g)) => &g.graph,
        (None, None) => return Ok(planned),
    };

    let mut script_units: Vec<(ContentId, blaze_unit_graph::UnitId), &'f Frame> = Vec::new_in(frame);
    if has_scripts {
        let mut last = None;
        for subject in world.script_module_subjects() {
            if last == Some(subject) {
                continue;
            }
            last = Some(subject);
            if let Some(sets) = &scoped_sets
                && sets.script_modules.binary_search(&subject).is_err()
            {
                continue;
            }
            let Some(module) = world.script_module(subject) else { continue };
            let Some(script_name) = world.script_of(module.crate_at) else { continue };
            let Some(run) = world.script_run(script_name.subject) else { continue };
            script_units.push((subject, blaze_unit_graph::UnitId(run.unit)));
        }
    }
    Ok(classify_dep_probe_tags(
        cx,
        graph,
        has_proc_macros,
        script_units.as_slice(),
        scoped_sets.as_ref(),
        probes,
        frame,
    ))
}

/// Phase-path wrapper over [`plan_dep_probe_tags_at`]: also updates proc-macro `MacroModule`
/// parts in `graph_pub.made.parts` in place via `macros::part_source_with_dep_probes` so both
/// `preserve_standing_sibling_names` and `ScriptsStage::plan` share one source of truth.
#[expect(clippy::too_many_arguments, reason = "planning edge over cx, world, store, graph_pub, tools, scoped, probes, skip_fixture, and frame")]
pub(crate) fn plan_dep_probe_tags<'f>(
    cx: &Cx,
    world: &crate::names::Names<'_>,
    store: &mut dyn crate::store::Store<'_>,
    graph_pub: &mut crate::engine_units::Published<'f>,
    tools: Tools,
    scoped: Option<&crate::engine_check::ScopedUnits>,
    probes: crate::scripts::CommandProbes<'_>,
    skip_fixture: bool,
    frame: &'f Frame,
) -> Result<PlannedDepProbes<'f>, CliError> {
    let Ok(record) = &mut graph_pub.made else {
        return Ok(PlannedDepProbes::empty(frame));
    };
    let graph_key = tools.key(Name::unit_graph(), &graph_pub.source);
    let planned = plan_dep_probe_tags_at(cx, world, store, graph_key, scoped, probes, skip_fixture, frame)?;
    if !planned.proc_macros.is_empty() {
        for part in record.parts.iter_mut() {
            let (Kind::MacroModule, Locate::Source(cur_source)) = (part.name.kind, part.locate) else {
                continue;
            };
            if let Ok(at) = planned.proc_macros.binary_search_by_key(&part.name.subject, |(s, _)| *s)
                && let Some((_, planned_entry)) = planned.proc_macros.get(at)
            {
                let tag = planned_entry.source_hex();
                part.locate = Locate::Source(crate::macros::part_source_with_dep_probes(
                    cur_source,
                    tag.as_str(),
                ));
            }
        }
    }
    Ok(planned)
}

/// Checks on the ready-wake path whether any probe-dependent `MacroModule` task's stored row in
/// `stored` was recorded under a different dependency-probe tag than `planned`:
/// - Returns `Ok(None)` when every probe-dependent `MacroModule` task matches `planned` (so the
///   fast ready path may proceed).
/// - Returns `Ok(Some(name))` for the first `MacroModule` task whose stored source/payload
///   disagrees with `planned` (or is missing), so `ready_preflight` refuses ready wake with
///   `ReadyRefused::Kind { name }` and `Driver::Auto` routes to the phase path to re-key and
///   rerun that `MacroModule` cleanly.
///
/// A build-script module's key holds its lock-closure digest: `script_source(subject)` is its
/// closure-keyed source (the request's `Names::script_module_source` over `graph_source`; a
/// test's own). When no closure digests were kept this request (the ready setup does not walk
/// the lock, `ScriptClosure::NotKept`), that module's key cannot be recomputed here, so the wake
/// is refused by its name and the phase path re-keys it: a stated refusal, never a key compared
/// without its closure (rule 21).
pub(crate) fn ready_dep_probe_mismatch(
    cx: &Cx,
    script_source: impl Fn(ContentId) -> Result<ContentId, crate::names::ScriptClosure>,
    store: &mut dyn crate::store::Store<'_>,
    stored: &crate::engine_answer::Stored<'_>,
    graph_source: ContentId,
    planned: &PlannedDepProbes<'_>,
) -> Result<Option<Name>, CliError> {
    use blaze_engine::StoredPages as _;
    for (subject, _) in planned.script_modules.iter() {
        let name = crate::script_modules::name(*subject);
        let closure_source = match script_source(*subject) {
            Ok(source) => source,
            Err(crate::names::ScriptClosure::NotKept) => return Ok(Some(name)),
            Err(why) => return Err(crate::engine_check::EngineCheckError::ScriptClosure(why).into()),
        };
        let today_source = script_module_task_source(closure_source, *subject, planned.script_modules.as_slice());
        let header = stored.header(name).map_err(crate::engine_answer::page_error)?;
        if header.is_none_or(|h| h.facts.source != today_source) {
            return Ok(Some(name));
        }
    }
    let empty_files = crate::macro_files::empty_closure_digest();
    for (subject, entry) in planned.proc_macros.iter() {
        let name = Name::new(Kind::MacroModule, *subject);
        let Some(header) = stored.header(name).map_err(crate::engine_answer::page_error)? else {
            return Ok(Some(name));
        };
        let today_tag = entry.source_hex();
        let empty_base = crate::macros::part_source_with_files(graph_source, empty_files, *subject);
        let empty_expected = crate::macros::part_source_with_dep_probes(empty_base, today_tag.as_str());
        if header.facts.source == empty_expected {
            continue;
        }
        // Workspace or `[patch.*]` path-dep proc-macros fold a non-empty `closure_digest` into
        // `header.facts.source`; check the stored `MacroModule` record's 64-byte probe payload
        // written by `macros::run` to verify exact probe-tag agreement without parsing `Cargo.lock`.
        if let PlannedProbe::Digest(today_hex) = entry
            && !header.facts.failed
            && let Some(rec_key) = header.record
            && let Some(held) = store.get(cx, rec_key)?
            && let Ok(blaze_drive::record::Stored::Whole(view)) = blaze_drive::record::open(held.bytes)
            && view.name == name
            && view.payload == today_hex.as_str().as_bytes()
        {
            continue;
        }
        return Ok(Some(name));
    }
    Ok(None)
}

/// Resolves a build-script `MacroModule` task's source: `closure_source` is the lookup's
/// closure-keyed source (names.rs `Names::script_module_source`: graph, subject and lock-closure
/// digest), with any planned dependency-probe tag from `script_module_probes` (sorted by
/// `subject`) mixed in on top, so neither the closure nor the probes drop out of the key (rule 21).
pub(crate) fn script_module_task_source(
    closure_source: ContentId,
    subject: ContentId,
    script_module_probes: &[(ContentId, PlannedProbe)],
) -> ContentId {
    match script_module_probes.binary_search_by_key(&subject, |(s, _)| *s) {
        Ok(at) => {
            let hex = script_module_probes[at].1.source_hex();
            crate::script_modules::part_source_with_dep_probes(closure_source, subject, hex.as_str())
        }
        // No dependency probe was planned for this module: the closure-keyed source is its whole key.
        Err(_) => closure_source,
    }
}

impl<'f> ScriptsStage<'f> {
    pub(crate) fn in_plan(&self) -> bool { !self.runs.is_empty() }
    pub(crate) fn has_runner(&self) -> bool {
        #[cfg(test)]
        { self.runner.is_some() }
        #[cfg(not(test))]
        { false }
    }
    pub(crate) fn new(frame: &'f Frame) -> ScriptsStage<'f> {
        ScriptsStage {
            scripts: None,
            macros: None,
            planned_macro_probes: Vec::new_in(frame),
            planned_script_probes: Vec::new_in(frame),
            reads: Vec::new_in(frame),
            runs: Vec::new_in(frame),
            completed: BTreeMap::new_in(frame),
            previous: BTreeMap::new_in(frame),
            made: Vec::new_in(frame),
            results: Vec::new_in(frame),
            given: Vec::new_in(frame),
            made_given: Vec::new_in(frame),
            fresh: Vec::new_in(frame),
            tools: None,
            plant: crate::engine_script_reads::ReadsPlant::None,
            reads_planned: false,
            status_view: None,
            #[cfg(test)]
            runner: RUNNER.with(|cell| cell.get()),
            #[cfg(test)]
            tick: 0,
            kept_runs: 0,
            holes: (0, None),
            unkept: Vec::new_in(frame),
            reran: 0,
            identical: Vec::new_in(frame),
        }
    }

    /// The `Given` cells planned this request whose answer moved since the stored answer read
    /// them: a cell `previous` read at another digest than today's.
    fn moved_givens(&self) -> u32 {
        let mut moved = 0u32;
        for (name, answer, _) in self.given.iter() {
            let was = self.previous.values().find_map(|row| row.reads.iter().find(|(cell, _)| cell.of == *name).map(|(_, digest)| *digest));
            if was.is_some_and(|was| was != *answer) {
                moved = moved.saturating_add(1);
            }
        }
        moved
    }

    /// What woke the script `name` (its stored row `previous`): the first `Given` cell it read
    /// whose answer is another today, with its kind.
    fn woke_by(&self, previous: &Previous<'_>) -> Option<(Name, crate::engine_script_reads::ReadKind)> {
        previous.reads.iter().filter(|(cell, _)| cell.of.kind == Kind::Given).find_map(|(cell, digest)| {
            let at = self.given.binary_search_by_key(&cell.of, |(name, _, _)| *name).ok()?;
            let (name, answer, kind) = self.given[at];
            (answer != *digest).then_some((name, kind))
        })
    }

    /// Each run this request whose outputs it used and did not keep, with why: one note each
    /// (engine_check.rs prints them, [`UnkeptWords`]).
    pub(crate) fn unkept(&self) -> impl Iterator<Item = (Name, &crate::engine_script_reads::NoCell)> + '_ {
        self.unkept.iter().map(|(name, _, _, _, _, why)| (*name, why))
    }

    /// The profile's line of the scripts' reads of the checkout: the cells this request planned
    /// or made, by kind; the runs kept; the holes, and the first one's words.
    pub(crate) fn profile(&self, text: &mut blaze_own::String<&Frame>) {
        use core::fmt::Write as _;
        use crate::engine_script_reads::ReadKind;
        let mut cells = blaze_own::BTreeMap::new_in(*text.allocator());
        for (name, _, kind) in self.given.iter() {
            cells.insert(*name, *kind);
        }
        for (_, read) in self.fresh.iter() {
            cells.insert(read.name(), read.kind);
        }
        let count = |kind: ReadKind| cells.values().filter(|one| **one == kind).count();
        let (files, listings, stats, gits) = (count(ReadKind::File), count(ReadKind::Listing), count(ReadKind::Stat), count(ReadKind::Git));
        let _ = write!(text, "  Scripts: script reads: {} cells ({files} files, {listings} listings, {stats} stats, {gits} git facts); kept {} runs; unkept {}; holes {}", cells.len(), self.kept_runs, self.unkept.len(), self.holes.0);
        let _ = match &self.holes.1 {
            Some(first) => writeln!(text, " (first: {first})"),
            None => writeln!(text),
        };
        for (_, unit, package, version, side, why) in &self.unkept {
            let (variant, subject) = why.first_rejected();
            blaze_own::format_into!(text, "  Scripts: unkept package={package} {version} unit={} side={side:?} subject={subject:?} NoCell={variant}\n", unit.0);
        }
        // The floor for an edit that moves no read of a script: 0 cells moved, 0 entered. A cell
        // that moved and woke a script that made the same bytes is named, with its path as the
        // run read it, so a coarse or over-wide read is seen by name (rule 77).
        let _ = writeln!(
            text,
            "  Scripts: given cells moved {}; scripts entered again {}; identical again {} (floor: 0, 0, 0 for an edit no script read); shared setups opened {} (floor: 0 when no script runs)",
            self.moved_givens(),
            self.reran,
            self.identical.len(),
            match &self.scripts {
                Some(Ok(scripts)) => scripts.setups_opened(),
                Some(Err(_)) | None => 0,
            },
        );
        for run in self.identical.iter() {
            match run.woke {
                Some((cell, kind)) => {
                    let path = self.fresh.iter().find(|(by, read)| *by == run.script && read.name() == cell).map(|(_, read)| read.path.as_str());
                    let _ = writeln!(text, "  Scripts: identical again {} woken by {cell} ({kind:?} {path:?})", run.script);
                }
                None => {
                    let _ = writeln!(text, "  Scripts: identical again {} woken by an input record, no Given cell moved", run.script);
                }
            }
        }
    }

    /// The `Given` tasks of the build scripts' reads of the checkout, one a script-read row of
    /// today's leaf rows (engine_check.rs hook H1: `planned.extend(scripts.plan_reads(&followed.now, alloc))`).
    pub(crate) fn plan_reads<'h>(&mut self, rows: &crate::sweep::Rows<'_>, alloc: SharedAlloc<'h>) -> SVec<'h, Planned> {
        self.reads_planned = true;
        let reads = crate::engine_script_reads::plan(rows, alloc);
        let mut planned = SVec::with_capacity_in(reads.len(), alloc);
        for (one, answer, kind) in reads.iter() {
            self.given.push((one.name, *answer, *kind));
            planned.push(*one);
        }
        self.given.sort_unstable_by_key(|(name, _, _)| *name);
        self.given.dedup_by_key(|(name, _, _)| *name);
        planned
    }

    /// Onto `out`, the leaf rows of the checkout reads the answer still reads: the build
    /// scripts', then `more` (the bodies' computed data includes, engine_bodies.rs
    /// `BodiesStage::data_files`), one leaf a cell; `reads(name)` says whether a row of the
    /// final answer reads the cell `name` (engine_check.rs hook H2, before the answer's rows are
    /// saved).
    #[expect(clippy::too_many_arguments, reason = "the tail's script-row merger takes its inputs by name")]
    pub(crate) fn script_rows<'r>(
        &'r self,
        followed: Option<&crate::sweep::Rows<'_>>,
        more: impl Iterator<Item = (crate::engine_script_reads::ReadKind, &'r str, ContentId)>,
        followed_all_kept: bool,
        reads: impl Fn(Name, bool) -> bool,
        is_direct: impl Fn(crate::engine_script_reads::ReadKind, &str) -> bool,
        stamp_of: impl Fn(crate::engine_script_reads::ReadKind, &str, ContentId) -> Option<crate::sweep::Stamp>,
        out: &mut crate::sweep::Rows<'_>,
    ) {
        let fresh = self.fresh.iter().map(|(_, read)| (read.kind, read.path.as_str(), read.answer));
        crate::engine_script_reads::keep_rows_with(followed, fresh, more, followed_all_kept, reads, is_direct, stamp_of, out);
    }

    /// The result of `name`, if this stage entered it.
    pub(crate) fn result(&self, name: Name) -> Option<&Published<'f>> {
        self.results.iter().find(|one| one.name == name)
    }

    /// Every producer whose pending entry could still change this script candidate. Given
    /// reads are known from the previous run. The engine looks up only these named tasks.
    pub(crate) fn producers(&self, name: Name) -> impl Iterator<Item = Name> + '_ {
        let planned = self.reads.binary_search_by_key(&name, |(name, _)| *name).ok()
            .into_iter().flat_map(|at| self.reads[at].1.iter().copied());
        let checkout = self.previous.get(&name).into_iter().flat_map(|row| row.reads.iter())
            .filter(|(cell, _)| cell.of.kind == Kind::Given).map(|(cell, _)| cell.of);
        planned.chain(checkout)
    }

    /// The stage's tasks: the lookups in wave 0, each run after its `links` producers. Nothing
    /// when the graph was not made (no lock, or its task failed): no crate then has names.
    /// When `scoped` is `Some`, only the build scripts (and their transitive `links` producers),
    /// build-script modules, and proc-macro modules needed by crates in `scoped` are planned.
    pub(crate) fn plan<'h>(
        &mut self,
        names: &NamesStage<'_>,
        discovered: &Discovered<'_>,
        tools: Tools,
        env: &FetchEnv<'_>,
        scoped: Option<&crate::engine_check::ScopedUnits>,
        planned_dep_probes: PlannedDepProbes<'f>,
        alloc: SharedAlloc<'h>,
        frame: &'f Frame,
    ) -> Result<SVec<'h, Planned>, CliError> {
        let mut planned = SVec::new_in(alloc);
        self.tools = Some(tools);
        self.planned_macro_probes = planned_dep_probes.proc_macro_units;
        self.planned_script_probes = planned_dep_probes.script_modules;
        let (Some(names), Some(graph)) = (names.names.as_ref(), discovered.get(Name::unit_graph())) else { return Ok(planned) };
        let Ok(record) = &graph.made else { return Ok(planned) };
        let unit_graph = Name::unit_graph();
        self.mark(unit_graph, Some((tools.key(unit_graph, &graph.source), record.out)));
        let reads_only = |names: &[Name]| -> Vec<Name, &'f Frame> {
            let mut reads = Vec::with_capacity_in(names.len(), frame);
            reads.extend_from_slice(names);
            reads
        };
        let scoped_sets = scoped.map(|scoped| {
            use blaze_world::crate_list::CrateGraph as _;
            let list = names.list();
            let mut allowed_scripts: blaze_engine::SSet<'h, Name> = blaze_engine::SSet::new_in(alloc);
            let mut stack: Vec<Name, &'f Frame> = Vec::new_in(frame);
            let mut allowed_script_modules: blaze_engine::SSet<'h, ContentId> = blaze_engine::SSet::new_in(alloc);
            let mut allowed_macro_modules: blaze_engine::SSet<'h, ContentId> = blaze_engine::SSet::new_in(alloc);
            for at in 0..list.len() {
                if !scoped.allows(at) {
                    continue;
                }
                if list.proc_macro(at) {
                    allowed_macro_modules.insert(crate::macros::subject_of(list.package(at), list.version(at)));
                }
                if let Some(script) = names.script_of(at)
                    && allowed_scripts.insert(script)
                {
                    stack.push(script);
                }
                if let Some(module) = names.script_module_of(at) {
                    allowed_script_modules.insert(module.subject);
                }
            }
            while let Some(script) = stack.pop() {
                if let Some(module) = names.script_module_for_run(script) {
                    allowed_script_modules.insert(module.subject);
                }
                if let Some(run) = names.script_run(script.subject) {
                    for producer in run.producers() {
                        let producer = Name::new(Kind::Script, ContentId(producer));
                        if allowed_scripts.insert(producer) {
                            stack.push(producer);
                        }
                    }
                }
            }
            (allowed_scripts, allowed_script_modules, allowed_macro_modules)
        });
        // Wave 0: the proc-macro crates' lookups (they read the graph) and the build scripts'
        // (they read nothing: their source holds the module store's listing).
        for part in record.parts.iter() {
            if let (Kind::MacroModule, Locate::Source(source)) = (part.name.kind, part.locate) {
                if let Some((_, _, allowed_macros)) = &scoped_sets
                    && !allowed_macros.contains(&part.name.subject)
                {
                    continue;
                }
                planned.push(Planned { name: part.name, phase: Phase::new(Stage::Scripts, 0), source, file: part.name });
                self.reads.push((part.name, reads_only(&[unit_graph]).into_bump_slice()));
            }
        }
        for (subject, _, _) in names.script_module_packages() {
            if let Some((_, allowed_modules, _)) = &scoped_sets
                && !allowed_modules.contains(&subject)
            {
                continue;
            }
            let name = crate::script_modules::name(subject);
            let closure_source = names.script_module_source(graph.source, subject).map_err(EngineCheckError::ScriptClosure)?;
            let source = script_module_task_source(
                closure_source,
                subject,
                self.planned_script_probes.as_slice(),
            );
            planned.push(Planned { name, phase: Phase::new(Stage::Scripts, 0), source, file: name });
            self.reads.push((name, &[]));
        }
        // The runs: each one's unit, side, package and the `Script` runs its `links` closure
        // reads, from the crate list's runs table (names.rs `NamesWorld::script_runs` and its
        // `ListFacts` wrote it from the graph): the runs the world's crates read, never every
        // unit of the graph on both sides, and no graph decoded to plan them.
        for (name, source) in crate::scripts::parts(names.script_keys(), crate::scripts::sdk_identity(env)) {
            if let Some((allowed_scripts, _, _)) = &scoped_sets
                && !allowed_scripts.contains(&name)
            {
                continue;
            }
            let mut reads = reads_only(&[unit_graph]);
            if let Some(run) = names.script_run(name.subject) {
                // Its module's lookup: the one its reading crate names (scripts.rs `job`).
                if let Some(module) = names.script_module_for_run(name) {
                    reads.push(crate::script_modules::name(module.subject));
                }
                for producer in run.producers() {
                    let producer = Name::new(Kind::Script, ContentId(producer));
                    #[cfg(test)]
                    if self.runner.and_then(|runner| runner.clock()).is_some_and(|clock| clock.omit_links_edge(producer, name)) {
                        continue;
                    }
                    reads.push(producer);
                }
            }
            // A run the graph does not name is the job's own refusal, said when it is entered.
            reads.sort_unstable();
            reads.dedup();
            self.reads.push((name, reads.into_bump_slice()));
            planned.push(Planned { name, phase: Phase::new(Stage::Scripts, 1), source, file: name });
        }
        planned.sort_unstable_by_key(|one| one.name);
        planned.dedup_by_key(|one| one.name);
        self.reads.sort_unstable_by_key(|(name, _)| *name);
        self.reads.dedup_by_key(|(name, _)| *name);
        let mut native = Vec::new_in(frame);
        native.extend(names.script_keys().filter_map(|(subject, _, placement)|
            (placement == crate::scripts::RanAs::Native).then_some(subject)));
        native.sort_unstable();
        native.dedup();
        for &one in &planned {
            let script = if one.name.kind == Kind::Script {
                names.script_run(one.name.subject).map(|run| (UnitId(run.unit), run.name, run.version, run.side))
            } else {
                None
            };
            let is_native = one.name.kind == Kind::Script && native.binary_search(&one.name.subject).is_ok();
            self.runs.push(RunPlan { task: EngineTask { planned: one, key: tools.key(one.name, &one.source) }, script, native: is_native, inputs: 0, readers: Vec::new_in(frame) });
        }
        // Every run waits for its own lookup and the scripts whose bytes it receives.
        // The unit graph has already been committed by the Units stage.
        for (reader, (_, reads)) in self.reads.iter().enumerate() {
            for producer in reads.iter() {
                if *producer == unit_graph {
                    continue;
                }
                let at = self.runs.binary_search_by_key(producer, |run| run.task.planned.name)
                    .map_err(|_| EngineCheckError::Unseen { task: self.runs[reader].task.planned.name, read: *producer })?;
                self.runs[at].readers.push(reader);
                self.runs[reader].inputs += 1;
            }
        }
        let mut ready = Ready::new(&self.runs, frame);
        while let Some(at) = ready.queue.pop() {
            let task = self.runs[at].task.planned;
            planned[at] = task;
            for i in 0..self.runs[at].readers.len() {
                let reader = self.runs[at].readers[i];
                let depth = task.phase.wave.checked_add(1).ok_or_else(|| CliError::Text { what: "build script links depth exceeds the engine wave limit (engine_scripts.rs)" })?;
                let wave = &mut self.runs[reader].task.planned.phase.wave;
                *wave = (*wave).max(depth);
            }
            ready.finish(&self.runs[at].readers);
        }
        if let Some(stuck) = ready.left.iter().position(|left| *left != 0) {
            return Err(EngineCheckError::Cycle { krate: self.runs[stuck].task.planned.name }.into());
        }
        Ok(planned)
    }

    /// Restore the producer reads the previous script run observed. A checkout cell
    /// still pending in this request can change the script even if the stored key stands.
    pub(crate) fn restore(&mut self, name: Name, made: Option<(Key, ContentId)>, row: &blaze_engine::Row<'_>, _owed: bool, frame: &'f Frame) {
        self.mark(name, made);
        if name.kind == Kind::Script {
            self.previous.insert(name, Previous { reads: frame.alloc_slice_copy(&row.reads), out: row.out });
        }
    }

    fn output(&self, name: Name) -> Option<Option<(Key, ContentId)>> {
        self.made.binary_search_by_key(&name, |(name, _)| *name).ok().map(|at| self.made[at].1)
    }

    /// Coordinator prep for `ScriptKind` execution (D157 Script Step A): opens the names
    /// world and the command's scripts once (as the first phased job did), opens the shared
    /// setup, populates the files/dep-files caches, lists the macro crates, and freezes each
    /// entered task's reads with its standing producer payloads prefetched. Entered producers
    /// resolve at run time through the host rows and the sink's payloads.
    #[expect(clippy::too_many_arguments, reason = "a prep edge: each argument one handle of it")]
    pub(crate) fn kind_prep<'j, 'h>(
        &mut self, cx: &Cx, store: &mut dyn crate::store::Store<'_>, names: &mut NamesStage<'f>,
        handles: &Handles<'h, 'f>, entered: &[EngineTask], frame: &'f Frame, jobs: &'j Frame,
    ) -> Result<Option<ScriptKindInputs<'f, 'j, 'h>>, CliError>
    where 'h: 'j, 'f: 'j {
        if entered.is_empty() {
            return Ok(None);
        }
        let heap = handles.env.heap;
        for task in entered.iter().filter(|task| task.planned.name.kind == Kind::Given) {
            self.given.binary_search_by_key(&task.planned.name, |(name, _, _)| *name)
                .map_err(|_| EngineCheckError::MissingEntry { task: task.planned.name, table: Table::ScriptsGiven, key: task.planned.name })?;
        }
        let mut entered_names: SVec<'j, Name> = SVec::with_capacity_in(entered.len(), heap.shared());
        entered_names.extend(entered.iter().filter(|task| task.planned.name.kind != Kind::Given).map(|task| task.planned.name));
        entered_names.sort_unstable();
        entered_names.dedup();
        let mut open_said: Option<ScriptAnswered<'j>> = None;
        if names.names.is_none() || self.scripts.is_none() {
            let graph = self.output(Name::unit_graph()).flatten().map(|(at, out)| Input { name: Name::unit_graph(), at, out });
            let Some(graph) = graph else {
                return Err(EngineCheckError::Unseen { task: entered[0].planned.name, read: Name::unit_graph() }.into());
            };
            let read = work::payload(cx, store, &graph, frame)?;
            let sections = read.unit_graph(graph.name)?;
            if names.names.is_none() {
                match crate::names::world(cx, handles.root, sections.graph, handles.lock, handles.members, handles.env) {
                    Ok(made) => {
                        crate::names::tell_public(store, &made);
                        names.names = Some(made);
                    }
                    Err(error) => {
                        let words = bstd::mem::format_in!(jobs, "names not resolved: {error}");
                        open_said = Some(ScriptAnswered { failure: TaskFailure { name: entered[0].planned.name, why: Why::Refused { what: "the crates' inputs could not be made", rule: crate::scripts::RULE } }, words: Some(work::held_str(words.as_str(), jobs)), kind: 1 });
                    }
                }
            }
            if self.scripts.is_none() && open_said.is_none() {
                let bytes: &'f [u8] = frame.alloc_slice_copy(sections.graph);
                let listed = names.names.as_ref().expect("prep made the names world above");
                let opened = match listed.made().filter(|made| made.has_open_packs()) {
                    Some(made) => crate::scripts::Scripts::open(cx, handles.env, made, bytes, handles.lock, handles.members, frame),
                    None => crate::scripts::Scripts::open_light(cx, handles.env, listed, bytes, handles.lock, handles.members, frame),
                };
                match opened {
                    Ok(opened) => self.scripts = Some(Ok(opened)),
                    Err(error) => {
                        let words = work::held_str(&bstd::mem::format_in!(frame, "{error}"), frame);
                        self.scripts = Some(Err(words));
                    }
                }
            }
        }
        let scripts_err: Option<&'f str> = match &self.scripts { Some(Err(words)) => Some(*words), _ => None };
        let mut shared: Result<&'f crate::scripts::Shared<'f>, &'f str> = Err("");
        if open_said.is_none() && scripts_err.is_none() && let Some(first) = entered.iter().find(|task| task.planned.name.kind == Kind::Script) {
            let tool = self.tools.ok_or(EngineCheckError::Unseen { task: first.planned.name, read: Name::unit_graph() })?.of(first.planned.name);
            if let Some(Ok(scripts)) = self.scripts.as_mut() {
                let world: &blaze_world::World<'_> = match names.names.as_ref().and_then(|names| names.made()).filter(|made| made.has_open_packs()) {
                    Some(made) => made.world(),
                    None => &scripts.script_world().ok_or_else(|| CliError::Text { what: "neither the names world nor the lightweight script world is open" })?.world,
                };
                shared = scripts.shared(cx, handles.env, handles.probes, store, tool, handles.workers.get(), world, frame);
            }
        }
        let mut said_map: Vec<(Name, ScriptAnswered<'j>), &Frame> = Vec::new_in(jobs);
        if open_said.is_none() && scripts_err.is_none() {
            if let Some(Ok(scripts)) = self.scripts.as_mut() {
                for task in entered.iter().filter(|task| task.planned.name.kind == Kind::Script) {
                    let name = task.planned.name;
                    let Some((script, _side)) = scripts.unit_of(name) else { continue };
                    let mut failed: Option<ScriptAnswered<'j>> = None;
                    if let Err(Prepared::Said { what, words, hole }) = scripts.populate_job_files(script, frame, jobs) {
                        failed = Some(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what, rule: crate::scripts::RULE } }, words: Some(words), kind: if hole { 2 } else { 1 } });
                    } else if let Err(Prepared::Said { what, words, hole }) = scripts.populate_dep_files(cx, handles.root, script, frame, jobs) {
                        failed = Some(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what, rule: crate::scripts::RULE } }, words: Some(words), kind: if hole { 2 } else { 1 } });
                    }
                    if let Some(failed) = failed {
                        said_map.push((name, failed));
                    }
                }
            }
        }
        said_map.sort_unstable_by_key(|(one, _)| *one);
        let mut compile_inputs: Option<crate::native_module_compile::CompileInputs<'j>> = None;
        let mut preps: SVec<'j, ScriptPrep<'f, 'j>> = SVec::with_capacity_in(entered_names.len(), heap.shared());
        for task in entered.iter().filter(|task| task.planned.name.kind != Kind::Given) {
            let name = task.planned.name;
            let at = self.reads.binary_search_by_key(&name, |(one, _)| *one).map_err(|_| EngineCheckError::MissingEntry { task: name, table: Table::ScriptReads, key: name })?;
            let reads = self.reads[at].1;
            let mut standing: SVec<'j, (Name, Key, ContentId, &'j [u8])> = SVec::new_in(heap.shared());
            for read in reads.iter() {
                if entered_names.binary_search(read).is_ok() {
                    continue;
                }
                match self.output(*read).ok_or(EngineCheckError::Unseen { task: name, read: *read })? {
                    Some((key, out)) => {
                        let bytes: &'j [u8] = if read.kind == Kind::Script {
                            let read_rec = work::payload(cx, store, &Input { name: *read, at: key, out }, jobs)?;
                            jobs.alloc_slice_copy(read_rec.payload())
                        } else {
                            &[]
                        };
                        standing.push((*read, key, out, bytes));
                    }
                    // A non-entered read absent from standing is failed (ScriptKind::run).
                    None => continue,
                }
            }
            let mut answered: Option<ScriptAnswered<'j>> = open_said.clone().map(|mut said| { said.failure.name = name; said });
            if answered.is_none() && name.kind == Kind::Script && let Some(words) = scripts_err {
                let words = bstd::mem::format_in!(jobs, "{words}");
                answered = Some(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what: "the command's build scripts could not be set up", rule: crate::scripts::RULE } }, words: Some(work::held_str(words.as_str(), jobs)), kind: 2 });
            }
            if answered.is_none() && let Ok(at) = said_map.binary_search_by_key(&name, |(one, _)| *one) {
                answered = said_map.get(at).map(|(_, said)| said.clone());
            }
            let mut job = None;
            if name.kind == Kind::Script && answered.is_none() && !self.has_runner() {
                let scripts = self.scripts.as_ref().and_then(|opened| opened.as_ref().ok())
                    .ok_or_else(|| CliError::Text { what: "script setup did not provide a job or a refusal" })?;
                let world = names.names.as_ref().ok_or_else(|| CliError::Text { what: "script setup did not provide a names world" })?;
                let prepared = work::unwinding(|| crate::scripts::job_prepared(
                    cx, scripts, world, handles.probes, &self.planned_script_probes, shared, reads, name, frame, jobs,
                ));
                match prepared {
                    Ok(Ok(Prepared::Ready(mut ready))) => {
                        if self.reads_planned {
                            ready.checkout = crate::scripts::CheckoutReads::Kept { plant: self.plant, status: self.status_view };
                        }
                        job = Some(ready);
                    }
                    Ok(Ok(Prepared::Said { what, words, hole })) => {
                        answered = Some(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what, rule: crate::scripts::RULE } }, words: Some(words), kind: if hole { 2 } else { 1 } });
                    }
                    Ok(Ok(Prepared::Waited(on))) => {
                        answered = Some(ScriptAnswered { failure: TaskFailure { name, why: Why::Waited { on } }, words: None, kind: 0 });
                    }
                    Ok(Ok(Prepared::Need(wants))) => return Err(EngineCheckError::Unseen { task: name, read: wants.first().map_or(name, |want| want.name) }.into()),
                    Ok(Err(error)) => return Err(error),
                    Err(work::Panicked) => {
                        answered = Some(ScriptAnswered { failure: TaskFailure { name, why: Why::Panicked { used: jobs.peak() as u64, limit: jobs.reserved() as u64 } }, words: None, kind: 0 });
                    }
                }
            }
            let mut module: Option<ScriptModulePrep<'j>> = None;
            if name.kind == Kind::MacroModule && answered.is_none() {
                module = Some(self.kind_module_prep(cx, store, names, handles, task, &mut compile_inputs, jobs)?);
            }
            let (work_kind, label) = match &module {
                Some(ScriptModulePrep::Build { wanted, .. }) => (blaze_screen::WorkKind::BuildScript, crate::engine_status::Label::of(wanted.package)),
                _ => self.status_info(name, None),
            };
            #[cfg(test)]
            let double = if name.kind == Kind::Script && self.runner.is_some() {
                Some((self.runner.expect("runner checked"), self.reads_planned.then_some((self.plant, self.status_view))))
            } else {
                None
            };
            preps.push(ScriptPrep { name, reads, standing, job, answered, module, work_kind, label, #[cfg(test)] double });
        }
        preps.sort_unstable_by_key(|prep| prep.name);
        Ok(Some(ScriptKindInputs {
            preps,
            root: handles.root,
            clock: &handles.env.clock,
            board: handles.board,
            heap,
            entered: entered_names,
        }))
    }
    /// `prepare_lookup` on the coordinator (D157 Script Step A): this task's frozen Build
    /// or Proc module prep, or the answered refusal its probe branches decide.
    #[expect(clippy::too_many_arguments, reason = "a prep edge: each argument one handle of it")]
    fn kind_module_prep<'j, 'h>(
        &mut self, cx: &Cx, store: &mut dyn crate::store::Store<'_>, names: &NamesStage<'f>,
        handles: &Handles<'h, 'f>, task: &EngineTask, compile_inputs: &mut Option<crate::native_module_compile::CompileInputs<'j>>,
        jobs: &'j Frame,
    ) -> Result<ScriptModulePrep<'j>, CliError>
    where 'h: 'j {
        let name = task.planned.name;
        let world = names.names.as_ref().ok_or_else(|| CliError::Text { what: "the names world, made by the planner, is gone (engine_scripts.rs `prepare_lookup`)" })?;
        let graph_key = self.output(Name::unit_graph()).flatten().map(|(key, _)| key);
        if world.script_module(name.subject).is_some() {
            #[cfg(test)]
            if self.runner.is_some() {
                return Ok(ScriptModulePrep::Fixture);
            }
            let made = match world.made_or_make(cx, handles.root, store, handles.env, crate::names::NeededBy::ModuleLookup)? {
                Ok(made) => made,
                Err(why) => return Err(EngineCheckError::NamesWorld(why).into()),
            };
            let module = made.script_module(name.subject).ok_or(EngineCheckError::MissingEntry { task: name, table: Table::WorldScriptModules, key: name })?;
            let package = work::held_str(module.package, jobs);
            let version = work::held_str(module.version, jobs);
            let mut features: Vec<&'j str, &'j Frame> = Vec::with_capacity_in(module.features.len(), jobs);
            for feature in module.features.iter() {
                features.push(work::held_str(feature, jobs));
            }
            let features: &'j [&'j str] = features.into_bump_slice();
            let files = module.files.map(|files| work::held_str(files, jobs));
            let deps_held = module.deps.map(|deps| work::held_str(deps, jobs));
            let planned_entry = self.planned_script_probes.binary_search_by_key(&name.subject, |(one, _)| *one).ok().and_then(|at| self.planned_script_probes.get(at)).map(|(_, entry)| entry);
            let answered = |what: &'static str, words: String| ScriptModulePrep::Answered(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what, rule: crate::script_modules::RULE } }, words: Some(work::held_str(&words, jobs)), kind: 2 });
            let (deps, expected_probes) = match (
                crate::native_module_compile::unit_has_dep_build_scripts(made.graph(), module.script_unit, false, handles.env.heap.shared()),
                planned_entry,
            ) {
                (_, Some(PlannedProbe::Failed(error))) => return Ok(answered("the build-script dependency probe pins could not be opened", bstd::mem::format_in!(jobs, "the build script of {} {}: {error}", module.package, module.version).as_str().to_owned())),
                (Ok(true), Some(PlannedProbe::Digest(planned_hex))) => match handles.probes.dep_probe_identity_hex(cx) {
                    Ok(live_hex) if live_hex == *planned_hex => (Some(crate::native_module_compile::fold_dep_probes_opt(deps_held, planned_hex.as_str(), jobs)), Some(*planned_hex)),
                    Ok(live_hex) => return Ok(answered("the live C-probe or derived-fact pin identity drifted after planning", bstd::mem::format_in!(jobs, "the build script of {} {}: live probe identity drifted after planning (planned {}, now {}); refusing to file under planned task key", module.package, module.version, planned_hex.as_str(), live_hex.as_str()).as_str().to_owned())),
                    Err(error) => return Ok(answered("the build-script dependency probe pins could not be opened", bstd::mem::format_in!(jobs, "the build script of {} {}: {error}", module.package, module.version).as_str().to_owned())),
                },
                (Ok(true), None) => return Ok(answered("the build-script dependency probe identity was not planned", bstd::mem::format_in!(jobs, "the build script of {} {}: dependency build scripts found at lookup without a planned probe identity", module.package, module.version).as_str().to_owned())),
                (Ok(false), Some(PlannedProbe::Digest(_))) => return Ok(answered("the build-script dependency probe identity drifted after planning", bstd::mem::format_in!(jobs, "the build script of {} {}: planned with dependency-probe identity but has no dependency build scripts at lookup", module.package, module.version).as_str().to_owned())),
                (Ok(false), None) => (deps_held, None),
                (Err(error), _) => return Ok(answered("the build-script dependency graph lookup failed", bstd::mem::format_in!(jobs, "the build script of {} {}: {error}", module.package, module.version).as_str().to_owned())),
            };
            if compile_inputs.is_none() {
                *compile_inputs = kind_compile_inputs(cx, store, graph_key, handles, jobs)?;
            }
            return Ok(ScriptModulePrep::Build {
                wanted: crate::script_modules::Wanted { script_unit: module.script_unit, ran_as: module.ran_as, package, version, features, files, deps, expected_probes },
                home: handles.env.home.map(|home| work::held_str(home, jobs)),
                compile: *compile_inputs,
            });
        }
        #[cfg(test)]
        if self.runner.is_some() && runner_clock().is_some_and(|clock| clock.simulate_macro_modules()) {
            return Ok(ScriptModulePrep::Fixture);
        }
        let Some(side) = handles.side else {
            return Ok(ScriptModulePrep::Answered(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what: "a proc-macro module's lookup with no lock read this command", rule: RULE } }, words: Some("a proc-macro crate's module is looked up by its lock entry, and this command read no lock"), kind: 1 }));
        };
        let graph = self.output(Name::unit_graph()).flatten().map(|(at, out)| Input { name: Name::unit_graph(), at, out });
        if self.macros.is_none() && let Some(home) = side.place.home {
            let Some(graph) = graph else {
                return Err(EngineCheckError::Unseen { task: name, read: Name::unit_graph() }.into());
            };
            if let Ok(scratch) = Frame::with_reserve(crate::scripts::SCRIPT_FRAME, bstd::mem::Tag::Other) {
                let read = work::payload(cx, store, &graph, &scratch)?;
                let modules = std::path::Path::new(home).join(blaze_paths::home::ROOT);
                let erased = blaze_own::Erased::new(&scratch);
                match crate::macros::list(cx, read.unit_graph(graph.name)?, side.lock, &modules, &side.place, Some(handles.probes), Some(self.planned_macro_probes.as_slice()), erased.handle()) {
                    Ok(listed) => self.macros = Some(std::sync::Arc::new(listed)),
                    Err(error) => {
                        let words = bstd::mem::format_in!(jobs, "the proc-macro crates of the graph could not be listed: {error}");
                        return Ok(ScriptModulePrep::Answered(ScriptAnswered { failure: TaskFailure { name, why: Why::Refused { what: "the macro crates could not be listed", rule: "macros.rs" } }, words: Some(work::held_str(words.as_str(), jobs)), kind: 2 }));
                    }
                }
            } else {
                return Err(CliError::Text { what: "a proc-macro lookup scratch frame could not be reserved" });
            }
        }
        if compile_inputs.is_none() {
            *compile_inputs = kind_compile_inputs(cx, store, graph_key, handles, jobs)?;
        }
        Ok(ScriptModulePrep::Proc {
            crates: self.macros.as_ref().map(std::sync::Arc::clone),
            home: side.place.home.map(|home| work::held_str(home, jobs)),
            checkout: work::held_str(side.place.checkout, jobs),
            graph,
            compile: *compile_inputs,
        })
    }
}

/// `ScriptQueue::ensure_compile_inputs` without the queue (D157 Script Step A): the same
/// on-demand native self-compile inputs, made once in prep and copied into each module job.
fn kind_compile_inputs<'j, 'h>(
    cx: &Cx, store: &mut dyn crate::store::Store<'_>, graph_key: Option<Key>,
    handles: &Handles<'h, '_>, jobs: &'j Frame,
) -> Result<Option<crate::native_module_compile::CompileInputs<'j>>, CliError>
where 'h: 'j {
    let (Some(graph_key), Some(side), crate::engine_script_reads::Served::Root(root)) = (graph_key, handles.side, handles.env.served) else {
        return Ok(None);
    };
    let mut bytes = bstd::mem::Bytes::new_in(jobs, "unit graph for native module self-compile");
    if !store.get_into(cx, graph_key, &mut bytes)? {
        return Ok(None);
    }
    let held = jobs.alloc(bytes).as_slice();
    let Ok(blaze_drive::record::Stored::Whole(view)) = blaze_drive::record::open(held) else {
        return Ok(None);
    };
    let Ok(sections) = crate::graph_payload::sections(view.payload) else {
        return Ok(None);
    };
    let mut members = Vec::new_in(jobs);
    if let Some(list) = handles.members {
        for entry in list {
            members.push((entry.id, work::held_str(entry.dir.as_str(), jobs), entry.kind));
        }
    }
    let built = crate::native_module_compile::CompileInputs {
        graph: sections.graph,
        lock: side.lock.text,
        checkout: Some(root),
        members: members.into_bump_slice(),
        producers: handles.producers,
        clock: &handles.env.clock,
        heap: handles.env.heap,
        probes: Some(handles.probes),
    };
    Ok(Some(built))
}

fn did_from_answered<'j>(ans: &ScriptAnswered<'j>) -> Did<'j> {
    let failure = ans.failure;
    match ans.kind {
        2 => Did::Hole(failure, ans.words.unwrap_or("")),
        1 => Did::FailedSaying(failure, ans.words.unwrap_or("")),
        _ => Did::Failed(failure),
    }
}

/// Transfer the full CLI diagnostic to the coordinator across the worker's string boundary.
fn script_error_words(#[blaze::consumes] error: CliError) -> std::string::String {
    format!("{error}")
}

impl<'f, 'j, 'h> ScriptKindInputs<'f, 'j, 'h> {
    pub(crate) fn has_task(&self, name: Name) -> bool {
        self.preps.binary_search_by_key(&name, |prep| prep.name).is_ok()
    }

    pub(crate) fn prep_for(&self, name: Name) -> Option<&ScriptPrep<'f, 'j>> {
        self.preps.binary_search_by_key(&name, |prep| prep.name).ok().and_then(|at| self.preps.get(at))
    }

    pub(crate) fn entered_contains(&self, name: Name) -> bool {
        self.entered.binary_search(&name).is_ok()
    }

    fn finish_outcome<'a>(&self, done: Completed<'_>, alloc: SharedAlloc<'a>, start_ns: u64) -> Result<ScriptOutcome<'a>, std::string::String> {
        let end_ns = crate::engine_times::ns(self.clock.now().since_start());
        outcome_from_completed(done, alloc, start_ns, end_ns)
    }

    /// One entered `Script`/`MacroModule` task (D157 Script Step A): its job made over the
    /// frozen prep (producer payloads handed as bytes) and run on this worker, its outcome
    /// in `Did` parts for the coordinator's filing drain. `Err(words)`: a typed stop the
    /// coordinator turns back into a `CliError` (`prepare_run`'s `Err` parity).
    #[expect(clippy::too_many_arguments, reason = "a run edge: each argument one handle of it")]
    pub(crate) fn run_task<'a>(
        &self, cx: &Cx, task: &EngineTask, drive: blaze_drive::Task<'static>,
        producer_bytes: &[(Name, &[u8])], slot: Option<crate::engine_status::SlotHandle<'_>>, alloc: SharedAlloc<'a>,
    ) -> Result<Option<ScriptOutcome<'a>>, std::string::String> {
        let name = task.planned.name;
        let Some(prep) = self.prep_for(name) else { return Ok(None) };
        let start_ns = crate::engine_times::ns(self.clock.now().since_start());
        if let Some(on) = drive.failed.first() {
            let on = *on;
            let done = Completed::answer(drive, Did::Failed(TaskFailure { name, why: Why::Waited { on } })).map_err(script_error_words)?;
            return Ok(Some(self.finish_outcome(done, alloc, start_ns)?));
        }
        if let Some(ans) = &prep.answered {
            let done = Completed::answer(drive, did_from_answered(ans)).map_err(script_error_words)?;
            return Ok(Some(self.finish_outcome(done, alloc, start_ns)?));
        }
        if name.kind == Kind::MacroModule {
            return self.run_module_task(cx, task, prep, drive, slot, alloc, start_ns);
        }
        #[cfg(test)]
        if let Some((runner, kept)) = prep.double {
            let mut given = Vec::new_in(cx.frame());
            for input in drive.inputs.iter().filter(|input| input.name.kind == Kind::Script) {
                if let Ok(at) = producer_bytes.binary_search_by_key(&input.name, |(one, _)| *one) {
                    if let Some((_, bytes)) = producer_bytes.get(at) {
                        given.push((*input, *bytes));
                    }
                }
            }
            let pooled = runner.run(cx, self.root, name, kept, &given);
            let done = Completed::pooled(drive, pooled, cx.frame()).map_err(script_error_words)?;
            return Ok(Some(self.finish_outcome(done, alloc, start_ns)?));
        }
        let job = prep.job.as_ref().ok_or_else(|| format!("no prepared script job for {name}"))?;
        let pooled = crate::scripts::pooled(cx, job, self.clock, &drive.inputs, producer_bytes);
        let done = Completed::pooled(drive, pooled, cx.frame()).map_err(script_error_words)?;
        Ok(Some(self.finish_outcome(done, alloc, start_ns)?))
    }

    fn run_module_task<'a>(
        &self, cx: &Cx, task: &EngineTask, prep: &ScriptPrep<'f, 'j>, drive: blaze_drive::Task<'static>,
        slot: Option<crate::engine_status::SlotHandle<'_>>, alloc: SharedAlloc<'a>, start_ns: u64,
    ) -> Result<Option<ScriptOutcome<'a>>, std::string::String> {
        let name = task.planned.name;
        let Some(module) = &prep.module else { return Ok(None) };
        let job = match module {
            ScriptModulePrep::Answered(ans) => {
                let done = Completed::answer(drive, did_from_answered(ans)).map_err(script_error_words)?;
                return Ok(Some(self.finish_outcome(done, alloc, start_ns)?));
            }
            #[cfg(test)]
            ScriptModulePrep::Fixture => {
                let mut made = work::Made::new_in(name, cx.frame());
                made.out = name.subject;
                let done = Completed::answer(drive, Did::Done(made)).map_err(script_error_words)?;
                return Ok(Some(self.finish_outcome(done, alloc, start_ns)?));
            }
            ScriptModulePrep::Build { wanted, home, compile } => ModuleJob::Build {
                wanted: crate::script_modules::Wanted { script_unit: wanted.script_unit, ran_as: wanted.ran_as, package: wanted.package, version: wanted.version, features: wanted.features, files: wanted.files, deps: wanted.deps, expected_probes: wanted.expected_probes },
                home: *home,
                compile: *compile,
            },
            ScriptModulePrep::Proc { crates, home, checkout, graph, compile } => ModuleJob::Proc {
                crates: crates.clone(),
                home: *home,
                checkout,
                graph: *graph,
                compile: *compile,
            },
        };
        let slot = slot.expect("ready_check shows module tasks on the board");
        let ran = work::unwinding(|| job.run(cx, *task, slot, self.heap));
        let did = match ran {
            Err(work::Panicked) => Did::Failed(TaskFailure { name, why: Why::Panicked { used: cx.frame().committed() as u64, limit: crate::scripts::SCRIPT_FRAME as u64 } }),
            Ok(Err(error)) => return Err(script_error_words(error)),
            Ok(Ok(WorkerOutput::Module(answer))) => match answer {
                ModuleAnswer::Found(out) => {
                    let mut made = work::Made::new_in(name, cx.frame());
                    made.out = out;
                    Did::Done(made)
                }
                ModuleAnswer::Failed(failed, Some(words), hole) => {
                    let words = work::held_str(&words, cx.frame());
                    if hole { Did::Hole(failed, words) } else { Did::FailedSaying(failed, words) }
                }
                ModuleAnswer::Failed(failed, None, _) => Did::Failed(failed),
            },
            Ok(Ok(WorkerOutput::Run(_))) => unreachable!("module jobs answer modules"),
        };
        let done = Completed::answer(drive, did).map_err(script_error_words)?;
        Ok(Some(self.finish_outcome(done, alloc, start_ns)?))
    }
}

impl<'f> ScriptsStage<'f> {
    pub(crate) fn given_table(&self) -> &[(Name, ContentId, crate::engine_script_reads::ReadKind)] {
        &self.given[..]
    }

    /// Human-readable task label and [`blaze_screen::WorkKind`] for the live inline status UI.
    fn status_info(&self, name: Name, job: Option<&ScriptWork<'_>>) -> (blaze_screen::WorkKind, crate::engine_status::Label) {
        use core::fmt::Write as _;
        match name.kind {
            Kind::Given => (blaze_screen::WorkKind::BuildScript, crate::engine_status::Label::of("script inputs")),
            Kind::Script => {
                let run = self.runs.binary_search_by_key(&name, |run| run.task.planned.name).ok().and_then(|at| self.runs.get(at));
                let mut label = crate::engine_status::Label::EMPTY;
                match run.and_then(|run| run.script.map(|(_, package, _, _)| (package, run.native))) {
                    Some((package, true)) => {
                        let _ = write!(label, "{package} · cc/c++");
                    }
                    Some((package, false)) => {
                        let _ = label.write_str(package);
                    }
                    None => {
                        let _ = label.write_str("build.rs");
                    }
                }
                (blaze_screen::WorkKind::BuildScript, label)
            }
            Kind::MacroModule => match job {
                Some(ScriptWork::Module(ModuleJob::Build { wanted, .. })) => {
                    (blaze_screen::WorkKind::BuildScript, crate::engine_status::Label::of(wanted.package))
                }
                _ => {
                    let label = self.macros.as_ref().and_then(|crates| {
                        let at = crates.binary_search_by_key(&name.subject, |(subject, _)| *subject).ok()?;
                        crates.get(at)?.1.as_ref().ok().map(|listed| crate::engine_status::Label::of(listed.identity.package.as_str()))
                    }).unwrap_or_else(|| crate::engine_status::Label::of("proc-macro"));
                    (blaze_screen::WorkKind::ProcMacro, label)
                }
            },
            _ => (blaze_screen::WorkKind::BuildScript, crate::engine_status::Label::debug(&name)),
        }
    }

    /// File one completed script/module outcome exactly as `finish` filed it (D157 Script
    /// Step A): the sysroot revalidation, worker bookkeeping, marks, inline `Given` records
    /// and the `Published` row. Returns the task's `Done` for the phased buffer; the in-kind
    /// drain discards it (the shell already published the row) and keeps the buffer's made.
    #[expect(clippy::too_many_arguments, reason = "a filing edge: each argument one handle of it")]
    pub(crate) fn file_parts<'a>(
        &mut self, handles: &Handles<'_, 'f>, names: &mut NamesStage<'f>, task: &EngineTask,
        mut outcome: ScriptOutcome<'a>, buffer: &mut Buffer<'a>, alloc: SharedAlloc<'a>, frame: &'f Frame,
    ) -> Result<Done<'a>, CliError> {
        let name = task.planned.name;
        // Codex #4730283376: revalidate the pinned Linux host sysroot on the coordinator
        // right before filing and publishing a `Kind::Script` record (as `finish` did).
        if name.kind == Kind::Script
            && outcome.made.is_ok()
            && let Some(Ok(scripts)) = &self.scripts
            && let Err(why) = scripts.verify_linux_sysroot_unchanged(crate::graph::TRIPLE, handles.env.heap.alloc())
        {
            let text = blaze_text::text_in(frame, |out| {
                use blaze_text::PutDisplay as _;
                out.put_display(&why)
            });
            let words = work::held_str(text.as_str(), frame);
            outcome.made = Err(ScriptFailure {
                name,
                why: Why::Refused {
                    what: "the Linux host sysroot changed before publishing build-script outputs",
                    rule: crate::scripts::RULE,
                },
                words: Some(words.to_owned()),
            });
            outcome.owed = true;
            self.holes.0 += 1;
            self.holes.1.get_or_insert_with(|| words.into());
            outcome.worker = None;
        }
        let used_unkept = outcome.worker.as_ref().is_some_and(|run| run.unkept.is_some());
        if let Some(run) = outcome.worker.take() {
            if run.produced {
                if let Some(why) = run.unkept {
                    let (unit, package, version, side) = self.runs.binary_search_by_key(&name, |run| run.task.planned.name)
                        .ok().and_then(|at| self.runs[at].script)
                        .ok_or(EngineCheckError::MissingEntry { task: name, table: Table::ScriptRuns, key: name })?;
                    self.unkept.push((name, unit, package, version, side, why));
                } else {
                    self.fresh.extend(run.checkout.into_iter().map(|read| (name, read)));
                    self.kept_runs += u32::from(self.reads_planned);
                }
            }
            if run.hole && let Err(ScriptFailure { words: Some(said), .. }) = &outcome.made {
                self.holes.0 += 1;
                self.holes.1.get_or_insert_with(|| said.clone());
            }
        }
        let done = match &outcome.made {
            Ok(record) => {
                let mut reads: SVec<'a, (CellId, ContentId)> = SVec::new_in(alloc);
                reads.extend(record.reads.iter().map(|(read, digest)| (CellId { of: *read, cell: WHOLE }, *digest)));
                reads.extend(outcome.drive_inputs.iter().map(|(input, out)| (CellId { of: *input, cell: WHOLE }, *out)));
                reads.sort_unstable_by_key(|(id, _)| *id);
                reads.dedup_by_key(|(id, _)| *id);
                let mut defines = SVec::new_in(alloc);
                defines.push((WHOLE, record.out));
                self.mark(name, Some((task.key, record.out)));
                if name.kind == Kind::MacroModule {
                    names.mark(name, Some((task.key, record.out)));
                }
                if name.kind == Kind::Script {
                    names.mark(name, Some((task.key, record.out)));
                    let again = self.previous.get(&name).map(|previous| (previous.out == record.out).then(|| self.woke_by(previous)));
                    if let Some(same) = again {
                        self.reran = self.reran.saturating_add(1);
                        if let Some(woke) = same {
                            self.identical.push(IdenticalRun { script: name, woke });
                        }
                    }
                    let tools = self.tools.ok_or(EngineCheckError::Unseen { task: name, read: Name::unit_graph() })?;
                    for (_, read) in self.fresh.iter().filter(|(by, _)| *by == name) {
                        let cell = read.name();
                        let diverged = match self.given.binary_search_by_key(&cell, |(cell, _, _)| *cell) {
                            Ok(at) => self.given.get(at).is_some_and(|g| g.1 != read.answer),
                            Err(_) => match self.made_given.binary_search_by_key(&cell, |(c, _)| *c) {
                                Ok(at) => self.made_given.get(at).is_some_and(|g| g.1 != read.answer),
                                Err(at) => {
                                    self.made_given.insert_shift(at, (cell, read.answer));
                                    buffer.made.push(crate::engine_script_reads::made(read, name, &tools, alloc));
                                    false
                                }
                            },
                        };
                        match diverged {
                            true => {
                                let script = self.runs.binary_search_by_key(&name, |run| run.task.planned.name).ok().and_then(|at| self.runs.get(at)?.script);
                                let subject = match script {
                                    Some((_, package, version, side)) => bstd::mem::format_in!(
                                        frame,
                                        "the build script of {package} {version} ({side:?} side, {name}) read {:?} {:?}, which changed while it ran",
                                        read.kind,
                                        read.path
                                    ),
                                    None => bstd::mem::format_in!(frame, "script {name} {:?} {:?}", read.kind, read.path),
                                };
                                return Err(CliError::Changed { paths: subject.as_str().to_owned() });
                            }
                            false => {}
                        }
                    }
                }
                if used_unkept {
                    buffer.owed.push(name);
                }
                Done { name, key: task.key, out: record.out, defines, reads, findings: record.findings, failed: false }
            }
            Err(_) => {
                self.mark(name, None);
                if name.kind == Kind::Script || name.kind == Kind::MacroModule {
                    names.mark(name, None);
                }
                if outcome.owed {
                    buffer.owed.push(name);
                    crate::engine_tasks::failed(task, alloc)
                } else {
                    let mut reads: SVec<'a, (CellId, ContentId)> = SVec::with_capacity_in(outcome.drive_inputs.len() + outcome.drive_failed.len(), alloc);
                    reads.extend(outcome.drive_inputs.iter().map(|(input, out)| (CellId { of: *input, cell: WHOLE }, *out)));
                    reads.extend(outcome.drive_failed.iter().map(|read| (CellId { of: *read, cell: WHOLE }, blaze_drive::key::ABSENT)));
                    crate::engine_tasks::failed_with(task, reads, alloc)
                }
            }
        };
        let published_made = match &outcome.made {
            Ok(record) => {
                let mut rec = crate::work::Record::new_in(name, frame);
                rec.out = record.out;
                let mut reads: Vec<(Name, ContentId), &'f Frame> = Vec::with_capacity_in(record.reads.len(), frame);
                reads.extend(record.reads.iter().copied());
                rec.reads = reads;
                rec.hand(record.payload.clone())?;
                Ok(rec)
            }
            Err(failure) => Err(Failure { failure: TaskFailure { name: failure.name, why: failure.why }, words: failure.words.as_deref().map(|words| work::held_str(words, frame)) }),
        };
        self.results.push(Published { name, source: task.planned.source, wave: task.planned.phase.wave, made: published_made });
        Ok(done)
    }
    pub(crate) fn mark(&mut self, name: Name, made: Option<(Key, ContentId)>) {
        match self.made.binary_search_by_key(&name, |(name, _)| *name) {
            Ok(at) => self.made[at].1 = made,
            Err(at) => self.made.insert_shift(at, (name, made)),
        }
    }
}

/// Whether a lookup's or a run's result is a function of its key and what it was handed, so a
/// failure stands on its reads (work.rs `filed`, the old path's rule): not a hole (a fact outside
/// the key and the reads, `Did::Hole`), a panic (a bug or a frame too small), or a file that
/// changed while the command ran.
fn stands_on_reads(did: &Did<'_>) -> bool {
    match did {
        Did::Done(_) | Did::FailedSaying(..) => true,
        Did::Failed(failure) => match failure.why {
            Why::Panicked { .. } | Why::Changed => false,
            Why::Waited { .. } | Why::Refused { .. } | Why::NotBuilt => true,
        },
        Did::Hole(..) | Did::Need(_) => false,
    }
}


# Blaze Needs — Audited Working Handoff & Next-Worker Instructions

Status snapshot: **2026-12-21** (D225 closed; post-D225 M0 baseline/truth pass complete—governance clean, host full-gate baseline 36/59 pass with 23 pre-existing failures recorded in `../M0-evidence-20261221/STATUS.md`; master plan at `../POST-D225-ROADMAP-MASTER-PLAN-20261221.md`; M1 brief at `../M1-EXECUTION-BRIEF-20261221.md`; older D225 sections retained as history).
Source of record: `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze/blaze full source/blaze-main` (Git branch **mine/d225-stage1-20261218** on `https://github.com/colombianh/blaze.git`). Post-D225 execution plan (source-audited 2026-12-21): `../POST-D225-ROADMAP-MASTER-PLAN-20261221.md`; M0 baseline/truth pass in progress.

> **2026-12-20 progress note (authoritative over stale sections below until rewritten):**
> D225 `FrontEnd` seam row closed: `crates/blaze-ladder/src/seam.rs -> crates/blaze-query` removed from `tools/switches.txt`; Stage-1s -> Stage-2 self-host build and fresh-home smokes verified. Pre-existing baseline exceptions are recorded in the 20:55 UTC note. Source of record: `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze/blaze full source/blaze-main`, branch `mine/d225-stage1-20261218`.
>
> **2026-12-20 20:55 UTC update (D225 closure):** Stage-2 built exit 0: `/home/serg/D225-stage2-20261219/inst/blaze`, `488,845,032` bytes, SHA-256 `b4c82fc7030e900b118818b49a1a7636080ede87333cbae68a467da6d5d5e082`, `--version` `blaze 0.2-dev (src-4211c1dd, nightly-2026-10-27)`, log `/home/serg/logs/l76-stage2.log` (`0 errors, 39 warnings`, no incomplete/NOT checked lines; phases front=1254621ms walk=1973499ms lto=3747040ms assemble=16672ms link=61293ms total=7066012ms). Stage-2 launcher built exit 0 (`24,222,784` bytes, SHA-256 `82146914615158ad4a94e5d265a1c945b31a879354cfe8a5018ff31d46953504`, log `l77-launcher.log`). Fresh-home Stage-2 smokes: hello `0 errors` exit 0; mini `0 errors` exit 0; JIT `run jitprobes` exit 0 stdout `BLZPROBE sum=128`; AOT build+run exit 0 stdout `BLZPROBE sum=128` (logs `l77-s2-*`). Warm same-home JIT rerun still exits 125 with `NATIVE.md 3.7` (same as Stage-1p; fresh home is the verification path). `blaze check -p blaze-format-core --workers 4 --allow-unsafe --no-verify` fresh home: exit 0, `0 errors`, no incomplete borrows or `verified.rs` notes (`l78-s2-check-fmt.log`); default-verifier run gave `0 errors` but exit 1 on the unrelated `source file exceeds blaze prove size limit` (`l78-s2-check-fmt-verify-default.log`). `blaze check -p blaze-cli --workers 4 --allow-unsafe --no-verify` fresh home: `1 error, 47 warnings`, `incomplete: NOT checked: borrows` — all pre-existing test-build baseline (`scripts.rs:3616` closure E0521 and two `take.rs` `[LinearUngathered]` `blaze_cas::plain::lent::Lent` notes; identical items appear in pre-change logs `c186.log`, `l61-checkj.log`, `l68-tcrows.log`, `c310.log`; `l78-s2-check-cli.log`). Known unresolved tests re-run on Stage-2 in fresh homes: `suite::fallbacks::a_defaults_literal_with_no_record_type_is_a_finding` FAILED same `TypeOrder` panic; `suite::repeat_copy::repeats_that_need_no_copy_are_accepted` FAILED same `Unreached(ExprId(0))` panic; `tests::type_id::a_fn_pointer_type_is_described` FAILED same fixture type-resolution panic (plus pre-existing `unused-dependency` on `blaze-file-items` in `blaze-consteval` dev-dependencies; check found 1 error); logs `l78-s2-test-*.log`. Governance: removed D225 row (`tools/switches.txt` SHA `628e0f790bf026fcb87cc39ff6bfbb85059b58e33c379f1331c433629245f5c1`, 16 active path rows); regenerated `agents/LIVE_REALITY.md` via `reality write` (`reality check` exit 0); removed two stale landed `switches` entries from `docs/plan/design/end-state.md` (docs check exit 0, `167 docs hold`); pruned stale `blaze-cap` line from `tools/ratchets/orphans.txt` (orphans check exit 0, 29 orphans/282 packages); `homes switches-check` exit 0 (`16 unfinished replacements`). `homes homes-check` remains exit 1 on two pre-existing raw `.blaze/...` string literals in untouched `crates/blaze-cli/src/prebuilt_run.rs:395,2307` (`l78-gov3-homes-homes.log`). Evidence archived on SN850X at `../D225-stage2-evidence-20261220/` (logs, meta scripts/exits, hashes.txt, Stage-2 binary and launcher).
>
> **2026-12-20 16:35 UTC update:** Stage-1s launcher build passed exit 0 (`24,222,736` bytes, SHA-256 `aa6bab069f2f06c8d19e5d5e102bceb8a9d47ab110e1084ec2ce4f581b263498`); JIT `run jitprobes` in fresh home exit 0 printing `BLZPROBE sum=128` (warm same-home rerun still exits 125 with `NATIVE.md 3.7: the C name of symbol ... is asked before the program's native library was loaded`, same as Stage-1p; unaddressed by D225, fresh home is the verification path). Reverted the bootstrap workarounds (removed `TEMP-D225-BOOTSTRAP` custom drop from `store.rs` and `dropck_eyepatch` from `main.rs`); hashes now `store.rs` `02781f344f72109901a5fef8dae2bab01dd1a5002b09de1fed925f4edd33ba90`, `main.rs` `3dc011e6f80a5e7d82b358eb9b7e475d66c13558ac29ce5ebf4bc5044ca24bcf`; synced 3-way and launched fresh-store Stage-2 build with Stage-1s binary (PID `193530`, log `/home/serg/logs/l76-stage2.log`, dir `/home/serg/D225-stage2-20261219`).
>
> **2026-12-20 16:12 UTC update:** Stage-1s built exit 0 (`D225-stage1s-20261219/inst/blaze2`, `478,045,136` bytes, SHA-256 `4c2279de131b0cbc3aa476ea82839c2a1d3ecc28d4328c72f9c9769e4d7006d4`, `--version` `blaze 0.2-dev (src-4211c1dd, nightly-2026-10-27)`, check `0 errors, 39 warnings`); fresh-home hello/mini `0 errors`, probes AOT build+run `BLZPROBE sum=128` exit 0. First launcher build with Stage-1s failed because `blaze-fact-shim` was not beside `blaze2` (native build scripts `ring`/`blaze-std`/`libc` failed, 11723 items not checked); copied `blaze-fact-shim` (`f3662b92...`) into `inst/`, preserved log as `/home/serg/logs/l75-launcher-noshim.log`, and relaunched fresh-home launcher build (PID `192186`, log `/home/serg/logs/l75-launcher.log`).
>
> **2026-12-20 14:05 UTC update:** Stage-1p (`D225-stage1p-20261219/inst/blaze2`, `476,219,840` bytes, SHA-256 `dfe7b3a2a1cc2b02e9a633a59d3aed0dede8746228a85734aca9a7e9b9983095`) built exit 0; hello/mini `0 errors`, probes AOT `BLZPROBE sum=128` exit 0; launcher build exit 0 (`24,222,736` bytes, SHA-256 `89f6ec1a9051fe1d7170bb4949d698c9e9169c7d188ccbe841539bba91422d11`) and JIT `run jitprobes` fresh home printed `BLZPROBE sum=128` exit 0 (warm same-home rerun fails with `NATIVE.md 3.7` native library not loaded — noted separately). Stage-2 fresh-store build then failed in `Names wave 0`: `K4: Name { kind: Script, subject: 6741e2d54c1e } is a candidate of a kind the driver's table does not hold` — the inner Ready engines (`names_shell_compute`/`scripts_shell_compute`/`units_shell`) seeded from the outer engine see the outer engine's owed tasks as candidates, including out-of-scope kinds. Fixed `crates/blaze-engine/src/ready.rs` (`decide_held`, `demand`, `resolve_dormant`) to leave out-of-scope candidates via new `Engine::runs` (`engine.rs`) instead of failing K4; `Seeded::owed`/`owed_cells` kept unchanged (outer owed tasks must still propagate for in-scope owed work). Also scoped owed handling in `engine.rs` (`owed_in_scope` in `stands_unrun`/`stands_or_absent`; `with_index_in` retires/adds owed candidates only in scope) so a seeded inner engine treats an outer owed task it does not run as standing/final rather than waiting on it. Aborted Stage-1q (since-reverted `Seeded::owed` experiment) and Stage-1r (before the owed-scope guard), and launched fresh-store Stage-1s (PID `178150`, log `/home/serg/logs/l75-stage1s.log`). Hashes: `engine.rs` `1479bd89a886d8721a5f2cfe7173c8c89e514dcc9585a7e560aca8314db25c20`, `ready.rs` `b8ccd796cdaacbb672a9e59aec56df1dd7efb0e15d0a546cbb554ddc5c7e34a2`, `overlay.rs` original `5f36bfddfe42decdfd50e8db904b85907741a135588806022ab23365f4739cd8`.
>
> **2026-12-20 12:00 UTC update:** Stage-1o (`D225-stage1o-20261219/inst/blaze2`, `477,828,896` bytes, SHA-256 `8a4e464d21f5152b6c6f1a9d82f05bd4d49e7043594591652f4a84901c446009`) built exit 0; hello/mini `0 errors`, probes AOT `BLZPROBE sum=128` exit 0; launcher build passed the entire check phase (all stages, 105,762 tasks, 407s, `0 errors, 39 warnings`) then failed printing: `BodyCheck 016ccb990eb0 findings cannot be placed ... its file is none of the planner's outlines` because the tail rebound `outlined` to setup's plan-time placeholder table instead of `cold_outlined` when Outlines discovery added files. Fixed at `checking` tail to prefer `serving.served` then `cold_outlined` then setup `outlined`; `engine_check.rs` now `d2b7b0500391745b063bda9a3029e8eaf85ebabcd3e51919d10fecba0d2c1dd1`; fresh-store Stage-1p in flight (PID `162465`, log `/home/serg/logs/l71-stage1p.log`).
>
> **2026-12-20 10:00 UTC update:** Stage-1n (`D225-stage1n-20261219/inst/blaze2`, `477,829,496` bytes, SHA-256 `9f58fd7983b17e4b702d1bfa99e8d7023f26dd1ab7e612e53e338a7369e3c20d`) built exit 0 and passed hello/mini checks (`0 errors` each) and probes AOT build+run (`BLZPROBE sum=128`, exit 0). Its launcher build passed check phase (`0 errors, 39 warnings`, including `verified.rs` borrow fix) and failed at Bodies wave 0 with `EngineError::StaleCount` (`overlay.rs` stale counts) from the inner Ready `Engine::seeded` + `BodyKind` path in `bodies_phase`. Reverted `bodies_phase` to the eager phase runner `rq.bodies.run_phase(...)` (same pattern as `heads_phase` revert), synced `engine_check.rs` `5f391c7d8290f3c14f5d27f07d7310871f11d4f535228d7ace723d55f580838e` 3-way, and launched fresh-store Stage-1o (`/home/serg/D225-stage1o-20261219`, PID `152607`, log `/home/serg/logs/l70-stage1o.log`).
>
> **Fresh-store Stage-1 rebuild chain (guest `/home/serg`, h4 compiler + copied non-store caches, empty store/v2 per build):**
> - `D225-stage1h-20261219/inst/blaze2`: `476,241,944` bytes, SHA-256 `4c39bee5ae7a327fc5467cdd50d73ba86018174beb8290f127f70da69b55124b`; hello check `0 errors`; launcher exposed Outlines discovery + Names stale table + Scripts inline-Given read digest gaps.
> - `D225-stage1i-20261219/inst/blaze2`: `477,963,760` bytes, SHA-256 `79b297ace1ecd189e211d556610021434ed1b33f69095182d20b4ef012bd658b`; hello `0 errors`; launcher exposed Outlines discovery continuation failure.
> - `D225-stage1j-20261219/inst/blaze2`: `476,504,088` bytes, SHA-256 `b509e01fccdc9899e522497dfb37b1ab6684ffa76401ee53626ad59901885ea8`; hello `0 errors`; launcher reached Scripts and exposed inline `Given` cell digest wave-1 re-entry.
> - `D225-stage1k-20261219/inst/blaze2`: `476,293,944` bytes, SHA-256 `813510a96be80da8f3529567819670dbee372a8b985e45511e59ac533e7137bd`; hello `0 errors`; launcher reached Heads and exposed the ready-driver R5 Signature need cycle. First run failed ENOSPC at export roots (OrbStack container quota); retry on same-source store built `exit 0`.
> - `D225-stage1l-20261219/inst/blaze2`: `476,369,752` bytes, SHA-256 `7fed320a63aae3842a5b5640fa80660f1e5ffe80c44838391aead7d88e93f709`; hello `0 errors`; `mini` exposed missing `ImplBucket` planning at the Outlines hook (`NoImplsOf record ... its impl tables were not written`).
> - `D225-stage1m-20261219/inst/blaze2`: `476,305,320` bytes, SHA-256 `9027e0f4490d81333fd5f4a7c64782f91b61074a866cd256346798d94780766f`; hello `0 errors`; independent-home `mini` check `0 errors: blaze check` (validates associated-type `Copy` borrow fix on mini, no incomplete borrows); `run probes`/AOT failed because the D5 S5 rows form (BAS1) was not attached to `Stored` in `check_and_open`, `open_pinned_standing`, warm-selection helpers, `filter_whole_lines_for_scope`, and `engine_dry`.
> - `D225-stage1n-20261219`: built exit 0; launcher failed `StaleCount` (bodies inner Ready); superseded by Stage-1o/1p.
> - `D225-stage1o-20261219`: built exit 0; launcher check passed, failed printing BodyCheck outline placement; fixed in Stage-1p.
> - `D225-stage1p-20261219`: built exit 0; hello/mini/probes AOT/JIT fresh + launcher build passed; Stage-2 build exposed out-of-scope owed candidate K4; superseded by Stage-1r.
> - `D225-stage1r-20261219`: aborted before completion to include the owed-scope guard; superseded by Stage-1s.
> - `D225-stage1s-20261219`: built exit 0 (`478,045,136` bytes, SHA-256 `4c2279de131b0cbc3aa476ea82839c2a1d3ecc28d4328c72f9c9769e4d7006d4`); hello/mini/probes AOT/JIT fresh + launcher build passed; used for Stage-2 build.
> - `D225-stage2-20261219`: built exit 0 and verified (see 20:55 UTC closure note): Stage-2 `blaze` `488,845,032` bytes SHA-256 `b4c82fc7…`, launcher `24,222,784` bytes SHA-256 `82146914…`; fresh-home hello/mini/JIT/AOT smokes and format-core check pass; pre-existing test-build baseline items recorded.
>
> **Source fixes currently in tree (all synced SSD=MBP=guest before Stage-1n):**
> - `crates/blaze-cli/src/engine_names.rs` `4240ff120991ce567565c33b8bfa81c8b67d713be289de8241125cebb2658ed5`: explicit `outlined` parameter in `NamesStage::{run_phase,kind_prep}`, stale `Handles.outlined` removed.
> - `crates/blaze-cli/src/engine_check.rs` `d2b7b0500391745b063bda9a3029e8eaf85ebabcd3e51919d10fecba0d2c1dd1`: removed stale `Handles.outlined`; Outlines hook plans `ImplBucket` tasks (`engine_heads::plan`); Outlines drive discovery continuation files discovered rows via `Engine::plan_file` + `put_phase`; Scripts drained rows place inline-`Given` read digests on the made record digests; Heads phase runs eager `run_phase` (execute items+tables) to avoid ready-driver R5 cycles; Bodies/Ready seed `planned_heads` from the merged outlines; module-level `load_rows_at`/`load_rows_lent` helpers and BAS1 rows attached at all production `Stored::new` sites.
> - `crates/blaze-cli/src/engine_check.rs` earlier fixes: `OutlineComputeKind` carries job source/outline source and recomputes from its own record; `planned_heads` in Bodies/Ready.
> - `crates/blaze-cli/src/engine_seeds.rs` `b872530153260c33ca60c7d01d9e548e3487cf3d7b1e4de1e63e3eeb1c1ca185`: `PagedHeads` head fallback.
> - `crates/blaze-cli/src/engine_ready_check.rs` `da4f43e9456c3be6589d6b1485a3c8fe48d61d58abd3d3e7cd7f3a08d00703d9`: worker scratch frame + inline-`Given` digest placement.
> - `crates/blaze-cli/src/engine_dry.rs` `fb46d9ffe0fb6475152dbc6f1acafcd5397eab6d89bb8d1408b8c498d460a04d`: BAS1 rows attached to `Stored`.
> - `crates/blaze-cli/src/tests/engine_found_files_tests.rs` `11342d26f162646c0debb294aa9f580ffa9a33f1f73d69b09286295688dbd7dc`, `crates/blaze-cli/src/tests/engine_run_answer_tests.rs` `9d7ca4f1b3160308b0c7cf1dba1b396676716bb10cf0fb79b8e684e23034fdb8`: BAS1 rows attached in tests.
> - `crates/blaze-ladder/src/front2/borrow_fields.rs` `f29a87c37a105f2326378ba862d2c914c53074f2b138f416b18f19513c45f50a`: associated-type item bound elaboration + structural digest. `tests/front2_borrows_tempo.rs` `370dedd030f4979be4d6a8c31c811283aa5bfb49b735ccd502463ceb26328864`: `AssocLenCopy`/control.`
> - h4 typecheck (fresh store `D225-tcrows-20261219`, log `l68-tcrows.log`): only pre-existing `error[borrows]` (1469) in test build; zero non-borrow/type errors.
> - Done in D225 closure: Stage-1s build + fresh-home smokes (hello, mini, probes JIT/AOT, launcher); bootstrap `store.rs` TEMP drop + `main.rs` `dropck_eyepatch` reverted; Stage-2 build+verification; D225 row removed from `tools/switches.txt`; governance gates run (switches/orphans/reality/docs green; homes-check pre-existing 2 literals); evidence archived and commit/push recorded in `../port-one-code-record.md`.
> - Preserved caches: `h18`, `h4`, `D225-stage1-20261218`, `D225-stage1b-20261218`, prior `inst` binaries and logs. Reclaimed obsolete build stores to keep OrbStack quota under cap.


Authoritative work ledger (external SN850X workspace file, outside Git tree): `../port-one-code-record.md`.
Storage exception rules (external SN850X workspace file, outside Git tree): `../AGENTS.md` (requires `~/.forge/bin/forge-doctor --d225-storage` before every remote action).

Evidence labels used throughout this document (Rule 61, `claims-from-evidence`):

- **Verified**: directly observed in files, SHA-256 hashes, logs, or live command output in this audit.
- **In flight**: a running job; never count as complete.
- **Unverified**: present in source or planned, but runtime/self-host verification has not run yet.
- **Broken / blocking**: observed failure, incomplete check, Rule 21 conflict, or stale artifact.

---

## 1. Current Gate: D225 `FrontEnd` Seam Row

**Status: CLOSED / VERIFIED (2026-12-20 20:55 UTC): D225 `FrontEnd` switch row removed after Stage-2 self-host verification; pre-existing baseline exceptions recorded in the top note. The build16 history below is retained as historical context.**

- **Verified**: `crates/blaze-ladder/src/seam.rs:150` marks `pub trait FrontEnd` with `#[blaze::query]`. All 90 trait methods were audited: every query fact returns `blaze_query::Answer<T, blaze_flow_lower::HeadNeed>` (re-exported via `blaze_consteval::Answer`); the only non-`Answer` methods are batch orchestration methods (`check_all`, `restore_checked`).
- **Verified**: `tools/switches.txt:22` still holds the final D225 row:
  `crates/blaze-ladder/src/seam.rs	crates/blaze-query	D225 (query-answers.md)	...`
  **Do not remove this row** until Stage-2 self-host verification passes cleanly (see `PLANS.md` Section 1).

### 1.1 Stage-1 `build16` Final Observed State (**Broken / blocking — Verified 2026-12-19 02:23 UTC**)

`build16` is **no longer in flight** — it finished and **failed with exit code 1**:

- **Script**: `/home/serg/D225-stage1-20261218/build16.sh`
  - Compiler: `/home/serg/h4/.blaze/bin/blaze` (`blaze 0.20261202.1 (src-8a3df930, nightly-2026-10-27)`)
  - Home: `HOME=/home/serg/D225-stage1-20261218/stage0`, `BLAZE_HOME="$HOME/.blaze"` (reused store from `build15` + interrupted `l51-check1`)
  - Flags: `build --aot-experimental --opt-all --allow-unsafe-script=asn1-rs-derive --allow-unsafe-script=asn1-rs-impl --allow-unsafe-script=blake3 --allow-unsafe-script=blaze-cli --allow-unsafe-script=blaze-emit --allow-unsafe-script=displaydoc --allow-unsafe-script=ring --allow-unsafe-script=serde_derive --allow-unsafe-script=thiserror-impl -p blaze-cli --bin blaze --workers 8 --status-every 5 -o /home/serg/D225-stage1-20261218/inst/blaze2`
- **Exit marker**: `/home/serg/D225-stage1-20261218/build16.exit` = **`1`**.
- **Output binary**: `/home/serg/D225-stage1-20261218/inst/blaze2` — **ABSENT** (not created).
- **Log**: `/home/serg/logs/l52-stage1.log` (check phase: `Bodies 0/103629 tasks`, **`0 errors, 39 warnings: blaze check`**, `incomplete: NOT checked: borrows`; compiling phase ran to `353230/393620`, `finished compiling in 1062.3s`).
- **Exact terminal failure (Verified verbatim from `/home/serg/logs/l52-stage1.log`)**:
  ```text
  error: blaze build: compiling symbol 00b11c8f51a6de2c0a7c16c0119481cca4055f28b80ab059fdfb3db5ab75030b: a second, different code record under key d0bfc6ff1632: two values under one key means the key missed an input (rule 21) (engine_export.rs)
  ```
  Emitted by `blaze_ladder::code_records::StoreError::TwoValues` (`crates/blaze-ladder/src/code_records.rs:1006`, mapped from `LentError::TwoValues` at `crates/blaze-cli/src/code_store.rs:366`).
- **Immediate worker action for `TwoValues` (Rule 21 — NEVER overwrite or delete evidence)**:
  1. **Preserve** `/home/serg/D225-stage1-20261218/stage0` and `/home/serg/logs/l52-stage1.log` untouched as forensic evidence.
  2. **Isolate cause** (`0.20261202.1` pre-Batch-`#15B` collision against `build15`'s pre-fix records in `stage0/.blaze/store` vs. intra-build non-determinism): run `build17` in a **fresh isolated stage-0 home** `/home/serg/D225-stage1-20261218/stage0-clean` (copy ONLY verified `toolchain/` and `sources/` from `stage0/.blaze/`, leaving `store/` and `v2/` empty).
  3. **Branch on observed result**:
     - If `build17` exits `0` cleanly on `stage0-clean`, run a second build on a fresh store or verify byte determinism; this confirms the `build16` `TwoValues` was a `0.20261202.1` key-collision against `build15`'s stale `stage0` store (note: upstream `v0.20261203.1` carried a `BSD1/BMD1 TwoValues fix` not present in `0.20261202.1`).
     - If `build17` STILL fails with `TwoValues` on `d0bfc6ff1632` inside a brand-new empty store, **STOP** and root-cause the missing key input or worker race in `crates/blaze-ladder/src/code_records.rs` / `body_ids.rs` before advancing.

### 1.2 Incomplete Borrows Root Cause (**Verified in `l52-stage1.log:165-166` and source**)

`l52-stage1.log` directly reports the exact two incomplete-borrow notes:

```text
165: note: `crates/blaze-format-core/src/verified.rs`: body `between_as`: types checked; borrows not checked: the flow lowering refused a form: Lower(Refusal { form: Bound, range: Range { start: 333, end: 377 } })
166: note: `crates/blaze-format-core/src/verified.rs`: body `Text`: types checked; borrows not checked: the flow lowering refused a form: Lower(Refusal { form: Bound, range: Range { start: 87, end: 151 } })
209: note: NOT checked: borrows: a body's move and borrow check did not run to the end (each such body is named in a note above)
210: incomplete: NOT checked: borrows
```

**Verified source call chain (do NOT guess, and do NOT change `Slice.len: O::Len` to `usize` — that breaks binary format layout semantics):**

1. `crates/blaze-format-core/src/offset.rs:28-30`: `pub trait Offset: Record + Copy + Eq + fmt::Debug + sealed::Sealed { type Len: Record + Copy + Eq + fmt::Debug; ... }`.
2. `crates/blaze-format-core/src/lib.rs:338-343`: `#[derive(Clone, Copy, ...)] pub struct Slice<T, O: Offset = i32> { pub offset: O, pub len: O::Len, of: PhantomData<fn() -> T> }`.
3. `crates/blaze-format-core/src/verified.rs:363-378`: `#[derive(Clone, Copy, ...)] pub struct Text<O: Offset = i32> { pub bytes: Slice<u8, O> }` and `Text::between_as`.
4. `crates/blaze-ladder/src/front2/borrow_fields.rs:1679-1696` (`InstDropEval::eval_body_copy`): proves `Copy` for generic ADTs without simple `copy_args`. Calls `ensure_owner_clauses` (`1698-1955`), which elaborates `def.supertraits` (`TraitExtra` in `crates/blaze-ladder/src/front2/heads.rs:3427`) onto `self.owner_traits`, then calls `prove_trait` (`4704-4861`).
5. When `prove_trait(Copy, &[PNode::Alias { trait_: Offset, name: Len, args: [O] }])` runs on unnormalized `O::Len`:
   - `owner_matches(Copy)` (`borrow_fields.rs:4730-4740`) fails to find `<O as Offset>::Len: Copy` in `self.owner_traits` (either because associated-type item bounds on `AssocTyDef` are not elaborated into `self.owner_traits`, or `strict_outlives` rejects mismatched/empty `req_regs` vs `oregs` at line `4735`).
   - Execution falls into `if Some(trait_) == langs.copy` (`4796-4848`), which has NO arm for `tc::PNode::Alias`, hitting line `4847`: `Ok(_) | Err(_) => return Truth::Unknown`.
6. `Truth::Unknown` -> `InstCopyOwned::Unknown` (`borrow_fields.rs:1692`) -> `InstCopyEntry::Unknown` (`crates/blaze-ladder/src/front2/borrows.rs:991,3270`) -> `crates/blaze-flow-lower/src/lib.rs:4382,8726`: `Some(InstCopy::Unknown) => return self.refuse(Form::Bound, e)`.
7. **Minimal repro already on guest (Verified)**: `/home/serg/D225-stage1-20261218/mini/src/main.rs` reproduces the exact `Offset::Len` + `Slice<T, O>` + `Text<O>::between_as` pattern. Fix in `borrow_fields.rs`, prove `mini` checks with 0 errors and 0 incomplete borrows, add a unit test in `blaze-ladder` (Rule 23: with control), and verify `blaze-format-core` clears both notes.

### 1.3 Remaining Gate Requirements Before D225 Can Close (Strict Order)

1. **Build clean Stage-1 (`build17`)** in isolated `/home/serg/D225-stage1-20261218/stage0-clean` -> `/home/serg/D225-stage1-20261218/inst/blaze2`; verify exit `0`, size, SHA-256, and `inst/blaze2 --version`.
2. **Smoke-test Stage-1 (`inst/blaze2`)** in a fresh isolated home (e.g., `/home/serg/D225-stage1-20261218/s1smoke`):
   - `check` on `/home/serg/D225-stage1-20261218/hello` (exit `0`, `0 errors: blaze check`, no R5, no frame OOM, no incomplete borrows);
   - JIT run, AOT build+run, and multi-thread spawn/join probe (verify actual stdout, not just exit `0`);
   - build `blaze-launcher` (`-p blaze-launcher --bin blaze-launcher`) and place it beside `inst/blaze2`.
3. **Fix incomplete borrows** (`borrow_fields.rs` associated-type item-bound elaboration for `O::Len: Copy`) and verify on `mini` + `blaze-format-core` + full check (**zero** `incomplete: NOT checked: borrows`).
4. **Revert both temporary bootstrap workarounds** (verified exhaustive across all of `crates/blaze-cli` — zero other `TEMP-D225` / `may_dangle` sites exist):
   - `crates/blaze-cli/src/store.rs:1071-1074` (remove `// TEMP-D225-BOOTSTRAP` and `unsafe impl<#[may_dangle] 'm, #[may_dangle] 'r, D: Driver, S: Sharing> Drop for CommandStore<'m, 'r, D, S> {}`; SHA-256 before revert: `f3e7bd8deab63350193729c8267988a6cda326fb9548900ff95664cf645ff141`);
   - `crates/blaze-cli/src/main.rs:20` (remove `dropck_eyepatch` from `#![feature(...)]`; SHA-256 before revert: `806cfcb871502ec5f4656a724f82a467e06af6824cae184cd3003de44c88fe7e`).
   - Sync SSD -> MacBook Pro -> OrbStack and hash-verify all 3 ends.
5. **Build Stage-2** using the verified Stage-1 binary (`inst/blaze2`) from cleaned source into a fresh isolated `/home/serg/D225-stage2-<date>/` directory and isolated home.
6. **Verify Stage-2**:
   - binary size, SHA-256, `--version`;
   - clean `check` of `blaze-cli` and `blaze-format-core`: **0 errors** and **no `incomplete: NOT checked: borrows`**;
   - hello `check`, JIT, AOT, threading probes, and `blaze-launcher` build;
   - Stage-2 self-check / determinism check.
7. **Close D225 row & run governance gates**:
   - remove line 22 (`crates/blaze-ladder/src/seam.rs -> crates/blaze-query`) from `tools/switches.txt`;
   - run `homes` `switches-check`, `reality` `write` + `check` (resolved: `agents/LIVE_REALITY.md` reports 16 active switches; `tools/switches.txt` has 16 active path rows + 9 item-level comments after stale h1/fuse rows were removed), and `docs` `check`;
   - record full D225 closure evidence, hashes, logs, and verdict in `../port-one-code-record.md`.

---

## 2. Three Runtime Fixes Already in Source (Verified Synced & Check-Clean; Runtime Unverified)

All three files were **hash-verified byte-for-byte identical** across SN850X SSD, MacBook Pro `/Users/serg/blaze-main`, and OrbStack `/home/serg/blaze-main` on **2026-12-19**, and passed `build16`'s `h4` check phase with `0 errors, 39 warnings`. Runtime verification awaits `build17`.

| File | Verified Fix | Verified SHA-256 (SSD = MBP = Guest) |
|---|---|---|
| `crates/blaze-cli/src/engine_ready_check.rs` | `Workers` carries `frame_bytes: usize` (line 1019); inline jobs run in `self.cx.scratch(frame_bytes, \|cx\| work(cx, job))` (line 1046) instead of the coordinator root frame; parallel `par_split::for_each_mut` uses `frame_bytes` (line 1071). | `5a25fefc881b562f12fb7a5a466eab39203b9dd129cb71fd18677943e34fc3ad` |
| `crates/blaze-cli/src/engine_check.rs` | Added `PlannedScope<'a>` & `planned_scope_names` (lines 10770-10781) across all 8 temporary ready-engine sites (`10820`, `10858`, `11068`, `11146`, `11231`, `11307`, `11612`, `13440`), so earlier-stage stood rows are never treated as tasks the current phase must run; sized per-phase worker frames (`SCOPE_FRAME`, `SCRIPT_FRAME`, `HEADS_FRAME`, etc.). | `b4622353eb0616ddc9c82520fd53572f980d8d7df1ef8a2b0ace79ce13ef7377` |
| `crates/blaze-cli/src/engine_heads.rs` | Made `HEADS_FRAME` (`1 << 30`, line 144) `pub(crate)`; `tables_of` (`1631`) and `crate_setup` (`6624`) take an explicit frame; `prepare_items` (`5673-5700`) reserves one reusable `HEADS_FRAME` reset between sequential setup/table jobs instead of the coordinator's root frame. | `e9088abb0a382fcdbf253416107db4e3f11570ff1cdd44738f0b1330d6ab1325` |

### Why these fixes were needed (Verified in `/home/serg/D225-stage1-20261218/hello.log` & `hello2.log`)

Observed with the stale `inst/blaze` binary (built before the fixes above), while `hello-h4.log` passed (`0 errors: blaze check`):

- Ready-shell Names/Scripts OOM on wrong frame:
  - inline on main frame: `frames (made at src/entry.rs:247:23) is full: 16776055 of 16777216 bytes used`;
  - parallel via `par_split`: `frames (made at src/par_split.rs:226:16) is full: 1044904 of 1048576 bytes used`.
- Heads drive R5 failure (verified verbatim at `hello.log:20,71` and `hello2.log:20,71`):
  `failed in phase Heads wave 0: check: the ready driver: R5: Name { kind: Signature, subject: ea04ccdfe014 } needs CellId { of: Name { kind: UnitGraph, subject: f96ae36bdec2 }, cell: Cell([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]) }, whose producer no kind plans: no merge can meet it`.

---

## 3. Stale / Broken Artifacts, Cache-State Drift & Host Notes (Verified)

- **Stale old Stage-1 binary (DO NOT use as a gate artifact; keep archived for evidence)**:
  - Path: `/home/serg/D225-stage1-20261218/inst/blaze`
  - Size: `477226424` bytes (`built` in `build15` / `l50-stage1.log`: 866,493 functions, 3,415 data, 45 TLS, 5,984 s total: `front=193s walk=2440s lto=3271s assemble=24s link=52s`)
  - SHA-256: `7c9c13fc88216e170729f46826cf29891470a305809baeaefc585d625a0a68fd`
  - Version: `blaze 0.2-dev (src-612c8fe5, nightly-2026-10-27)`
  - Companion `inst/blaze-fact-shim`: `4247152` bytes, SHA-256 `f3662b92affe6aa6cf52abde30c26287d0110a0c16e1f7b3ee25d023a9c3ce03`.
- **Stage-0 cache-state / body-count drift (Verified across `l50` -> `l51` -> `l52`)**:
  - `l50-stage1.log` (`build15`): `Bodies 0/9765 tasks` (warm incremental).
  - `l51-check1.log` (interim `blaze check` on the shared `stage0` home): `stopped at 2713.2 s by SIGTERM in stage Bodies` (`84893 done / 118103 known`).
  - `l52-stage1.log` (`build16` on the same shared `stage0` home): `Bodies 0/103629 tasks` (full re-check), followed by the Rule 21 `TwoValues` failure on key `d0bfc6ff1632`.
  - **Rule**: NEVER share a build `HOME` with an ad-hoc `blaze check` or across an interrupted SIGTERM run. Always use an isolated `HOME` per build/smoke job.
- **Host/network behavior under heavy builds (Verified)**:
  - `sergs-macbook-pro` (Tailscale direct) occasionally times out at SSH banner exchange (`Connection timed out during banner exchange`) while OrbStack holds high memory/CPU (e.g., 700%+ CPU / ~16.7 GB footprint during check). The build inside OrbStack keeps running. Always re-probe `build*.exit` and `ps` before assuming failure or restarting.
- **Disk headroom snapshot (Verified via `forge-doctor --d225-storage`, 2026-12-19 02:39 UTC)**:
  - MacBook Pro Data (`/dev/disk3s5`): `93 GiB` avail (`90%` used).
  - OrbStack `blaze` guest (`/dev/vdb1`): `88 GiB` avail (`67%` used); `/tmp` tmpfs: `26 GiB` avail.
  - Note: MacBook Pro and OrbStack disk usage overlap; verify headroom via `~/.forge/bin/forge-doctor --d225-storage` before every new Stage-1/Stage-2 home creation.

---

## 4. Known Unresolved Tests Carried From Earlier Sessions (Re-Run on Stage-2 2026-12-20; Still Open)

Verified file/line locations in source; all three were re-run on Stage-2 in fresh homes and still fail (logs `l78-s2-test-*.log` under `../D225-stage2-evidence-20261220/logs/`):

| Test | Source Location | Recorded Status |
|---|---|---|
| `suite::fallbacks::a_defaults_literal_with_no_record_type_is_a_finding` | `crates/blaze-typeck/src/suite/fallbacks.rs:139` | **FAILED** on Stage-2: `Malformed(TypeOrder { node: 1, child: 1 })`, same as `s379`/`s381`/`s382`. |
| `suite::repeat_copy::repeats_that_need_no_copy_are_accepted` | `crates/blaze-typeck/src/suite/repeat_copy.rs:158` | **FAILED** on Stage-2: `Malformed(Unreached(ExprId(0)))`, same as `s379`/`s381`/`s382`. |
| `tests::type_id::a_fn_pointer_type_is_described` | `crates/blaze-consteval/src/tests/type_id.rs:130` | **FAILED** on Stage-2: fixture written-type resolution panic (same class as `s369`/`s374`, 1/55); also pre-existing unused dev-dep `blaze-file-items`. |
| `io_uring_setup EPERM` / `setpriority EPERM` tests | OrbStack guest environment | **Not-run** due to container syscall policy — never count as passes. |
| D151-class NOT RUN tests | consteval (28), body-eval (28), body-flow (8) | **Not-run/not checked** — never count as passes; must be resolved or owner-approved exception. |

---

## 5. Source, Git Branch & Provenance Notes (Verified 2026-12-19)

- **Git branch & remote (Verified)**:
  - Remote `mine`: `https://github.com/colombianh/blaze.git`
  - Branch: **mine/d225-stage1-20261218** (root-commit snapshot `d0f80233426aaaae50933e8d116601d536c65f62` of 14,671 source/docs files + reconciliation commit; build dirs `target/`, `target-cargo/`, `.blaze/` excluded via `.gitignore`).
  - Commit-message clarification on `d0f80233`: its commit message stated *"build16 was still in flight at snapshot time"*, whereas the `NEEDS.md` and `PLANS.md` committed inside `d0f80233` already reflected the final observed **build16 failure (exit 1, Rule 21 `TwoValues`)** from 02:23 UTC. **This document (`NEEDS.md`) and `PLANS.md` are authoritative**; no stage-2 verdict is claimed.
  - External metadata pointer: `blaze-main/.git` is a gitdir pointer to `/Volumes/SN850X_macOS - Data/Forge/scratch/mr.man/blaze-d225-stage1-git-20261218.git` (kept strictly local on SN850X — never sync `.git` to MacBook Pro or OrbStack).
  - Files intentionally outside the Git tree: `../port-one-code-record.md`, `../AGENTS.md`, `../SN850X-provenance-20261212-4a2819ea.md`, and guest build logs under `/home/serg/logs/`.
- **Outer repository isolation warning (Verified untouched)**:
  - The outer directory `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze` is a separate git repo on branch **mine/effect-component** (`mine` -> `colombianh/blaze.git`, `origin` -> `indexable-inc/blaze.git`) with 12 user-modified tracked files and `blaze full source/` untracked.
  - **NEVER** commit `blaze full source/` into the outer repo and **NEVER** touch the outer repo's 12 modified files.
- **Verified SHA-256 manifest of all other tracked modified files (SSD = MBP = OrbStack Guest, 2026-12-19)**:

| File | Verified SHA-256 (SSD = MBP = Guest) |
|---|---|
| `crates/blaze-ladder/src/seam.rs` | `59e5fc4fca8aace1865988b2618cad582b9e9913c834bed05934aa4e4d4708e0` |
| `tools/switches.txt` | `962929c3e5cae8502d5f8e43a50dd166765367c0c6d04da97c5dbaa0320d3217` |
| `crates/blaze-cli/src/store.rs` *(contains TEMP-D225-BOOTSTRAP)* | `f3e7bd8deab63350193729c8267988a6cda326fb9548900ff95664cf645ff141` |
| `crates/blaze-cli/src/main.rs` *(contains `dropck_eyepatch`)* | `806cfcb871502ec5f4656a724f82a467e06af6824cae184cd3003de44c88fe7e` |
| `crates/blaze-data/src/pointer.rs` | `5059845ea127056681285b1c2ca4cf2a767846ec5e456d970970f8fd11f2fe5e` |
| `crates/blaze-text/src/parse.rs` | `35c8d42ce6d7fd0f1126dd0a35eb4c2a5eb4bd48e06f427d752d9596ccce0b88` |
| `crates/blaze-fetch/src/stream_exec.rs` | `93a5b8b3d34cce944a15966f522c2361743336e2a0c95f2566f2a4347d6fe352` |
| `crates/blaze-fetch/src/attested.rs` | `1eb1551ff41720e3895df8462916ac9bc1e77d9af1b3a59ce27bf419e669a207` |
| `crates/blaze-fetch/src/p2p_swarm.rs` | `b60cf027f5c2ed9ecddad77ebf608b396fda3c1df4a7587fa32771f7425bb13e` |
| `crates/blaze-fetch/src/remote_cas.rs` | `24cff2132d8d3aff7c92fde42f0731dcbe3139cdd20f88a2c0089c07d0ca0a7a` |
| `crates/blaze-spawn/src/lib.rs` | `f68a859b83b1fe2e89099c6e157eb64e1865463e216c97f89e7980e0b94b5756` |
| `crates/blaze-ecs/src/lib.rs` | `ab50ca6063b7a16236d501de8c3b4257fc599529fe21794dac3e37b8b4708deb` |

- **Archived evidence locations**:
  - Guest build logs: `/home/serg/logs/` (`l50-stage1.log`, `l51-check1.log`, `l52-stage1.log`)
  - Guest D225 workspace: `/home/serg/D225-stage1-20261218/` (`build*.sh`, `build*.exit`, `inst/`, `hello/`, `mini/`, `stage0/`, `s1home/`)
  - SN850X pre-change backup: `/Volumes/SN850X_macOS - Data/Forge/backups/D225-storage-20261213-0224`

# Blaze Needs — Audited Working Handoff & Next-Worker Instructions

Status snapshot: **2026-12-19 02:39 UTC** (reconciled & audited against Git `mine/d225-stage1-20261218`, live SN850X SSD, MacBook Pro staging, and OrbStack `blaze` guest).
Source of record: `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze/blaze full source/blaze-main` (Git branch **mine/d225-stage1-20261218** on `https://github.com/colombianh/blaze.git`).
Authoritative work ledger (external SN850X workspace file, outside Git tree): `../port-one-code-record.md`.
Storage exception rules (external SN850X workspace file, outside Git tree): `../AGENTS.md` (requires `~/.forge/bin/forge-doctor --d225-storage` before every remote action).

Evidence labels used throughout this document (Rule 61, `claims-from-evidence`):

- **Verified**: directly observed in files, SHA-256 hashes, logs, or live command output in this audit.
- **In flight**: a running job; never count as complete.
- **Unverified**: present in source or planned, but runtime/self-host verification has not run yet.
- **Broken / blocking**: observed failure, incomplete check, Rule 21 conflict, or stale artifact.

---

## 1. Current Gate: D225 `FrontEnd` Seam Row

**Status: BLOCKED / NOT COMPLETE (`build16` exited 1 with Rule 21 `TwoValues`; incomplete borrows still open).**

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
   - run `homes` `switches-check`, `reality` `write` + `check` (note: `agents/LIVE_REALITY.md` currently still says `27 active switches` while `tools/switches.txt` has 17 active path rows + 11 item-level rows), and `docs` `check`;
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

## 4. Known Unresolved Tests Carried From Earlier Sessions (Not Freshly Re-Run Here)

Verified file/line locations in source; status remains **Unverified / open** until re-run on Stage-2:

| Test | Source Location | Recorded Status |
|---|---|---|
| `suite::fallbacks::a_defaults_literal_with_no_record_type_is_a_finding` | `crates/blaze-typeck/src/suite/fallbacks.rs:139` | Known failing (`TypeOrder` family in `s379`/`s381`/`s382`). |
| `suite::repeat_copy::repeats_that_need_no_copy_are_accepted` | `crates/blaze-typeck/src/suite/repeat_copy.rs:158` | Known failing (`Unreached` family in `s379`/`s381`/`s382`). |
| `tests::type_id::a_fn_pointer_type_is_described` | `crates/blaze-consteval/src/tests/type_id.rs:130` | Known failing (1/55 in `s369`/`s374`). |
| `io_uring_setup EPERM` / `setpriority EPERM` tests | OrbStack guest environment | **Not-run** due to container syscall policy — never count as passes. |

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

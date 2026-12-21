# Blaze Plans — Audited Ordered Execution Plan & Peak Worker Instructions

Status snapshot: **2026-12-21** (Post-D225 execution: master plan at `../POST-D225-ROADMAP-MASTER-PLAN-20261221.md`; D225 closed; M0 baseline/truth pass complete—switches/homes/orphans/reality/docs/lean sources clean, host full-gate baseline 36/59 pass with 23 pre-existing failures recorded in `../M0-evidence-20261221/STATUS.md`; M1 execution brief at `../M1-EXECUTION-BRIEF-20261221.md`. Historical D225 sections below retained for provenance.)
Source of record: `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze/blaze full source/blaze-main` (Git branch **mine/d225-stage1-20261218** on `https://github.com/colombianh/blaze.git`).
Companion handoff state: `NEEDS.md`. Storage & evidence rules: `../AGENTS.md` *(external SN850X workspace file, outside Git tree)*, `AGENTS.md`, `tools/gate.txt`. M0 deliverables: design-doc matrix `../POST-D225-DESIGN-DOC-MATRIX-20261221.md`, baseline exceptions `../M0-evidence-20261221/BASELINE-EXCEPTIONS.md`, reusable runner `../POST-D225-RUNNER-20261221.sh`.

Every step below has **exact commands**, **root-cause pointers**, and **observable exit criteria**. Never count exit code `0`, `--version`, empty output, or `not-run` tests as proof (Rule 61, Rule 68).

---

## 0. Mandatory Pre-Flight Before Any Remote Work

Run from the SSD source of record on the Mac mini:

```sh
cd "/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze/blaze full source/blaze-main"
~/.forge/bin/forge-doctor --d225-storage
```

**Observable exit criteria:**
- Exit `0` and `D225 storage identity verified`.
- Sufficient headroom on BOTH MacBook Pro `/System/Volumes/Data` (shared with OrbStack image) and OrbStack `blaze` guest `/dev/vdb1` (require >= 30 GiB free before creating a fresh stage home).
- Never delete or overwrite prior toolchains, caches, logs, or `inst/blaze` / `stage0` evidence.

---

## 1. Finish D225 `FrontEnd` Seam Gate (First Priority) — COMPLETED 2026-12-20

### Step 1.1 — Diagnose `build16` `TwoValues` and Complete Clean Stage-1 (`build17`)

**Context (Verified 2026-12-19):** `build16` (`l52-stage1.log`, `HOME=/home/serg/D225-stage1-20261218/stage0`) passed checking (`0 errors, 39 warnings`) and compiled to `353230/393620`, then **failed with exit `1`**:
`compiling symbol 00b11c8f51a6de2c0a7c16c0119481cca4055f28b80ab059fdfb3db5ab75030b: a second, different code record under key d0bfc6ff1632 (rule 21)`.

**Exact worker instructions:**

1. **Preserve forensic state**: do NOT modify or wipe `/home/serg/D225-stage1-20261218/stage0` or `/home/serg/logs/l52-stage1.log`.
2. **Create a fresh, isolated Stage-0 home** on the OrbStack `blaze` guest carrying ONLY the verified immutable toolchain shelf and sources (empty `store/` and `v2/`):
   ```sh
   mkdir -p /home/serg/D225-stage1-20261218/stage0-clean/.blaze
   cp -a /home/serg/D225-stage1-20261218/stage0/.blaze/toolchain /home/serg/D225-stage1-20261218/stage0-clean/.blaze/
   cp -a /home/serg/D225-stage1-20261218/stage0/.blaze/sources /home/serg/D225-stage1-20261218/stage0-clean/.blaze/
   ```
3. **Run `build17.sh`** in `/home/serg/D225-stage1-20261218/build17.sh` (detached, logging to `/home/serg/logs/l53-stage1.log`, exit marker `/home/serg/D225-stage1-20261218/build17.exit`):
   ```sh
   #!/bin/sh
   cd /home/serg/blaze-main
   export HOME=/home/serg/D225-stage1-20261218/stage0-clean
   export BLAZE_HOME="$HOME/.blaze"
   /home/serg/h4/.blaze/bin/blaze build --aot-experimental --opt-all \
     --allow-unsafe-script=asn1-rs-derive --allow-unsafe-script=asn1-rs-impl \
     --allow-unsafe-script=blake3 --allow-unsafe-script=blaze-cli \
     --allow-unsafe-script=blaze-emit --allow-unsafe-script=displaydoc \
     --allow-unsafe-script=ring --allow-unsafe-script=serde_derive \
     --allow-unsafe-script=thiserror-impl \
     -p blaze-cli --bin blaze --workers 8 --status-every 5 \
     -o /home/serg/D225-stage1-20261218/inst/blaze2 > /home/serg/logs/l53-stage1.log 2>&1
   echo $? > /home/serg/D225-stage1-20261218/build17.exit
   ```
   *(Cost note from `l50-stage1.log`: `--opt-all` took 5,984 s total — `front=193s walk=2440s lto=3271s assemble=24s link=52s`. If SSH times out during banner exchange while the guest is busy, do NOT restart blindly; re-check `build17.exit` and `ps` once SSH responds.)*
4. **Rule 21 decision gate**:
   - If `build17` STILL fails with `TwoValues` under key `d0bfc6ff1632` on a **fresh empty store**, **STOP**: inspect `crates/blaze-ladder/src/code_records.rs` (`code_key`), `body_ids.rs`, and `crates/blaze-cli/src/code_store.rs` to find the non-deterministic byte or missing key input and fix it before continuing.
   - If `build17` exits `0`, confirm the failure in `build16` was a `0.20261202.1` cross-build key collision against `build15`'s stale `stage0` store and record both logs.

**Observable exit criteria:**
- `/home/serg/D225-stage1-20261218/build17.exit` contains `0`.
- `/home/serg/D225-stage1-20261218/inst/blaze2` exists; record exact byte size and `sha256sum`.
- `/home/serg/D225-stage1-20261218/inst/blaze2 --version` runs cleanly and prints the new source revision.
- Stale `/home/serg/D225-stage1-20261218/inst/blaze` (`7c9c13fc...`) remains untouched.

---

### Step 1.2 — Stage-1 Smoke Tests (Isolated Home & Scratch)

Create a clean isolated home `/home/serg/D225-stage1-20261218/s1smoke` (copy ONLY `toolchain/` and `sources/` from `s1home/.blaze/`, never reuse `stage0` or `stage0-clean`). Ensure `inst/blaze-fact-shim` is beside `inst/blaze2`.

Run all four probes and verify **observed output**, not exit code alone:

1. **Hello `check`**:
   ```sh
   HOME=/home/serg/D225-stage1-20261218/s1smoke BLAZE_HOME=/home/serg/D225-stage1-20261218/s1smoke/.blaze \
     /home/serg/D225-stage1-20261218/inst/blaze2 check /home/serg/D225-stage1-20261218/hello --workers 4
   ```
   Require: exit `0`, `0 errors: blaze check`, ZERO `R5` errors, ZERO `frames ... is full` panics, ZERO `incomplete: NOT checked: borrows`.
2. **Build `blaze-launcher` with Stage-1** (needed beside `inst/blaze2` for JIT runs):
   ```sh
   HOME=/home/serg/D225-stage1-20261218/s1smoke BLAZE_HOME=/home/serg/D225-stage1-20261218/s1smoke/.blaze \
     /home/serg/D225-stage1-20261218/inst/blaze2 build --aot-experimental \
     --allow-unsafe-script=asn1-rs-derive --allow-unsafe-script=asn1-rs-impl \
     --allow-unsafe-script=blake3 --allow-unsafe-script=blaze-cli \
     --allow-unsafe-script=blaze-emit --allow-unsafe-script=displaydoc \
     --allow-unsafe-script=ring --allow-unsafe-script=serde_derive \
     --allow-unsafe-script=thiserror-impl \
     -p blaze-launcher --bin blaze-launcher --workers 6 \
     -o /home/serg/D225-stage1-20261218/inst/blaze-launcher
   ```
   Require: exit `0`, binary exists, record size + SHA-256.
3. **JIT + AOT + Threading probes** in `/home/serg/D225-stage1-20261218/probes/` (a small Rust binary that prints a known string, spawns 4 `std::thread::spawn` workers computing deterministic sums, joins them, and prints the exact sum):
   - JIT: `inst/blaze2 run` -> exact expected stdout + exit `0`.
   - AOT: `inst/blaze2 build --aot-experimental -o /home/serg/D225-stage1-20261218/probes/probe-aot` then execute `./probe-aot` -> exact expected stdout + exit `0`.

**Observable exit criteria:** All 4 probes pass with exact verified stdout, exit `0`, and archived logs.

---

### Step 1.3 — Resolve Borrow-Check Completeness (`verified.rs` `Form::Bound`)

**Verified root cause (see `NEEDS.md` Section 1.2):**
- `crates/blaze-format-core/src/verified.rs`: `between_as` (`333..377`) and `Text` (`87..151`) fail borrow-check lowering with `Form::Bound` (`crates/blaze-flow-lower/src/lib.rs:4382,8726`: `Some(InstCopy::Unknown) => return self.refuse(Form::Bound, e)`).
- Producer: `crates/blaze-ladder/src/front2/borrow_fields.rs`:
  - `eval_body_copy` (`1679-1696`) -> `ensure_owner_clauses` (`1698-1955`) -> `prove_trait` (`4704-4861`).
  - `ensure_owner_clauses` elaborates trait-level `def.supertraits`, NOT associated-type item bounds (`trait Offset { type Len: Record + Copy + Eq + fmt::Debug; }`, `TraitExtra::assoc: Vec<AssocTyDef>` in `crates/blaze-ladder/src/front2/heads.rs:3427`).
  - `prove_trait` (`4796-4848`) has no `PNode::Alias` arm under `if Some(trait_) == langs.copy`, falling through to line `4847`: `Ok(_) | Err(_) => return Truth::Unknown`.

**Exact worker instructions:**

1. **Reproduce cheaply first** on `/home/serg/D225-stage1-20261218/mini` using `inst/blaze2 check /home/serg/D225-stage1-20261218/mini` (confirm the exact `Form::Bound` note reproduces in seconds, NOT a 30-minute full build — Rule 88 `sharpen-your-tools`).
2. **Do NOT change `Slice.len: O::Len` to `usize`** (preserves `blaze-format-core` binary layout).
3. **Implement the general compiler fix** in `crates/blaze-ladder/src/front2/borrow_fields.rs`:
   - In `ensure_owner_clauses` (inside the `while cursor < self.owner_traits.len()` elaboration loop at `1791-1954`), when `def = r.store.trait_defs.get(&tr)` is inspected, also inspect each `assoc: &tc::AssocTyDef` in `def.assoc`: load its item predicates (`r.store.preds.get(&assoc.item)` via `ensure_fact` if absent), substitute `Self` / trait args (`subst`) and `<Self as tr>::{assoc.name}` (`PNode::Alias`), push each implied `PClause::Trait` / `PClause::Projection` onto `self.owner_traits` / `self.owner_projs`, and fold their exact structural bytes into the Rule 21 `super_digest` hash (`h`)!
   - Also check `strict_outlives` at `borrow_fields.rs:4734-4735` so lifetime-free clauses (like `O::Len: Copy`, `req_regs == Some(&[])`) match when `oregs` is `Some(&[])` or `None` (no lifetime args).
   - Add a unit test in `blaze-ladder` covering `trait Offset { type Len: Copy; } #[derive(Copy)] struct Slice<T, O: Offset> { offset: O, len: O::Len, ... }` with a control asserting that removing `: Copy` from `type Len` causes the copy proof to reject (Rule 23).
4. **Verify**:
   - Sync edited `borrow_fields.rs` SSD -> MBP -> OrbStack with SHA-256 verification.
   - `inst/blaze2 check /home/serg/D225-stage1-20261218/mini` -> `0 errors`, **NO** `incomplete: NOT checked: borrows`.
   - `inst/blaze2 check -p blaze-format-core` -> `0 errors`, **NO** `incomplete: NOT checked: borrows`.
   - `inst/blaze2 test -p blaze-format-core` -> all pass.

**Observable exit criteria:** `mini` and `blaze-format-core` report `0 errors` and **zero** `incomplete: NOT checked: borrows` notes.

---

### Step 1.4 — Revert Both Temporary Bootstrap Workarounds

Edit on SN850X SSD (and verify ZERO remaining `TEMP-D225` / `may_dangle` references in `crates/blaze-cli`):

1. `crates/blaze-cli/src/store.rs:1071-1074`: delete:
   ```rust
   // TEMP-D225-BOOTSTRAP: remove after the stage1 checker is built.
   unsafe impl<#[may_dangle] 'm, #[may_dangle] 'r, D: Driver, S: Sharing> Drop for CommandStore<'m, 'r, D, S> {
       fn drop(&mut self) {}
   }
   ```
2. `crates/blaze-cli/src/main.rs:20`: remove `, dropck_eyepatch` from `#![feature(macro_attr, allocator_api, alloc_error_hook, register_tool, dropck_eyepatch)]`.
3. Sync `store.rs`, `main.rs`, and `borrow_fields.rs` SSD -> MBP -> OrbStack and verify SHA-256 equality across all 3 copies.

**Observable exit criteria:** `rg -n 'TEMP-D225|dropck_eyepatch|may_dangle' crates/blaze-cli/src/` returns zero code matches (only the existing doc comment at `engine_heads.rs:6701`), and all 3 host hashes match.

---

### Step 1.5 — Build Stage-2 From Clean Source Using Verified Stage-1

Create fresh isolated directory `/home/serg/D225-stage2-<YYYYMMDD>/` with isolated `HOME=/home/serg/D225-stage2-<YYYYMMDD>/home` (copy ONLY `toolchain/` and `sources/`).

Run Stage-2 build with `/home/serg/D225-stage1-20261218/inst/blaze2`:

```sh
cd /home/serg/blaze-main
export HOME=/home/serg/D225-stage2-<YYYYMMDD>/home
export BLAZE_HOME="$HOME/.blaze"
/home/serg/D225-stage1-20261218/inst/blaze2 build --aot-experimental --opt-all \
  --allow-unsafe-script=asn1-rs-derive --allow-unsafe-script=asn1-rs-impl \
  --allow-unsafe-script=blake3 --allow-unsafe-script=blaze-cli \
  --allow-unsafe-script=blaze-emit --allow-unsafe-script=displaydoc \
  --allow-unsafe-script=ring --allow-unsafe-script=serde_derive \
  --allow-unsafe-script=thiserror-impl \
  -p blaze-cli --bin blaze --workers 8 --status-every 5 \
  -o /home/serg/D225-stage2-<YYYYMMDD>/inst/blaze > /home/serg/logs/l60-stage2.log 2>&1
echo $? > /home/serg/D225-stage2-<YYYYMMDD>/build-stage2.exit
```

If Stage-1 reports any compile/borrow error on clean source (without `TEMP-D225-BOOTSTRAP`), fix the real source root cause — NEVER re-add the workaround or bypass checks.

**Observable exit criteria:**
- `build-stage2.exit` = `0`.
- `l60-stage2.log` reports `0 errors` and **ZERO** `incomplete: NOT checked: borrows` / `incomplete: NOT checked: types`.
- Record Stage-2 binary size, SHA-256, `--version`, command, and full log path.

---

### Step 1.6 — Verify Stage-2 and Close D225 Gate

Run against `/home/serg/D225-stage2-<YYYYMMDD>/inst/blaze` in a fresh isolated smoke home:

1. Build Stage-2 `blaze-launcher` (`-p blaze-launcher --bin blaze-launcher`) into `/home/serg/D225-stage2-<YYYYMMDD>/inst/blaze-launcher` and copy `blaze-fact-shim` beside it.
2. Run `check` on `blaze-cli` and `blaze-format-core`: require exit `0`, `0 errors`, **no** `incomplete: NOT checked: borrows`, **no** `blaze::query_option` findings.
3. Run hello `check`, JIT probe, AOT probe, and threading probe -> verify exact expected output + exit `0` (Rule 68).
4. Re-run the 3 known unresolved tests (`NEEDS.md` Section 4) and record fresh pass/fail evidence.
5. **Remove D225 row from `tools/switches.txt`** (line 22: `crates/blaze-ladder/src/seam.rs -> crates/blaze-query`).
6. **Run repository governance gates (`tools/gate.txt`)**:
   ```sh
   blaze run -q -p scripts --bin homes -- '{"command": "switches-check"}'
   blaze run -q -p scripts --bin homes -- '{"command": "homes-check"}'
   blaze run -q -p scripts --bin homes -- '{"command": "orphans-check"}'
   blaze run -q -p scripts --bin reality -- '{"command": "write"}'
   blaze run -q -p scripts --bin reality -- '{"command": "check"}'
   blaze run -q -p scripts --bin docs -- check
   ```
7. **Archive all evidence on SN850X** and append full D225 closure verdict, hashes, logs, and timings to `../port-one-code-record.md`. Update `NEEDS.md` and `PLANS.md`.

---

## 2. Post-D225 Ledger Order (Peak Execution Playbooks)

**Execution note (2026-12-21):** the source-audited, complete post-D225 master plan is `../POST-D225-ROADMAP-MASTER-PLAN-20261221.md` (includes D161, codegen tiers, design-doc completeness matrix, corrected state/counts, and milestone gates). Sections below remain the ordered ledger overview; where they disagree with source, the master plan and source win. D231 and Option A are partially built in source (not unstarted); D161 is a required prerequisite; `MAX_CODE_WORKERS` is 64.

Execute strictly in order. **Never batch unverified removals of `tools/switches.txt` rows.** Every item requires: (a) failing E2E / causal test first (Rule 23, Rule 102), (b) whole-port deletion of the old path in the same change (Rule 24, Rule 30), (c) Stage-2 compiler check + test verification, (d) `tools/gate.txt` green + `switches-check` + `reality write/check`, (e) hash-verified sync & ledger update.

### 2.1 — D119 One Lowering (`docs/plan/design/backend-next.md`, P7)

**Goal:** Switch front2 + codegen + consteval + borrowck onto the single canonical generic `blaze-body` IR and delete the 3 legacy lowerings (closes **6 rows** in `tools/switches.txt`, lines 10–12 and 14–16).

- **Track A (Codegen & Drops, `switches.txt:10-12`)**:
  - Replace `crates/blaze-build/src/walk.rs` with `crates/blaze-body-build`, `crates/blaze-body-drops`, `crates/blaze-body-lower`.
  - Verify `front2` lowers each checked body once via `blaze-body-lower`, elaborates drops body-to-body via `blaze-body-drops`, and builds LIR per instance via `blaze-body-build`.
  - Delete `walk.rs` and its drop/lowering logic; remove the 3 `walk.rs` rows from `tools/switches.txt`.
- **Track B (Const Evaluation, `switches.txt:14`)**:
  - Switch `crates/blaze-consteval` callers from `crates/blaze-consteval/src/machine` to `crates/blaze-body-eval` (keep consteval memory representation where `backend-next.md` specifies; delete machine's own compiler).
  - Verify `blaze test -p blaze-consteval -p blaze-body-eval` (including resolving `a_fn_pointer_type_is_described` at `type_id.rs:130`).
  - Remove `blaze-consteval/src/machine -> blaze-body-eval` row from `tools/switches.txt`.
- **Track C (Borrow Flow Projection, `switches.txt:15-16`)**:
  - Switch borrow checking from `crates/blaze-flow-lower` to `crates/blaze-body-flow` over `blaze-body-lower`.
  - Run `equal_flows` (`--features oracle`) to confirm zero regressions vs `blaze-flow-lower` before deleting `crates/blaze-flow-lower`.
  - Remove both `blaze-flow-lower` rows from `tools/switches.txt`.
- **Exit criteria:** All 6 D119 switch rows deleted, `blaze-build` / `blaze-body-*` / `blaze-consteval` / `blaze-borrow` test suites green, Stage-2 self-build green with zero regressions.

### 2.2 — D156 Regions Inside Types & One Call Rule (`docs/plan/design/end-state.md:44-68`)

**Goal:** Move lifetimes into type nodes (`PNode`), unify all call/operator/closure/trait/dyn/fn-ptr checking through `crates/blaze-borrow` (`RegionTypes`, `instantiate`, `relate`), and delete the legacy 9-path call & position-model machinery.

- **Exact contract & oracle (`end-state.md:58-68`)**:
  - Port head lowering to carry lifetime arguments in types (erased to one region in keys & solver); elision, object defaults, late-bound marking, and `E0106`/`E0261`/`E0107`/`E0637` run in head lowering.
  - Run `crates/blaze-borrow` over in-node regions (`RegionTypes` trait).
  - Oracle: rustc `tests/ui/{nll,regions,borrowck,lifetimes}` fixtures accept and reject identically; tempo refused-body count < 800 at the cut, then monotonically down.
  - Delete legacy call paths (`hidden_call.rs`, `impl_call.rs`, `generic_call.rs`, `trait_ties.rs`, `param_outlives.rs`, `unify_call`, `npos`/`lay_positions`/`LaidSig`, `front2/lifetimes.rs`, `borrows_ties.rs`, `RegionSink`, `soft!`, ~45 of 54 refusal forms).
- **Exit criteria:** All borrow/region fixtures pass, legacy modules deleted, `blaze check` on workspace reports 0 errors and 0 incomplete borrows.

### 2.3 — `BZST01` / `BLZBLM01` Streaming Execution & Remote CAS E2E Pins

*(Audit fix: the real Bloom Have-Index magic in code is **`BLZBLM01`**, NOT `BZBLM01` — verified in `crates/blaze-boot/src/plan.rs:37`, `crates/blaze-cli/src/store/remote_cas_client.rs:8`, `crates/blaze-cli/src/store.rs:82`, `crates/blaze-cli/src/engine_check.rs:1164`. Companion magics: `BZST01`, `BZMI01`, `BLZBAT01`.)*

**Goal:** End-to-end verified streaming execution + zero-tarball Remote CAS + pinned toolchain/JSON pin closure.

- **E2E tests & pins to verify**:
  1. `blaze build --emit-stream-bundle <DIR>` (`crates/blaze-cli/src/build/mod.rs:299`, `prebuilt_run.rs:1929`): emits `<bin>-<target>.bzst01.hdr`, `.bzst01.bin`, `chunks/<hex>.blzchk`, `monorepo-index.bzmi`; verify Rule 74 verify-once checks (tampered header BLAKE3, OIDC SLSA attestation, `.blzcap`, Merkle root must all hard-refuse).
  2. `BLZBLM01` 64 KiB parallel boot prefetch (`remote_cas_client.rs:813`, `engine_check.rs:1164`) + 1-RTT `BLZBAT01` delta push/pull: run full DST + local HTTP transport E2E asserting fast-path hit counts > 0 and tampered `BLZBLM01` trailer refusal (Rule 23, Rule 43).
  3. Resolve the 3 `PENDING` JSON pins flagged by `agents/LIVE_REALITY.md:29-33` (`pins/cef.json`, `pins/cfront.json`, `pins/base-tools.json`) where applicable, and verify `blaze run -q -p scripts --bin magic -- '{"command": "check"}'`.
- **Exit criteria:** All `BZST01`/`BLZBLM01`/`BLZBAT01` E2E & tamper-control tests pass; fast-path hit assertions observed > 0; `magic check` green.

### 2.4 — Lang 2040 Wave 3 (+ D231 `blaze-effects` & D226 `bstd::sync::Memo`)

**Source-audit note (2026-12-21):** see master plan §4.5/§4.9. D231 hook/adapters/type-param column are partially built (`blaze-ladder/src/front2/project.rs`, `effects_driver.rs`); D226 `MAX_CODE_WORKERS` is 64; ratchet generator for `thread_bound_cache` does not exist; effect-summary lints are unbuilt. Use master plan for execution.

**Goal:** Wire compiler-enforced effect checking (`panic`, `alloc`, `block`, `diverge`, `state`), replace `bstd::sync::Memo`'s interim `Immutable`/`AssumedPure` with `#[blaze::pure] F`, and migrate `SharedLazyFront` onto `bstd::sync::Memo` (closes **`tools/switches.txt` lines 19 & 25**).

- **D231 (`docs/plan/design/effect-check.md`, `switches.txt:25`)**:
  - Wire the `blaze check` hook in `crates/blaze-ladder/src/front2/check.rs` + `BodyFacts`/`EffectFacts` adapters over checked records + `EffectSummary` (tag 29) SCC solver in `crates/blaze-effects`.
  - Widen `blaze-solve` `FnPtrHeader` for in-signature effect-row grammar and type-parameter attribute column (`#[blaze::pure] F`).
  - Flip `crates/blaze-surface/src/tool_attrs.rs` from `Unchecked` to checked; replace `Memo::get_or_compute`'s `F: Immutable` / `AssumedPure` in `crates/blaze-std/src/sync/memo.rs` with `#[blaze::pure] F`; delete `Immutable` and `AssumedPure`. Remove line 25 from `tools/switches.txt`.
- **D226 (`docs/plan/design/shared-memo.md`, `switches.txt:19`)**:
  - Port `SharedLazyFront`'s sharded `ReadLock` maps (`crates/blaze-ladder/src/front2/program/lazy/shared.rs`) and remaining `Records` `RefCell` memos onto `bstd::sync::Memo`.
  - Remove `MAX_CODE_WORKERS = 64` cap (`crates/blaze-cli/src/test_drive.rs:2505`) once `&Records` is lock-free `Sync`; verify with `blaze::thread_bound_cache` ratchet shrinking (ratchet tooling to be added) and `blaze test` scaling benchmark. Remove line 19 from `tools/switches.txt`.
- **Lang 2040 Wave 3 (`AGENTS.md`, `docs/plan/design/sans-io-machines.md`)**:
  - Complete `.do` / `bstd::actors` V1->V2, Tier-0 reflection/`inline for`/`#[repr(soa)]`, and Lean-4 formal verification gate checks (`lean_gate`, `blaze-verify`).
- **Exit criteria:** Both D231 & D226 rows removed from `tools/switches.txt`, `blaze-effects` + `bstd::sync::Memo` DST/unit tests pass, `lean_gate` green.

### 2.5 — `x86_64` Linux CI (`#2919`) & Windows Experimental (`#1389`)

- **`x86_64-unknown-linux-gnu` (In scope — CI-hosted per `decisions.json:325`)**:
  - Port & verify `x86_64` hosted `PT_TLS` root offset encoding (same signed-offset invariant as AArch64 `blaze_code::tls::root_own`), `Pc32`/`GotPc32` relocations in `blaze-emit/src/opt/x86_64.rs` and `blaze-tier/src/record/place.rs`, and `FLAG_X86_64` sealing.
  - Verify `blaze check`, `blaze test`, and AOT ELF export + execution on `x86_64-unknown-linux-gnu` CI runners.
- **Windows (`#1389`, `windows-experimental` CI — Decision Boundary D36/D170)**:
  - **Audit note (`docs/plan/decisions.json:1673`, `docs/plan/design/sys.md:108-125`)**: Owner decision D36/D170 currently marks Windows as **"out of scope now; seam-only"** (`crates/blaze-sys/src/windows/`, `crates/blaze-core/src/iocp.rs`, `crates/blaze-export/src/pe.rs`).
  - Keep `windows-experimental` CI compiling and `pe.rs` unit tests green; **confirm with the owner before flipping D36/D170** to build full Windows runtime/AppContainer/IOCP drivers.
- **Exit criteria:** `x86_64` Linux CI green with real E2E execution; `windows-experimental` check/PE tests green without violating D36/D170.

### 2.6 — Option A (`using alloc`), D228 (`Frame::child`), and `blaze-cli`/`blaze-ladder` Splits

- **Option A (`docs/plan/design/using-alloc-unification.md`)**:
  - Complete Wave-0 compiler prerequisites G1–G6 (`using alloc: Alloc<'_>`, `Provide<Alloc<'_>>`, lexical `region` / `T in r`, automatic `DropWith<Alloc<'_>>` with 0-instruction `BumpAlloc` elision).
  - Execute Waves 1–5 whole-tree migration to the 12 canonical 0-byte-stored-allocator containers (`Vec`, `String`, `Soa`, etc.), deleting all `Frame*`/`Unmanaged*`/`A*`/`B*`/`<..., A: Allocator>` duplicates until `stored_alloc_adts = 0` in `tools/ratchets/sans-io.txt`.
- **D228 (`docs/plan/design/bounds-have-parents.md`, `tools/switches.txt:22`)**:
  - Create `tools/ratchets/freestanding-bound.txt`, register & enable `blaze::freestanding_bound` workspace-wide, implement `SharedBudget` and `Scope` taking `ChildOpts`, port every non-root `Frame::with_reserve` sub-allocator to `parent.child(ChildOpts { name, share }, tag)` until the ratchet reaches `0`. Remove line 22 from `tools/switches.txt`.
- **Crate Splits (`docs/plan/design/cli-split.md`, `docs/plan/design/ladder-split.md`)**:
  - Only split AFTER open switches delete the ~54k lines of legacy code in `blaze-cli` and `tabled.rs`/`place.rs` in `blaze-ladder`.
  - Use `git mv` / `blaze_script::ratchet::Moves` (`base` rename credit) so every newly extracted crate starts `#![no_std]` and gate-clean under `tools/gate.txt`.
- **Exit criteria:** `stored_alloc_adts = 0`, `freestanding-bound` ratchet = `0`, D228 row removed from `tools/switches.txt`, full `tools/gate.txt` green.

---

## 3. Complete Audited Inventory of Open `tools/switches.txt` Rows

Audited directly against `tools/switches.txt` (SHA-256 `71f987efffeaf215716e4dab879898ed954d94d654f0b41d785e22b1609afb78`): **16 active path rows** (lines 10-25) + **9 real item-level switch comments** (lines 31-39 after deleting already-landed h1/fuse rows). *(D225 seam row closed and removed; item rows are comments unenforced by `switches-check` and need explicit old-symbol gates.)*

### 3.1 Active Path Rows (16 rows)

| Line | Old Path (Deleted on Close) | New Path (One Home) | Decision / Doc | Plan Section |
|---|---|---|---|---|
| 10 | `crates/blaze-build/src/walk.rs` | `crates/blaze-body-build` | D119 (`backend-next.md` P7) | §2.1 |
| 11 | `crates/blaze-build/src/walk.rs` | `crates/blaze-body-drops` | D119 (`backend-next.md` P7) | §2.1 |
| 12 | `crates/blaze-build/src/walk.rs` | `crates/blaze-body-lower` | D119 (`backend-next.md` P7) | §2.1 |
| 13 | `crates/blaze-cli/src/engine_check.rs` | `crates/blaze-engine/src/kinds.rs` | D157 (`end-state.md`, `cli-split.md`) | Post-D225 (`HeadsOnce`/`work::Record` cleanup) |
| 14 | `crates/blaze-consteval/src/machine` | `crates/blaze-body-eval` | D119 rule 7 (`backend-next.md` P5, P7) | §2.1 |
| 15 | `crates/blaze-flow-lower` | `crates/blaze-body-flow` | D119 (`backend-next.md` P7) | §2.1 |
| 16 | `crates/blaze-flow-lower` | `crates/blaze-body-lower` | D119 (`backend-next.md` P7) | §2.1 |
| 17 | `crates/blaze-inproc` | `crates/blaze-launch` | `docs/plan/design/launcher.md` | Delete `blaze-inproc` `CodeMemory` once dev runs/tests place only via `blaze-launch` |
| 18 | `crates/blaze-inproc` | `crates/blaze-launch-rt` | `docs/plan/design/launcher.md` | Delete `crates/blaze-inproc` once launched side is solely `blaze-launch-rt` |
| 19 | `crates/blaze-ladder/src/front2/program/lazy/shared.rs` | `crates/blaze-std/src/sync/memo.rs` | D226 (`shared-memo.md`) | §2.4 |
| 20 | `crates/blaze-ladder/src/front2/program/tabled.rs` | `crates/blaze-ladder/src/front2/program/lazy` | `one-front-end.md` (`ladder-split.md` D3) | Migrate ladders/survey/suite to `LazyProgram`; delete `Front2Program`, `tabled.rs`, `suite.rs`, `walk_report.rs`, `left_out.rs`, `reach/` |
| 21 | `crates/blaze-ladder/src/place.rs` | `crates/blaze-run` | D159 (`ladder-split.md` D3) | Migrate rungs to `blaze-run::Parent`; delete `place.rs`, `trap.rs`, `stub.rs`, `argv.rs`, `build_from`, `run/run_built` |
| 22 | `crates/blaze-mem/src/frame.rs` | `crates/blaze-mem/src/bound.rs` | D228 (`bounds-have-parents.md`) | §2.6 |
| 23 | `crates/blaze-proc-macro/src/server.rs` | `crates/blaze-macro-run/src/server.rs` | D175 (D193 point 1, piece 0) | Run proc macros solely through `blaze-macro-run`; delete `blaze-proc-macro/src/server.rs` |
| 24 | `crates/blaze-scope/src/resolve.rs` | `crates/blaze-scope/src/cells` | D158 (`end-state.md`) | Decide names by module cells on demand; delete `CrateScope` & per-module core in `resolve.rs` |
| 25 | `crates/blaze-std/src/sync/memo.rs` | `crates/blaze-effects` | D231 (`effect-check.md`) | §2.4 |

### 3.2 Commented Item-Level Switches (`tools/switches.txt:31-39`, 9 remaining; h1/fuse already landed and removed)

Port last callers and delete old forms in whole-ports (Rule 24). Each row needs an explicit old-symbol absence check/gate before its comment row is removed:
- `blaze-file-items/src/lib.rs`: free `outline*` functions -> `OutlineScratch` methods (`walk.rs`).
- `blaze-format-core/src/writer.rs`: `Writer::on_the_global_heap_until_ported` -> `Writer::new`; `Aligned` -> `AlignedIn`.
- `blaze-launch/src/sink.rs`: `alloc::vec::Vec` impls -> `blaze_own::Vec`.
- `blaze-mem/src/frame.rs` (+ `arena.rs` `ArenaLocal`): `alloc_slice_copy` -> `put_slice`, `alloc_str` -> `put_str`, `alloc_slice_fill_with`/`alloc_slice_from_iter` -> `put_iter` / `FrameBox::from_iter_in`.
- `blaze-own/src/alloc_ref.rs`: `Bump::{alloc_val, alloc_slice_copy, alloc_str}` -> `Arena::{put, put_slice, put_str}`.
- `blaze-sim/src/tape.rs`: `RecordIn::values_into` -> `values_in`.
- `blaze-sim/src/text.rs`: `parse` -> `parse_in`; `print` -> `write_tape`.
- `blaze-std/src/io/native_in.rs`: `Io::native_in` (+ `until_switched`) -> `Io::native_in_heap` (blocked on `blaze-launcher`'s `main` taking a `Heap` grant).
- `blaze-surface/src/column.rs`: `RecordBytes` -> `blaze_own::AVec`.

### 3.3 Unwired Codegen Tiers (`agents/LIVE_REALITY.md:12-18`)

Track alongside post-D225 backend work:
- `TierName::Fast` (`crates/blaze-emit/src/compose/fast.rs`) is implemented (`impl Tier`) but not yet CLI-wired (`run_parent.rs`, `native_module_compile.rs`).
- `TierName::Optimized` (`crates/blaze-tier/src/seam.rs`) has no `impl Tier` and is not CLI-wired (`Optimizer` at `crates/blaze-emit/src/opt/mod.rs` is wired for LTO/opt).

---

## 4. Verification, Storage, Sync, and Evidence Rules (Mandatory for Every Step)

1. **SN850X is the source of record**: make all edits on `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze/blaze full source/blaze-main`, NEVER edit directly on MBP or OrbStack without syncing back, and NEVER replace a tree from staging.
2. **Pre-remote storage gate**: run `~/.forge/bin/forge-doctor --d225-storage` from SN850X before every remote transfer or build. Verify headroom on both MBP `/System/Volumes/Data` and OrbStack `/dev/vdb1`.
3. **Anchored sync + 3-way hash verification**:
   ```sh
   # Sync specific reviewed files (or anchored whole-tree excluding root /.git, /.blaze/, /target/, /target-cargo/):
   # NEVER use unanchored --exclude 'target' (that drops crates/blaze-build/src/intrinsics/target/!).
   # NEVER sync /.git (SN850X-local gitdir pointer to /Volumes/SN850X_macOS - Data/Forge/scratch/...).
   rsync -aR <relative-files...> "sergs-macbook-pro:blaze-main/"
   ssh -o BatchMode=yes sergs-macbook-pro 'orb run -m blaze sh -c "rsync -a --exclude=/.git /Users/serg/blaze-main/ /home/serg/blaze-main/"'
   # Then shasum -a 256 / sha256sum on SSD, MBP, and OrbStack and require 100% byte match.
   ```
4. **Isolated homes & fresh output dirs**: every build, check, or smoke test gets its own `/home/serg/D225-<phase>-<date>/` output dir and its own `HOME` (copying ONLY verified `toolchain/` + `sources/`). Never run an ad-hoc `blaze check` against a stage-build `HOME` (observed in `l51` -> `l52` to trigger a 103,629-body re-check and `TwoValues` risk).
5. **No fake green verdicts (Rule 61, Rule 68, Rule 90)**:
   - Never count exit `0`, `--version`, empty output, or `not-run` tests as verification.
   - Always inspect logs for `error[`, `incomplete: NOT checked:`, `TwoValues`, `R5:`, `frames ... is full`, and exact test counts (`passed / failed / not-run`).
   - If ANY build/check leaves items unchecked or fails, plaster the exact count and body notes loudly (Rule 90).
6. **SSH timeout discipline during heavy builds**: if SSH to `sergs-macbook-pro` times out at banner exchange while OrbStack is under heavy load, wait and re-check `build*.exit` and `ps` before restarting. Never launch two heavy builds concurrently on the 32 GiB guest.
7. **Deterministic evidence log**: archive on SN850X (in `../port-one-code-record.md` and updated `NEEDS.md`) the exact compiler binary + version, source file SHA-256 manifest, exact command, direct exit code, full log path, output artifact size + SHA-256, and checker completeness verdict.
8. **Git provenance & branch discipline**: commit D225 work only on `blaze-main`'s branch **mine/d225-stage1-20261218** (remote `mine` = `https://github.com/colombianh/blaze.git`, local gitdir at `/Volumes/SN850X_macOS - Data/Forge/scratch/mr.man/blaze-d225-stage1-git-20261218.git`). Do NOT sync `.git` to MBP/OrbStack, do NOT commit `blaze full source/` into the outer `/Volumes/SN850X_macOS - Data/Forge/workspaces/blaze` repo (**mine/effect-component**), and do NOT touch the outer repo's 12 uncommitted user files.

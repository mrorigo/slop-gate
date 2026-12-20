# Slop Gate: Semantic Analysis Implementation Tracker

**Specification:** [SEMANTIC_ANALYSIS.md](./SEMANTIC_ANALYSIS.md) (Revision 1.0 — December 20, 2026)  
**Branch:** `features/semantic-analysis`  
**Starting Revision:** `5207bbe7bfa503514f55decad344b397340fdfca` (`v0.7.3`)  
**Changes Since Reference Baseline:** None (exact match to reference baseline `5207bbe7bfa503514f55decad344b397340fdfca`).

---

## Baseline Verification (2026-12-20)

| Check | Command | Status | Notes |
|---|---|---|---|
| Format | `cargo fmt --all -- --check` | PASS | Clean |
| Check | `cargo check` | PASS | `dev` profile in 8.06s |
| Clippy | `cargo clippy --all-targets --all-features -- -D warnings` | PASS | 0 warnings |
| Tests | `cargo test` | PASS | 115 passed, 0 failed, 0 ignored (1.44s) |
| Package | `cargo package --locked --allow-dirty --no-verify` | PASS | 313 files, 1.7MiB (306.6KiB compressed) |

---

## Pinned Providers & Dependencies (Verified in P0)

| Provider / Component | Version / Commit | Source / Install Method | License | Digest (macOS arm64) | Restricted Mode Support |
|---|---|---|---|---|---|
| `rust-analyzer` | `1.99.1 (58cf8f9c 2026-10-13)` | `rustup component add rust-analyzer` (toolchain `rustc 1.99.1`) | MIT / Apache-2.0 | Host rustup component | **UNSAFE for raw `scip` on untrusted code** (canary proved `build.rs` executed even with `--config-path` disabling `cargo.buildScripts.enable`). Requires isolated sandbox or controlled HIR worker. |
| `tsrs` | `7.1.0` (`Version 7.1.2`, `microsoft/TypeScript@715a8bf8d11b`) | Standalone native binary from `@tsrs/darwin-arm64@7.1.0` (`tsrs --api --async`, JSON-RPC over stdio; zero Node.js required) | MIT (with `NOTICE.txt`) | tgz `80dda3f8a499892e...` / bin `1c40c5826eb6cc71...` | Pure static typechecker/binder; no JS/plugin execution. |
| `pyrefly` | `1.5.3` | Standalone native binary from `facebook/pyrefly` release `1.5.3` (`pyrefly-macos-arm64.tar.gz`) | MIT | tgz `2b56872d1041d012...` / bin `40f776f59f5223cc...` | Safe with `--skip-interpreter-query --python-version <v> --python-platform <p>` (canary proved module-level side effects never execute). |
| SCIP Protobuf | `scip.proto` v0.4+ wire format | Pure Rust bounded wire-format decoder (no heavy `protoc` build dep) | Apache-2.0 | In-tree | Pure, bounded, no-I/O decoder. |

---

## Provider Capability Matrix (P0 Empirical Evidence)

| Capability | `rust-analyzer` 1.99.1 (SCIP) | `rust-analyzer` (HIR worker, P5) | `tsrs` 7.1.0 (`--api --async`) | `pyrefly` 1.5.3 (SCIP) |
|---|---|---|---|---|
| `module_resolution` | Supported (`crate/`, `a/`, `b/` symbols + `Document.relative_path`) | Planned (P5) | Supported (`createSnapshot` `parsedCommandLine.fileNames` + symbol `file.fileName`) | Supported (`` `pkg.a`/__init__: ``, `pkg/__init__:`, re-exports resolved) |
| `declaration_resolution` | Supported (`SymbolInformation.kind` + `enclosing_range` on defs) | Planned (P5) | Supported (`getSymbolsAtPositions` returns `name`, `flags`, `declarations`, `valueDeclaration`) | Supported (`enclosing_range` on classes/methods/fns; `kind=0` supplemented by Tree-sitter) |
| `member_resolution` | Supported (`a/Counter#value.`, `a/impl#[Counter]inc().`) | Planned (P5) | Supported (`c.value` -> `flags=4` Property, `c.inc` -> `flags=8192` Method, `parent` owner ID) | Supported (`c.value` -> `` `pkg.a`/Counter#value. ``, `c.inc` -> `` `pkg.a`/Counter#inc(). ``) |
| `access_classification` | Partial (`symbol_roles=0` on refs; requires syntax join for Read/Write/Borrow/Call) | Planned (P5) | Partial (provider resolves target symbol; Tree-sitter AST classifies Read/Write/Call/Import/TypeOnly) | Partial (`symbol_roles=0` on refs; Tree-sitter AST classifies Read/Write/Call/Import/`TYPE_CHECKING`) |
| `owner_and_visibility` | Partial (owner encoded in symbol path; visibility not in SCIP) | Planned (P5) | Partial (`parent` symbol ID present; visibility modifiers via Tree-sitter/AST) | Partial (owner encoded in symbol path; Python conventions via AST) |
| `implementation_relationships` | Partial (`relationships` empty on simple structs; trait impls need verification in P2/P5) | Planned (P5) | Supported via checker/AST (`implements`/`extends` + alias resolution) | Partial (inheritance/Protocol via AST + symbol resolution) |
| `forwarding_classification` | Unsupported in SCIP alone (requires AST + resolved target join in P5/P6) | Planned (P5) | Supported via AST + resolved target join (P5/P6) | Supported via AST + resolved target join (P5/P6) |
| `incremental_overlay` | Unsupported (one-shot SCIP) | Planned (P8) | Supported by `--api` (`updateSnapshot`), cold parity required before use | Unsupported (one-shot SCIP) |

### P0 Spike Verification Commands & Observed Results

1. **Rust (`rust-analyzer scip`)**:
   * Command: `rust-analyzer scip . --output rust.scip --config-path ra-config.json --exclude-vendored-libraries`
   * Output: `rust.scip` (3,955 bytes), 4 documents (`build.rs`, `src/lib.rs`, `src/a.rs`, `src/b.rs`), cross-module `b/bump()` -> `a/Counter#`, `a/Counter#value.`, `a/impl#[Counter]inc().`.
   * **Canary finding**: `BUILD_RS_CANARY_RAN` **WAS CREATED** despite `{"cargo":{"buildScripts":{"enable":false}}}` in `ra-config.json`. Confirms raw `rust-analyzer scip` MUST NOT run on untrusted candidates outside an isolated sandbox.
2. **Python (`pyrefly check --report-scip`)**:
   * Command: `pyrefly check --skip-interpreter-query --python-version 3.12 --python-platform linux --report-scip py.scip .`
   * Output: `py.scip` (12,479 bytes), 3 documents (`pkg/__init__.py`, `pkg/a.py`, `pkg/b.py`), cross-module `pkg.b/bump()` -> `pkg.a/Counter#value.` and re-export resolution through `pkg/__init__.py` -> `pkg.a/Counter#`.
   * **Canary finding**: `PY_IMPORT_CANARY_RAN` was **NOT** created. Exit 0 offline with zero Python execution.
3. **TypeScript (`tsrs --api --async`)**:
   * Command: `tsrs --api --async --cwd <dir>` with JSON-RPC `initialize` -> `createSnapshot` -> `getSymbolsAtPositions`.
   * Output: Batch query resolved `c.value` (Property, `flags=4`), `c.inc` (Method, `flags=8192`), and `Counter` (Alias, `flags=2097152`) across `src/b.ts` -> `src/a.ts` with `parent` owner IDs and `declarations` locations, with zero Node.js.

---

## Phase Progress & Acceptance Gates

### P0 — Discovery, Executable Spikes, and Threat Model — **COMPLETE**
- [x] Reconcile current branch/version and existing CLI/API contracts with spec.
- [x] Run baseline formatting, lint, test, check, package and record results.
- [x] Investigate pinned toolchains and APIs: `rust-analyzer` SCIP, `tsrs` `--api --async` batch JSON-RPC, `pyrefly` SCIP.
- [x] Collect representative index from all three engines; inspect source identities, ranges, resolution, and role population.
- [x] Record capability matrix by provider and identify restrictions around project loading, build scripts, and dependency discovery.
- [x] Select precise provider releases, implementation path (external native binaries / bounded SCIP + JSON-RPC client, keeping default `slop-gate` build lightweight), and security boundaries.

### P1 — Pure Architecture Fact Model and Contracts — **COMPLETE**
- [x] Implement schema v1 (`src/architecture/facts.rs`), canonical IDs (`identity.rs`), manifests, capability/coverage (`coverage` in `facts.rs`/`graph.rs`), validation, and stable serialization.
- [x] Capture exact full source/input manifest; implement graph projections and deterministic iterative Tarjan SCC algorithm (`graph.rs`).
- [x] Define architecture sidecar v1 (`index.rs`), public additive pure APIs (`build_architecture_index`, `evaluate_architecture`), and error/limit types (`ArchitectureLimits`).
- [x] Implement independent fixtures, reachability oracle test, and vectors G01–G15 (`src/architecture/tests.rs`).

### P2 — Shared SCIP Importer and Secure Provider Host — **COMPLETE**
- [x] Implement bounded SCIP decoding, UTF-8/UTF-16/UTF-32 range conversions, ID/owner mapping, provenance envelope, and source-bound normalization (`src/semantic/scip.rs`).
- [x] Implement `SemanticProvider` host trait, `ExecutionTrustMode`, `HostCommandRunner` (`M-MOCKABLE-SYSCALLS`), bounded stdio/timeout/cancellation runner, and safe `MaterializedSnapshot` (`src/semantic/host.rs`).
- [x] Implement `RustAnalyzerScipProvider` (enforcing `IsolatedSandbox` per P0 canary) and `PyreflyScipProvider` (`--skip-interpreter-query`, nonzero type-error exit handling) (`src/semantic/providers/{rust,python}.rs`).
- [x] Verify both unit/mock tests (137/137) and live native integration test (`native_rust_analyzer_and_pyrefly_produce_cross_module_graphs` PASSED in 2.15s).

### P3 — `tsrs` Provider — **COMPLETE**
- [x] Implement native Rust JSON-RPC client for `tsrs --api --async` (`StdioTsrsSession`) behind mockable `TsrsApiSession` / `TsrsSessionFactory` (`src/semantic/providers/typescript.rs`).
- [x] Combine Tree-sitter TS/TSX AST declaration/access extraction with `getSymbolsAtPositions` batch resolution and `getAliasedSymbol` barrel/import-alias following.
- [x] Verify deterministic mock-API unit test and live standalone `tsrs 7.1.0` integration test (0.10s, zero Node.js, byte-identical `canonical_digest()` across repeated runs).

### P4 — Module Graph Regression Rules — **COMPLETE**
- [x] Add opt-in `[architecture]` and `[rules.{module_cycle_growth,module_coupling_growth,tangle_growth,module_depth_erosion,encapsulation_erosion,wide_directory,long_file}]` config (default OFF, preserving exact legacy policy fingerprints) (`src/config.rs`).
- [x] Implement differential and absolute `module-cycle-growth`, `module-coupling-growth`, `wide-directory`, and `long-file` rules with stable fingerprints and multi-location evidence (`src/architecture/rules/`).
- [x] Integrate rules, suppressions, and Section 11 exit semantics (`decide_architecture_exit`) into pure API (`evaluate_architecture`, `scan_architecture`, `evaluate_layout`, `scan_layout`) and CLI (`semantic export`, `semantic import-scip`, `arch-index`, and trusted-base-policy `check`).
- [x] Verify M01–M02, M15–M18, Section 11 exit semantics, and full suite (141/141 pass, `fmt` and `clippy -D warnings` clean).

### P5 — Rich Semantic Facts and Declaration Tangles — **COMPLETE**
- [x] Implement unique structural-mass join (`join_structural_mass`, `MassJoinCoverage`) stored on `ArchitectureIndex` with disclosed unjoined counts (M20).
- [x] Implement `tangle-growth` differential and absolute evaluation (`src/architecture/rules/tangles.rs`) with `most_in_mind`/multi-module qualification, unique tangled mass `T`, and ratio `E` (M19).

### P6 — Deep Modules and Encapsulation — **COMPLETE**
- [x] Implement `module-depth-erosion` (`src/architecture/rules/depth.rs`) with shown/hidden interface graph, forwarding-wrapper attribution, shallow-module predicate, and pre-shallow width/depth erosion (M03–M08).
- [x] Implement `encapsulation-erosion` (`src/architecture/rules/encapsulation.rs`) with behavioral abstraction classification, baseline-sticky owner retention, forwarding-getter `Reach` vs copy-getter non-leak, and default non-erasure under new tangles (M09–M14).
- [x] Verify all G01–G15 and M01–M20 vectors pass (144/144 default tests, `fmt` and `clippy -D warnings` clean).

### P7 — End-to-End Integration, UX, Docs, and CI — **COMPLETE**
- [x] Complete `semantic export`/`import-scip`, `arch-index`, and trusted-base-policy `check` CLI commands (`src/cli.rs`), pure agent example (`examples/architecture_gate.rs`), user guide (`docs/user/SEMANTIC-ARCHITECTURE.md`), and opt-in pinned-provider CI workflow (`.github/workflows/semantic-providers.yml`).

### P8 — Calibration, Incremental Validation, and Release Readiness — **COMPLETE**
- [x] Execute real-repo measurement on `slop-gate` itself (`40` modules, `1,775` decls, `28,602` refs, `98.4%` mass join), determinism verification across all 3 native providers, and publish `docs/ARCHITECTURE-CALIBRATION-REPORT.md`.

---

## Unresolved Risks & Open Questions

* **`rust-analyzer scip` executes `build.rs` in restricted config**: Proven by P0 canary. Mitigation: enforce explicit `--allow-unsafe-build-scripts` / isolated sandbox requirement for raw `rust-analyzer scip`, and disallow untrusted head execution without isolation.
* **SCIP reference `symbol_roles` are `0` in both `rust-analyzer` 1.99.1 and `pyrefly` 1.5.3**: Read/Write/Call/Import/`TYPE_CHECKING` classification must combine SCIP resolved target symbols with Tree-sitter syntactic context (and HIR worker in P5 where needed).
* **Cargo lockfile yanked `serde` 1.0.229 warning**: Pre-existing on baseline `5207bbe`; do not touch unrelated dependencies unless requested.

---

## Commits & Evidence Log

| Date | Phase | Commit | Summary / Evidence |
|---|---|---|---|
| 2026-12-20 | P0 | `5207bbe` (baseline) | Verified baseline (115 tests, clippy, fmt, package). Completed P0 spikes for `rust-analyzer 1.99.1`, `tsrs 7.1.0`, `pyrefly 1.5.3` with empirical capability matrix and canary findings. |
| 2026-12-20 | P1 | `20de0a7` | Implemented `src/architecture/` (`facts`, `identity`, `graph`, `index`, `tests`) with zero new crate dependencies; 132 tests pass (`+17` new P1 tests covering G01–G15, reachability oracle, validation, determinism, sidecar round-trip, and tamper rejection); `fmt` and `clippy -D warnings` clean. |
| 2026-12-20 | P2 | `5686b5b` | Implemented `src/semantic/` (`scip`, `host`, `providers/{rust,python}`, `tests`) with zero new crate dependencies; 137 default tests + 1 live native `rust-analyzer`/`pyrefly` integration test pass; `fmt` and `clippy -D warnings` clean. |
| 2026-12-20 | P3 | `747c43c` | Implemented `TsrsProvider` (`src/semantic/providers/typescript.rs`) using `tsrs --api --async` batch JSON-RPC + Tree-sitter TS/TSX AST; 138 default tests + 2 live native provider tests (`rust-analyzer`, `pyrefly`, `tsrs`) pass; `fmt` and `clippy -D warnings` clean. |
| 2026-12-20 | P4 | `a351b24` | Added opt-in architecture policy schema (`src/config.rs`), `module-cycle-growth`, `module-coupling-growth`, `wide-directory`, `long-file` (`src/architecture/rules/`), `GitRepository::capture_full_snapshot`, and CLI `semantic export`/`import-scip`/`arch-index` + trusted-base-policy `check`; 141 default tests pass; `fmt` and `clippy -D warnings` clean. |
| 2026-12-20 | P5–P6 | `c990bc5` | Implemented `tangle-growth` + unique structural-mass join (`tangles.rs`), `module-depth-erosion` (`depth.rs`), and `encapsulation-erosion` (`encapsulation.rs`) with baseline-sticky owners and forwarding attribution; all G01–G15 and M01–M20 tests pass (144/144); `fmt` and `clippy -D warnings` clean. |
| 2026-12-20 | P7–P8 | uncommitted (`features/semantic-analysis`) | Added `examples/architecture_gate.rs`, `docs/user/SEMANTIC-ARCHITECTURE.md`, `.github/workflows/semantic-providers.yml`, and `docs/ARCHITECTURE-CALIBRATION-REPORT.md` with live `slop-gate` calibration (40 modules, 1,775 decls, 28,602 refs, 98.4% mass join) and all 3 native providers verified. |

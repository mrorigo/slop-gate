# Slop Gate: Architecture Analysis Calibration & Performance Report

**Date:** December 20, 2026  
**Repository:** `slop-gate` (`features/semantic-analysis` at `c990bc5`, baseline `5207bbe` / `v0.7.3`)  
**Host Environment:** macOS `aarch64-apple-darwin`, `rustc 1.99.1` / `cargo 1.99.1`

---

## 1. Pinned Providers & Supported Matrix

| Language | Provider | Pinned Version | Transport | Runtime Deps | Restricted Mode |
|---|---|---|---|---|---|
| Rust | `rust-analyzer` | `1.99.1 (58cf8f9c 2026-10-13)` | SCIP (`rust-analyzer scip`) | Rust toolchain | **Requires `--isolated-sandbox`** (P0 canary proved `build.rs` executes despite JSON config) |
| TypeScript / TSX | `tsrs` | `7.1.0` (`microsoft/TypeScript@715a8bf8d11b`) | Native JSON-RPC (`tsrs --api --async`) | None (zero Node.js) | Safe (`Restricted` supported) |
| Python | `pyrefly` | `1.5.3` | SCIP (`pyrefly check --skip-interpreter-query --report-scip`) | None (zero Python) | Safe (`Restricted` supported) |

---

## 2. Real-Repository Measurement: `slop-gate` (Rust)

Measured end-to-end on `slop-gate` itself (`HEAD` at `c990bc5`) using `rust-analyzer scip`, `slop-gate semantic import-scip`, and `slop-gate arch-index` (`dev` profile):

| Metric | Observed Value |
|---|---|
| `rust-analyzer scip` wall time (cold) | **3.62 s** |
| `semantic import-scip` + `arch-index` wall time (`dev` profile) | **12.18 s** |
| Raw SCIP size (`slop-gate.scip`) | 4,374,953 bytes (4.17 MiB) |
| Canonical `SemanticFactBundle` JSON (pretty) | 16,883,237 bytes (16.10 MiB) |
| `ArchitectureIndex` sidecar v1 JSON (compact) | 11,520,524 bytes (10.99 MiB) |
| Indexed files / logical modules | 40 files / 40 modules |
| Canonical declarations | 1,775 |
| Canonical deduplicated references | 28,602 |
| Structural-mass join (`MassJoinCoverage`) | **690 / 701** eligible callables joined (**98.4%**), 11 unjoined disclosed, total joined mass `18,445.47` |
| Completeness disclosure | Explicitly `incomplete`: 2 fixture `.rs` files outside Cargo workspace + `AccessClassification` partial (`symbol_roles = 0` in `rust-analyzer` SCIP) |

---

## 3. Native Provider Fixture & Determinism Verification

| Suite | Result | Duration | Notes |
|---|---|---|---|
| Unit & contract suite (`cargo test --offline`) | **144 / 144 PASS** | 1.53 s | Includes all **G01–G15** graph vectors, independent Floyd-Warshall reachability oracle, all **M01–M20** metric/rule vectors, SCIP wire safety, mock host/worker contracts, and Section 11 exit semantics |
| Live `rust-analyzer 1.99.1` + `pyrefly 1.5.3` (`native_rust_analyzer_and_pyrefly_produce_cross_module_graphs`) | **PASS** | 2.15 s | Verified real cross-module edges (`demo_ra::b -> demo_ra::a`, `demo_py::pkg::b -> demo_py::pkg::a`) and Pyrefly import-canary non-execution |
| Live `tsrs 7.1.0` (`native_tsrs_resolves_cross_module_members_barrels_and_is_deterministic`) | **PASS** | 0.10 s | Verified barrel re-export resolution, `Write` + `Call` member classification, and **byte-identical `canonical_digest()` across repeated cold runs** |
| Pure agent API example (`cargo run --example architecture_gate`) | **PASS** | 1.00 s | Zero repo/process I/O; detects `module-cycle-growth` error finding |
| Default crate dependency impact | **0 new crates added** | — | Default `slop-gate` binary remains lightweight and structural-only compatible |

---

## 4. Known Gaps & Calibration Caveats

1. **SCIP reference `symbol_roles` are `0` in `rust-analyzer 1.99.1` and `pyrefly 1.5.3`**:
   * Module cycles, module coupling, declaration tangles, and module depth work directly on resolved SCIP targets.
   * `encapsulation-erosion` requires `Write` / `BorrowMutable` / `Reach` access classification; currently fully populated by `TsrsProvider` (Tree-sitter AST + `tsrs` resolution) and explicitly marked `Partial` on raw SCIP bundles until syntax/HIR access enrichment is added.
2. **Rust `build.rs` / proc-macro safety**:
   * Raw `rust-analyzer scip` executes `build.rs` regardless of JSON config; `RustAnalyzerScipProvider` therefore enforces `ExecutionTrustMode::IsolatedSandbox`.
3. **Default policy**:
   * All 7 architectural rules remain `off` by default; recommended opt-in profile is `warn` until multi-repo PR history calibration justifies promoting any rule to `error`.
4. **Incremental overlays**:
   * Immutable baseline `ArchitectureIndex` sidecar reuse is implemented and content-hash verified; warm incremental provider overlays are deferred until cold-rebuild parity is benchmarked across config/export edits.

# What's New in Slop Gate v0.8.0

## Native Semantic Analysis & Architectural Regression Gates

Slop Gate now includes **opt-in semantic architecture analysis** across **Rust**, **TypeScript/TSX**, and **Python** — detecting architectural deterioration relative to a trusted baseline without adding any heavyweight compiler dependencies to the default `slop-gate` binary.

Existing structural-only workflows (`init`, `index`, `check`, `scan`, `history`), `IndexArtifact` v5, `SnapshotIndex` schema 1, and legacy `.slop-gate.toml` policy fingerprints remain **100% unchanged**.

---

### Highlights

#### 1. Three Native Semantic Providers (Zero Node.js, Zero Python Runtime)
* **Rust (`rust-analyzer 1.99.1`)**: Native SCIP exporter via `RustAnalyzerScipProvider`, gated behind explicit `--isolated-sandbox` attestation because `rust-analyzer scip` may execute `build.rs` and proc macros.
* **TypeScript / TSX (`tsrs 7.1.0`)**: Standalone native `tsrs --api --async` JSON-RPC client (`TsrsProvider`) combining Tree-sitter AST access classification with batch `getSymbolsAtPositions` and `getAliasedSymbol` barrel/import-alias resolution — no Node.js required.
* **Python (`pyrefly 1.5.3`)**: Standalone native `PyreflyScipProvider` running offline with `--skip-interpreter-query` (never imports or executes candidate modules), safely distinguishing valid SCIP output emitted alongside type errors from operational failures.
* **Pure-Rust Bounded SCIP Importer**: Built-in Protobuf wire-format decoder (`src/semantic/scip.rs`) with explicit byte, document, symbol, occurrence, and recursion bounds, UTF-8/UTF-16/UTF-32 range conversion, and source-bound snapshot verification.

#### 2. Seven Opt-In Architectural & Layout Rules (All Default `off`)
All new rules are disabled by default so existing repositories are unaffected until they opt in:

| Rule | Category | What It Detects |
| --- | --- | --- |
| `module-cycle-growth` | Semantic | New sibling-module cycles, expanded or merged SCCs (`new_mutual_pairs`), and new internal edges inside existing cycles, with deterministic shortest cycle witnesses. |
| `module-coupling-growth` | Semantic | Modules adding more than `max_new_edges_per_module` distinct outgoing internal dependencies (even when old edges are removed). |
| `tangle-growth` | Semantic | Declaration-level SCCs spanning multiple modules or exceeding `most_in_mind`, joined to structural `FunctionRecord.mass` with disclosed join coverage. |
| `module-depth-erosion` | Semantic | Modules becoming shallow, worsening while shallow, or widening their externally consumed interface while depth declines (with forwarding-wrapper attribution). |
| `encapsulation-erosion` | Semantic | New external field writes or representation reach (including forwarding getters) on behavioral abstractions, with baseline-sticky owner classification. |
| `wide-directory` | Physical layout | Directories crossing or growing past `max_children` immediate source children (no semantic provider required). |
| `long-file` | Physical layout | Source files crossing or growing past `max_lines` physical lines (no semantic provider required). |

#### 3. New CLI Commands & Trusted-Policy `check`
* `slop-gate semantic export`: Capture an immutable Git revision and collect canonical `SemanticFactBundle` JSON from an explicitly pinned provider.
* `slop-gate semantic import-scip`: Normalize a pre-generated `.scip` file against an immutable Git revision with explicit provenance.
* `slop-gate arch-index`: Build an independent, content-hashed `ArchitectureIndex` sidecar v1 bound to the exact snapshot and trusted policy.
* `slop-gate check --architecture-index <BASE.arch.json> --semantic-facts <HEAD.facts.json> [--policy <PATH>]`: Evaluate structural and architectural regressions together using **trusted base-commit policy** (candidates cannot weaken severities or suppressions).

#### 4. Pure No-I/O Library API & Agent Integration
* New `slop_gate::architecture` module exposing `build_architecture_index`, `evaluate_architecture`, `scan_architecture`, `evaluate_layout`, `scan_layout`, and `decide_architecture_exit` with zero filesystem, process, or network I/O.
* Executable example for coding agents reviewing uncommitted snapshots in [examples/architecture_gate.rs](examples/architecture_gate.rs).

#### 5. Honest Completeness & Security Boundaries
* Missing required semantic facts or incomplete coverage for an `error`-severity semantic rule exits with code `2` rather than reporting a false clean gate.
* Real-repository calibration on `slop-gate` itself (`40` modules, `1,775` declarations, `28,602` references, `98.4%` structural-mass join) and known limitations are published in [docs/ARCHITECTURE-CALIBRATION-REPORT.md](docs/ARCHITECTURE-CALIBRATION-REPORT.md).

---

### Documentation
* [User Guide: Semantic Architecture](docs/user/SEMANTIC-ARCHITECTURE.md)
* [Commands](docs/user/commands.md) | [Configuration](docs/user/configuration.md) | [Rules](docs/user/rules.md) | [Results and CI](docs/user/results-and-ci.md)
* [Calibration Report](docs/ARCHITECTURE-CALIBRATION-REPORT.md)

# Slop Gate: Native Semantic Analysis and Architectural Regression Gates

**Technical implementation specification / Agent execution brief**  
**Revision:** 1.0 — December 20, 2026  
**Target:** https://github.com/mrorigo/slop-gate  
**Reference baseline:** `main` at `5207bbe7bfa503514f55decad344b397340fdfca` (Cargo package version 0.7.3)  
**Status:** Proposed implementation; no provider integration has yet been compiled or benchmarked.

## 0. Instructions to Agent 

Implement this specification in the existing Slop Gate repository. Treat the checked-out source and its current `AGENTS.md` as authoritative for existing behavior. This document defines new behavior, not a claim that the proposed APIs already exist.

1. Inspect the repository, current branch, dirty changes, tests, release workflow, public API and compatibility constraints. Do not overwrite unrelated work. Record the starting revision and identify changes since the reference baseline.
2. Create an implementation tracking document under `docs/plans/` with the phases and acceptance tests in section 15. Update it with commits, evidence, dependency pins, unresolved risks and observed measurements.
3. Execute phases in order. The three provider adapters are independently buildable after the shared contract is established. Implement all three primary backends: rust-analyzer, tsrs and Pyrefly. Do not substitute heuristics for unsupported semantic queries or silently mark a stub complete.
4. Verify provider APIs and versions with actual source/build experiments before binding to them. Pin audited versions/commits and record the precise commands. Do not treat code snippets in this plan as upstream API signatures.
5. Keep existing structural checks, artifact validation, report formats, exits, library API and no-I/O snapshot contract intact. Prefer additive changes to breaking refactors.
6. Write production code and deterministic fixtures, not a demo. Ensure the final behavior is exercised on real repositories, including Slop Gate itself. Run formatting, Clippy, tests, checks, packaging and provider integration tests before declaring completion.
7. Apply the repository's Rust guidelines: American English, public API documentation, recoverable errors as Results, no panics as control flow, no new unsafe code in Slop Gate, focused modules, mockable I/O. Audit dependencies and preserve appropriate license notices.
8. If an upstream provider cannot supply a required fact reliably, implement explicit unsupported/incomplete coverage and document the limitation. This is not permission to fake results. A phase with an unfulfilled mandatory acceptance criterion is not complete.
9. Do not publish a release or change repository protections without authorization. Keep changes reviewable and land small coherent commits.

---

## 1. Objective and product boundaries

Slop Gate currently evaluates structural change: function mass, near-clones including block clones, Rust lint suppression and unsafe surface growth, Cargo dependency growth, and Rust structural erosion. Its Tree-sitter analyzers support Rust, Python and TypeScript/TSX; the latter two currently have function mass and same-language clone detection. Its Git workflow indexes a trusted revision and evaluates a changed candidate. Its typed API accepts caller-owned snapshots and returns findings and analysis coverage without discovering a repository or doing process/network I/O.

Extend this system to identify **architectural regression** with actual semantic resolution across these three languages.

* Rust: rust-analyzer.
* TypeScript: Oxc's tsrs Rust-native compiler and language server.
* Python: Meta's Pyrefly Rust-native type checker and language server.
* Optional interoperability: SCIP ingestion; optional later Python provider Astral ty. Neither ty nor a JavaScript-based TypeScript indexer is required for delivery.

Retain Tree-sitter for existing function records, physical SLOC, cyclomatic complexity, AST fingerprints and near-clone detection. Do not replace these extractors or recalibrate their rules in this work.

The new engine must find deterioration relative to a trusted base, not simply punish existing debt. It must also support absolute audit mode, identify the concrete causal relationships, and be usable by coding agents before committing.

### Success conditions

A user with all relevant native providers installed can:

* Index a trusted commit of a mixed Rust/Python/TS repository.
* Evaluate a candidate commit or explicit in-memory snapshot with architectural findings using the same stable rule and report conventions as existing Slop Gate rules.
* Identify newly introduced cycles, expanding or merging tangles, new coupling, widening shallow interfaces, representation leaks and layout growth.
* Distinguish reliable findings from incomplete semantic analysis; never mistake absent evidence for a clean architecture.
* Run existing Slop Gate in structural-only mode without installing or compiling any semantic engine.
* Reproduce findings when source, policy, environment, provider versions and semantic facts are identical.

### Non-goals

No LLM, embedding model, network use during analysis, automatic code modification, dynamic execution of analyzed applications, runtime call graph completeness, semantic equivalence proofs, generic type-error gate, custom compiler implementation, mandatory editor server, database service or global architectural score. No cross-language call resolution across FFI/RPC in v1. No need to migrate the entire repository into a Cargo workspace merely to implement this feature.

---

## 2. Baseline inspection and compatibility

As observed on the reference revision:

| File | Current role | Extension |
|---|---|---|
| `src/analysis/model.rs` | `AnalyzedFile`, `FunctionRecord`, `FunctionIdentity`, repository summary | Join structural facts to declaration IDs without changing their meaning |
| `src/analysis/{extract,python,typescript}.rs` | Syntax analysis | Remain authoritative for existing metrics; optional source-span extraction for joins |
| `src/analysis/artifact.rs` | `IndexArtifact`, artifact version 5, analyzer fingerprint | Retain v5 structural contract; add separate architecture artifact |
| `src/api.rs` | `SourceSnapshot`, `SnapshotEntry`, `SnapshotIndex` schema 1, `build_index`, `evaluate`, `RuleCoverage`, `Completeness` | Add pure semantic companion operations, preserve old signatures |
| `src/gate.rs` | Gate findings, structural rules, CLI check/scan | Shared architecture-to-finding conversion and composed reports |
| `src/config.rs` | Strict TOML version 1, rule severities, suppressions | Add opt-in architecture policy; validate strictly |
| `src/cli.rs` | `init/index/check/scan/history` | Explicit architecture collection and sidecar loading |
| `src/git.rs` | Git revisions, source files, diffs | Capture full semantic-input manifest, including project config; never confuse changed-only set with graph scope |
| `src/sarif.rs` | SARIF formatter | Related locations and structured cycle/access evidence |
| `docs/user/`, `calibration/`, tests, examples, workflows | Consumer contracts | Add docs, pinned integration fixtures, calibration and opt-in CI |

Current CLI loads repository policy from the working directory. Preserve that default for structural-only legacy users, but any architecture-enabled Git gate MUST use the policy from the resolved base commit or explicitly supplied trusted policy bytes. A candidate cannot select weaker severities, exclusions or execution settings. Document the deliberate distinction.

Public Rust structs are often constructible via literals. Avoid adding required fields to existing public types. Add new types and additive functions; if impossible, explicitly version the breaking change and provide a migration path rather than silently breaking consumers.

### Compatibility strategy

Use an independent, schema-versioned architecture sidecar. Do not bump `IndexArtifact` v5 or snapshot schema 1 just to store semantic facts. Retain structural artifacts unchanged in content semantics. If the analyzer source or policy fingerprint changes, rebuild artifacts through the current validation mechanism. The new sidecar has independent fingerprints and links to the same exact source/policy identity as the structural index.

Existing configurations with only legacy fields must remain valid; new rules default OFF. `init` may include commented or explicit OFF examples. Legacy reports and exit semantics remain unchanged when no architecture rule is enabled. Enabled architecture rules must fail explicitly on missing required evidence, as specified in section 11.

---

## 3. Architecture and responsibilities

```mermaid
flowchart TD
    S[Immutable source snapshot] --> T[Existing Tree-sitter analyzers]
    S --> H[Explicit semantic collection host]
    C[Dependency context and analysis policy] --> H
    H --> RA[rust-analyzer provider]
    H --> TS[tsrs provider]
    H --> PY[Pyrefly provider]
    RA --> N[Normalize and validate semantic facts]
    TS --> N
    PY --> N
    X[Imported SCIP plus provenance] --> N
    T --> J[Join function records to declarations]
    N --> J
    J --> G[Canonical architecture graph]
    G --> B[Trusted architecture sidecar]
    G --> V[Candidate graph]
    B --> E[Differential architectural evaluation]
    V --> E
    T --> F[Existing structural gate]
    E --> R[Combined findings and coverage]
    F --> R
    R --> O[Human / JSON / SARIF / API]
```

**Architecture core:** pure graph analysis, canonical IDs, validation, projection, rule evaluation, attribution and formatting-neutral findings. It knows no compiler-specific IDs, directories, processes or package managers.

**Provider adapters:** native Rust implementations that resolve semantic facts. Their version and dependencies can change independently. Explicitly collect facts in a controlled host or consume caller-provided facts. Native workers exchange bounded, versioned data; they never make gate decisions.

**CLI host:** resolves revisions, captures files and environment, starts explicitly selected providers, validates their output and associates it with source identity. It handles artifact storage and exit statuses. No automatic download, package installation, or hidden subprocess inside the core.

**Recommended layout (adapt to actual repository):**

```text
src/
  architecture/
    mod.rs
    facts.rs            # canonical provider-independent input schema
    identity.rs         # normalization and matching
    graph.rs            # directed typed graph, SCCs, projection
    index.rs            # semantic index + sidecar persistence
    coverage.rs
    compare.rs
    rules/
      cycles.rs
      coupling.rs
      tangles.rs
      depth.rs
      encapsulation.rs
      layout.rs
  semantic/
    mod.rs              # DTOs and capability contracts
    scip.rs             # bounded decoder and normalization
    host.rs             # CLI-only process boundary
    manifest.rs         # provenance and context
    providers/
      rust.rs
      typescript.rs
      python.rs
```

Use dedicated provider packages/workers only if necessary to isolate compiler dependencies, ideally under `providers/`. First use the existing crate with small modules. If a separate workspace is needed, preserve `cargo install slop-gate --locked` and the public crate name. Keep heavyweight native providers out of the default dependency graph. A native worker is acceptable: "Rust-native" does not require all engines to be statically linked into one executable.

---

## 4. Semantic fact contract

Design the serializable contract before writing providers. The following are logical types, not declarations that must be copied literally. Implement documented Rust equivalents with validated enums/newtypes and a canonical schema. Use explicit UTF-8 byte ranges [start, end), offsets relative to source bytes. Convert provider UTF-16/line-column coordinates with verified source content; render one-based lines/columns. Never treat byte offsets as universal compiler identifiers.

```rust
pub struct SemanticFactBundle {
    pub schema_version: u32,
    pub snapshot_fingerprint: Digest,
    pub context_fingerprint: Digest,
    pub provider: ProviderDescriptor,
    pub files: Vec<FileIdentity>,
    pub modules: Vec<ModuleRecord>,
    pub declarations: Vec<DeclarationRecord>,
    pub references: Vec<ReferenceRecord>,
    pub coverage: Vec<SemanticCoverage>,
}

pub struct ModuleRecord {
    pub id: ModuleId,
    pub language: Language,
    pub project: ProjectId,
    pub logical_path: Vec<String>,
    pub parent: Option<ModuleId>,
    pub source_files: Vec<RepoPath>,
}

pub struct DeclarationRecord {
    pub id: DeclarationId,
    pub module: ModuleId,
    pub kind: DeclarationKind,
    pub name: String,
    pub qualified_name: String,
    pub owner: Option<DeclarationId>,
    pub visibility: Visibility,
    pub definition: SourceSpan,
    pub body: Option<SourceSpan>,
    pub exported: Option<bool>,
    pub forwards_to: Option<DeclarationId>,
    pub forwards_field: Option<DeclarationId>,
    pub origin: Origin,  // source, generated, macro expansion, external
}

pub struct ReferenceRecord {
    pub from: DeclarationId,  // includes synthetic module initialization scope
    pub target: ReferenceTarget,
    pub kinds: BTreeSet<ReferenceKind>,
    pub resolution: Resolution,
    pub site: SourceSpan,
    pub context: ContextId,
}

pub enum ReferenceTarget {
    Internal(DeclarationId),
    External(ExternalSymbolKey),
    Ambiguous(Vec<DeclarationId>),
    Unresolved { category: UnresolvedReason },
}

pub enum ReferenceKind {
    Import, ReExport, TypeReference, Call, Read, Write, Reach,
    BorrowShared, BorrowMutable, Inherit, Implements, TraitReference,
}
```

Kinds may coexist: e.g. a call through a collection field is a field Reach and a method Call, represented as appropriate distinct references to each target. Only positively established facts may receive these labels; otherwise mark capabilities/coverage unavailable. A write to a field is different from a call to a read-only method on a field. Reach expresses representation dependence, not mutation proof.

### 4.1 Identity

* File: normalized repository-relative POSIX path + content BLAKE3 hash; no absolute host paths in fingerprints.
* Project: language + logical workspace/package/config root + stable project/target discriminator, not the package version alone.
* Module: project + logical path. Use language-aware logical boundaries, not merely directory names.
* Declaration: project/module + kind + qualified name/owner + stable disambiguator (signature shape, namespace, or provider-specific normalized discriminator). A source offset/range is evidence, not identity. Represent merged/overloaded declarations canonically; preserve separate bodies where relevant.
* Context: target/toolchain configuration. Multiple configurations are separate graph projections, not indiscriminately unioned into a fictitious SCC. In v1 accept one explicitly selected supported configuration per project; report other configurations as out of coverage.
* Internal graph node IDs may be dense integers after normalization; never persist opaque compiler/session IDs as durable identity.
* Stable matching order: exact normalized identity, then explicit Git/caller rename map with uniqueness checks; then optional uniquely matched structural identity documented as advisory. Ambiguous moves remain unmatched, not guessed. Require injective mappings; normalize base IDs to candidate space for comparison. No matching solely by name or line number.
* Provider source coordinates must resolve to a file present in the snapshot; dependencies and stubs outside it may be marked external, never masquerade as repository nodes.

### 4.2 Coverage and capability negotiation

Each provider advertises supported fact classes, not merely a language name:

```text
module_resolution
declaration_resolution
member_resolution
access_classification
owner_and_visibility
implementation_relationships
forwarding_classification
physical_layout (core, not provider)
incremental_overlay
```

Track scope and completion by project/context, file, capability, and cause: complete, partial, unsupported, excluded_by_trusted_policy, failed, cancelled, budget_exceeded. Report counts of relevant sites considered/resolved/unresolved/ambiguous, unknown denominators explicitly, plus reason categories. Distinguish the intentionally unknown runtime behavior of dynamic code from a provider failure. A provider having a capability does not mean every file is covered.

Consumers must be able to inspect per-rule requirements, applicable scopes, actual completion and reasons. Include capabilities for both base and head. Never turn a missing reference into a negative assertion. Rules requiring absence (e.g. hidden operations, eliminated tangles) need adequate relevant coverage on both sides. A demonstrably present cycle may be shown on a partial graph, but its growth attribution needs sufficiently complete base evidence; otherwise mark observational only, not a blocking regression.

### 4.3 Provenance and serialization

Canonical sorted vectors/maps, normalized ranges, enum discriminants and canonical encoding. Validate schema versions, duplicate IDs, dangling edges, ownership/parent cycles, paths, spans, coverage populations, capability declarations, hashes and limits. Reject malformed or inconsistent fact packs as operational errors. Use deterministic BLAKE3 hashes over length-delimited canonical bytes; avoid hash-map iteration order, wall-clock timestamps, absolute paths and environment-dependent ordering.

Hash source tree identity (including config files, modes and symlink contents), policy, provider name/version/build digest, protocol/schema version, toolchain, selected target/features/cfg, Python version/platform, resolved dependency/stub environment, TypeScript compiler options and project references, exclusion policy, and execution mode. Treat host environment/actual tool versions as explicit inputs. Record source content hashes per indexed file and bind external environment manifests to the result. A hash binds bytes; it does not authenticate their producer. Only trusted CI/host collectors may produce gate-authoritative facts. Untrusted candidate-supplied packs cannot certify themselves.

---

## 5. Providers and integration

### 5.1 Shared adapter contract

Implement a provider interface logically equivalent to:

```rust
pub trait SemanticProvider {
    fn descriptor(&self) -> ProviderDescriptor;
    fn collect(
        &self,
        request: &SemanticRequest,
        cancellation: &AtomicBool,
    ) -> Result<SemanticFactBundle, SemanticError>;
}
```

This trait is a HOST interface; implementations may use processes and a controlled virtual filesystem. The pure core takes validated bundles directly and never calls this trait implicitly. Requests include exact input identity, declared project roots, dependency manifests, selected context, file population, capability requirements and budgets.

Use executable paths pinned by trusted deployment configuration. Never use repo-provided executable paths in a privileged CI environment. For custom workers, implement framed protocol (e.g. length-prefixed bounded JSON over stdio) with handshake: protocol/version, capabilities, input manifest, result or typed error; stderr only diagnostics, stdout protocol only. Disallow ambiguous paths, oversized frames, unbounded logs, stalls, partial results presented as complete. Workers must be killable and use deterministic canonicalization. Test with mock workers.

### 5.2 Shared SCIP importer

SCIP is a Protobuf interchange format containing document-relative occurrences, symbol identities, optional roles, symbol relationships and definition/reference evidence. Implement an adapter using a vetted Rust SCIP/Protobuf library, with a pinned schema. No CLI JSON conversion required in production. Translate ranges based on declared encoding; validate source hashes against the input snapshot. Map symbol definitions to enclosing declarations using provider enclosing ranges or syntax tree spans; module-level references attach to synthetic scope. Ignore external targets for internal graph projections but retain provenance. Decode definition/import/read/write roles when populated; never assume role bit availability. Derive Call/Reach/Write from syntactic context only when target resolution and access evidence are sufficient; label derivation explicitly. Do not infer mutation from a method name.

SCIP may omit implicit operators, some macro/trait relationships, access roles or precise owner ranges. Prove coverage per producer/version/fixture, not from the schema alone. Keep source manifest, toolchain and environment provenance in a separate trusted envelope; raw SCIP files alone are insufficient to establish exact snapshot and context.

### 5.3 Rust provider: rust-analyzer

**Phase A:** consume rust-analyzer's native SCIP exporter on a trusted isolated workspace.

```sh
rust-analyzer scip . --output rust.scip
```

Verify command options against pinned binary. Current exporter may run Cargo build scripts and proc macros: NEVER run raw SCIP collection against an untrusted PR outside the isolated execution boundary in section 12. For restricted mode, use a custom safe loader/worker or import pre-generated trusted facts.

**Phase B:** build a pinned native worker based on rust-analyzer's `hir`, `ide`, `ide-db`, `syntax`, `load-cargo`, `project-model` (published `ra_ap_*` equivalents where suitable). Investigate `StaticIndex::compute` for bulk traversal and `Semantics` for richer resolution, including field and method resolution. Check actual versions/signatures before implementation. Use Cargo workspace and crate graph; deliberately select features, target and cfg. Construct logical modules including inline modules, `mod.rs`, `#[path]`, re-exports, crate roots and visibility scopes. Map struct/enum/trait/impl ownership and distinguish inherent methods, trait definitions, concrete dispatch where established and uncertain dynamic dispatch. Group a type's inherent methods with its declaration; represent trait implementations separately with explicit relationship edges rather than conflating all trait implementors into one node.

For fields, resolve actual declaring struct; collect assignment, compound assignment, mutable/shared borrow, nested access and method calls with known receiver type. Public DTOs and deliberately exposed tuple structs are not automatically violations. Track macro-expanded locations only when traceable to repository source; classify generated/implicit edges separately. Unexpanded macros or missing build output are partial coverage. Rust-analyzer's HIR is configuration-specific and its crates are not a long-term stable embedding API; isolate pins and test against upgrades. Do not write a Rust type resolver.

### 5.4 TypeScript provider: tsrs

Use Oxc's `tsrs`, Rust port of TypeScript 7 compiler/language server. Its 7.1 product release is stable as of December 18, 2026, but upstream docs still mark several programmatic symbol queries as partially verified. The native crates include `tsrs_parser`, `tsrs_binder`, `tsrs_checker`, `tsrs_compiler`, `tsrs_module`, `tsrs_vfs`, `tsrs_api`. Investigate exact distribution/version/toolchain support. Do not require Node.js to run Slop Gate. Existing package-manager-installed dependencies/types may be needed as read-only analysis inputs.

Preferred integration: pinned standalone tsrs native binary using `--api` with a Rust client (protocol verified against upstream) and batch symbol-at-position queries, or a separately pinned Rust worker using compiler crates. Prototype the batch API first; if it cannot produce declarations/member facts, implement a worker around its checker/binder APIs. `--lsp -stdio` is an alternative for navigation prototyping, not the default whole-project solution if thousands of individual queries are needed. Do not simply parse diagnostic output.

Use full tsconfig/project references, workspace package roots, .ts/.tsx, path aliases, package exports and type/value namespaces. Match reference symbols to original declarations through import aliases/barrels, preserving import and re-export facts separately. Resolve member references via receiver types. Canonicalize overloads and merged declarations; recognize arrow/function expressions as declarations in semantic graph where applicable without modifying existing structural metrics. Preserve coverage for unresolved/union/any/indexed/dynamic properties, JS files outside declared scope and external library stubs.

For ts-invariants parity, use its RunQueue fixture and expected module cycles, tangles, field leaks and shallow interfaces. Compare resolved graph facts and findings with the reference implementation where semantics overlap. Upstream ts-invariants is a calibration oracle, not a runtime dependency. A basic Oxc lexical analyzer can supplement access context; it cannot substitute for type-resolved member references.

Use a reproducible checker configuration; do not enable speed modes that change semantic results without repeatability tests. Pin exact compiler and context in the fact manifest.

### 5.5 Python provider: Pyrefly

Use Meta's Rust-native Pyrefly (MIT) as primary analyzer. It solves module exports, bindings and types and currently provides native SCIP output:

```sh
pyrefly check --report-scip python.scip
```

Use configured project environment and read-only installed dependencies/stubs. Pyrefly can emit an index even when type errors make its exit nonzero: distinguish valid output with type diagnostics from failure/incomplete output using the pinned tool's contract, not exit code alone. Validate scope, provenance and expected documents. One-shot SCIP export is not watch mode; do not claim incremental SCIP updates.

Resolve relative and absolute imports, `src/` layouts, packages and `__init__.py` re-exports, namespace packages, import aliases, star imports where resolved, conditional imports, platform/Python version, external stubs. Distinguish `TYPE_CHECKING` and annotation references from runtime dependencies, including postponed annotation semantics where supported. Classify owner/type for member accesses, `self`, class methods, properties and forwarding getters. Use syntax plus resolved symbols to detect write and reach, not underscore heuristics alone. Preserve Dynamic/Any/ambiguous facts and mark known reflection/monkey patch limitation; no invented concrete receiver.

If SCIP lacks needed access or owner facts, build a version-pinned native Pyrefly adapter using its module/binding/state/solver information, or use its LSP for bounded queries. Verify actual APIs first, avoid maintaining a fork unless necessary. Do not require Python interpreter execution of candidate modules. A trusted Python interpreter may be used for environment discovery only in isolation; pass a captured explicit dependency environment wherever possible. Do not run `setup.py`, application imports, framework hooks, package installation or arbitrary scripts.

Dataclasses, named tuples, Pydantic/ORM models and public records can expose data legitimately. Model structural records separately from behavioral classes. Treat dynamic features as limited static coverage, not defects by themselves.

Astral ty is an optional future provider (Rust, fine-grained incremental analysis, supported LSP references/call hierarchy; internal Rust crates unstable). Do not implement ty for this milestone.

### 5.6 Native distribution

Use trusted preinstalled/pinned native executables and independently compiled workers, with documented checksums/install instructions. Default build/install remains lightweight. Feature flags or companion binaries may embed providers later. Record supported OS/architecture per provider; unsupported targets must degrade explicitly, not silently. Existing release targets continue to build structural-only. Track compiler license notices, dependency audits, toolchain minimums, binary sizes and build time.

---

## 6. Logical graph model and projections

Represent a directed multigraph of typed reference evidence. Deduplicate identical occurrences; topology uses distinct directed endpoints; retain site counts for evidence and metrics. Create the following projections from the same validated facts:

1. **Module runtime graph:** edges arising from positively classified runtime imports/accesses/calls, excluding pure type-only references; exclude self edges. Distinguish edges known to be dynamic/conditional. This is a static dependency graph, not a proof of runtime execution order.
2. **Module knowledge graph:** includes type/value and declaration dependencies, explicitly labeled. Default module-cycle-growth checks this projection for architectural coupling, with policy-selectable runtime projection. Report the chosen graph; never mix the two silently.
3. **Declaration knowledge graph:** directed edges between canonical semantic declarations or grouped things. For tangle analysis, group members/inherent methods under owner where appropriate; exclude synthetic module-scope nodes and self edges; ignore local variable-to-variable noise by mapping uses to containing architectural declarations. Preserve the underlying member-level graph for field analysis.
4. **Access graph:** source owner/declaration -> target field/property with access mode, sites, module and provenance.
5. **Interface graph:** operation membership in a module and actual external consumers, including wrapper and re-export resolution.

Internal nodes belong to the selected repository/project; cross-project first-party relationships may be measured in an explicitly named workspace graph, separate from sibling-module analysis. External dependencies are outside cycle/tangle graph by default, while their resolution may be required to resolve first-party accesses. Tests, fixtures, mocks and generated files are exclusions only via trusted policy. Retain test/layout facts separately; exclude tests as consumers/targets of production architectural rules by default. Include root/project logical modules, not arbitrary package manager directories.

### 6.1 Hierarchical module cycles

Match ts-invariants' intent for sibling modules: project each inter-module edge to the immediate children under the modules' least common ancestor; do not create a sibling cycle purely from parent-to-child references. For TypeScript, map `dir/index.ts` to directory module; for Python, `dir/__init__.py` to the package; for Rust use logical modules rather than path assumptions. Barrel/re-export edges must not be double-counted as independent dependencies when they merely alias an underlying definition. Keep separate initialization/import edges as appropriate.

Compute SCCs using Tarjan, Kosaraju or equivalent bounded deterministic algorithm, O(V+E) per graph. Avoid recursive stack overflow. Canonically sort vertices, adjacency and components. Produce deterministic cycle witnesses by selecting the lexicographically smallest newly implicated edge and a deterministic shortest return path (when available); list all component members separately. Cap displayed witnesses, not underlying measurement; never enumerate all simple cycles.

---

## 7. Differential semantics

Core principle: **existing debt is not a new violation**. Both snapshots must have comparable policy, projection, provider/context and adequate coverage. Evaluate full relevant graph, not merely changed functions or changed lines. A new export, deleted module or changed config can re-resolve references in untouched files. Reconstruct candidate semantic graph from authoritative full-candidate facts; later incremental collection must invalidate all affected semantic dependencies, and demonstrate parity with cold collection.

Match normalized identities and rename mappings before diff. Compute base and head edges, component partitions, interface sets and access sets. Record introduced, worsened, unchanged, improved and removed conditions for audit/history. `check` reports introductions/worsenings only. `scan` reports absolute conditions; `history` reports metrics and coverage. Avoid reporting unrelated historical violations.

For cycles, a component with at least two distinct nodes is cyclic. Let each head component C intersect base SCCs B_i (acyclic vertices count as singletons); unmatched new vertices also count as singletons. Count newly mutually reachable unordered pairs without enumerating them:

```text
new_pairs(C) = choose(|C|, 2) - sum_i choose(|C ∩ B_i|, 2)
choose(n,2) = n*(n-1)/2
```

Use checked arithmetic. This catches new cycles, enlargements, merges and reorganizations of SCCs, even when the number of cycles falls. A new internal edge in an already cyclic component is separately measured, since pair counts may remain unchanged. Internal-edge count includes distinct endpoint pairs, not sites. Compare stable edge identities and report new edges, never penalize changed line offsets alone. A component split/removal is an improvement only if coverage is adequate. No global cancellation of a worsening by improvements elsewhere.

Attribution: select primary causal new/changed edge or declaration using diff evidence; if edge changed due to re-resolution in an unmodified file, explain the triggering changed configuration/source and point to both the changed cause where known and the unchanged site. If no direct cause established, report scope and treat as regression evidence, not a false claim of causality. Preserve deterministic finding order.

---

## 8. Architectural rules

All new rules are individually configurable OFF/WARN/ERROR, with strict schema validation. Defaults OFF, recommended initial profile WARN. Thresholds below are launch hypotheses, not certified quality cutoffs. Make metrics visible; do not synthesize a universal slop score.

### 8.1 `module-cycle-growth`

Input: module graph under selected projection and scope. Detect any head sibling SCC with new_pairs > 0. Detect added distinct internal edges in matched existing cyclic components as a separate breach, configurable. For new/head-only components report all relevant members/witness. Absolute scan reports SCCs with ≥2 members. Default configured threshold: zero newly mutually dependent pairs; report any new internal edge. Use evidence from graph adjacency and actual reference locations. Deleting dependencies cannot by itself create new graph edges, but re-resolution can.

### 8.2 `module-coupling-growth`

For each module, count distinct outgoing and incoming internal module dependencies, C_e and C_a. Compare added sets as well as net change; report new outgoing edges when their count exceeds max_new_edges_per_module (initial 3). Optionally report fan-in growth separately (disabled by default; high fan-in may indicate good reuse). Include before/after counts, added/removed sets, projection and sample sites. Do not mistake every import from an external library for an internal coupling edge. Absolute audit uses max_outgoing (initial 12). Do not claim a threshold implies a design defect.

### 8.3 `tangle-growth`

Use declaration knowledge graph grouped by owner. Report an SCC of ≥2 things spanning ≥2 modules or containing > most_in_mind (initial 7) things. Unlike sibling modules, parent/child declaration cycles can be tangles. Compare new qualifying components, threshold crossings, new mutually dependent pairs, module span growth and new internal edges. Report new qualifying tangle or enlargement even if aggregate repository SCC count decreases. Same-module mutual recursion below threshold is not a finding by itself; skip self recursion. Optionally enforce configurable tangle component growth tolerance, default zero.

Measure repository and per-project tangled function mass: unique linked structural functions in qualifying components, summed once even if multiple projections/owners exist. M(f)=CC(f)*sqrt(SLOC(f)); use existing FunctionRecord.mass. T = sum tangled mass, E=T/total eligible mass (zero if denominator zero). Report both absolute T and E; a ratio alone can be gamed by adding unrelated code. Graph facts may include functions not represented by Tree-sitter; disclose mass-join coverage, never assign invented complexity. Initial delta thresholds for optional aggregate warning: +8% absolute mass over nonzero base (base=0: report any positive growth above configurable min absolute mass), +0.08 ratio points when T also increases. Treat aggregate metrics advisory until calibrated; individual tangle regression still enforced according to severity.

### 8.4 `module-depth-erosion`

For a module m, classify operations with resolved external consumers as shown; only classify remaining operations as hidden when relevant use coverage establishes absence of external use. Track declared/exported API as a separate metric (unused public API is still surface). Attribute forwarding wrappers to their final underlying function where confidently proven; resolve cycles/bounded chains without assuming a target. Do not count wrappers as both independent exposed functionality and hidden behavior. Exclude constructors/test operations from depth counts where analogous to ts-invariants. Group operations by owner and associated types; free functions may be their own thing. Avoid redundant pass-through directory reporting.

Define W=number of distinct externally used operations, H=number hidden; shallow predicate W>7, W>=H and (more than 7 things shown OR a single thing shows more than 7 operations). Limits configurable. A head module triggers on newly shallow status or worsening existing shallow state: W increases, H falls, or shown owner width increases beyond configured tolerance. Also warn on significant interface growth (initial max +20%, min absolute +2) AND depth decline (>15% of base), even before shallow threshold. If base W=0, use absolute delta, not division by zero.

Track hidden structural mass M_h, exposed mass M_e and D=M_h/(1+W); mark D unavailable if necessary join/coverage missing. D is an experimental secondary measure, never sole gate condition. Do not reward additions of needless internal complexity. Report concrete added consumers/operations, removed hidden operations, widths, ratios and evidence. Treat unused exported symbols separately from actual cross-boundary use.

### 8.5 `encapsulation-erosion`

Detect new externally written fields or new reach into representation, including access via confidently resolved forwarding getters. Pure reads of a field value are not leaks by default. An owner is a behavioral abstraction if it has methods using its own state and evidence of protected/owned state; allow explicit trusted exclusions for DTOs. For parity with ts-invariants, consider subclasses and same-tangle entities insiders in optional compatibility mode. For differential Slop Gate policy, do NOT allow a growing tangle or exposing all remaining fields to erase a detected leak. Preserve baseline protected-owner classification in the matched candidate (unless approved exemption); same-tangle membership is not a blanket default exemption. Rust visibility scopes and trait relationships; Python record conventions; TS private/protected semantics are language-specific. Prefer only verified owner/target/access evidence.

Deduplicate by stable external consumer declaration -> field -> access class; track source sites separately, using structural evidence to match modified/moved occurrence where possible. New consumer or new access class is a regression; repeated copies in same consumer may be configured as site-growth warning. Default thresholds zero newly external writers or reach relationships. Mutation of exposed object is not automatically a write to the field; use Reach. Attribute forwarded getters when the implementation returns backing representation (not a copy/derived value). Unknown accessor behavior is unknown.

### 8.6 `wide-directory` and `long-file`

These require no external semantic provider. Count distinct immediate child source files and directories containing included source, using selected snapshot (exclude dependency/generated dirs and maintain documented test layout policy). Ignore repository root by default; use physical layout rather than language logical modules. Initial max_children=15, max_lines=2000. Physical lines include comments/blank lines; specify final EOF behavior and CRLF normalization in tests. Report absolute threshold breaches in scan, threshold crossing or growth beyond an already breached limit in check, not unrelated old violations. Directory findings should point to added child file as primary location when possible, and carry actual directory identity.

---

## 9. Policy, findings and user-facing behavior

Proposed additive TOML schema (all shown severities deliberately opt in, not defaults). Adapt existing rule names and strict deserialization conventions.

```toml
version = 1

[architecture]
projection = "knowledge" # knowledge | runtime
exclude_tests = true
exclude_generated = true
most_in_mind = 7
incomplete_warning = "report" # report | fail; error rules always fail on required incomplete coverage

[rules.module_cycle_growth]
severity = "warn"
max_new_mutual_pairs = 0
max_new_internal_edges = 0

[rules.module_coupling_growth]
severity = "warn"
max_new_edges_per_module = 3
max_outgoing = 12

[rules.tangle_growth]
severity = "warn"
max_new_mutual_pairs = 0
mass_growth_limit = 0.08
ratio_growth_limit = 0.08

[rules.module_depth_erosion]
severity = "warn"
max_interface_growth = 0.20
min_new_operations = 2
max_depth_decline = 0.15

[rules.encapsulation_erosion]
severity = "warn"
max_new_external_writers = 0
max_new_reach_relationships = 0

[rules.wide_directory]
severity = "off"
max_children = 15

[rules.long_file]
severity = "off"
max_lines = 2000

[[suppressions]]
rule = "module-cycle-growth"
path = "src/legacy/bridge.rs"
reason = "Approved migration bridge; remove after the compatibility boundary is retired."
```

Ensure all numbers are finite, within meaningful bounds; integer limits checked; unknown rule/enum/field errors. Suppressions follow existing exact-path/line contract; architecture adds optional stable subject/evidence fingerprint only if desired as an additive validated extension. A reason is mandatory. A suppression can silence a finding but not hide metric changes, or waive provider failures. Protect policy from the candidate. Keep execution mode, provider binary path, resource limit overrides and sandbox controls outside untrusted project config.

Findings use stable hyphen-separated rule IDs, severity, repository path/line, explanation, stable fingerprint, base/head metrics, changed-reference evidence, affected scopes, provider/projection and coverage. Fingerprints exclude lines, display order/timestamps and ephemeral graph IDs. For SCC one finding per changed component/condition, deterministic evidence ordering and cap. Carry multi-location related evidence through a new architecture-specific report with typed evidence; adapt legacy `Finding.properties` to preserve current consumers and enrich SARIF relatedLocations/codeFlows where possible. Do not use absolute paths or raw tool logs as findings.

Example:

```text
warning[module-cycle-growth] src/storage/repository.ts:42
  New mutually dependent modules: services, storage
  Projection: knowledge; TypeScript project: apps/api
  Base: separate components
  Head: 2-node strongly connected component; new mutual pairs: 1
  Introduced edge: storage -> services at src/storage/repository.ts:42
  Witness: storage -> services -> storage
  Related: src/services/order.ts:7
  Evidence: resolved reference; scope coverage complete
  Review: consider introducing a shared interface or inverting the dependency.
```

Suggestions are optional deterministic hints, not mandatory prescriptions.

---

## 10. Artifacts, API, CLI and agent integration

### 10.1 Architecture sidecar v1

Create `ArchitectureIndex`, independent from existing structural index formats, including exact source snapshot fingerprint and optional resolved Git OID, canonical graph/facts and file manifest, policy/analyzer fingerprint, provider/context manifests, metric join fingerprint, completeness, schema/protocol versions and canonical content hash. Include sufficient source-identity metadata to validate against the exact captured input, not full source bytes. Mark partial indexes incomplete; never reuse incomplete baseline as complete. On invalid schema/context/policy/version, require rebuild, not implicit conversion. Cache keys include exact source and context identity. Write atomically via temp file on same filesystem; no trusted artifact writes to candidate tree. Validate byte limits before deserialization.

### 10.2 Pure library interfaces

Add a separate architecture module/public API, maintaining existing `build_index` and `evaluate`:

```rust
pub fn build_architecture_index(
    snapshot: &SourceSnapshot,
    structural: &SnapshotIndex,
    policy: &Policy,
    semantic: &[SemanticFactBundle],
    cancelled: &AtomicBool,
    limits: &ArchitectureLimits,
) -> Result<ArchitectureIndex, ArchitectureError>;

pub fn evaluate_architecture(
    base: &ArchitectureIndex,
    head: &ArchitectureIndex,
    manifest: &ChangeManifest,
    policy: &Policy,
    cancelled: &AtomicBool,
    limits: &ArchitectureLimits,
) -> Result<ArchitectureReport, ArchitectureError>;
```

These signatures are design targets. Use existing error conventions; opaque validated types may be preferable. Provide additive combined evaluation helper with existing EvaluationReport and ArchitectureReport rather than mutate existing public structs in place. Pure functions accept evidence from caller, never discover environment or launch workers. No mutable global state. Support cancellation and bounded computation; incomplete results carry explicit reasons, not invented empty success. Reuse snapshot IDs/hash and checked rename mappings. Attach architecture evidence to a new combined report version while keeping existing report schema 1 when structural-only.

### 10.3 Proposed CLI

Add explicit collection and architecture indexing commands; no provider startup in a normal structural-only check.

```sh
# Proposed collection command: host materializes exact snapshot safely.
# --provider repeated or auto from explicitly provisioned trusted providers
slop-gate semantic export --ref "$BASE" \
  --provider rust-analyzer --provider tsrs --provider pyrefly \
  --output base.facts.json

slop-gate semantic export --ref "$HEAD" \
  --provider rust-analyzer --provider tsrs --provider pyrefly \
  --output head.facts.json

slop-gate index --ref "$BASE" --output base.json
slop-gate arch-index --ref "$BASE" --facts base.facts.json \
  --index base.json --output base.arch.json

slop-gate check --base "$BASE" --head "$HEAD" --index base.json \
  --architecture-index base.arch.json --semantic-facts head.facts.json \
  --format sarif
```

Provide `semantic import-scip` with trusted manifest and explicit source/ref to normalize pre-generated SCIP; never let raw SCIP silently stand in for source-bound facts. Enable provider subset based on actual languages and policy; absent language is inapplicable. If only layout rules are enabled, semantic facts need not be supplied. The `index` and `check` commands under architecture mode use the same trusted policy bytes; add `--policy` explicit trusted override if necessary. No HEAD/candidate fallback. Existing flag combinations retain behavior in structural-only mode.

`scan --ref/--working-tree --semantic-facts ...` evaluates absolute architectural violations; optional `--path` filters reported evidence AFTER full graph construction, not graph vertices. `--top` cannot affect exit status or completeness. `history --architecture-index-dir ...` may use cached per-revision sidecars; if absent, explicitly report not collected, never launch providers for each commit implicitly. Add architecture history metrics, schema, documentation and tests in final phase.

For coding agents, host captures candidate SourceSnapshot, reuses trusted baseline, collects new semantic facts in bounded isolated provider worker, builds head index and returns typed result. Gate decisions remain independent of agent. Never bless baseline automatically after a rejected candidate.

---

## 11. Completion, exit status, resource control

Legacy structural behavior remains unchanged. Architecture-enabled reports distinguish:

* Complete with no error-severity findings: exit 0.
* Complete with error-severity regression: exit 1.
* Invalid/untrusted/incompatible input, malformed artifact, provider operational failure preventing required analysis, or incomplete required analysis for any ERROR rule: exit 2 (takes precedence; still emit reliable known findings with completeness info).
* A WARN-only rule with partial/not-supported relevant coverage may yield exit 0 only with explicit incomplete status, prominent warning and machine-readable aggregate/per-rule coverage; if policy selects fail, exit 2. Missing required provider facts for an enabled semantic rule are explicit configuration/operational error, not success. Intentional exclusion/inapplicable language is distinct from failure.
* A cancellation or exhausted budget cannot appear as a successful completed analysis. Caller may inspect partial observations; CI treats required incomplete analysis as failure.

Introduce ArchitectureLimits separately from existing ResourceLimits: max bundled bytes, source bytes, projects, files, declarations, references, graph edges, occurrences per symbol/scoped witness display, elapsed wall time (host), worker output bytes, memory/process constraints (host). Defaults documented and measured; allow explicit trusted override. Avoid unbounded pair enumeration; use linear SCCs and set differences. Check cancellation between collection chunks, validation phases and graph traversals; worker host enforces wall/memory and terminates process tree. Report budget reason and scope. No lossy prefiltering of actual graph edges just to fit a finding presentation cap. On resource exhaustion, mark incomplete.

---

## 12. Security and reproducibility

Semantic collection changes the execution threat model. Source can be adversarial and providers may execute build tools.

1. Base and head must be captured from exact immutable revisions (or caller-owned snapshot bytes) including manifests/config, file modes, symlinks, submodules as metadata. Do not follow symlinks outside captured roots, honor Git ignored rules for working-tree mode, and never invoke candidate hooks. Validate paths before materialization; reject traversal, absolute paths, duplicate paths, platform case-collisions and unsupported entries explicitly.
2. Collect using a dedicated unprivileged process/container with read-only snapshot and dependency cache, empty writable temp/output directory, network disabled, no credentials/SSH tokens, limited CPU/memory/time/processes. Deny arbitrary host filesystem access; never run untrusted provider binary. Configure sandbox via trusted CI or caller. Merely using a subprocess is NOT a sandbox. If required isolation is unavailable, refuse full semantic execution on untrusted candidates.
3. Restricted default: Rust build scripts off, proc macros off; no package installation, no Python candidate imports, no Node package scripts/plugins, no fetching dependencies. Do not assume rust-analyzer's raw SCIP CLI meets these restrictions; verify pinned behavior and use controlled loader or trusted pre-collected facts. Resolve with pre-provisioned locked dependency context installed by trusted tooling, not PR-supplied executable scripts.
4. Full semantic mode explicitly authorized: execute necessary build scripts/proc macros only inside isolated no-secret/no-network environment, with captured outputs manifest. Cargo metadata/project loading can have effects; verify actual calls. Candidate changes to lockfiles/config may cause unresolved dependencies or alter semantic context; distinguish intentional source/config change from incompatible toolchain/environment. Never treat changed dependency environment as comparable without disclosure and trustworthy comparable scope.
5. Pin provider version/checksum/toolchain; prohibit implicit tool version upgrades. A context compatibility fingerprint includes invariant environment and policy; input-specific manifest includes revision-specific project config/dependency graph. Evaluate config changes within comparable analysis mode by rebuilding affected graph, not by suppressing the comparison. If different dependencies obscure resolution, mark impacted comparisons incomplete.
6. Trusted base artifacts and facts live in controlled CI storage keyed by exact commits and policy/environment/version. Head cannot replace them. Fact provenance is authenticated by producer/storage or verified against trusted host, not just self-reported hashes.
7. Reject malformed fact payloads safely; bound decompression/Protobuf recursion and repeated fields. No raw source or secrets in diagnostics beyond bounded relevant locations/names; sanitize terminal control characters, paths and SARIF output. Audit third-party licenses and advisories.
8. Demonstrate determinism with repeated cold runs and reordered file input; canonical facts and findings should be identical under declared inputs. If upstream scheduling changes facts, pin a deterministic mode or classify provider as unsuitable for blocking until fixed.

## 13. Testing and reference vectors

Implement the following as executable fixtures/tests, not just documentation. Separate pure graph unit tests (no external tools), fake-worker contract tests, provider golden tests, and opt-in real repository integration tests. Default `cargo test` must not download tools, install packages or depend on a live language server. Integration test failures are visible in the dedicated CI jobs; skipped tools must be explicitly identified.

### 13.1 Deterministic graph vectors

Notation: A→B represents a distinct directed internal edge; source-site changes alone do not change topology. All vectors assume adequate scope coverage and default zero new-cycle-pair tolerance.

| ID | Base graph | Candidate graph | Required result |
|---|---|---|---|
| G01 | A→B, B→C | Add C→A | One new cyclic SCC {A,B,C}; new_pairs=3 |
| G02 | A↔B | A↔B plus C→A | No cycle growth; C only points into SCC |
| G03 | A↔B | Add B↔C | One expanded SCC; new_pairs=2 |
| G04 | A↔B, C↔D | Add B→C, D→A | One merged SCC of four; new_pairs=4, even though component count falls |
| G05 | A→B→C→A | Add A→C | Existing three-node SCC; new_pairs=0; one new internal edge |
| G06 | A↔B, C↔D | Remove B→A; retain C↔D | No regression, one improvement |
| G07 | A↔B | Rename A to X with validated rename map | No regression solely due to rename |
| G08 | A→B | Same edge, reference shifted +50 lines | No topology regression |
| G09 | A→B | A↔B, base graph unknown/incomplete for B | Observation, not proven delta; incomplete rule coverage |
| G10 | A→A | A→A | Self recursion alone is not a cycle violation |
| G11 | A in parent, B in child; mutual references | Same topology | No sibling cycle; declaration tangle can qualify |
| G12 | Feature X: A→B; feature Y: B→A; mutually exclusive | Same contexts | Never fabricate a cycle by union of incompatible contexts |
| G13 | A→B type-only | Add B→A type-only | Knowledge-cycle finding; no runtime-cycle finding |
| G14 | A→B | Candidate maps B to C due to changed alias config, source A untouched | New A→C fact considered; diff cannot filter it out |
| G15 | A→B and A→C | Remove A→B, add A→D | Net fan-out unchanged; added-edge count=1 |

Use property tests for SCC partition correctness versus a small independent reachability oracle. Check new_pairs against brute force on small graphs, including unmatched nodes, rename and splits. Verify deterministic sorted witnesses under random insertion order, edge/site deduplication and checked-overflow paths.

### 13.2 Metric and rule vectors

| ID | Base → head | Expected |
|---|---|---|
| M01 | 4 outgoing dependencies → 8, four new; limit=3 | Coupling warning |
| M02 | 4 outgoing → 4, all four replaced | Coupling warning despite no net growth |
| M03 | Module shown=7, hidden=7 → shown=9, hidden=7; eligible thing width >7 | Newly shallow finding |
| M04 | Shown=9, hidden=12 → shown=14, hidden=12, eligible width >7 | Interface regression; D declines if hidden mass unchanged |
| M05 | Shown=9, hidden=3 → unchanged | Audit finding, no check regression |
| M06 | Shown=9, hidden=3 → shown=9, hidden=2 | Existing shallow worsens |
| M07 | Replace one exposed method with forwarding wrapper to same method | Underlying operation width unchanged |
| M08 | Add many unused wrappers or private dummy functions | Do not let them eliminate justified interface growth; hidden mass alone cannot clear finding |
| M09 | Existing field leak owned by Q; new outside consumer | New external reach relationship |
| M10 | Same consumer now writes field instead of read-only value use | New write relationship |
| M11 | Getter returns backing collection; outside mutator reaches getter result | Reach relationship if forwarding verified |
| M12 | Getter returns copy/derived value | Not a proven leak |
| M13 | Leak owner loses last protected field, outside leak persists | No automatic clearing due to owner reclassification |
| M14 | New mutual tangle makes old outside writer a tangle member | Default policy does not erase leak |
| M15 | 15 directory children → 16 | New wide-directory finding |
| M16 | 16 children → 17, max 15 | Worsening; 16 → 16 unchanged |
| M17 | 2000 physical lines → 2001 | New long-file finding |
| M18 | 2100 lines → 2050 | Improvement, no check finding; audit finding remains |
| M19 | Tangled mass 100→110, total 200→1000 | Absolute tangled mass growth not concealed by lower ratio |
| M20 | Missing mass join for a semantic arrow function | Explicit metric coverage gap; no fabricated mass |

Ensure syntax-based rules are unaffected, including all existing near-clone risk classifications, block detection, test role handling and structural erosion.

### 13.3 Provider fixtures

Create equivalent small source projects for the three languages, with golden normalized semantic facts. Prefer minimal intentionally compilable/typeable examples; where invalid code is tested, specify expected partial coverage. Include project config and dependency fixtures in repository. Use independently generated base/head snapshots for each case.

**Rust:** Cargo workspace with two crates; inline modules, nested files, `mod.rs`, `#[path]`, re-exports, aliases, tuple/record structs, inherent impls, multiple traits with same method name, associated types, generic and dynamic dispatch, public versus `pub(crate)` versus restricted visibility, field read/write and mutable borrow, forwarding/inherent method, direct recursion, cyclic types/declarations, cfg-exclusive modules, macro_rules-generated references, proc-macro disabled, build-generated include unavailable. Assert resolved trait targets when actually supported, not inferred arbitrary impls. Force a toolchain/config mismatch and reject or mark affected projection incomplete. Include trusted baseline/candidate Slop Gate repo fixture.

**TypeScript:** tsconfig with paths and project references, nested directory barrels, import/re-export aliases, TSX, type-only imports, value/type namespaces, inferred factory return type, same field name on distinct classes, generics/union/any, class inheritance, getter returning field versus copy, mutable collection reach, overloads, merged declarations, free and arrow functions, declaration files, test exclusions. Import/adapt the MIT ts-invariants RunQueue fixture with notices; compare findings under compatibility policy and record divergences where Slop Gate semantics differ. Prove batch API returns actual distinct resolved symbols for matching names in separate classes.

**Python:** pyproject and pinned source layout, relative/absolute imports, namespace package and __init__ re-exports, TYPE_CHECKING imports, annotations, inferred factory return types, same attribute name on different classes, dataclass/data record, property forwarding, tuple/collection reach, static/class methods, inheritance, Protocol/union/Any/dynamic attributes, wrapped/decorated methods, missing stubs and generated/dynamic imports. Verify Pyrefly SCIP indexes all required first-party documents; distinguish nonzero exit with valid output from failed indexing. Check actual role and owner/range coverage; use richer adapter if needed. Include setup/import side-effect canary that must not execute.

**Cross-provider:** normalized source span handling with emoji/non-ASCII, CRLF, final no-newline, Windows path separators and symlink modes; same symbol name in two modules, project overlap and deterministic de-duplication, external stub versus internal declaration, changed package version without spurious identity reset, mixed language repo with one unused provider.

### 13.4 Host, artifact and CLI test matrix

- Round-trip canonical facts and architecture sidecar; byte-identical across insertion order, with stable fingerprints.
- Reject wrong commit/snapshot/hash, stale policy, incompatible analyzer/provider, bad schema, missing source, malformed encoding, duplicate IDs, dangling endpoints, overlapping/mismatched scopes, wrong range encoding, oversized record, malicious path traversal or absolute path, and symlink escapes.
- Reject stale candidate semantic output after source edit or config/dependency change.
- Verify indexes can be reused across multiple candidate snapshots without mutation; parallel callers get same results and no global state.
- Mock worker success, partial, malformed output, stderr flood, timeout, cancellation, process death, unsupported capability, inconsistent version/handshake and excessive payload; enforce resource budgets.
- Test zero enabled new rules with missing providers: normal existing behavior. Enable layout only: no provider needed. Enable semantic rule with missing facts: explicit failure. Partial WARN mode reports incomplete; partial ERROR returns 2.
- Candidate changes policy to OFF, exclusions to all paths, or provider path to untrusted script: no trust bypass.
- Existing CLI exit 0/1/2 contracts and JSON/SARIF snapshots with no architecture rules enabled are retained. For new reports, ensure multiple evidence locations and deterministic fingerprints.
- Full graph comparison with path-filtered display; unrelated old violations do not fail diff gate; warnings/errors remain regardless of --top.
- Restricted-mode canaries for build.rs/proc macro/Python imports/package scripts; no unauthorized execution. Verify offline dependencies and controlled temp writes. Use test sandbox environment, not the user's real credentials/network.
- End-to-end Git test: base index + sidecar built at immutable base; head changes one internal edge; check returns expected warning/error; reindexing same bytes is deterministic.
- End-to-end API test: no repository or provider process; caller-supplied base/head source bytes and facts, complete/incomplete paths, correct rule/coverage and cancellation.

---

## 14. Calibration and performance

Treat new thresholds as hypotheses, not product claims. Use current Slop Gate calibration practices; write `docs/ARCHITECTURE-CALIBRATION-REPORT.md` including exact repos/revisions, provider/toolchain/contexts, hardware and measured results. Use pinned public repositories with relevant languages, plus controlled fixtures and Slop Gate itself. Example candidates: ts-invariants and a moderate TS workspace; Slop Gate plus a representative Rust project; a moderate typed Python project plus a dynamically typed project. Choose actual commits and record feasibility; do not mock them as real measurements.

Measure:

| Dimension | Required evidence |
|---|---|
| Correctness | Ground-truth fixture pass rate, manually reviewed real findings, false positives/negatives |
| Capability coverage | Relevant unresolved/ambiguous sites, missing projects/stubs/macros, access and owner coverage |
| Performance | Cold export, canonicalization, graph evaluation, peak RSS, sidecar bytes, time for repeated candidate runs |
| Determinism | Repeat cold exports ≥3 times, hash canonical facts/reports; input ordering permutations |
| Incrementality | Compare incremental candidate graph/report to cold rebuild across edits to source/config/exports; no performance claim until parity |
| Regression | Existing structural-only tests and benchmarks, default binary size, compile duration, packaging |
| Ergonomics | Useful changed-edge locations, human-readable graph evidence, actionable findings, stable suppressions |

Initial performance objectives (engineering targets, not release claims): linear graph algorithms; no all-pairs materialization; graph evaluation fast relative to provider collection; bounded output and memory. Establish numerical platform-specific targets from initial baseline and publish them before optimization. Do not select thresholds merely to achieve a green benchmark; retain fixtures that demonstrate valid detections.

Sample historical PRs across projects and classify findings into real regression, intended architectural change, legitimate idiom, resolution error and ambiguous. Record per-rule/per-language precision and coverage; do not extrapolate aggregate percentages to populations not sampled. Test anti-gaming moves (wrappers, moving files, adding dummy code, suppressions, broadening public state). Keep defaults OFF and recommended config WARN until calibration supports stronger policies. Promoting any rule to error by default requires separate explicit product decision.

---

## 15. Execution plan, dependencies and acceptance gates

Complete phases as independently reviewable changes. Every phase has a testable exit condition; preserve legacy behavior throughout. Do not mark later phases complete on the basis of pure fixtures alone.

### P0 — Discovery, executable spikes and threat model

- Reconcile current branch/version and existing CLI/API contracts with this spec.
- Run baseline formatting, lint, test, check, package and record results.
- Investigate pinned toolchains and APIs: rust-analyzer SCIP/HIR, tsrs batch API and native worker alternatives, Pyrefly SCIP and richer member/access mechanisms.
- Collect tiny representative index from each engine, inspect actual source identities, ranges, resolution and role population. Record a capability matrix by provider. Identify restrictions around project loading/build scripts and dependency discovery.
- Select precise provider release or commit, implementation path, dependency/license and deployment policy. Use minimal prototype not production fork.

**Gate:** Reproducible commands, actual output evidence for three providers with at least cross-module declarations and references; explicit unresolved risks and supported facts. No unsupported promises about embedding or semantic completeness.

### P1 — Pure architecture fact model and contracts

- Implement schema v1, IDs, manifests, capability/coverage and validation; stable serialization.
- Capture exact full source/input manifest; make graph projections and deterministic SCC algorithm.
- Define architecture sidecar, public additive pure APIs and error/limit types.
- Implement independent fixtures and mock providers; no heavy dependencies default.

**Gate:** G01–G15 and canonicalization/validation tests pass; existing tests/API unchanged; no I/O in pure API; malformed/partial fact packs never silently succeed.

### P2 — Shared SCIP importer and secure provider host

- Implement bounded decoding, range conversions, ID/owner mapping, provenance envelope; source-bound normalization.
- Implement explicit export/import command skeleton, worker handshake/limits/trusted configuration, process cancellation and sandbox integration contract.
- Implement Rust exporter adapter, controlled restricted loader path and Pyrefly SCIP adapter. No implicit tool installation.
- Document restricted/full collection and limitations.

**Gate:** Real Rust and Python fixture graphs from native providers; source identity and coverage validated; security canaries pass; no raw SCIP execution on untrusted head outside sandbox.

### P3 — tsrs provider

- Implement native Rust client for verified batch API or isolated native worker, choosing pathway from P0.
- Resolve full project and symbol/member targets, normalize exact spans and re-exports.
- Compare to ts-invariants reference cases and test aliases/TSX/overloads; explicit coverage for unsupported queries.

**Gate:** Real TS fixture graph, cross-module and member resolution demonstrated without mandatory Node.js; repeatability measured; integration tested on configured supported platforms, fallback/unsupported behavior explicit.

### P4 — Module graph regression rules

- Implement module hierarchy and runtime/knowledge projections; cycles and coupling rules, including optimized pair counting, deterministic witnesses and diff attribution.
- Integrate both CLI and snapshot API path with trusted policy, sidecar, coverage and existing renderers.
- Add layout invariants. Test graph delta, scope filtering and baseline migration.

**Gate:** All module/coupling/layout cases pass for each language; base vs candidate graph regression demonstrated in real provider-backed fixtures and exact Git revisions; existing reports and commands continue to work.

### P5 — Rich semantic facts and declaration tangles

- Extend Rust HIR worker where SCIP lacks traits/member/access; extend Pyrefly beyond SCIP if necessary; implement tsrs rich queries.
- Establish declaration ownership, forwarding, visibility, access classification and limitations; provide capability-specific coverage.
- Implement declaration-group projection, tangle growth and unique structural-mass join; metrics available without fabrication.

**Gate:** Verified multi-module declaration tangles for Rust, Python and TS; same-module recursion behavior tested; mass join coverage known; unsupported rich facts explicitly incomplete (do not mark fully supported until actual evidence exists).

### P6 — Deep modules and encapsulation

- Implement shown/hidden interface graph, owner widths, wrapper/DTO treatment, baseline-sticky abstraction classification, field write/reach rules.
- Tune language semantics while retaining common comparison algorithms.
- Implement typed multi-location reporting, warning-only profile and historical metrics.

**Gate:** M03–M14 and real provider-backed class/struct examples pass in all three languages; unresolved dynamic subjects report incomplete; no tangle-growth or visibility gaming bypass; audit/check behavior consistent.

### P7 — End-to-end integration, UX, docs and CI

- Complete `semantic export/import-scip`, `arch-index`, check/scan/history integration and documentation with executable examples, provider setup, policy, output and migration.
- Add dedicated pinned-provider CI matrix or opt-in workflow, isolated untrusted PR behavior, cache keys, artifact signatures/provenance where needed.
- Ensure default structural installation remains lightweight; test packaged crate/default release targets.
- Add pure and host usage examples for agent-driven uncommitted candidate review.

**Gate:** All mandatory CLI/API/host fixtures pass; three-language mixed repo demo generates actual findings; existing structural suite passes; missing/partial required provider can't produce false clean status.

### P8 — Calibration, incremental validation and release readiness

- Execute real-repo and history calibration; record limits, precision and known gaps.
- Optimize fact reuse and incremental analysis only after comparing to cold full result. At minimum reuse immutable baseline and cached project facts; do not imply incremental provider output if unavailable. If implementing warm overlays, require exact manifest validation and parity.
- Document provider version upgrade procedure, reproducibility matrix, performance, licensing and release caveats.
- Finish all user-guide and roadmap updates; produce short handoff with tests, observed measurements, completed work and remaining limitations.

**Gate:** Supported target and provider matrix published; measured cold/warm performance, repeatability and calibration report; no regressions in existing suite; release checklist satisfied; no publish unless authorized.

### Dependency graph

```mermaid
flowchart TD
    P0[ P0 Spikes ] --> P1[ P1 Fact contract ]
    P1 --> P2[ P2 SCIP + Rust/Python ]
    P1 --> P3[ P3 tsrs ]
    P2 --> P4[ P4 Module rules ]
    P3 --> P4
    P2 --> P5[ P5 Rich graph + tangles ]
    P3 --> P5
    P4 --> P6[ P6 Depth + encapsulation ]
    P5 --> P6
    P6 --> P7[ P7 CI + UX ]
    P7 --> P8[ P8 Calibration ]
```

---

## 16. Definition of done and upstream reference material

**Final acceptance checklist**

- [ ] Native rust-analyzer, tsrs and Pyrefly providers run on documented fixtures and supported environments.
- [ ] Shared typed semantic fact model, verified provenance, separate architecture sidecar and pure API are implemented.
- [ ] Module cycles, coupling, tangles, depth, encapsulation, wide-directory and long-file rules implement differential and absolute semantics.
- [ ] Real provider-backed before/after examples exist for each language and every advertised supported rule.
- [ ] Explicit capability/coverage, safe partial results, trusted policy and operational failure behavior are tested.
- [ ] No mandatory compiler dependencies or provider startup for legacy structural-only users.
- [ ] No claims of complete dynamic language/call resolution, and known gaps are published.
- [ ] Source manifests, deterministic identity, rename handling, graph algorithms, budgets and artifact validation have executable tests.
- [ ] Human, JSON, SARIF and snapshot API reports agree on findings, severities and incomplete states.
- [ ] Security boundary tested with untrusted input and execution canaries; trusted tool/dependency pins recorded.
- [ ] Real-repo calibration and performance report, documentation, examples and handoff are complete.
- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo check`, relevant provider-feature/worker build/test commands and `cargo package --locked` pass (adjust workspace variants where appropriate).
- [ ] No unrelated user changes overwritten or release published.

### Upstream references (verified during planning; implementation must pin exact versions)

This document is standalone: graph semantics, policies, proposed interfaces, phases and required tests are specified above. The links below provide primary implementation evidence and integration references, not missing requirements.

**Existing project**

- Slop Gate repository at reference commit: https://github.com/mrorigo/slop-gate/tree/5207bbe7bfa503514f55decad344b397340fdfca
- Structural and snapshot API source: https://github.com/mrorigo/slop-gate/blob/main/src/api.rs
- CLI and rule engine: https://github.com/mrorigo/slop-gate/blob/main/src/cli.rs ; https://github.com/mrorigo/slop-gate/blob/main/src/gate.rs
- Existing roadmap: https://github.com/mrorigo/slop-gate/blob/main/ROADMAP.md

**Architectural reference implementation**

- ts-invariants (MIT): https://github.com/QAdottech/ts-invariants
- Model: https://github.com/QAdottech/ts-invariants/blob/main/src/model.ts
- Semantic indexing: https://github.com/QAdottech/ts-invariants/blob/main/src/buildModel.ts
- Invariants: https://github.com/QAdottech/ts-invariants/tree/main/src/invariants

**Rust**

- rust-analyzer architecture: https://rust-analyzer.github.io/book/contributing/architecture.html
- HIR semantic API: https://docs.rs/ra_ap_hir/latest/ra_ap_hir/struct.Semantics.html
- Cargo loader: https://rust-lang.github.io/rust-analyzer/load_cargo/index.html
- SCIP exporter: https://github.com/rust-lang/rust-analyzer/blob/master/crates/rust-analyzer/src/cli/scip.rs
- Example SCIP coverage limitations: https://github.com/rust-lang/rust-analyzer/discussions/21124

**TypeScript**

- tsrs release announcement (December 18, 2026): https://oxc.rs/blog/2026-12-18-tsrs-7-1
- Repository and license: https://github.com/oxc-project/tsrs
- Programmatic API and compatibility evidence: https://github.com/oxc-project/tsrs/blob/main/docs/NODE_API.md
- LSP support: https://github.com/oxc-project/tsrs/blob/main/docs/LSP.md
- Compiler and API crates: https://docs.rs/tsrs_compiler/latest/tsrs_compiler/ ; https://docs.rs/tsrs_api/latest/tsrs_api/
- Complementary lexical analyzer: https://docs.rs/oxc_semantic/latest/oxc_semantic/

**Python**

- Pyrefly repository: https://github.com/meta/pyrefly
- Architecture: https://github.com/meta/pyrefly/blob/main/ARCHITECTURE.md
- SCIP command and limitations: https://pyrefly.org/en/docs/scip/
- Optional ty backend: https://docs.astral.sh/ty/
- ty Rust crate stability policy: https://docs.astral.sh/ty/reference/versioning/
- ty LSP capability list: https://docs.astral.sh/ty/features/language-server/

**Interchange**

- SCIP protocol: https://github.com/scip-code/scip/blob/main/scip.proto
- SCIP reference documentation: https://github.com/scip-code/scip/blob/main/docs/scip.md

---

**Implementation principle:** Slop Gate owns the definition of architectural regression. Language analyzers own language semantics. The host owns execution trust. Do not compromise any of these boundaries to obtain a superficially green quality gate.

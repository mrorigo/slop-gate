---
name: slop-gate
description: Install and run Slop Gate for deterministic Rust, Python, and TypeScript/TSX code-quality and semantic architecture checks in an agentic repository workflow. Use when an agent needs to create a baseline, export or import semantic facts, evaluate commit-to-commit structural or architectural changes, scan a revision or working tree, or interpret gate results.
---

# Slop Gate

Use Slop Gate to detect newly introduced function growth, near-clones, Rust lint
suppressions, Rust unsafe surface, Cargo production/build dependency surface,
Rust structural erosion, and (opt-in) **semantic architectural regressions** and
**physical layout growth** across Rust, Python, and TypeScript/TSX.

Near-clone findings are reported at two scopes. `whole-function` compares
complete functions within the same language. `block` is function-independent: it
locates the same contiguous run of statements inside two different functions,
which is how a byte-identical block inside two large functions is caught at all.
Each finding carries `clone_scope`, `clone_risk` (`high`, `medium`, `low`),
`left_role` and `right_role` (`test`, `accessor`, `constructor`, `general`), and
`same_file`. Triage `high` before `medium`, and treat `low` as usually
acceptable. A clone-family summary reports `duplicate_mass` as recoverable mass,
which is the family total minus its largest member.

Use `history` to inspect erosion across a bounded first-parent commit window.
History JSON includes deterministic top-contributor paths, qualified names,
lines, complexity, and mass. `check` attributes erosion findings only to
high-complexity functions whose source ranges intersect added head lines. The
`index`, `arch-index`, `semantic`, and `check` commands evaluate immutable Git
revisions. The `scan` command can also inspect uncommitted working-tree edits.

## Language & rule coverage

- **Structural rules**:
  - Rust: `function-mass`, `near-clone` (whole-function + block), `lint-suppression-growth`, `unsafe-surface-growth`, `dependency-surface-growth`, `structural-erosion`.
  - Python (`.py`) and TypeScript (`.ts`, `.tsx`): `function-mass` and same-language `near-clone`.
- **Opt-in semantic architecture rules** (all default `off`; Rust via `rust-analyzer`, TypeScript/TSX via standalone `tsrs`, Python via standalone `pyrefly`):
  - `module-cycle-growth`, `module-coupling-growth`, `tangle-growth`, `module-depth-erosion`, `encapsulation-erosion`.
- **Opt-in physical layout rules** (default `off`; no semantic provider required):
  - `wide-directory`, `long-file`.

## Prerequisite

Require `cargo` (or a preinstalled `slop-gate` binary) and a Git repository with
the revisions to compare:

```sh
cargo --version
git rev-parse --show-toplevel
```

## Install

If `slop-gate` is not already available, install the published crate:

```sh
cargo install slop-gate --locked
slop-gate --version
```

Installation may need network access. Do not reinstall on every invocation;
reuse the installed binary when it is present.

When `cargo-binstall` is available, use it for a prebuilt release binary:

```sh
cargo binstall slop-gate
slop-gate --version
```

Use `cargo install` when the host target has no published binary archive.

## Add a status badge

For a GitHub repository, copy the reference workflow from
`.github/workflows/slop-gate.yml` into the adopter repository. Add this badge
near the top of its `README.md`:

```markdown
[![Slop Gate passing](https://github.com/<owner>/<repo>/actions/workflows/slop-gate.yml/badge.svg)](https://github.com/<owner>/<repo>/actions/workflows/slop-gate.yml)
```

Replace `<owner>` and `<repo>` with the repository path. The badge reports the
latest Slop Gate workflow status. It is a CI status indicator, not a permanent
claim that the repository contains no duplication or complexity.

Pin `SLOP_GATE_RELEASE` in the copied workflow when reproducible tool
selection matters. The reference workflow verifies the downloaded binary
checksum before running it. Enable the workflow on the default branch before
adding the badge so GitHub can display its status.

## Initialize policy

Create a commented policy file with warning-only structural defaults:

```sh
slop-gate init
```

The command refuses to overwrite `.slop-gate.toml`. Use
`slop-gate init --force` only when replacing the existing policy is intended.

## Agent workflow (structural)

1. Check for `.slop-gate.toml` at the repository root. Respect its rule
   severities, thresholds, and suppressions. A missing policy uses
   warning-only structural defaults and `off` for architectural rules. Do not
   silently change policy to make a check pass.
2. Select immutable commit IDs for `BASE` and `HEAD`. Resolve symbolic refs
   before invoking the tool when the workflow needs reproducibility:

   ```sh
   BASE="$(git rev-parse origin/main)"
   HEAD="$(git rev-parse HEAD)"
   ```

3. Build or reuse an artifact for the exact base commit and current policy:

   ```sh
   mkdir -p .slop-gate
   slop-gate index \
     --ref "$BASE" \
     --output .slop-gate/main.json
   ```

   The artifact is bound to both the commit and policy. Rebuild it if either
   changes. Keep `.slop-gate/` out of commits unless the repository explicitly
   chooses to version artifacts.

4. Evaluate introduced debt using JSON for machine interpretation:

   ```sh
   slop-gate check \
     --base "$BASE" \
     --head "$HEAD" \
     --index .slop-gate/main.json \
     --format json
   ```

   Preserve stdout as the report and capture stderr separately for diagnostics.
   Use `--format sarif` when uploading findings to a code-scanning service and
   `--format human` when presenting a concise developer-facing report.

5. For a repository-wide audit of one revision, use:

   ```sh
   slop-gate scan --ref "$HEAD" --format json
   ```

For a bounded historical erosion view, use:

```sh
slop-gate history --ref "$HEAD" --count 20 --format json
```

For a local pre-commit audit, include working-tree changes:

```sh
slop-gate scan --working-tree --format human
```

## Agent workflow (semantic architecture)

When `.slop-gate.toml` enables semantic architecture rules (or the user asks for
architectural regression checks):

1. Export canonical semantic facts for `BASE` and `HEAD` using an explicitly
   pinned native provider (`rust-analyzer`, `tsrs`, or `pyrefly`), or import a
   pre-generated `.scip` file:

   ```sh
   # Python (standalone Pyrefly; offline, --skip-interpreter-query enforced)
   slop-gate semantic export --ref "$BASE" \
     --provider pyrefly --executable /path/to/pyrefly --provider-version 1.5.3 \
     --project app --output .slop-gate/base.py.facts.json

   # TypeScript/TSX (standalone tsrs; zero Node.js)
   slop-gate semantic export --ref "$BASE" \
     --provider tsrs --executable /path/to/tsrs --provider-version 7.1.0 \
     --project app --output .slop-gate/base.ts.facts.json

   # Rust (requires --isolated-sandbox because rust-analyzer scip may run build.rs)
   slop-gate semantic export --ref "$BASE" \
     --provider rust-analyzer --executable /path/to/rust-analyzer --provider-version 1.99.1 \
     --isolated-sandbox --project app --output .slop-gate/base.rs.facts.json

   # Or import an existing SCIP file bound to an exact commit
   slop-gate semantic import-scip --ref "$BASE" --scip base.scip \
     --language rust --project app --output .slop-gate/base.rs.facts.json
   ```

2. Build the independent `ArchitectureIndex` sidecar v1 for `BASE`:

   ```sh
   slop-gate arch-index \
     --ref "$BASE" \
     --facts .slop-gate/base.rs.facts.json \
     --output .slop-gate/main.arch.json
   ```

3. Run `check` with both baseline artifacts and candidate semantic facts:

   ```sh
   slop-gate check \
     --base "$BASE" \
     --head "$HEAD" \
     --index .slop-gate/main.json \
     --architecture-index .slop-gate/main.arch.json \
     --semantic-facts .slop-gate/head.rs.facts.json \
     --format json
   ```

In architecture mode, `check` always reads policy from `--base` (or explicit
`--policy <PATH>`), never from an untrusted candidate tree. If only physical
layout rules (`wide-directory`, `long-file`) are enabled, no semantic facts or
`--architecture-index` are required.

## Configuration reference

The repository policy is strict: use schema version `1`, the exact rule table
names below, and only `off`, `warn`, or `error` severities. Unknown keys and
invalid values are operational failures (status `2`). Omitting the
`[architecture]` section and default-`off` architectural rules preserves exact
legacy policy fingerprints.

```toml
version = 1

[architecture]
projection = "knowledge"      # knowledge | runtime
exclude_tests = true
exclude_generated = true
most_in_mind = 7
incomplete_warning = "report" # report | fail

[rules.function_mass]
severity = "warn"
new_function_limit = 80.0
delta_limit = 20.0

[rules.near_clone]
severity = "warn"
minimum_sloc = 8
minimum_tokens = 40
similarity_threshold = 0.85
max_candidates = 64
detect_blocks = true
block_max_candidates = 256
block_max_families = 3
# block_minimum_tokens = 120

[rules.structural_erosion]
severity = "warn"
erosion_limit = 0.50
delta_limit = 0.08
mass_growth_limit = 0.08
complexity_cutoff = 10
top_contributors = 3

[rules.lint_suppression]
severity = "warn"

[rules.unsafe_surface]
severity = "warn"

[rules.dependency_surface]
severity = "warn"

# Opt-in architectural & layout rules (all default off)
[rules.module_cycle_growth]
severity = "off"
max_new_mutual_pairs = 0
max_new_internal_edges = 0

[rules.module_coupling_growth]
severity = "off"
max_new_edges_per_module = 3
max_outgoing = 12

[rules.tangle_growth]
severity = "off"
max_new_mutual_pairs = 0
mass_growth_limit = 0.08
ratio_growth_limit = 0.08

[rules.module_depth_erosion]
severity = "off"
max_interface_growth = 0.20
min_new_operations = 2
max_depth_decline = 0.15

[rules.encapsulation_erosion]
severity = "off"
max_new_external_writers = 0
max_new_reach_relationships = 0

[rules.wide_directory]
severity = "off"
max_children = 15

[rules.long_file]
severity = "off"
max_lines = 2000

[[suppressions]]
rule = "near-clone"
path = "src/compat.rs"
line = 42
reason = "Protocol compatibility requires this implementation."
```

Suppression `rule` values accept `function-mass`, `near-clone`,
`lint-suppression-growth`, `unsafe-surface-growth`, `dependency-surface-growth`,
`structural-erosion`, `module-cycle-growth`, `module-coupling-growth`,
`tangle-growth`, `module-depth-erosion`, `encapsulation-erosion`,
`wide-directory`, and `long-file`. Suppression `path` values are
repository-relative. Omit `line` to suppress a rule for the whole path;
otherwise the path and line must match exactly. Use suppressions sparingly and
never add one merely to make an agent check pass. Changing policy changes the
artifact fingerprint, so rebuild the index (and architecture sidecar) after a
policy change. See [docs/user/configuration.md](../../docs/user/configuration.md)
and [docs/user/SEMANTIC-ARCHITECTURE.md](../../docs/user/SEMANTIC-ARCHITECTURE.md).

## Result handling

Interpret the process status explicitly:

| Status | Meaning | Agent action |
| --- | --- | --- |
| `0` | Complete with no `error`-severity findings (or warn-only incomplete coverage under `incomplete_warning = "report"`). | Continue. Review warning findings and any disclosed incomplete coverage. |
| `1` | Complete with at least one unsuppressed `error` finding. | Report the findings and address or obtain an explicit policy decision. |
| `2` | Configuration, Git, artifact, missing semantic facts, operational failure, or incomplete coverage for an `error`-severity semantic rule. | Stop the gate workflow, report the diagnostic, and fix the underlying problem. |

Warnings are findings, not failures. Do not promote warnings to errors in the
agent or reinterpret status `2` as a code-quality result.

## Operational constraints

- Run `check` only against committed revisions. Commit intended changes before
  evaluating them; do not claim that an uncommitted tree passed. (For library
  callers reviewing uncommitted snapshots, use the pure no-I/O
  `slop_gate::api` and `slop_gate::architecture` APIs as shown in
  `examples/architecture_gate.rs`.)
- Use `scan --working-tree` for local edits. It includes untracked non-ignored
  supported source files (Rust, Python, TypeScript/TSX) and respects
  `.gitignore` unless `--no-ignore` is supplied. `--path` filters are applied
  before parsing, and unparseable files are skipped with `warning[analysis-error]`
  unless `--strict` is passed. Use `exclude = [...]` in `.slop-gate.toml` for
  deliberate syntax-error test fixtures.
- Use the artifact and architecture sidecar matching `BASE`; a stale,
  policy-mismatched, or tool-version-mismatched artifact must be rebuilt rather
  than bypassed.
- Never pass `--isolated-sandbox` to `semantic export --provider rust-analyzer`
  on untrusted code unless running inside an actual isolated no-network,
  no-secret sandbox.
- Never treat incomplete semantic coverage or missing provider facts as a clean
  architectural pass.
- Do not lower `block_minimum_tokens` to find more duplication. The default is
  set where repeated idioms stop dominating the report. Raise it if a
  repository's block findings are mostly boilerplate.
- Treat malformed baseline source, malformed configuration, malformed manifests,
  missing revisions, and Git failures as operational failures.
- Changed head syntax errors are reported as advisory `analysis-error`
  findings; surface them to the user instead of hiding them.
- `dependency-surface-growth` covers direct Cargo production and build
  dependencies, not dev dependencies, lockfiles, workspace declarations alone,
  or transitive resolution changes.
- Do not modify `.slop-gate.toml`, suppress findings, or change severity without
  the user's direction or an explicit repository policy.

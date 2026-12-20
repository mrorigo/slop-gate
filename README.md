# Slop Gate

> A deterministic CI gate for code that is getting larger, more complex, or
> suspiciously similar to code you already own.

[![Slop Gate passing](https://github.com/mrorigo/slop-gate/actions/workflows/slop-gate.yml/badge.svg)](https://github.com/mrorigo/slop-gate/actions/workflows/slop-gate.yml)

`slop-gate` reviews a pull request in repository context. It builds a compact
baseline artifact from a trusted Git commit, then evaluates only changed
functions in supported source files. It runs locally, uses no model, and makes
no network request during analysis.

See the [user guide](docs/user/index.md) for installation, commands,
configuration, rule behavior, and CI setup, and [WHATS_NEW.md](WHATS_NEW.md)
for highlights in **v0.8.0**.

```text
main commit ── slop-gate index ──► versioned baseline artifact
                                        │
pull request ── slop-gate check ────────┴──► human, JSON, or SARIF findings
```

## What it catches

| Rule | Question it answers | Measurement |
| --- | --- | --- |
| `function-mass` | Did this change add too much function-level complexity? | `CC × √SLOC` and the change from the base function. |
| `near-clone` | Did this pull request add an implementation that already exists? | Bounded token-shingle candidates requiring both normalized token and AST-shingle similarity. |
| `lint-suppression-growth` | Did this change weaken a compiler or Clippy diagnostic? | Added or broadened `allow`/`expect` attributes. |
| `unsafe-surface-growth` | Did this change add unsafe surface? | Added unsafe blocks, declarations, implementations, or extern blocks. |
| `dependency-surface-growth` | Did this change expand production dependency surface? | New direct edges or added features/default features. |
| `structural-erosion` | Is complexity becoming concentrated in high-complexity functions? | High-complexity function mass divided by total function mass. |

### Architectural & physical layout rules (opt-in, default `off`)

Slop Gate v0.8.0 adds differential architectural regression gates powered by
optional external native providers — **Rust** (`rust-analyzer`), **TypeScript/TSX**
(`tsrs`, no Node.js), and **Python** (`pyrefly`, no Python runtime) — plus
provider-free physical layout rules. Default structural-only builds add **zero**
compiler dependencies.

| Rule | Question it answers | Measurement |
| --- | --- | --- |
| `module-cycle-growth` | Did this change introduce or expand a sibling-module cycle? | New mutually reachable pairs and internal edges in LCA-projected SCCs, with shortest cycle witnesses. |
| `module-coupling-growth` | Did a module take on too many new internal dependencies? | Newly added outgoing internal edges per module (even if net fan-out is unchanged). |
| `tangle-growth` | Did declaration-level tangles or tangled function mass grow? | Multi-module or `> most_in_mind` declaration SCCs joined to structural `FunctionRecord.mass`. |
| `module-depth-erosion` | Did a module become shallower or widen its consumed interface? | Externally consumed vs hidden operations (with forwarding-wrapper attribution) and depth ratio. |
| `encapsulation-erosion` | Did external code start writing or reaching into private state? | New external field writes or representation reach (including forwarding getters) on behavioral types. |
| `wide-directory` | Did a directory cross or grow past its child limit? | Immediate source files and subdirectories per non-root directory (no semantic provider needed). |
| `long-file` | Did a source file cross or grow past its physical line limit? | CRLF-normalized physical line count (no semantic provider needed). |

See [Semantic architecture](docs/user/SEMANTIC-ARCHITECTURE.md),
[examples/architecture_gate.rs](examples/architecture_gate.rs), and
[docs/ARCHITECTURE-CALIBRATION-REPORT.md](docs/ARCHITECTURE-CALIBRATION-REPORT.md).

Cyclomatic complexity (CC) counts independent control-flow paths. Source lines
of code (SLOC) exclude blank and comment-only lines. Identifiers and literals
are normalized before clone comparison, so a renamed copy still matches. Clone
candidates must pass both normalized token and AST similarity thresholds.

## Language support

Slop Gate analyzes Rust, Python (`.py`), and TypeScript (`.ts`, `.tsx`). Python
and TypeScript support function-mass checks and near-clone detection within the
same language. Their metrics are newly introduced; keep their findings at
warning severity until they have been calibrated on real repositories. See
[Language support and limits](docs/user/rules.md#language-support) for the
functions each analyzer records.

━━ How block detection works

Whole-function similarity dilutes as functions grow: a byte-identical 30-line
block inside two 187-line functions scores near 0.16 as a whole-function pair
and is never reported. Block detection is function-independent. It takes the
longest contiguous run of shingles that also occurs in another function and
scores that run against block_minimum_tokens, which defaults to three times
minimum_tokens. The finding points at both islands, not at two declarations.

Whole-function comparison alone would miss the case that matters most, where a
byte-identical pair silently diverges when someone fixes one copy.

────────────────────────────────────────────────────────────────────────────────
 block_minimum_tokens   Findings on a 9.3k-line repository   30-line island    
────────────────────────────────────────────────────────────────────────────────
 40 (= minimum_tokens)                                          82      found  
 60                                                           24      found  
 80                                                           10      found  
 120 (default)                                                 2      found  
 160                                                            1      found  
────────────────────────────────────────────────────────────────────────────────

The default sits at the knee of that curve: it keeps the recall that motivates
the rule while reporting only duplication substantial enough to extract. The
two findings at the default are real duplicated blocks in the analyzer.

Block detection has its own candidate budget (block_max_candidates) because it
compares every shingle window of a function rather than one summary per
function. The default is 256 against 64 for whole-function comparison; reusing
the smaller budget reintroduces the recall gap the rule exists to close.

Findings carry a scope, a risk, and a role for both sides:

────────────────────────────────────────────────────────────────────────────────
 Property       Values                                                       
────────────────────────────────────────────────────────────────────────────────
 clone_scope    whole-function, block                                        
 clone_risk     high, medium, low                                              
 left_role      test, accessor, constructor, general                           
 right_role     test, accessor, constructor, general                           
 same_file      true, false                                                    
────────────────────────────────────────────────────────────────────────────────

Risk is high when both sides are production logic, medium when one side is a
constructor, and low when either side is a test or an accessor. A clone-family
summary reports duplicate_mass as the recoverable mass, which is the family
total minus its largest member, alongside the raw family_mass. Reporting the
family total overstates the available refactor by roughly the size of the
function that would be kept.

Index artifacts now carry an ordered shingle sequence and a run-length encoded
line table per function so a block can be located in source. That raises a
schema-9k-line-repository artifact from 1.29 MB to 1.72 MB.

## Install

Build from this checkout:

```sh
cargo install --path .
```

Install the published release from crates.io:

```sh
cargo install slop-gate --locked
```

If `cargo-binstall` is installed, it can download the matching release binary
instead of compiling the crate:

```sh
cargo binstall slop-gate
```

Or run without installing:

```sh
cargo run --release -- --help
```

Slop Gate analyzes Rust, Python, and TypeScript (including TSX). Python and
TypeScript analysis extracts named `def` and `function` declarations, class
methods, and nested named functions. Python `@overload` stubs and TypeScript
overload signatures without bodies are skipped. Lambdas, arrows, and other
nested function expressions contribute to an extracted enclosing function but
do not get independent records. Top-level function expressions are not
analyzed. Clone matching compares functions only within the same language. Keep
Python and TypeScript metrics at warning severity until real repositories have
been calibrated.

Rust parsing uses `tree-sitter-rust-orchard`, including its fix for valid
macro-rule patterns that use the `~` token. Slop Gate rejects Rust files with
parser error nodes rather than applying a macro-specific recovery workaround.

Create a policy file with warning-only defaults:

```sh
slop-gate init
```

The command refuses to replace an existing `.slop-gate.toml`. Use
`slop-gate init --force` only when replacement is intentional.

## Use it in CI

1. Build an artifact from the protected branch after merge.

   ```sh
   slop-gate index --ref origin/main --output .slop-gate/main.json
   ```

2. Store `.slop-gate/main.json` in CI storage keyed by the exact main commit.

3. Fetch the pull request base commit and restore its matching artifact.

4. Run the gate against the pull request head.

   ```sh
   slop-gate check \
     --base "$BASE_SHA" \
     --head HEAD \
     --index .slop-gate/main.json \
     --format sarif > slop-gate.sarif
   ```

The artifact is tied to the exact base commit, the active policy, the tool
version, and a build-script fingerprint of the analyzer sources. Any of those
changing requires a rebuilt artifact, and the failure names both versions:

  slop-gate check: invalid artifact tool version: index was built by slop-gate
  0.6.0, this is slop-gate 0.7.0; rebuild the index with `slop-gate index`

The workflow prints the resolved version before it runs the gate, so a drifted
SLOP_GATE_RELEASE is visible in the first lines of the log. Its cache key includes
both the exact base commit and resolved Slop Gate version, so an index built by
an older release is not restored. A cache miss rebuilds the index with the
installed version. The reference GitHub Actions workflow is
[`.github/workflows/slop-gate.yml`](.github/workflows/slop-gate.yml).
It downloads and verifies the latest published Linux binary, so copying the
workflow into another repository does not require adding Slop Gate to that
repository's Cargo workspace. Set `SLOP_GATE_RELEASE` to a release tag to pin
the tool version.

### Add a status badge

Copy the reference workflow into `.github/workflows/slop-gate.yml`. Then add
this badge near the top of your `README.md`:

```markdown
[![Slop Gate passing](https://github.com/<owner>/<repo>/actions/workflows/slop-gate.yml/badge.svg)](https://github.com/<owner>/<repo>/actions/workflows/slop-gate.yml)
```

Replace `<owner>` and `<repo>` with the repository path. The badge reports the
status of the latest Slop Gate workflow run. It is a CI status indicator, not a
permanent claim that the repository contains no duplication or complexity.

Pin `SLOP_GATE_RELEASE` in the copied workflow when reproducible tool
selection matters. The workflow verifies the downloaded binary checksum before
running it. Enable the workflow on the default branch before adding the badge
so GitHub can display its status.

## Start with an audit

Use `scan` for a local repository audit. With no revision argument it scans
`HEAD`; `--working-tree` includes untracked non-ignored supported source files and local
edits. Git-ignored files remain excluded unless `--no-ignore` is supplied.

```sh
slop-gate scan --format human
slop-gate scan --working-tree --path crates/core --top 20
slop-gate scan --ref HEAD --format sarif > slop-gate.sarif
slop-gate history --ref HEAD --count 20 --format json
slop-gate history --ref HEAD --count 12 --complexity-cutoffs 5,10,15 --format json
```

Use `--threshold`, `--min-sloc`, and `--top` to tune exploratory output.
Warning findings do not fail the command; configured error findings exit 1.
Reports include pair findings at both scopes and clone-family summaries. A
summary's `duplicate_mass` is recoverable mass, the family total minus its
largest member, and `family_mass` is the raw total.

Follow the [calibration protocol](docs/CALIBRATION.md) before changing a rule
from `warn` to `error`.

## Configure policy

Create `.slop-gate.toml` in the repository root. Missing configuration uses
warning-only defaults. Unknown keys are errors, so a misspelled rule cannot
silently weaken a gate.

```toml
version = 1

[rules.function_mass]
severity = "warn"          # off | warn | error
new_function_limit = 80.0
delta_limit = 20.0

[rules.near_clone]
severity = "warn"          # off | warn | error
detect_blocks = true       # duplicated statement blocks inside large functions
block_max_candidates = 256 # wider budget than whole-function comparison
block_max_families = 3     # blocks reported per function
# block_minimum_tokens = 120  # defaults to 3x minimum_tokens

[rules.lint_suppression]
severity = "warn"

[rules.unsafe_surface]
severity = "warn"

[rules.dependency_surface]
severity = "warn"

[rules.structural_erosion]
severity = "warn"
erosion_limit = 0.50
delta_limit = 0.08
mass_growth_limit = 0.08   # growth of absolute high-complexity mass
complexity_cutoff = 10
top_contributors = 3

[[suppressions]]
rule = "near-clone"
path = "src/compat.rs"
line = 42                   # optional; omit to suppress this rule for the path
reason = "Protocol compatibility requires this implementation."
```

Use suppressions sparingly. A suppression must name a supported rule, use a
repository-relative path, and include a reason. Prefer a shared utility or a
refactor when possible.

## Understand results and exits

`check` and `scan` render the same findings in three formats:

| Format | Use |
| --- | --- |
| `human` | Local review and CI logs. |
| `json` | Custom CI processing. |
| `sarif` | Code-scanning integrations. |

| Exit code | Meaning |
| --- | --- |
| `0` | Analysis completed without error-severity findings. |
| `1` | Analysis completed with at least one error-severity finding. |
| `2` | Configuration, Git, artifact, missing semantic facts, analyzer failure, or incomplete coverage for an error-severity semantic rule prevented a trustworthy result. |

Warnings are always reported. They do not fail the command.

## Design boundaries

Slop Gate complements, rather than replaces, the standard Rust checks.

| Tool | Primary job |
| --- | --- |
| `cargo fmt --check` | Formatting consistency. |
| `cargo clippy -- -D warnings` | Local correctness and idiomatic Rust. |
| `cargo audit` | Dependency advisory checks. |
| `slop-gate check` | PR-introduced function growth and repository-scale duplication. |

It does not prove semantic equivalence, assess security, or replace a linter.
The `index` and `check` commands use immutable Git revisions.
The `scan --working-tree` command analyzes local changes, including untracked
non-ignored supported source files. A malformed changed source file produces an analyzer
warning and is skipped. A malformed baseline prevents artifact creation.

## Develop

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The full design, semantic analysis specification, and phase history live in
[docs/SLOP-GATE-PLAN.md](docs/SLOP-GATE-PLAN.md),
[docs/plans/SEMANTIC_ANALYSIS.md](docs/plans/SEMANTIC_ANALYSIS.md),
[docs/plans/SEMANTIC_ANALYSIS_TRACKER.md](docs/plans/SEMANTIC_ANALYSIS_TRACKER.md),
and [HANDOFF.md](HANDOFF.md).

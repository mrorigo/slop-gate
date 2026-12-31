# Commands

Run `slop-gate --help` or `slop-gate <command> --help` for options supported by the installed version.

## `init`

Create `.slop-gate.toml` in the Git repository root:

```sh
slop-gate init
```

The generated policy uses warning-only defaults. Existing files are preserved unless `--force` is supplied:

```sh
slop-gate init --force
```

See [Configuration](configuration.md).

## `index`

Analyze supported source files at a Git revision. Write a versioned JSON
baseline artifact:

```sh
slop-gate index --ref origin/main --output .slop-gate/main.json
```

`--ref` is required. The configured policy is loaded from the repository root and bound into the artifact's compatibility fingerprint. See [Results and CI](results-and-ci.md).

## `check`

Evaluate changes between a base and head revision using an artifact built for the base:

```sh
slop-gate check --base "$BASE_SHA" --head HEAD \
  --index .slop-gate/main.json --format human
```

Required options:

- `--base`: Git revision represented by the artifact.
- `--head`: Git revision to inspect.
- `--index`: baseline artifact path.
- `--format`: `human` (default), `json`, or `sarif`.

Optional architecture options:

- `--architecture-index PATH`: trusted baseline `ArchitectureIndex` sidecar v1 built for `--base`.
- `--semantic-facts PATH`: candidate `SemanticFactBundle` JSON file(s) built for `--head` (repeatable).
- `--policy PATH`: explicit trusted policy file overriding `.slop-gate.toml`.

When architecture rules or flags are active, `check` loads policy from `--policy` or `.slop-gate.toml` at `--base` (never from an untrusted candidate working tree). If only physical layout rules (`wide-directory`, `long-file`) are enabled, no semantic facts are required.

The artifact must match the resolved base commit, analyzer version, and active
policy. `check` evaluates changed Rust, Python, and TypeScript files. It also
checks relevant Cargo manifest changes. See [Rules](rules.md), [Semantic
architecture](semantic-architecture.md), and [Results and CI](results-and-ci.md).

## `semantic`

Collect or import canonical `SemanticFactBundle` JSON bound to an immutable Git revision.

### `semantic export`

Invoke an explicitly pinned native provider (`rust-analyzer`, `tsrs`, or `pyrefly`):

```sh
slop-gate semantic export --ref "$BASE_SHA" \
  --provider pyrefly --executable /opt/tools/pyrefly --provider-version 1.5.3 \
  --project app --output base.py.facts.json
```

Key options:

- `--ref REV`: immutable Git revision to capture and analyze.
- `--provider rust-analyzer | pyrefly | tsrs`: native provider to run.
- `--executable PATH`: trusted path to the pinned provider binary.
- `--provider-version VERSION`: pinned version label recorded in provenance.
- `--project ID` / `--context ID`: logical project and build context identifiers.
- `--isolated-sandbox`: required for `rust-analyzer` (attests the process runs inside an isolated no-network, no-secret sandbox).
- `--python-version VER` / `--python-platform PLAT`: explicit offline environment passed to Pyrefly (`--skip-interpreter-query` is always enforced).
- `--output PATH`: destination path written atomically.

### `semantic import-scip`

Normalize a pre-generated `.scip` Protobuf file against an immutable Git revision:

```sh
slop-gate semantic import-scip --ref "$BASE_SHA" --scip rust.scip \
  --language rust --project app --output base.rs.facts.json
```

Options: `--ref`, `--scip`, `--language rust | python | typescript`, `--project`, `--context`, and `--output`.

## `arch-index`

Build an independent, content-hashed `ArchitectureIndex` sidecar v1 from one or more canonical semantic fact bundles:

```sh
slop-gate arch-index --ref "$BASE_SHA" \
  --facts base.rs.facts.json --facts base.py.facts.json \
  --output .slop-gate/main.arch.json
```

Options:

- `--ref REV`: Git revision to index.
- `--facts PATH`: canonical `SemanticFactBundle` JSON file(s) produced for `--ref` (repeatable).
- `--policy PATH`: optional explicit trusted policy file; defaults to `.slop-gate.toml` at `--ref`.
- `--output PATH`: destination path written atomically.

See [Semantic architecture](semantic-architecture.md).

## `scan`

Find structural near-clones in a committed revision or working tree:

```sh
slop-gate scan
slop-gate scan --ref v1.2.0 --format json
slop-gate scan --working-tree --path src --top 20
```

Options:

- `--ref REV`: scan a Git revision; defaults to `HEAD` and conflicts with `--working-tree`.
- `--working-tree`: include local edits and untracked, non-ignored supported source files.
- `--path PATH`: restrict by file or directory before parsing; repeat to select multiple paths.
- `--no-ignore`: include Git-ignored files.
- `--strict`: abort with exit code 2 on any source parse error instead of skipping with `warning[analysis-error]`.
- `--threshold 0.0..=1.0`: override the near-clone similarity threshold for this scan.
- `--min-sloc N`: override the minimum function size for this scan.
- `--top N`: limit output to the top N clone pairs (`analysis-error` warnings are never hidden by `--top`).
- `--format`: `human` (default), `json`, or `sarif`.

By default, `scan` skips files with syntax errors and emits a `warning[analysis-error]` finding for each skipped file so audits can complete without silently dropping files. Pass `--strict` to fail with exit code 2 instead, or configure `exclude` in `.slop-gate.toml` for intentional syntax-error fixtures. The scan uses the near-clone rule's other settings from `.slop-gate.toml`. Warning findings do not fail the command; findings configured as errors do. See [Rules](rules.md).

## `history`

Report complexity and erosion metrics over first-parent Git history:

```sh
slop-gate history --ref HEAD --count 20
slop-gate history --ref HEAD --count 12 \
  --complexity-cutoffs 5,10,15 --format json
```

Options:

- `--ref REV`: end of the history window; defaults to `HEAD`.
- `--count N`: number of commits from 1 through 100; defaults to 10.
- `--complexity-cutoff CC`: override the policy cutoff for high-complexity functions.
- `--complexity-cutoffs CC,CC,...`: report several cutoffs from one source analysis; conflicts with `--complexity-cutoff`.
- `--format`: `human` (default), `json`, or `sarif`.

History is an observational report and exits successfully when analysis completes. The default cutoff comes from the structural-erosion policy. See [Rules](rules.md).

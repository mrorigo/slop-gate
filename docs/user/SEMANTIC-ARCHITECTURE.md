# Native Semantic Analysis & Architectural Regression Gates

Slop Gate supports optional, opt-in **architectural regression gates** powered by native Rust semantic providers, with **zero heavy compiler dependencies** in the default `slop-gate` binary and **zero impact** on existing structural-only workflows.

## Supported Native Providers

| Language | Provider | Transport | Runtime Requirements | Restricted Mode |
|---|---|---|---|---|
| Rust | `rust-analyzer` (pinned `1.99.1`) | SCIP (`rust-analyzer scip`) | Rust toolchain + `rust-analyzer` component | **Requires `--isolated-sandbox`** (`rust-analyzer scip` may execute `build.rs`/proc macros) |
| TypeScript / TSX | `tsrs` (pinned `7.1.0`) | Native JSON-RPC (`tsrs --api --async`) | Standalone native binary only (**no Node.js**) | Safe (`Restricted` supported) |
| Python | `pyrefly` (pinned `1.5.3`) | SCIP (`pyrefly check --skip-interpreter-query --report-scip`) | Standalone native binary only (**no Python**) | Safe (`Restricted` supported) |

## Opt-In Policy Configuration

All architectural rules default to `off`. Legacy `.slop-gate.toml` files without these sections retain identical policy fingerprints and behavior.

```toml
version = 1

[architecture]
projection = "knowledge" # knowledge | runtime
exclude_tests = true
exclude_generated = true
most_in_mind = 7
incomplete_warning = "report" # report | fail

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
```

## CLI Workflow

```sh
# 1. Export canonical semantic facts for base and head
slop-gate semantic export --ref "$BASE" \
  --provider pyrefly --executable /opt/tools/pyrefly --provider-version 1.5.3 \
  --project app --output base.py.facts.json

slop-gate semantic export --ref "$HEAD" \
  --provider pyrefly --executable /opt/tools/pyrefly --provider-version 1.5.3 \
  --project app --output head.py.facts.json

# Or import a pre-generated SCIP index bound to an immutable Git commit:
slop-gate semantic import-scip --ref "$BASE" --scip rust.scip \
  --language rust --project app --output base.rs.facts.json

# 2. Build the structural index and architecture sidecar v1 at BASE
slop-gate index --ref "$BASE" --output base.json
slop-gate arch-index --ref "$BASE" --facts base.py.facts.json --output base.arch.json

# 3. Evaluate HEAD against BASE using trusted BASE policy
slop-gate check --base "$BASE" --head "$HEAD" \
  --index base.json \
  --architecture-index base.arch.json \
  --semantic-facts head.py.facts.json \
  --format sarif
```

### Security & Trust Guarantees

1. **Trusted Policy**: In architecture mode, `slop-gate check` loads `.slop-gate.toml` from `--base` (or `--policy <path>`), never from an untrusted candidate working tree.
2. **Isolated Rust Collection**: `slop-gate semantic export --provider rust-analyzer` refuses to run unless `--isolated-sandbox` is explicitly attested, because `rust-analyzer scip` may execute `build.rs` and proc macros.
3. **Explicit Exit Semantics**:
   * `0`: Complete with no error-severity findings (or warn-only incomplete under `incomplete_warning = "report"`).
   * `1`: Complete with one or more error-severity findings.
   * `2`: Missing required semantic facts, tampered/incompatible sidecar, operational failure, or incomplete coverage for any `error`-severity semantic rule.

## Known Limitations

* Both `rust-analyzer 1.99.1` SCIP and `pyrefly 1.5.3` SCIP emit `symbol_roles = 0` on references; `AccessClassification` is reported as `partial` for raw SCIP bundles until enriched with syntax/HIR access facts.
* Dynamic Python/TypeScript dispatch (`Any`, reflection, computed property keys) is reported as unresolved coverage rather than guessed.
* Cross-language FFI/RPC edges are out of scope in v1.

# Rules

`check` evaluates changes in repository context using the configured rules. All rule severities default to `warn`. Set a rule to `error` to make its findings fail `check`; set it to `off` to disable it. `scan` applies the near-clone rule to a whole selected revision or working tree. See [Configuration](configuration.md).

## Language support

Rust supports every rule listed here. Python and TypeScript support
`function-mass` and same-language `near-clone` analysis. Rust-only rules cover
lint suppressions, unsafe constructs, Cargo dependencies, and structural
erosion.

Python records named `def` declarations, including nested definitions. The
analyzer skips stubs decorated with `@overload`. TypeScript records named
`function` declarations and class methods. It skips overload signatures without
bodies. Lambdas, arrow functions, and other nested function expressions
contribute to an extracted enclosing function but do not get separate records.
Top-level function expressions are not analyzed. Clone matching never compares
different languages.

## `function-mass`

Measures function size and control-flow complexity. Mass is:

```text
cyclomatic complexity × √(source lines of code)
```

Source lines exclude blank and comment-only lines. Cyclomatic complexity uses a versioned syntax-node map for each language.

The rule reports a new function when its mass exceeds `new_function_limit` (default 80). It reports a changed function when its mass increase exceeds `delta_limit` (default 20). Python and TypeScript maps need calibration on real repositories. Keep their findings at warning severity until that work is complete.

## `near-clone`

Finds structurally similar functions within the same language and repeated blocks. Identifiers and literals are normalized, so renaming a copied implementation does not prevent a match. Whole-function candidates must pass both normalized token and AST-shingle similarity checks.

Block detection finds long contiguous shingle runs shared by separate functions in the same language. It can find matching regions inside otherwise dissimilar functions. Block detection is enabled by default and has a separate candidate budget. Findings show the matching locations, scope (`whole-function` or `block`), similarity, and roles. Clone families summarize related pairs. Their `duplicate_mass` is recoverable mass: family mass minus its largest member.

Risk is high when both functions are production logic, medium when one is a constructor, and low when either is a test or accessor. A finding is a review prompt; similarity does not establish semantic equivalence. Consider extracting shared behavior when the match is real and likely to evolve together.

`scan` reports this rule against all selected functions. `check` reports duplication introduced by changed functions compared with the baseline. Tune comparison thresholds in [Configuration](configuration.md), or temporarily override scan threshold and minimum SLOC with CLI options.

## `lint-suppression-growth`

Reports newly added or broadened Rust `allow` and `expect` attributes, including conditional allow attributes. Review whether the suppression is scoped narrowly and whether the underlying diagnostic can be fixed instead.

## `unsafe-surface-growth`

Reports newly introduced unsafe blocks, unsafe functions, unsafe traits, unsafe implementations, and unsafe extern blocks. Review the safety invariants and whether the unsafe boundary can be narrowed.

## `dependency-surface-growth`

Reports new direct production dependency edges and expanded dependency declarations, including enabling default features or adding features. It inspects Cargo dependencies and build-dependencies, including target-specific sections. It does not replace advisory or license checks.

## `structural-erosion`

Measures concentration of Rust function mass in functions whose cyclomatic complexity exceeds the configured cutoff. A finding is produced when any of these conditions is breached between base and head:

- High-complexity mass grows beyond `mass_growth_limit` (default 8%).
- The erosion ratio increases beyond `delta_limit` (default 8 percentage points).
- The head erosion ratio exceeds `erosion_limit` (default 50%).

The erosion ratio is high-complexity Rust function mass divided by total Rust function mass. Findings include the breaches, base and head measurements, and top changed contributors. The level condition can reflect older code, so review contributors and history before attributing all erosion to the current change. Use `history` to compare measurements across commits.

## Architectural & physical layout rules (opt-in)

All rules below default to `off`. Semantic rules require canonical facts from a native provider (`rust-analyzer`, `tsrs`, or `pyrefly`); layout rules operate directly on snapshots with no external provider. See [Semantic architecture](semantic-architecture.md).

### `module-cycle-growth`

Compares sibling-module strongly connected components (projected under each pair's least common ancestor, respecting `knowledge` vs `runtime` projection and build context isolation). Reports newly mutually reachable pairs (`new_mutual_pairs > max_new_mutual_pairs`) and newly added internal edges inside existing cyclic components, with a deterministic shortest cycle witness.

### `module-coupling-growth`

Tracks distinct outgoing internal module dependencies per module. Triggers when newly added outgoing edges exceed `max_new_edges_per_module` (default 3), even if removed edges keep net fan-out unchanged. Absolute audit mode checks `max_outgoing` (default 12).

### `tangle-growth`

Evaluates owner-grouped declaration SCCs that span at least 2 modules or exceed `most_in_mind` (default 7) declarations. Joins tangled declarations to structural `FunctionRecord.mass` (disclosing any unjoined declarations without fabricating mass) and reports both structural tangle growth and absolute tangled-mass growth (`mass_growth_limit`).

### `module-depth-erosion`

Measures externally consumed operations (`W`) vs hidden operations (`H`) per module, attributing forwarding wrappers to their underlying target. Triggers when a module becomes shallow (`W > most_in_mind`, `W >= H`, and shown owner width exceeds `most_in_mind`), worsens while already shallow, or widens its interface significantly while depth declines.

### `encapsulation-erosion`

Detects newly introduced external field writes (`Write` / `BorrowMutable`) or representation reach (`Reach`, including forwarding getters returning backing state) on behavioral abstractions. Owner classification is baseline-sticky so exposing remaining fields or creating a new tangle cannot erase an existing leak.

### `wide-directory` and `long-file`

Physical layout rules requiring no semantic provider. `wide-directory` counts immediate source files and subdirectories per non-root directory (`max_children`, default 15). `long-file` counts physical lines with CRLF normalization (`max_lines`, default 2000). Differential `check` reports threshold crossings and growth beyond an already breached limit; improvements and unchanged violations are not flagged.

## Analysis errors

`check` and `scan` report a `warning[analysis-error]` finding and skip a supported source file that cannot be parsed; this is not a rule severity and does not by itself fail the command (pass `scan --strict` to exit `2` on any parse error instead). Parse failures should be investigated, since skipped files cannot produce trustworthy rule results. For intentional syntax-error test fixtures, add their directory or path to `exclude` in `.slop-gate.toml`. Rust-specific rules do not analyze Python or TypeScript files.

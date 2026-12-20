// Rust guideline compliant 2026-09-12
//! Command-line interface for `slop-gate`.

use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use clap::{Parser, Subcommand, ValueEnum};

use crate::analysis::{ContributorLocation, IndexArtifact};
use crate::api::{ChangeManifest, ResourceLimits, build_index, parse_policy};
use crate::architecture::{
    ArchSeverity, ArchitectureExit, ArchitectureFinding, ArchitectureIndex, ArchitectureLimits,
    ContextId, Digest, Language, ProjectId, SemanticFactBundle, build_architecture_index,
    decide_architecture_exit, evaluate_architecture, evaluate_layout,
};
use crate::config::GateConfig;
use crate::error::{Error, Result};
use crate::gate::{
    Finding, Location, Severity, bind_policy, build_artifact, build_working_tree_artifact,
    check_mass, limit_scan_report, render_human, scan_clones, summarize_revision_with_cutoffs,
};
use crate::git::GitRepository;
use crate::sarif;
use crate::semantic::{
    ExecutionTrustMode, HostLimits, PyreflyConfig, PyreflyScipProvider, RustAnalyzerConfig,
    RustAnalyzerScipProvider, ScipImportLimits, ScipProvenanceEnvelope, SemanticProvider,
    SemanticRequest, TsrsConfig, TsrsProvider, import_scip_bytes,
};

/// Parses arguments and executes the `slop-gate` command-line interface.
///
/// # Returns
///
/// Returns the process exit status: zero for a successful gate, one for gate
/// findings with error severity, and two for an operational failure.
pub fn main() -> ExitCode {
    let args = Args::parse();
    match args.command {
        Command::Init { force } => run_init(force),
        Command::Index {
            ref_name,
            policy,
            output,
        } => run_index(&ref_name, policy.as_deref(), &output),
        Command::Check {
            base,
            head,
            index,
            architecture_index,
            semantic_facts,
            policy,
            format,
        } => run_check(
            &base,
            &head,
            &index,
            architecture_index.as_deref(),
            &semantic_facts,
            policy.as_deref(),
            format,
        ),
        Command::Semantic { action } => run_semantic(action),
        Command::ArchIndex {
            ref_name,
            facts,
            policy,
            output,
        } => run_arch_index(&ref_name, &facts, policy.as_deref(), &output),
        Command::Scan {
            ref_name,
            working_tree,
            path,
            no_ignore,
            threshold,
            min_sloc,
            top,
            format,
        } => run_scan(ScanOptions {
            ref_name: ref_name.as_deref(),
            working_tree,
            paths: &path,
            no_ignore,
            threshold,
            min_sloc,
            top,
            format,
        }),
        Command::History {
            ref_name,
            count,
            complexity_cutoff,
            complexity_cutoffs,
            format,
        } => run_history(
            &ref_name,
            count,
            complexity_cutoff,
            complexity_cutoffs,
            format,
        ),
    }
}

/// Deterministic repository-aware code quality gates for CI.
#[derive(Debug, Parser)]
#[command(name = "slop-gate", version, about)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

/// Top-level product commands.
#[derive(Debug, Subcommand)]
enum Command {
    /// Create a warning-only repository policy file.
    Init {
        /// Replace an existing `.slop-gate.toml`.
        #[arg(long)]
        force: bool,
    },
    /// Build a baseline analysis artifact for a Git revision.
    Index {
        /// Git revision to analyze.
        #[arg(long = "ref")]
        ref_name: String,
        /// Optional explicit trusted policy file overriding `.slop-gate.toml`.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Destination for the versioned JSON artifact.
        #[arg(long)]
        output: PathBuf,
    },
    /// Evaluate changed functions and optional architectural deltas against a baseline.
    Check {
        /// Git base revision represented by the artifact.
        #[arg(long)]
        base: String,
        /// Git head revision under review.
        #[arg(long)]
        head: String,
        /// Versioned JSON artifact built for `--base`.
        #[arg(long)]
        index: PathBuf,
        /// Optional trusted baseline architecture sidecar built for `--base`.
        #[arg(long)]
        architecture_index: Option<PathBuf>,
        /// Optional candidate semantic fact bundle(s) for `--head`.
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append)]
        semantic_facts: Vec<PathBuf>,
        /// Optional explicit trusted policy file overriding `.slop-gate.toml`.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Report encoding written to stdout.
        #[arg(long, value_enum, default_value_t = OutputFormat::Human)]
        format: OutputFormat,
    },
    /// Collect or import canonical semantic fact bundles.
    Semantic {
        /// Semantic collection or import action.
        #[command(subcommand)]
        action: SemanticCommand,
    },
    /// Build a versioned architecture sidecar index from semantic fact bundles.
    ArchIndex {
        /// Git revision to index.
        #[arg(long = "ref")]
        ref_name: String,
        /// Canonical semantic fact bundle JSON file(s) produced for `--ref`.
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append)]
        facts: Vec<PathBuf>,
        /// Optional explicit trusted policy file; defaults to `.slop-gate.toml` at `--ref`.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Destination for the versioned architecture sidecar JSON.
        #[arg(long)]
        output: PathBuf,
    },
    /// Audit one revision for structural near-clones.
    Scan {
        /// Git revision to audit; defaults to HEAD.
        #[arg(long = "ref", conflicts_with = "working_tree")]
        ref_name: Option<String>,
        /// Audit the current working tree, including untracked non-ignored files.
        #[arg(long, conflicts_with = "ref_name")]
        working_tree: bool,
        /// Restrict analysis to a file or directory. Repeat for multiple paths.
        #[arg(long, value_name = "PATH", action = clap::ArgAction::Append)]
        path: Vec<PathBuf>,
        /// Include files ignored by Git.
        #[arg(long)]
        no_ignore: bool,
        /// Override the near-clone similarity threshold for this scan.
        #[arg(long, value_name = "0.0..=1.0")]
        threshold: Option<f64>,
        /// Override the minimum function SLOC for this scan.
        #[arg(long)]
        min_sloc: Option<usize>,
        /// Limit output to the top N clone pairs.
        #[arg(long, value_name = "N")]
        top: Option<usize>,
        /// Report encoding written to stdout.
        #[arg(long, value_enum, default_value_t = OutputFormat::Human)]
        format: OutputFormat,
    },
    /// Report complexity erosion across a bounded first-parent history.
    History {
        /// Revision at the end of the history window.
        #[arg(long = "ref", default_value = "HEAD")]
        ref_name: String,
        /// Number of commits to include, from 1 through 100.
        #[arg(long, default_value_t = 10)]
        count: usize,
        /// Override the structural-erosion complexity cutoff.
        #[arg(long, value_name = "CC")]
        complexity_cutoff: Option<u32>,
        /// Evaluate several cutoffs in one source analysis, separated by commas.
        #[arg(long, value_name = "CC,CC,...", conflicts_with = "complexity_cutoff")]
        complexity_cutoffs: Option<String>,
        /// Report encoding written to stdout.
        #[arg(long, value_enum, default_value_t = OutputFormat::Human)]
        format: OutputFormat,
    },
}

#[derive(Debug, Serialize)]
struct HistoryEntry {
    commit: String,
    total_mass: f64,
    erosion_ratio: f64,
    high_complexity_function_count: usize,
    maximum_function_cc: u32,
    maximum_function_mass: f64,
    top_contributors: Vec<ContributorLocation>,
    erosion_by_cutoff: BTreeMap<u32, f64>,
}

const POLICY_TEMPLATE: &str = r#"# Slop Gate policy. Missing values use warning-only defaults.
version = 1

[rules.function_mass]
severity = "warn"          # off | warn | error
new_function_limit = 80.0
delta_limit = 20.0

[rules.near_clone]
severity = "warn"          # off | warn | error
minimum_sloc = 8
minimum_tokens = 40
similarity_threshold = 0.85
max_candidates = 64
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

# Add an exact-location exception only after review.
# [[suppressions]]
# rule = "near-clone"
# path = "src/compat.rs"
# line = 42
# reason = "Protocol compatibility requires this implementation."
"#;

/// Semantic fact collection and SCIP import subcommands.
#[derive(Debug, Subcommand)]
enum SemanticCommand {
    /// Export canonical semantic facts for a Git revision using an explicit native provider.
    Export {
        /// Git revision to capture and analyze.
        #[arg(long = "ref")]
        ref_name: String,
        /// Native semantic provider to invoke.
        #[arg(long, value_enum)]
        provider: CliProvider,
        /// Trusted path to the pinned provider executable.
        #[arg(long)]
        executable: PathBuf,
        /// Pinned provider version label recorded in provenance.
        #[arg(long, default_value = "pinned")]
        provider_version: String,
        /// Logical project identifier.
        #[arg(long, default_value = "default")]
        project: String,
        /// Build/toolchain context identifier.
        #[arg(long, default_value = "default")]
        context: String,
        /// Attest that this process runs inside an isolated no-network/no-secret sandbox.
        #[arg(long)]
        isolated_sandbox: bool,
        /// Python version passed to Pyrefly (`--python-version`).
        #[arg(long, default_value = "3.12")]
        python_version: String,
        /// Python platform passed to Pyrefly (`--python-platform`).
        #[arg(long, default_value = "linux")]
        python_platform: String,
        /// Destination path for the canonical `SemanticFactBundle` JSON.
        #[arg(long)]
        output: PathBuf,
    },
    /// Import a pre-generated SCIP file bound to an immutable Git revision.
    ImportScip {
        /// Git revision the SCIP file was generated from.
        #[arg(long = "ref")]
        ref_name: String,
        /// Path to the raw `.scip` Protobuf file.
        #[arg(long)]
        scip: PathBuf,
        /// Target language of the SCIP index.
        #[arg(long, value_enum)]
        language: CliLanguage,
        /// Logical project identifier.
        #[arg(long, default_value = "default")]
        project: String,
        /// Build/toolchain context identifier.
        #[arg(long, default_value = "default")]
        context: String,
        /// Destination path for the canonical `SemanticFactBundle` JSON.
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliProvider {
    RustAnalyzer,
    Pyrefly,
    Tsrs,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliLanguage {
    Rust,
    Python,
    Typescript,
}

/// Report encoding for completed gate commands.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    /// Stable human-readable diagnostics.
    Human,
    /// Structured JSON diagnostics.
    Json,
    /// SARIF 2.1.0 diagnostics for CI code-scanning integrations.
    Sarif,
}

/// Builds and writes a versioned baseline artifact.
fn run_index(
    ref_name: &str,
    explicit_policy: Option<&std::path::Path>,
    output: &PathBuf,
) -> ExitCode {
    let result: Result<()> = (|| {
        let current_dir = std::env::current_dir().map_err(|source| Error::Io {
            operation: "determine current directory",
            path: PathBuf::from("."),
            source,
        })?;
        let repository = GitRepository::open(&current_dir)?;
        let config = if let Some(path) = explicit_policy {
            let bytes = std::fs::read(path).map_err(|source| Error::Io {
                operation: "read trusted policy",
                path: path.to_path_buf(),
                source,
            })?;
            parse_policy(&bytes)?.config().clone()
        } else {
            GateConfig::load(repository.root())?
        };
        let mut artifact = build_artifact(&repository, ref_name)?;
        bind_policy(&mut artifact, &config)?;
        let json = artifact.to_json()?;
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                operation: "create artifact directory",
                path: parent.to_path_buf(),
                source,
            })?;
        }
        std::fs::write(output, json).map_err(|source| Error::Io {
            operation: "write artifact",
            path: output.clone(),
            source,
        })
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            write_error("index", &error);
            ExitCode::from(2)
        }
    }
}

/// Creates the repository policy file without overwriting it by default.
fn run_init(force: bool) -> ExitCode {
    let result = (|| {
        let path = init_policy(force)?;
        write_init_message(&path)
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            write_error("init", &error);
            ExitCode::from(2)
        }
    }
}

fn init_policy(force: bool) -> Result<PathBuf> {
    let current_dir = std::env::current_dir().map_err(|source| Error::Io {
        operation: "determine current directory",
        path: PathBuf::from("."),
        source,
    })?;
    let repository = GitRepository::open(&current_dir)?;
    let path = repository.root().join(".slop-gate.toml");
    GateConfig::from_toml(POLICY_TEMPLATE)?;
    write_policy_file(&path, force)?;
    Ok(path)
}

fn write_policy_file(path: &std::path::Path, force: bool) -> Result<()> {
    if !force && path.exists() {
        return Err(Error::invalid(
            "configuration file",
            format!(
                "{} already exists; pass --force to replace it",
                path.display()
            ),
        ));
    }
    if force {
        return std::fs::write(path, POLICY_TEMPLATE).map_err(|source| Error::Io {
            operation: "write configuration",
            path: path.to_path_buf(),
            source,
        });
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| Error::Io {
            operation: "create configuration",
            path: path.to_path_buf(),
            source,
        })?;
    file.write_all(POLICY_TEMPLATE.as_bytes())
        .map_err(|source| Error::Io {
            operation: "write configuration",
            path: path.to_path_buf(),
            source,
        })
}

fn write_init_message(path: &std::path::Path) -> Result<()> {
    writeln!(std::io::stdout().lock(), "created {}", path.display()).map_err(|source| Error::Io {
        operation: "write command output",
        path: PathBuf::from("stdout"),
        source,
    })
}

/// Loads an artifact, evaluates function mass and optional architecture deltas, and renders the report.
fn run_check(
    base: &str,
    head: &str,
    index: &PathBuf,
    architecture_index: Option<&std::path::Path>,
    semantic_facts: &[PathBuf],
    explicit_policy: Option<&std::path::Path>,
    format: OutputFormat,
) -> ExitCode {
    let result: Result<(crate::gate::CheckReport, Option<ArchitectureExit>)> = (|| {
        let current_dir = std::env::current_dir().map_err(|source| Error::Io {
            operation: "determine current directory",
            path: PathBuf::from("."),
            source,
        })?;
        let repository = GitRepository::open(&current_dir)?;

        let arch_requested =
            architecture_index.is_some() || !semantic_facts.is_empty() || explicit_policy.is_some();

        // In architecture mode, policy MUST come from --policy or the resolved base commit,
        // never from an untrusted candidate working tree (Section 2 & 12).
        let (policy_bytes, config) = if arch_requested {
            let bytes = load_trusted_policy_bytes(&repository, base, explicit_policy)?;
            let parsed = parse_policy(&bytes)?;
            let cfg = parsed.config().clone();
            (Some(bytes), cfg)
        } else {
            let cfg = GateConfig::load(repository.root())?;
            (None, cfg)
        };

        let raw = std::fs::read(index).map_err(|source| Error::Io {
            operation: "read artifact",
            path: index.clone(),
            source,
        })?;
        let artifact = IndexArtifact::from_json_with_fingerprint(
            &raw,
            &crate::analysis::analyzer_fingerprint_with_policy(&config.fingerprint()?),
        )?;
        let mut report = check_mass(&repository, base, head, &artifact, &config)?;

        let arch_exit = if arch_requested || config.has_any_architecture_rule() {
            let trusted_bytes = match policy_bytes {
                Some(b) => b,
                None => load_trusted_policy_bytes(&repository, base, explicit_policy)?,
            };
            run_architecture_check(
                &repository,
                base,
                head,
                &trusted_bytes,
                architecture_index,
                semantic_facts,
                &mut report,
            )?
        } else {
            None
        };

        Ok((report, arch_exit))
    })();
    let (report, arch_exit) = match result {
        Ok(pair) => pair,
        Err(error) => {
            write_error("check", &error);
            return ExitCode::from(2);
        }
    };
    if let Err(error) = render_report(&report, format) {
        write_error("check", &error);
        return ExitCode::from(2);
    }
    if arch_exit == Some(ArchitectureExit::IncompleteFailure) {
        return ExitCode::from(2);
    }
    if report.has_errors() || arch_exit == Some(ArchitectureExit::ErrorFindings) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_architecture_check(
    repository: &GitRepository,
    base: &str,
    head: &str,
    trusted_bytes: &[u8],
    architecture_index: Option<&std::path::Path>,
    semantic_facts: &[PathBuf],
    report: &mut crate::gate::CheckReport,
) -> Result<Option<ArchitectureExit>> {
    let trusted_policy = parse_policy(trusted_bytes)?;
    let trusted_cfg = trusted_policy.config();

    let base_snap = repository.capture_full_snapshot(base)?;
    let head_snap = repository.capture_full_snapshot(head)?;

    for finding in evaluate_layout(&base_snap, &head_snap, &trusted_policy) {
        report.findings.push(arch_finding_to_gate_finding(finding));
    }

    if !trusted_cfg.has_any_semantic_rule()
        && architecture_index.is_none()
        && semantic_facts.is_empty()
    {
        return Ok(None);
    }

    let Some(arch_idx_path) = architecture_index else {
        return Err(Error::invalid(
            "architecture check",
            "semantic architecture rules are enabled, but --architecture-index was not supplied",
        ));
    };
    if semantic_facts.is_empty() {
        return Err(Error::invalid(
            "architecture check",
            "semantic architecture rules are enabled, but --semantic-facts was not supplied for --head",
        ));
    }

    let limits = ArchitectureLimits::default();
    let cancelled = AtomicBool::new(false);
    let arch_bytes = std::fs::read(arch_idx_path).map_err(|source| Error::Io {
        operation: "read architecture index",
        path: arch_idx_path.to_path_buf(),
        source,
    })?;
    let base_arch = ArchitectureIndex::from_json(&arch_bytes, &trusted_policy, &limits)?;
    let head_bundles = read_semantic_fact_bundles(semantic_facts)?;
    let head_structural = build_index(
        &head_snap,
        &trusted_policy,
        &cancelled,
        ResourceLimits::default(),
    )?;
    let head_arch = build_architecture_index(
        &head_snap,
        &head_structural,
        &trusted_policy,
        &head_bundles,
        &cancelled,
        &limits,
    )?;

    let arch_report = evaluate_architecture(
        &base_arch,
        &head_arch,
        &ChangeManifest::default(),
        &trusted_policy,
        &cancelled,
        &limits,
    )?;
    let exit = decide_architecture_exit(&arch_report, &trusted_policy);
    for finding in arch_report.findings {
        report.findings.push(arch_finding_to_gate_finding(finding));
    }
    Ok(Some(exit))
}

fn read_semantic_fact_bundles(paths: &[PathBuf]) -> Result<Vec<SemanticFactBundle>> {
    let mut bundles = Vec::with_capacity(paths.len());
    for path in paths {
        let raw = std::fs::read(path).map_err(|source| Error::Io {
            operation: "read semantic facts",
            path: path.clone(),
            source,
        })?;
        let bundle: SemanticFactBundle =
            serde_json::from_slice(&raw).map_err(|e| Error::invalid("semantic facts JSON", e))?;
        bundles.push(bundle);
    }
    Ok(bundles)
}

fn run_semantic(action: SemanticCommand) -> ExitCode {
    let result: Result<()> = (|| {
        let current_dir = std::env::current_dir().map_err(|source| Error::Io {
            operation: "determine current directory",
            path: PathBuf::from("."),
            source,
        })?;
        let repository = GitRepository::open(&current_dir)?;
        let cancelled = AtomicBool::new(false);

        match action {
            SemanticCommand::ImportScip {
                ref_name,
                scip,
                language,
                project,
                context,
                output,
            } => {
                let snapshot = repository.capture_full_snapshot(&ref_name)?;
                let scip_bytes = std::fs::read(&scip).map_err(|source| Error::Io {
                    operation: "read SCIP file",
                    path: scip,
                    source,
                })?;
                let lang = match language {
                    CliLanguage::Rust => Language::Rust,
                    CliLanguage::Python => Language::Python,
                    CliLanguage::Typescript => Language::TypeScript,
                };
                let envelope = ScipProvenanceEnvelope {
                    language: lang,
                    project: ProjectId(project),
                    context: ContextId(context.clone()),
                    context_fingerprint: Digest::of_bytes(
                        format!("import-scip:{}:{context}", lang.as_str()).as_bytes(),
                    ),
                    provider_name: None,
                    provider_version: None,
                    provider_build_digest: None,
                };
                let bundle = import_scip_bytes(
                    &scip_bytes,
                    &snapshot,
                    &envelope,
                    &ScipImportLimits::default(),
                )?;
                let json = serde_json::to_vec_pretty(&bundle)
                    .map_err(|e| Error::Persistence(e.to_string()))?;
                write_atomic(&output, &json)
            }
            SemanticCommand::Export {
                ref_name,
                provider,
                executable,
                provider_version,
                project,
                context,
                isolated_sandbox,
                python_version,
                python_platform,
                output,
            } => {
                let snapshot = repository.capture_full_snapshot(&ref_name)?;
                let trust_mode = if isolated_sandbox {
                    ExecutionTrustMode::IsolatedSandbox
                } else {
                    ExecutionTrustMode::Restricted
                };
                let req = SemanticRequest {
                    snapshot,
                    project: ProjectId(project),
                    context: ContextId(context),
                    trust_mode,
                    limits: HostLimits::default(),
                };
                let bundle = match provider {
                    CliProvider::RustAnalyzer => {
                        RustAnalyzerScipProvider::new(RustAnalyzerConfig {
                            executable,
                            version: provider_version,
                            build_digest: None,
                            num_threads: None,
                            scip_limits: ScipImportLimits::default(),
                        })
                        .collect(&req, &cancelled)?
                    }
                    CliProvider::Pyrefly => PyreflyScipProvider::new(PyreflyConfig {
                        executable,
                        version: provider_version,
                        build_digest: None,
                        python_version,
                        python_platform,
                        site_packages_paths: vec![],
                        threads: None,
                        scip_limits: ScipImportLimits::default(),
                    })
                    .collect(&req, &cancelled)?,
                    CliProvider::Tsrs => TsrsProvider::new(TsrsConfig {
                        executable,
                        version: provider_version,
                        build_digest: None,
                        tsconfig_paths: vec![],
                    })
                    .collect(&req, &cancelled)?,
                };
                let json = serde_json::to_vec_pretty(&bundle)
                    .map_err(|e| Error::Persistence(e.to_string()))?;
                write_atomic(&output, &json)
            }
        }
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            write_error("semantic", &error);
            ExitCode::from(2)
        }
    }
}

fn run_arch_index(
    ref_name: &str,
    facts: &[PathBuf],
    explicit_policy: Option<&std::path::Path>,
    output: &std::path::Path,
) -> ExitCode {
    let result: Result<()> = (|| {
        let current_dir = std::env::current_dir().map_err(|source| Error::Io {
            operation: "determine current directory",
            path: PathBuf::from("."),
            source,
        })?;
        let repository = GitRepository::open(&current_dir)?;
        let snapshot = repository.capture_full_snapshot(ref_name)?;
        let policy_bytes = load_trusted_policy_bytes(&repository, ref_name, explicit_policy)?;
        let policy = parse_policy(&policy_bytes)?;

        let mut bundles = Vec::with_capacity(facts.len());
        for path in facts {
            let raw = std::fs::read(path).map_err(|source| Error::Io {
                operation: "read semantic facts",
                path: path.clone(),
                source,
            })?;
            let bundle: SemanticFactBundle = serde_json::from_slice(&raw)
                .map_err(|e| Error::invalid("semantic facts JSON", e))?;
            bundles.push(bundle);
        }

        let cancelled = AtomicBool::new(false);
        let structural = build_index(&snapshot, &policy, &cancelled, ResourceLimits::default())?;
        let arch_index = build_architecture_index(
            &snapshot,
            &structural,
            &policy,
            &bundles,
            &cancelled,
            &ArchitectureLimits::default(),
        )?;
        let json = arch_index.to_json()?;
        write_atomic(output, &json)
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            write_error("arch-index", &error);
            ExitCode::from(2)
        }
    }
}

fn load_trusted_policy_bytes(
    repository: &GitRepository,
    revision: &str,
    explicit_policy: Option<&std::path::Path>,
) -> Result<Vec<u8>> {
    if let Some(path) = explicit_policy {
        return std::fs::read(path).map_err(|source| Error::Io {
            operation: "read trusted policy",
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(repository
        .read_optional_blob_bytes(revision, ".slop-gate.toml")?
        .unwrap_or_default())
}

fn write_atomic(output: &std::path::Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| Error::Io {
            operation: "create output directory",
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let tmp = output.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|source| Error::Io {
        operation: "write temporary output",
        path: tmp.clone(),
        source,
    })?;
    std::fs::rename(&tmp, output).map_err(|source| Error::Io {
        operation: "commit atomic output",
        path: output.to_path_buf(),
        source,
    })
}

fn arch_finding_to_gate_finding(f: ArchitectureFinding) -> Finding {
    let base_location = f.related_locations.first().map(|loc| Location {
        path: loc.path.clone(),
        line: loc.line,
    });
    Finding {
        rule_id: f.rule_id,
        severity: match f.severity {
            ArchSeverity::Warning => Severity::Warning,
            ArchSeverity::Error => Severity::Error,
        },
        message: f.message,
        location: Location {
            path: f.path,
            line: f.line,
        },
        base_location,
        base_mass: None,
        head_mass: None,
        delta: None,
        threshold: None,
        similarity: None,
        properties: f.properties,
    }
}

/// Builds a revision artifact in memory and audits it for near-clones.
struct ScanOptions<'a> {
    ref_name: Option<&'a str>,
    working_tree: bool,
    paths: &'a [PathBuf],
    no_ignore: bool,
    threshold: Option<f64>,
    min_sloc: Option<usize>,
    top: Option<usize>,
    format: OutputFormat,
}

fn run_scan(options: ScanOptions<'_>) -> ExitCode {
    let result = run_scan_result(&options);
    let report = match result {
        Ok(report) => report,
        Err(error) => {
            write_error("scan", &error);
            return ExitCode::from(2);
        }
    };
    if let Err(error) = render_report(&report, options.format) {
        write_error("scan", &error);
        return ExitCode::from(2);
    }
    if report.has_errors() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_history(
    ref_name: &str,
    count: usize,
    complexity_cutoff: Option<u32>,
    complexity_cutoffs: Option<String>,
    format: OutputFormat,
) -> ExitCode {
    let result = collect_history_entries(ref_name, count, complexity_cutoff, complexity_cutoffs);
    match result {
        Ok(entries) => match render_history(&entries, format) {
            Ok(rendered) => {
                print!("{rendered}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                write_error("history", &error);
                ExitCode::from(2)
            }
        },
        Err(error) => {
            write_error("history", &error);
            ExitCode::from(2)
        }
    }
}

fn collect_history_entries(
    ref_name: &str,
    count: usize,
    complexity_cutoff: Option<u32>,
    complexity_cutoffs: Option<String>,
) -> Result<Vec<HistoryEntry>> {
    if !(1..=100).contains(&count) {
        return Err(Error::invalid("history count", "must be within 1..=100"));
    }
    let current_dir = std::env::current_dir().map_err(|source| Error::Io {
        operation: "determine current directory",
        path: PathBuf::from("."),
        source,
    })?;
    let repository = GitRepository::open(&current_dir)?;
    let config = GateConfig::load(repository.root())?;
    let cutoffs = parse_history_cutoffs(
        complexity_cutoff,
        complexity_cutoffs,
        config.rules.structural_erosion.complexity_cutoff,
    )?;
    repository
        .revision_history(ref_name, count)?
        .into_iter()
        .map(|revision| {
            let (commit, mut summaries) =
                summarize_revision_with_cutoffs(&repository, &revision, &cutoffs)?;
            let erosion_by_cutoff = cutoffs
                .iter()
                .zip(summaries.iter().map(|summary| summary.erosion_ratio))
                .map(|(cutoff, ratio)| (*cutoff, ratio))
                .collect();
            let summary = summaries.remove(0);
            Ok(HistoryEntry {
                commit,
                total_mass: summary.total_mass,
                erosion_ratio: summary.erosion_ratio,
                high_complexity_function_count: summary.high_complexity_function_count,
                maximum_function_cc: summary.maximum_function_cc,
                maximum_function_mass: summary.maximum_function_mass,
                top_contributors: summary.top_contributors,
                erosion_by_cutoff,
            })
        })
        .collect()
}

fn parse_history_cutoffs(
    complexity_cutoff: Option<u32>,
    complexity_cutoffs: Option<String>,
    default_cutoff: u32,
) -> Result<Vec<u32>> {
    let cutoffs = complexity_cutoffs
        .map(|values| {
            values
                .split(',')
                .map(|value| {
                    value
                        .parse::<u32>()
                        .map_err(|_| Error::invalid("complexity cutoff", "must be an integer"))
                })
                .collect::<Result<Vec<_>>>()
        })
        .unwrap_or_else(|| Ok(vec![complexity_cutoff.unwrap_or(default_cutoff)]))?;
    if cutoffs.is_empty() || cutoffs.contains(&0) {
        return Err(Error::invalid(
            "complexity cutoff",
            "must be greater than zero",
        ));
    }
    Ok(cutoffs)
}

fn render_history(entries: &[HistoryEntry], format: OutputFormat) -> Result<String> {
    match format {
        OutputFormat::Human => Ok(entries
            .iter()
            .map(|entry| {
                format!(
                    "{}: erosion {:.2}% (mass {:.2}, high-CC {})\n",
                    entry.commit,
                    entry.erosion_ratio * 100.0,
                    entry.total_mass,
                    entry.high_complexity_function_count
                )
            })
            .collect()),
        OutputFormat::Json => serde_json::to_string_pretty(entries)
            .map(|json| json + "\n")
            .map_err(|error| Error::invalid("history JSON", error)),
        OutputFormat::Sarif => Err(Error::invalid(
            "history format",
            "supports only human and json",
        )),
    }
}

fn run_scan_result(options: &ScanOptions<'_>) -> Result<crate::gate::CheckReport> {
    let current_dir = std::env::current_dir().map_err(|source| Error::Io {
        operation: "determine current directory",
        path: PathBuf::from("."),
        source,
    })?;
    let repository = GitRepository::open(&current_dir)?;
    let config = scan_config(options, repository.root())?;
    let mut artifact = scan_artifact(options, &repository)?;
    filter_artifact_paths(&mut artifact, repository.root(), options.paths)?;
    let mut report = scan_clones(&artifact, &config);
    if let Some(top) = options.top {
        limit_scan_report(&mut report, top)?;
    }
    Ok(report)
}

fn scan_config(options: &ScanOptions<'_>, root: &std::path::Path) -> Result<GateConfig> {
    let mut config = GateConfig::load(root)?;
    if let Some(value) = options.threshold {
        config.rules.near_clone.similarity_threshold = value;
    }
    if let Some(value) = options.min_sloc {
        config.rules.near_clone.minimum_sloc = value;
    }
    config.validate()?;
    Ok(config)
}

fn scan_artifact(options: &ScanOptions<'_>, repository: &GitRepository) -> Result<IndexArtifact> {
    if options.working_tree {
        build_working_tree_artifact(repository, options.no_ignore)
    } else {
        build_artifact(repository, options.ref_name.unwrap_or("HEAD"))
    }
}

fn filter_artifact_paths(
    artifact: &mut IndexArtifact,
    root: &std::path::Path,
    paths: &[PathBuf],
) -> Result<()> {
    let filters = paths
        .iter()
        .map(|path| {
            let absolute = if path.is_absolute() {
                path.clone()
            } else {
                root.join(path)
            };
            let relative = absolute.strip_prefix(root).map_err(|_| {
                Error::invalid(
                    "scan path",
                    format!("{} is outside the repository", path.display()),
                )
            })?;
            if !absolute.exists() {
                return Err(Error::invalid(
                    "scan path",
                    format!("{} does not exist", path.display()),
                ));
            }
            Ok(relative.to_string_lossy().replace('\\', "/"))
        })
        .collect::<Result<Vec<_>>>()?;
    if filters.is_empty() || filters.iter().any(String::is_empty) {
        return Ok(());
    }
    artifact.files.retain(|file| {
        filters.iter().any(|filter| {
            file.path == *filter
                || file.path.starts_with(filter)
                    && file.path.as_bytes().get(filter.len()) == Some(&b'/')
        })
    });
    Ok(())
}

/// Writes one report encoding to stdout.
fn render_report(report: &crate::gate::CheckReport, format: OutputFormat) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    render_report_to(&mut stdout, report, format)
}

/// Writes one report encoding to an injected output stream.
fn render_report_to(
    output: &mut impl Write,
    report: &crate::gate::CheckReport,
    format: OutputFormat,
) -> Result<()> {
    let rendered = match format {
        OutputFormat::Human => render_human(report),
        OutputFormat::Json => format!(
            "{}\n",
            serde_json::to_string_pretty(report)
                .map_err(|error| Error::invalid("JSON report", error))?
        ),
        OutputFormat::Sarif => format!(
            "{}\n",
            serde_json::to_string_pretty(&sarif::render(report))
                .map_err(|error| Error::invalid("SARIF report", error))?
        ),
    };
    output
        .write_all(rendered.as_bytes())
        .map_err(|source| Error::Io {
            operation: "write report",
            path: PathBuf::from("stdout"),
            source,
        })
}

/// Writes a best-effort operational diagnostic to the command's stderr stream.
fn write_error(command: &str, error: &Error) {
    let _ = writeln!(std::io::stderr().lock(), "slop-gate {command}: {error}");
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use clap::CommandFactory;

    use super::{Args, OutputFormat, render_report_to};
    use crate::gate::{CheckReport, Finding, Location, Severity};

    #[test]
    fn help_exposes_only_gate_commands() {
        let command = Args::command();
        let names: Vec<_> = command
            .get_subcommands()
            .map(|subcommand| subcommand.get_name())
            .collect();
        assert_eq!(
            names,
            [
                "init",
                "index",
                "check",
                "semantic",
                "arch-index",
                "scan",
                "history"
            ]
        );
    }

    #[test]
    fn policy_template_is_valid_configuration() {
        super::GateConfig::from_toml(super::POLICY_TEMPLATE).unwrap();
    }

    #[test]
    fn writes_json_reports_to_an_injected_stream() {
        let mut output = Vec::new();
        render_report_to(&mut output, &CheckReport::default(), OutputFormat::Json).unwrap();
        assert_eq!(output, b"{\n  \"findings\": []\n}\n");
    }

    #[test]
    fn writes_lint_suppression_properties_to_json() {
        let mut output = Vec::new();
        let report = CheckReport {
            findings: vec![Finding {
                rule_id: "lint-suppression-growth".to_string(),
                severity: Severity::Warning,
                message: "new lint suppression introduced".to_string(),
                location: Location {
                    path: "src/lib.rs".to_string(),
                    line: 2,
                },
                base_location: None,
                base_mass: None,
                head_mass: None,
                delta: None,
                threshold: None,
                similarity: None,
                properties: BTreeMap::from([
                    ("pattern_id".to_string(), "allow".to_string()),
                    ("lint_paths".to_string(), "clippy::unwrap_used".to_string()),
                    ("target_kind".to_string(), "function_item".to_string()),
                ]),
            }],
        };
        render_report_to(&mut output, &report, OutputFormat::Json).unwrap();
        let document: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(document["findings"][0]["properties"]["pattern_id"], "allow");
    }
}

// Rust guideline compliant 2026-12-20
//! Architecture sidecar v1 persistence and pure, no-I/O library entry points.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::api::{
    ChangeManifest, Completeness, IncompleteReason, Policy, SnapshotIndex, SourceSnapshot,
};
use crate::architecture::facts::{
    Capability, ContextId, DeclarationId, DeclarationRecord, Digest, FileIdentity, ModuleRecord,
    ProviderDescriptor, ReferenceRecord, ScopeStatus, SemanticCoverage, SemanticFactBundle,
};
use crate::architecture::graph::{
    GraphDiff, ModuleProjectionKind, compare_graphs, incomplete_vertices_from_coverage,
    project_declaration_graphs, project_sibling_module_graphs,
};
use crate::architecture::identity::{RenameMap, compute_snapshot_fingerprint};
use crate::architecture::rules::{
    ArchSeverity, ArchitectureFinding,
    coupling::{evaluate_module_coupling_growth, scan_module_coupling},
    cycles::{evaluate_module_cycle_growth, scan_module_cycles},
    depth::{compute_module_depth_metrics, evaluate_module_depth_erosion, scan_module_depth},
    encapsulation::{
        LeakCollectionOptions, classify_behavioral_abstractions, collect_encapsulation_leaks,
        evaluate_encapsulation_erosion, scan_encapsulation,
    },
    finalize_findings,
    layout::{evaluate_layout_rules, scan_layout_rules},
    tangles::{
        MassJoinCoverage, TangleEvalContext, evaluate_tangle_growth, join_structural_mass,
        scan_tangles,
    },
};
use crate::config::{ArchitectureProjection, IncompleteWarningMode, RuleSeverity};
use crate::error::{AppError, AppResult};

/// Supported schema version for [`ArchitectureIndex`].
pub const ARCHITECTURE_INDEX_SCHEMA_VERSION: u32 = 1;

/// Compatibility identifier for the pure architecture graph engine.
pub const ARCHITECTURE_ANALYZER_FINGERPRINT: &str = "slop-gate-architecture-v1";

/// Cooperative resource limits for architecture indexing, deserialization, and evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchitectureLimits {
    /// Maximum serialized bytes accepted when decoding an [`ArchitectureIndex`] or bundle.
    pub max_bundle_bytes: Option<usize>,
    /// Maximum total source bytes across snapshot entries.
    pub max_source_bytes: Option<usize>,
    /// Maximum indexed files.
    pub max_files: Option<usize>,
    /// Maximum indexed modules.
    pub max_modules: Option<usize>,
    /// Maximum indexed declarations.
    pub max_declarations: Option<usize>,
    /// Maximum indexed references.
    pub max_references: Option<usize>,
    /// Maximum distinct edges per projected graph.
    pub max_graph_edges: Option<usize>,
    /// Maximum cycle witnesses displayed per report.
    pub max_witnesses: usize,
}

impl Default for ArchitectureLimits {
    fn default() -> Self {
        Self {
            max_bundle_bytes: Some(64 * 1024 * 1024),
            max_source_bytes: Some(128 * 1024 * 1024),
            max_files: Some(100_000),
            max_modules: Some(50_000),
            max_declarations: Some(500_000),
            max_references: Some(2_000_000),
            max_graph_edges: Some(500_000),
            max_witnesses: 16,
        }
    }
}

/// Independent schema-versioned semantic architecture sidecar for one immutable snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureIndex {
    /// Sidecar schema version; must equal [`ARCHITECTURE_INDEX_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Exact BLAKE3 fingerprint of the input [`SourceSnapshot`].
    pub snapshot_fingerprint: Digest,
    /// Caller-supplied snapshot identity (e.g. Git OID or revision label).
    pub source_id: String,
    /// Effective policy compatibility fingerprint.
    pub policy_fingerprint: String,
    /// Architecture engine compatibility fingerprint.
    pub analyzer_fingerprint: String,
    /// Linked structural [`SnapshotIndex::snapshot_id`].
    pub structural_snapshot_id: String,
    /// Providers that contributed facts to this index.
    pub providers: Vec<ProviderDescriptor>,
    /// Provider name -> context fingerprint map.
    pub context_fingerprints: BTreeMap<String, Digest>,
    /// Canonical indexed files.
    pub files: Vec<FileIdentity>,
    /// Canonical logical modules.
    pub modules: Vec<ModuleRecord>,
    /// Canonical semantic declarations.
    pub declarations: Vec<DeclarationRecord>,
    /// Canonical deduplicated references.
    pub references: Vec<ReferenceRecord>,
    /// Granular semantic coverage records.
    pub coverage: Vec<SemanticCoverage>,
    /// Structural `FunctionRecord.mass` joined by canonical [`DeclarationId`].
    #[serde(default)]
    pub declaration_mass: BTreeMap<DeclarationId, f64>,
    /// Disclosed coverage of the structural-mass join (M20).
    #[serde(default)]
    pub mass_join_coverage: MassJoinCoverage,
    /// Aggregate completeness state of this architecture index.
    pub completeness: Completeness,
    /// Canonical BLAKE3 hash over all content fields of this index.
    pub content_hash: Digest,
}

impl ArchitectureIndex {
    /// Serializes this architecture index to compact canonical JSON bytes.
    ///
    /// # Errors
    /// Returns [`AppError::Persistence`] if serialization fails.
    pub fn to_json(&self) -> AppResult<Vec<u8>> {
        serde_json::to_vec(self).map_err(|error| AppError::Persistence(error.to_string()))
    }

    /// Deserializes and validates an [`ArchitectureIndex`] sidecar.
    ///
    /// Enforces `limits.max_bundle_bytes` before JSON decoding, then verifies schema version,
    /// analyzer fingerprint, policy fingerprint, and canonical `content_hash`.
    ///
    /// # Arguments
    /// * `bytes` - Serialized JSON bytes.
    /// * `policy` - Trusted effective policy required for reuse.
    /// * `limits` - Resource limits applied before decoding.
    ///
    /// # Errors
    /// Returns [`AppError::BudgetExceeded`], [`AppError::Persistence`], or
    /// [`AppError::IncompatibleBaseline`] on validation failure.
    pub fn from_json(
        bytes: &[u8],
        policy: &Policy,
        limits: &ArchitectureLimits,
    ) -> AppResult<Self> {
        if let Some(max_bytes) = limits.max_bundle_bytes
            && bytes.len() > max_bytes
        {
            return Err(AppError::BudgetExceeded(format!(
                "architecture index size {} exceeds max_bundle_bytes {}",
                bytes.len(),
                max_bytes
            )));
        }
        let index: Self = serde_json::from_slice(bytes)
            .map_err(|error| AppError::Persistence(error.to_string()))?;

        if index.schema_version != ARCHITECTURE_INDEX_SCHEMA_VERSION {
            return Err(AppError::IncompatibleBaseline(format!(
                "unsupported architecture index schema {}, expected {}",
                index.schema_version, ARCHITECTURE_INDEX_SCHEMA_VERSION
            )));
        }
        if index.analyzer_fingerprint != ARCHITECTURE_ANALYZER_FINGERPRINT {
            return Err(AppError::IncompatibleBaseline(format!(
                "architecture analyzer fingerprint mismatch: got {}, expected {}",
                index.analyzer_fingerprint, ARCHITECTURE_ANALYZER_FINGERPRINT
            )));
        }
        if index.policy_fingerprint != policy.fingerprint() {
            return Err(AppError::IncompatibleBaseline(format!(
                "policy fingerprint mismatch: index has {}, active policy has {}",
                index.policy_fingerprint,
                policy.fingerprint()
            )));
        }
        let expected_hash = compute_index_content_hash(&index)?;
        if index.content_hash != expected_hash {
            return Err(AppError::IncompatibleBaseline(
                "architecture index content_hash verification failed".to_string(),
            ));
        }

        Ok(index)
    }
}

/// Pure differential or absolute architectural evaluation report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureReport {
    /// Report schema version.
    pub schema_version: u32,
    /// Baseline snapshot fingerprint.
    pub base_snapshot_fingerprint: Digest,
    /// Candidate snapshot fingerprint.
    pub head_snapshot_fingerprint: Digest,
    /// Effective policy fingerprint.
    pub policy_fingerprint: String,
    /// Projection used for module graph analysis.
    pub projection: ModuleProjectionKind,
    /// Per-context differential graph results.
    pub context_diffs: Vec<GraphDiff>,
    /// Typed architectural findings after policy suppression filtering.
    pub findings: Vec<ArchitectureFinding>,
    /// Overall completeness status across base and head.
    pub completeness: Completeness,
}

/// Process exit decision for an architecture-enabled gate (Section 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchitectureExit {
    /// Complete with no error-severity findings (exit 0).
    Pass,
    /// Complete with one or more error-severity findings (exit 1).
    ErrorFindings,
    /// Incomplete required coverage for an error rule or fail-on-incomplete policy (exit 2).
    IncompleteFailure,
}

/// Determines the Section 11 exit decision for an [`ArchitectureReport`] under `policy`.
pub fn decide_architecture_exit(report: &ArchitectureReport, policy: &Policy) -> ArchitectureExit {
    let cfg = policy.config();
    let arch_cfg = cfg.architecture_settings();

    if !report.completeness.complete {
        let any_error_semantic_rule = cfg.rules.module_cycle_growth.severity == RuleSeverity::Error
            || cfg.rules.module_coupling_growth.severity == RuleSeverity::Error
            || cfg.rules.tangle_growth.severity == RuleSeverity::Error
            || cfg.rules.module_depth_erosion.severity == RuleSeverity::Error
            || cfg.rules.encapsulation_erosion.severity == RuleSeverity::Error;
        if any_error_semantic_rule || arch_cfg.incomplete_warning == IncompleteWarningMode::Fail {
            return ArchitectureExit::IncompleteFailure;
        }
    }

    if report
        .findings
        .iter()
        .any(|f| f.severity == ArchSeverity::Error)
    {
        return ArchitectureExit::ErrorFindings;
    }

    ArchitectureExit::Pass
}

/// Builds a canonical, validated [`ArchitectureIndex`] purely from caller-owned inputs.
///
/// Performs no filesystem, process, or network I/O. Validates that every supplied
/// [`SemanticFactBundle`] matches `snapshot`'s exact fingerprint and per-file content hashes.
///
/// # Arguments
/// * `snapshot` - Immutable caller-owned source snapshot.
/// * `structural` - Validated structural [`SnapshotIndex`] for the same snapshot.
/// * `policy` - Trusted effective policy.
/// * `semantic` - Zero or more semantic fact bundles produced for `snapshot`.
/// * `cancelled` - Cooperative cancellation flag.
/// * `limits` - Explicit resource bounds.
///
/// # Errors
/// Returns an error if cancelled, budget-exceeded, or if any bundle is malformed or
/// inconsistent with `snapshot` or `policy`.
pub fn build_architecture_index(
    snapshot: &SourceSnapshot,
    structural: &SnapshotIndex,
    policy: &Policy,
    semantic: &[SemanticFactBundle],
    cancelled: &AtomicBool,
    limits: &ArchitectureLimits,
) -> AppResult<ArchitectureIndex> {
    check_cancelled(cancelled)?;

    if structural.policy_fingerprint != policy.fingerprint() {
        return Err(AppError::IncompatibleBaseline(
            "structural index policy fingerprint does not match active policy".to_string(),
        ));
    }

    if let Some(max_files) = limits.max_files
        && snapshot.entries.len() > max_files
    {
        return Err(AppError::BudgetExceeded(format!(
            "snapshot file count {} exceeds max_files {}",
            snapshot.entries.len(),
            max_files
        )));
    }
    let total_source_bytes: usize = snapshot.entries.iter().map(|e| e.bytes.len()).sum();
    if let Some(max_bytes) = limits.max_source_bytes
        && total_source_bytes > max_bytes
    {
        return Err(AppError::BudgetExceeded(format!(
            "snapshot source bytes {} exceeds max_source_bytes {}",
            total_source_bytes, max_bytes
        )));
    }

    let snapshot_fingerprint = compute_snapshot_fingerprint(snapshot)?;
    let snapshot_file_map: BTreeMap<&str, (Digest, u64)> = snapshot
        .entries
        .iter()
        .map(|e| {
            (
                e.path.as_str(),
                (Digest::of_bytes(&e.bytes), e.bytes.len() as u64),
            )
        })
        .collect();

    let mut providers = Vec::with_capacity(semantic.len());
    let mut context_fingerprints = BTreeMap::new();
    let mut files_map: BTreeMap<String, FileIdentity> = BTreeMap::new();
    let mut modules_map: BTreeMap<String, ModuleRecord> = BTreeMap::new();
    let mut decls_map: BTreeMap<String, DeclarationRecord> = BTreeMap::new();
    let mut references = Vec::new();
    let mut coverage = Vec::new();

    for raw_bundle in semantic {
        check_cancelled(cancelled)?;
        let mut bundle = raw_bundle.clone();
        bundle.validate_and_canonicalize()?;

        if bundle.snapshot_fingerprint != snapshot_fingerprint {
            return Err(AppError::InvalidSnapshot(format!(
                "semantic bundle from {} has snapshot_fingerprint {}, expected {}",
                bundle.provider.name, bundle.snapshot_fingerprint.0, snapshot_fingerprint.0
            )));
        }

        // Verify every file in the bundle matches the exact snapshot bytes.
        for file in &bundle.files {
            let Some((snap_hash, snap_len)) = snapshot_file_map.get(file.path.as_str()) else {
                return Err(AppError::InvalidSnapshot(format!(
                    "semantic bundle references file {:?} absent from snapshot",
                    file.path
                )));
            };
            if &file.content_hash != snap_hash || file.byte_len != *snap_len {
                return Err(AppError::InvalidSnapshot(format!(
                    "semantic bundle file {:?} hash/length disagrees with snapshot",
                    file.path
                )));
            }
            files_map
                .entry(file.path.clone())
                .or_insert_with(|| file.clone());
        }

        providers.push(bundle.provider.clone());
        context_fingerprints.insert(
            format!("{}@{}", bundle.provider.name, bundle.provider.version),
            bundle.context_fingerprint.clone(),
        );

        for module in bundle.modules {
            if let Some(existing) = modules_map.insert(module.id.0.clone(), module.clone())
                && existing != module
            {
                return Err(AppError::invalid(
                    "architecture index",
                    format!("conflicting module definitions for {}", module.id.0),
                ));
            }
        }
        for decl in bundle.declarations {
            if let Some(existing) = decls_map.insert(decl.id.0.clone(), decl.clone())
                && existing != decl
            {
                return Err(AppError::invalid(
                    "architecture index",
                    format!("conflicting declaration definitions for {}", decl.id.0),
                ));
            }
        }
        references.extend(bundle.references);
        coverage.extend(bundle.coverage);
    }

    check_cancelled(cancelled)?;

    if let Some(max_mod) = limits.max_modules
        && modules_map.len() > max_mod
    {
        return Err(AppError::BudgetExceeded(format!(
            "module count {} exceeds max_modules {}",
            modules_map.len(),
            max_mod
        )));
    }
    if let Some(max_decl) = limits.max_declarations
        && decls_map.len() > max_decl
    {
        return Err(AppError::BudgetExceeded(format!(
            "declaration count {} exceeds max_declarations {}",
            decls_map.len(),
            max_decl
        )));
    }

    providers.sort();
    providers.dedup();
    references.sort();
    references.dedup();
    coverage.sort();
    coverage.dedup();

    if let Some(max_refs) = limits.max_references
        && references.len() > max_refs
    {
        return Err(AppError::BudgetExceeded(format!(
            "reference count {} exceeds max_references {}",
            references.len(),
            max_refs
        )));
    }

    let completeness = summarize_completeness(&coverage);
    let declarations: Vec<DeclarationRecord> = decls_map.into_values().collect();
    let (declaration_mass, mass_join_coverage) = join_structural_mass(&declarations, structural);

    let mut index = ArchitectureIndex {
        schema_version: ARCHITECTURE_INDEX_SCHEMA_VERSION,
        snapshot_fingerprint,
        source_id: snapshot.id.clone(),
        policy_fingerprint: policy.fingerprint().to_string(),
        analyzer_fingerprint: ARCHITECTURE_ANALYZER_FINGERPRINT.to_string(),
        structural_snapshot_id: structural.snapshot_id.clone(),
        providers,
        context_fingerprints,
        files: files_map.into_values().collect(),
        modules: modules_map.into_values().collect(),
        declarations,
        references,
        coverage,
        declaration_mass,
        mass_join_coverage,
        completeness,
        content_hash: Digest(String::new()),
    };
    index.content_hash = compute_index_content_hash(&index)?;
    Ok(index)
}

/// Evaluates architectural graph deltas between a trusted baseline and candidate index.
///
/// Pure function: performs no filesystem, process, or network I/O and mutates no global state.
///
/// # Arguments
/// * `base` - Trusted baseline [`ArchitectureIndex`].
/// * `head` - Candidate [`ArchitectureIndex`].
/// * `manifest` - Validated change/rename manifest between base and head.
/// * `policy` - Trusted effective policy.
/// * `cancelled` - Cooperative cancellation flag.
/// * `limits` - Explicit resource bounds.
///
/// # Errors
/// Returns an error if cancelled, incompatible, budget-exceeded, or if `manifest` contains
/// non-injective rename mappings.
pub fn evaluate_architecture(
    base: &ArchitectureIndex,
    head: &ArchitectureIndex,
    manifest: &ChangeManifest,
    policy: &Policy,
    cancelled: &AtomicBool,
    limits: &ArchitectureLimits,
) -> AppResult<ArchitectureReport> {
    check_cancelled(cancelled)?;

    if base.policy_fingerprint != policy.fingerprint()
        || head.policy_fingerprint != policy.fingerprint()
    {
        return Err(AppError::IncompatibleBaseline(
            "base and head architecture indexes must match the active policy fingerprint"
                .to_string(),
        ));
    }
    if base.analyzer_fingerprint != ARCHITECTURE_ANALYZER_FINGERPRINT
        || head.analyzer_fingerprint != ARCHITECTURE_ANALYZER_FINGERPRINT
    {
        return Err(AppError::IncompatibleBaseline(
            "base and head architecture indexes must match the current analyzer fingerprint"
                .to_string(),
        ));
    }

    let renames = RenameMap::from_change_manifest(manifest)?;
    let cfg = policy.config();
    let arch_cfg = cfg.architecture_settings();
    let projection = match arch_cfg.projection {
        ArchitectureProjection::Knowledge => ModuleProjectionKind::Knowledge,
        ArchitectureProjection::Runtime => ModuleProjectionKind::Runtime,
    };

    let base_graphs = project_sibling_module_graphs(
        &base.modules,
        &base.declarations,
        &base.references,
        projection,
        arch_cfg.exclude_tests,
        arch_cfg.exclude_generated,
    );
    let head_graphs = project_sibling_module_graphs(
        &head.modules,
        &head.declarations,
        &head.references,
        projection,
        arch_cfg.exclude_tests,
        arch_cfg.exclude_generated,
    );

    let all_contexts: BTreeSet<ContextId> = base_graphs
        .keys()
        .chain(head_graphs.keys())
        .cloned()
        .collect();

    let mut context_diffs = Vec::new();
    let mut findings = Vec::new();
    for ctx in all_contexts {
        check_cancelled(cancelled)?;
        let empty_base = crate::architecture::graph::DirectedGraph::new(ctx.clone());
        let empty_head = crate::architecture::graph::DirectedGraph::new(ctx.clone());
        let b_graph = base_graphs.get(&ctx).unwrap_or(&empty_base);
        let h_graph = head_graphs.get(&ctx).unwrap_or(&empty_head);

        if let Some(max_edges) = limits.max_graph_edges
            && (b_graph.edge_count() > max_edges || h_graph.edge_count() > max_edges)
        {
            return Err(AppError::BudgetExceeded(format!(
                "projected graph edge count exceeds max_graph_edges {}",
                max_edges
            )));
        }

        let incomplete_base = incomplete_vertices_from_coverage(
            &base.modules,
            &base.coverage,
            &ctx,
            Capability::ModuleResolution,
        );
        let diff = compare_graphs(b_graph, h_graph, &renames, &incomplete_base)?;

        findings.extend(evaluate_module_cycle_growth(
            &diff,
            h_graph,
            &head.modules,
            projection,
            &cfg.rules.module_cycle_growth,
            limits.max_witnesses,
        ));
        findings.extend(evaluate_module_coupling_growth(
            &diff,
            h_graph,
            &head.modules,
            projection,
            &cfg.rules.module_coupling_growth,
            limits.max_witnesses,
        ));

        context_diffs.push(diff);
    }

    // P5: Declaration tangle-growth across per-context declaration graphs.
    let base_decl_graphs = project_declaration_graphs(
        &base.modules,
        &base.declarations,
        &base.references,
        arch_cfg.exclude_tests,
        arch_cfg.exclude_generated,
    );
    let head_decl_graphs = project_declaration_graphs(
        &head.modules,
        &head.declarations,
        &head.references,
        arch_cfg.exclude_tests,
        arch_cfg.exclude_generated,
    );
    let all_decl_contexts: BTreeSet<ContextId> = base_decl_graphs
        .keys()
        .chain(head_decl_graphs.keys())
        .cloned()
        .collect();
    for ctx in all_decl_contexts {
        check_cancelled(cancelled)?;
        let empty_b = crate::architecture::graph::DirectedGraph::new(ctx.clone());
        let empty_h = crate::architecture::graph::DirectedGraph::new(ctx.clone());
        let b_decl = base_decl_graphs.get(&ctx).unwrap_or(&empty_b);
        let h_decl = head_decl_graphs.get(&ctx).unwrap_or(&empty_h);
        let decl_diff = compare_graphs(b_decl, h_decl, &renames, &BTreeSet::new())?;
        findings.extend(evaluate_tangle_growth(&TangleEvalContext {
            diff: &decl_diff,
            base_graph: b_decl,
            head_graph: h_decl,
            base_declarations: &base.declarations,
            head_declarations: &head.declarations,
            base_decl_mass: &base.declaration_mass,
            head_decl_mass: &head.declaration_mass,
            base_mass_cov: &base.mass_join_coverage,
            head_mass_cov: &head.mass_join_coverage,
            most_in_mind: arch_cfg.most_in_mind,
            rule: &cfg.rules.tangle_growth,
            max_witnesses: limits.max_witnesses,
        }));
    }

    // P6: Module depth erosion.
    if cfg.rules.module_depth_erosion.severity != RuleSeverity::Off {
        let base_depth = compute_module_depth_metrics(
            &base.modules,
            &base.declarations,
            &base.references,
            &base.declaration_mass,
            arch_cfg.most_in_mind,
            arch_cfg.exclude_tests,
            arch_cfg.exclude_generated,
        );
        let head_depth = compute_module_depth_metrics(
            &head.modules,
            &head.declarations,
            &head.references,
            &head.declaration_mass,
            arch_cfg.most_in_mind,
            arch_cfg.exclude_tests,
            arch_cfg.exclude_generated,
        );
        findings.extend(evaluate_module_depth_erosion(
            &base_depth,
            &head_depth,
            &cfg.rules.module_depth_erosion,
            arch_cfg.most_in_mind,
        ));
    }

    // P6: Encapsulation erosion with baseline-sticky behavioral abstraction classification (M13).
    if cfg.rules.encapsulation_erosion.severity != RuleSeverity::Off {
        let base_owners = classify_behavioral_abstractions(
            &base.modules,
            &base.declarations,
            &base.references,
            arch_cfg.exclude_tests,
            arch_cfg.exclude_generated,
        );
        let mut sticky_head_owners = classify_behavioral_abstractions(
            &head.modules,
            &head.declarations,
            &head.references,
            arch_cfg.exclude_tests,
            arch_cfg.exclude_generated,
        );
        sticky_head_owners.extend(base_owners.iter().cloned());

        let base_leaks = collect_encapsulation_leaks(
            &base.modules,
            &base.declarations,
            &base.references,
            &base_owners,
            LeakCollectionOptions {
                decl_graph: base_decl_graphs.values().next(),
                tangle_insider_compat: cfg.rules.encapsulation_erosion.tangle_insider_compat,
                exclude_tests: arch_cfg.exclude_tests,
                exclude_generated: arch_cfg.exclude_generated,
            },
        );
        let head_leaks = collect_encapsulation_leaks(
            &head.modules,
            &head.declarations,
            &head.references,
            &sticky_head_owners,
            LeakCollectionOptions {
                decl_graph: head_decl_graphs.values().next(),
                tangle_insider_compat: cfg.rules.encapsulation_erosion.tangle_insider_compat,
                exclude_tests: arch_cfg.exclude_tests,
                exclude_generated: arch_cfg.exclude_generated,
            },
        );
        findings.extend(evaluate_encapsulation_erosion(
            &base_leaks,
            &head_leaks,
            &cfg.rules.encapsulation_erosion,
        ));
    }

    findings.retain(|f| !cfg.is_suppressed(&f.rule_id, &f.path, f.line));
    findings.sort_by(|a, b| {
        (&a.rule_id, &a.path, a.line, &a.fingerprint).cmp(&(
            &b.rule_id,
            &b.path,
            b.line,
            &b.fingerprint,
        ))
    });

    let mut reasons = base.completeness.reasons.clone();
    reasons.extend(head.completeness.reasons.iter().cloned());
    let complete = base.completeness.complete && head.completeness.complete;

    Ok(ArchitectureReport {
        schema_version: ARCHITECTURE_INDEX_SCHEMA_VERSION,
        base_snapshot_fingerprint: base.snapshot_fingerprint.clone(),
        head_snapshot_fingerprint: head.snapshot_fingerprint.clone(),
        policy_fingerprint: policy.fingerprint().to_string(),
        projection,
        context_diffs,
        findings,
        completeness: Completeness { complete, reasons },
    })
}

/// Evaluates absolute (`scan` mode) architectural rules on a single [`ArchitectureIndex`].
///
/// # Errors
/// Returns an error if `index` does not match `policy` or exceeds graph edge limits.
pub fn scan_architecture(
    index: &ArchitectureIndex,
    policy: &Policy,
    limits: &ArchitectureLimits,
) -> AppResult<ArchitectureReport> {
    if index.policy_fingerprint != policy.fingerprint() {
        return Err(AppError::IncompatibleBaseline(
            "architecture index policy fingerprint does not match active policy".to_string(),
        ));
    }
    let cfg = policy.config();
    let arch_cfg = cfg.architecture_settings();
    let projection = match arch_cfg.projection {
        ArchitectureProjection::Knowledge => ModuleProjectionKind::Knowledge,
        ArchitectureProjection::Runtime => ModuleProjectionKind::Runtime,
    };

    let graphs = project_sibling_module_graphs(
        &index.modules,
        &index.declarations,
        &index.references,
        projection,
        arch_cfg.exclude_tests,
        arch_cfg.exclude_generated,
    );

    let mut findings = Vec::new();
    for graph in graphs.values() {
        if let Some(max_edges) = limits.max_graph_edges
            && graph.edge_count() > max_edges
        {
            return Err(AppError::BudgetExceeded(format!(
                "projected graph edge count exceeds max_graph_edges {}",
                max_edges
            )));
        }
        findings.extend(scan_module_cycles(
            graph,
            &index.modules,
            projection,
            &cfg.rules.module_cycle_growth,
            limits.max_witnesses,
        ));
        findings.extend(scan_module_coupling(
            graph,
            &index.modules,
            projection,
            &cfg.rules.module_coupling_growth,
        ));
    }

    let decl_graphs = project_declaration_graphs(
        &index.modules,
        &index.declarations,
        &index.references,
        arch_cfg.exclude_tests,
        arch_cfg.exclude_generated,
    );
    for d_graph in decl_graphs.values() {
        findings.extend(scan_tangles(
            d_graph,
            &index.declarations,
            arch_cfg.most_in_mind,
            &cfg.rules.tangle_growth,
            limits.max_witnesses,
        ));
    }

    if cfg.rules.module_depth_erosion.severity != RuleSeverity::Off {
        let depth = compute_module_depth_metrics(
            &index.modules,
            &index.declarations,
            &index.references,
            &index.declaration_mass,
            arch_cfg.most_in_mind,
            arch_cfg.exclude_tests,
            arch_cfg.exclude_generated,
        );
        findings.extend(scan_module_depth(
            &depth,
            &cfg.rules.module_depth_erosion,
            arch_cfg.most_in_mind,
        ));
    }

    if cfg.rules.encapsulation_erosion.severity != RuleSeverity::Off {
        let owners = classify_behavioral_abstractions(
            &index.modules,
            &index.declarations,
            &index.references,
            arch_cfg.exclude_tests,
            arch_cfg.exclude_generated,
        );
        let leaks = collect_encapsulation_leaks(
            &index.modules,
            &index.declarations,
            &index.references,
            &owners,
            LeakCollectionOptions {
                decl_graph: decl_graphs.values().next(),
                tangle_insider_compat: cfg.rules.encapsulation_erosion.tangle_insider_compat,
                exclude_tests: arch_cfg.exclude_tests,
                exclude_generated: arch_cfg.exclude_generated,
            },
        );
        findings.extend(scan_encapsulation(&leaks, &cfg.rules.encapsulation_erosion));
    }

    findings.retain(|f| !cfg.is_suppressed(&f.rule_id, &f.path, f.line));
    findings.sort_by(|a, b| {
        (&a.rule_id, &a.path, a.line, &a.fingerprint).cmp(&(
            &b.rule_id,
            &b.path,
            b.line,
            &b.fingerprint,
        ))
    });

    Ok(ArchitectureReport {
        schema_version: ARCHITECTURE_INDEX_SCHEMA_VERSION,
        base_snapshot_fingerprint: index.snapshot_fingerprint.clone(),
        head_snapshot_fingerprint: index.snapshot_fingerprint.clone(),
        policy_fingerprint: policy.fingerprint().to_string(),
        projection,
        context_diffs: Vec::new(),
        findings,
        completeness: index.completeness.clone(),
    })
}

/// Evaluates physical layout rules (`wide-directory`, `long-file`) differentially without a semantic provider.
pub fn evaluate_layout(
    base: &SourceSnapshot,
    head: &SourceSnapshot,
    policy: &Policy,
) -> Vec<ArchitectureFinding> {
    let cfg = policy.config();
    let exclude_tests = cfg.architecture_settings().exclude_tests;
    finalize_findings(
        evaluate_layout_rules(
            base,
            head,
            &cfg.rules.wide_directory,
            &cfg.rules.long_file,
            exclude_tests,
        ),
        cfg,
    )
}

/// Evaluates absolute (`scan` mode) physical layout rules without a semantic provider.
pub fn scan_layout(snapshot: &SourceSnapshot, policy: &Policy) -> Vec<ArchitectureFinding> {
    let cfg = policy.config();
    let exclude_tests = cfg.architecture_settings().exclude_tests;
    finalize_findings(
        scan_layout_rules(
            snapshot,
            &cfg.rules.wide_directory,
            &cfg.rules.long_file,
            exclude_tests,
        ),
        cfg,
    )
}

fn check_cancelled(cancelled: &AtomicBool) -> AppResult<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled);
    }
    Ok(())
}

fn summarize_completeness(coverage: &[SemanticCoverage]) -> Completeness {
    let mut reasons = Vec::new();
    for cov in coverage {
        let label = format!("{} ({}/{:?})", cov.project.0, cov.context.0, cov.capability);
        match cov.status {
            ScopeStatus::Complete | ScopeStatus::ExcludedByTrustedPolicy => {}
            ScopeStatus::Cancelled => reasons.push(IncompleteReason::Cancelled),
            ScopeStatus::BudgetExceeded => reasons.push(IncompleteReason::BudgetExceeded(label)),
            ScopeStatus::Partial | ScopeStatus::Unsupported | ScopeStatus::Failed => {
                let detail = cov
                    .detail
                    .as_deref()
                    .map(|d| format!("{label}: {d}"))
                    .unwrap_or(label);
                reasons.push(IncompleteReason::UnsupportedInput(detail));
            }
        }
    }
    Completeness {
        complete: reasons.is_empty(),
        reasons,
    }
}

fn compute_index_content_hash(index: &ArchitectureIndex) -> AppResult<Digest> {
    let mut clone = index.clone();
    clone.content_hash = Digest(String::new());
    let bytes =
        serde_json::to_vec(&clone).map_err(|error| AppError::Persistence(error.to_string()))?;
    Ok(Digest::of_bytes(&bytes))
}

// Rust guideline compliant 2026-12-20
//! Pure semantic architecture graph model, contracts, and differential evaluation.
//!
//! This module contains no compiler-specific IDs, filesystem access, or subprocess execution.
//! All functions operate solely on caller-owned validated snapshots and semantic fact bundles.

pub mod facts;
pub mod graph;
pub mod identity;
pub mod index;
pub mod rules;

#[cfg(test)]
mod tests;

pub use facts::{
    Capability, ContextId, CoverageCounts, DeclarationId, DeclarationKind, DeclarationRecord,
    Digest, ExternalSymbolKey, FileIdentity, Language, ModuleId, ModuleRecord, Origin, ProjectId,
    ProviderDescriptor, ReferenceKind, ReferenceRecord, ReferenceTarget, Resolution,
    SEMANTIC_FACT_SCHEMA_VERSION, ScopeStatus, SemanticCoverage, SemanticFactBundle, SourceSpan,
    UnresolvedReason, Visibility,
};
pub use graph::{
    CouplingDelta, CyclicComponentDelta, DeltaConfidence, DirectedEdge, DirectedGraph, GraphDiff,
    ModuleProjectionKind, choose_two, compare_graphs, incomplete_vertices_from_coverage,
    project_declaration_graphs, project_sibling_module_graphs,
};
pub use identity::{RenameMap, compute_snapshot_fingerprint};
pub use index::{
    ARCHITECTURE_ANALYZER_FINGERPRINT, ARCHITECTURE_INDEX_SCHEMA_VERSION, ArchitectureExit,
    ArchitectureIndex, ArchitectureLimits, ArchitectureReport, build_architecture_index,
    decide_architecture_exit, evaluate_architecture, evaluate_layout, scan_architecture,
    scan_layout,
};
pub use rules::depth::{ModuleDepthMetrics, compute_module_depth_metrics};
pub use rules::encapsulation::{
    AccessLeakKey, AccessLeakKind, LeakCollectionOptions, classify_behavioral_abstractions,
    collect_encapsulation_leaks,
};
pub use rules::tangles::{MassJoinCoverage, compute_tangled_mass, join_structural_mass};
pub use rules::{ArchSeverity, ArchitectureFinding, EvidenceLocation};

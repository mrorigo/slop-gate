// Rust guideline compliant 2026-12-20
//! Pure, no-I/O architectural gate example for coding agents reviewing uncommitted snapshots.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

use slop_gate::api::{
    ChangeManifest, EntryKind, ResourceLimits, SnapshotEntry, SourceSnapshot, build_index,
    parse_policy,
};
use slop_gate::architecture::{
    ArchitectureLimits, Capability, ContextId, CoverageCounts, DeclarationId, DeclarationKind,
    DeclarationRecord, Digest, FileIdentity, Language, ModuleId, ModuleRecord, Origin, ProjectId,
    ProviderDescriptor, ReferenceKind, ReferenceRecord, ReferenceTarget, Resolution,
    SEMANTIC_FACT_SCHEMA_VERSION, ScopeStatus, SemanticCoverage, SemanticFactBundle, SourceSpan,
    Visibility, build_architecture_index, compute_snapshot_fingerprint, decide_architecture_exit,
    evaluate_architecture, evaluate_layout,
};

fn main() -> slop_gate::AppResult<()> {
    let policy = parse_policy(
        br#"
version = 1
[architecture]
projection = "knowledge"
[rules.module_cycle_growth]
severity = "error"
[rules.wide_directory]
severity = "warn"
max_children = 15
"#,
    )?;

    let src_a = b"pub fn a() {}\n".to_vec();
    let src_b = b"pub fn b() {}\n".to_vec();
    let snapshot = SourceSnapshot {
        id: "candidate".into(),
        entries: vec![
            SnapshotEntry {
                path: "src/a.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: src_a.clone(),
            },
            SnapshotEntry {
                path: "src/b.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: src_b.clone(),
            },
        ],
    };

    let cancelled = AtomicBool::new(false);
    let structural = build_index(&snapshot, &policy, &cancelled, ResourceLimits::default())?;
    let snap_fp = compute_snapshot_fingerprint(&snapshot)?;

    let make_bundle = |add_cycle: bool| {
        let mut refs = vec![ReferenceRecord {
            from: DeclarationId("a::a".into()),
            target: ReferenceTarget::Internal(DeclarationId("b::b".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: SourceSpan {
                path: "src/a.rs".into(),
                start: 0,
                end: 1,
                start_line: 1,
                start_col: 1,
            },
            context: ContextId("default".into()),
            type_only: false,
            dynamic_or_conditional: false,
        }];
        if add_cycle {
            refs.push(ReferenceRecord {
                from: DeclarationId("b::b".into()),
                target: ReferenceTarget::Internal(DeclarationId("a::a".into())),
                kinds: BTreeSet::from([ReferenceKind::Call]),
                resolution: Resolution::Semantic,
                site: SourceSpan {
                    path: "src/b.rs".into(),
                    start: 0,
                    end: 1,
                    start_line: 1,
                    start_col: 1,
                },
                context: ContextId("default".into()),
                type_only: false,
                dynamic_or_conditional: false,
            });
        }
        SemanticFactBundle {
            schema_version: SEMANTIC_FACT_SCHEMA_VERSION,
            snapshot_fingerprint: snap_fp.clone(),
            context_fingerprint: Digest::of_bytes(b"example-ctx"),
            provider: ProviderDescriptor {
                name: "example".into(),
                version: "1.0.0".into(),
                build_digest: None,
                languages: BTreeSet::from([Language::Rust]),
                capabilities: BTreeSet::from([Capability::ModuleResolution]),
            },
            files: vec![
                FileIdentity {
                    path: "src/a.rs".into(),
                    content_hash: Digest::of_bytes(&src_a),
                    byte_len: src_a.len() as u64,
                    language: Some(Language::Rust),
                },
                FileIdentity {
                    path: "src/b.rs".into(),
                    content_hash: Digest::of_bytes(&src_b),
                    byte_len: src_b.len() as u64,
                    language: Some(Language::Rust),
                },
            ],
            modules: vec![
                ModuleRecord {
                    id: ModuleId("a".into()),
                    language: Language::Rust,
                    project: ProjectId("demo".into()),
                    logical_path: vec!["a".into()],
                    parent: None,
                    source_files: vec!["src/a.rs".into()],
                    is_test: false,
                    is_generated: false,
                },
                ModuleRecord {
                    id: ModuleId("b".into()),
                    language: Language::Rust,
                    project: ProjectId("demo".into()),
                    logical_path: vec!["b".into()],
                    parent: None,
                    source_files: vec!["src/b.rs".into()],
                    is_test: false,
                    is_generated: false,
                },
            ],
            declarations: vec![
                DeclarationRecord {
                    id: DeclarationId("a::a".into()),
                    module: ModuleId("a".into()),
                    kind: DeclarationKind::Function,
                    name: "a".into(),
                    qualified_name: "a::a".into(),
                    owner: None,
                    visibility: Visibility::Public,
                    definition: SourceSpan {
                        path: "src/a.rs".into(),
                        start: 0,
                        end: 1,
                        start_line: 1,
                        start_col: 1,
                    },
                    body: None,
                    exported: Some(true),
                    forwards_to: None,
                    forwards_field: None,
                    origin: Origin::Source,
                },
                DeclarationRecord {
                    id: DeclarationId("b::b".into()),
                    module: ModuleId("b".into()),
                    kind: DeclarationKind::Function,
                    name: "b".into(),
                    qualified_name: "b::b".into(),
                    owner: None,
                    visibility: Visibility::Public,
                    definition: SourceSpan {
                        path: "src/b.rs".into(),
                        start: 0,
                        end: 1,
                        start_line: 1,
                        start_col: 1,
                    },
                    body: None,
                    exported: Some(true),
                    forwards_to: None,
                    forwards_field: None,
                    origin: Origin::Source,
                },
            ],
            references: refs,
            coverage: vec![SemanticCoverage {
                project: ProjectId("demo".into()),
                context: ContextId("default".into()),
                file: None,
                capability: Capability::ModuleResolution,
                status: ScopeStatus::Complete,
                counts: CoverageCounts {
                    considered: Some(2),
                    resolved: 2,
                    unresolved: 0,
                    ambiguous: 0,
                },
                detail: None,
            }],
        }
    };

    let limits = ArchitectureLimits::default();
    let base_idx = build_architecture_index(
        &snapshot,
        &structural,
        &policy,
        &[make_bundle(false)],
        &cancelled,
        &limits,
    )?;
    let head_idx = build_architecture_index(
        &snapshot,
        &structural,
        &policy,
        &[make_bundle(true)],
        &cancelled,
        &limits,
    )?;

    let report = evaluate_architecture(
        &base_idx,
        &head_idx,
        &ChangeManifest::default(),
        &policy,
        &cancelled,
        &limits,
    )?;
    let layout_findings = evaluate_layout(&snapshot, &snapshot, &policy);
    let decision = decide_architecture_exit(&report, &policy);

    println!(
        "Decision: {:?}; semantic findings: {}; layout findings: {}",
        decision,
        report.findings.len(),
        layout_findings.len()
    );
    for finding in &report.findings {
        println!(
            "  {}[{}] {}:{} - {}",
            finding.severity.as_str(),
            finding.rule_id,
            finding.path,
            finding.line,
            finding.message
        );
    }
    Ok(())
}

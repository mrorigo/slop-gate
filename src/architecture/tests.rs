// Rust guideline compliant 2026-12-20
//! Executable test suite for P1: graph vectors G01–G15, reachability oracle, validation, and sidecar persistence.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;

use crate::api::{
    ChangeManifest, EntryKind, ResourceLimits, SnapshotEntry, SourceSnapshot, build_index,
    parse_policy,
};
use crate::architecture::{
    ARCHITECTURE_INDEX_SCHEMA_VERSION, ArchSeverity, ArchitectureExit, ArchitectureIndex,
    ArchitectureLimits, Capability, ContextId, CoverageCounts, DeclarationId, DeclarationKind,
    DeclarationRecord, DeltaConfidence, Digest, DirectedGraph, FileIdentity, Language, ModuleId,
    ModuleProjectionKind, ModuleRecord, Origin, ProjectId, ProviderDescriptor, ReferenceKind,
    ReferenceRecord, ReferenceTarget, RenameMap, Resolution, SEMANTIC_FACT_SCHEMA_VERSION,
    ScopeStatus, SemanticCoverage, SemanticFactBundle, SourceSpan, Visibility,
    build_architecture_index, compare_graphs, compute_snapshot_fingerprint,
    decide_architecture_exit, evaluate_architecture, evaluate_layout, project_declaration_graphs,
    project_sibling_module_graphs, scan_architecture, scan_layout,
};

fn ctx() -> ContextId {
    ContextId("default".to_string())
}

fn span(path: &str, line: u32) -> SourceSpan {
    SourceSpan {
        path: path.to_string(),
        start: 0,
        end: 1,
        start_line: line,
        start_col: 1,
    }
}

fn graph_from_edges(edges: &[(&str, &str)]) -> DirectedGraph {
    let mut g = DirectedGraph::new(ctx());
    for &(u, v) in edges {
        g.add_edge(u.to_string(), v.to_string(), Some(span("src/lib.rs", 1)));
    }
    g
}

fn empty_renames() -> RenameMap {
    RenameMap::default()
}

fn no_incomplete() -> BTreeSet<String> {
    BTreeSet::new()
}

#[test]
fn g01_new_three_node_cycle() {
    let base = graph_from_edges(&[("A", "B"), ("B", "C")]);
    let head = graph_from_edges(&[("A", "B"), ("B", "C"), ("C", "A")]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    let c = &diff.cyclic_deltas[0];
    assert_eq!(c.members, vec!["A", "B", "C"]);
    assert_eq!(c.new_mutual_pairs, 3);
    assert_eq!(
        c.new_internal_edges,
        vec![("C".to_string(), "A".to_string())]
    );
    assert_eq!(c.confidence, DeltaConfidence::Proven);
    assert_eq!(
        c.witness,
        Some(vec!["C".into(), "A".into(), "B".into(), "C".into()])
    );
}

#[test]
fn g02_external_incoming_edge_causes_no_cycle_growth() {
    let base = graph_from_edges(&[("A", "B"), ("B", "A")]);
    let head = graph_from_edges(&[("A", "B"), ("B", "A"), ("C", "A")]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(diff.cyclic_deltas[0].new_mutual_pairs, 0);
    assert!(diff.cyclic_deltas[0].new_internal_edges.is_empty());
}

#[test]
fn g03_expanded_scc_counts_two_new_pairs() {
    let base = graph_from_edges(&[("A", "B"), ("B", "A")]);
    let head = graph_from_edges(&[("A", "B"), ("B", "A"), ("B", "C"), ("C", "B")]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(diff.cyclic_deltas[0].members, vec!["A", "B", "C"]);
    assert_eq!(diff.cyclic_deltas[0].new_mutual_pairs, 2);
}

#[test]
fn g04_merged_sccs_count_four_new_pairs_even_as_component_count_falls() {
    let base = graph_from_edges(&[("A", "B"), ("B", "A"), ("C", "D"), ("D", "C")]);
    let head = graph_from_edges(&[
        ("A", "B"),
        ("B", "A"),
        ("C", "D"),
        ("D", "C"),
        ("B", "C"),
        ("D", "A"),
    ]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(diff.cyclic_deltas[0].members, vec!["A", "B", "C", "D"]);
    assert_eq!(diff.cyclic_deltas[0].new_mutual_pairs, 4);
}

#[test]
fn g05_new_internal_edge_in_existing_scc() {
    let base = graph_from_edges(&[("A", "B"), ("B", "C"), ("C", "A")]);
    let head = graph_from_edges(&[("A", "B"), ("B", "C"), ("C", "A"), ("A", "C")]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(diff.cyclic_deltas[0].new_mutual_pairs, 0);
    assert_eq!(
        diff.cyclic_deltas[0].new_internal_edges,
        vec![("A".to_string(), "C".to_string())]
    );
}

#[test]
fn g06_removed_cycle_is_improvement_not_regression() {
    let base = graph_from_edges(&[("A", "B"), ("B", "A"), ("C", "D"), ("D", "C")]);
    let head = graph_from_edges(&[("A", "B"), ("C", "D"), ("D", "C")]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert_eq!(diff.improved_cycles, 1);
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(diff.cyclic_deltas[0].new_mutual_pairs, 0);
    assert!(diff.cyclic_deltas[0].new_internal_edges.is_empty());
}

#[test]
fn g07_validated_rename_causes_no_regression() {
    let base = graph_from_edges(&[("A", "B"), ("B", "A")]);
    let head = graph_from_edges(&[("X", "B"), ("B", "X")]);
    let mut renames = RenameMap::default();
    renames
        .insert_module_rename(ModuleId("X".into()), ModuleId("A".into()))
        .unwrap();
    let diff = compare_graphs(&base, &head, &renames, &no_incomplete()).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(diff.cyclic_deltas[0].new_mutual_pairs, 0);
    assert!(diff.cyclic_deltas[0].new_internal_edges.is_empty());
}

#[test]
fn g08_shifted_line_numbers_cause_no_topology_regression() {
    let mut base = DirectedGraph::new(ctx());
    base.add_edge("A".into(), "B".into(), Some(span("src/a.rs", 10)));
    let mut head = DirectedGraph::new(ctx());
    head.add_edge("A".into(), "B".into(), Some(span("src/a.rs", 60)));
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert!(diff.cyclic_deltas.is_empty());
    let a_delta = diff
        .coupling_deltas
        .iter()
        .find(|d| d.vertex == "A")
        .unwrap();
    assert!(a_delta.added_outgoing.is_empty());
}

#[test]
fn g09_incomplete_base_marks_cycle_observational() {
    let base = graph_from_edges(&[("A", "B")]);
    let head = graph_from_edges(&[("A", "B"), ("B", "A")]);
    let mut incomplete = BTreeSet::new();
    incomplete.insert("B".to_string());
    let diff = compare_graphs(&base, &head, &empty_renames(), &incomplete).unwrap();
    assert_eq!(diff.cyclic_deltas.len(), 1);
    assert_eq!(
        diff.cyclic_deltas[0].confidence,
        DeltaConfidence::Observational
    );
}

#[test]
fn g10_self_recursion_is_not_a_cycle_violation() {
    let mut base = DirectedGraph::new(ctx());
    base.add_edge("A".into(), "A".into(), Some(span("src/a.rs", 1)));
    let mut head = DirectedGraph::new(ctx());
    head.add_edge("A".into(), "A".into(), Some(span("src/a.rs", 1)));
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    assert!(diff.cyclic_deltas.is_empty());
    assert_eq!(head.edge_count(), 0);
}

#[test]
fn g11_parent_child_mutual_refs_not_sibling_cycle_but_declaration_tangle() {
    let modules = vec![
        ModuleRecord {
            id: ModuleId("root".into()),
            language: Language::Rust,
            project: ProjectId("p".into()),
            logical_path: vec!["root".into()],
            parent: None,
            source_files: vec!["src/lib.rs".into()],
            is_test: false,
            is_generated: false,
        },
        ModuleRecord {
            id: ModuleId("root::child".into()),
            language: Language::Rust,
            project: ProjectId("p".into()),
            logical_path: vec!["root".into(), "child".into()],
            parent: Some(ModuleId("root".into())),
            source_files: vec!["src/child.rs".into()],
            is_test: false,
            is_generated: false,
        },
    ];
    let declarations = vec![
        DeclarationRecord {
            id: DeclarationId("d_parent".into()),
            module: ModuleId("root".into()),
            kind: DeclarationKind::Function,
            name: "f".into(),
            qualified_name: "root::f".into(),
            owner: None,
            visibility: Visibility::Public,
            definition: span("src/lib.rs", 1),
            body: None,
            exported: Some(true),
            forwards_to: None,
            forwards_field: None,
            origin: Origin::Source,
        },
        DeclarationRecord {
            id: DeclarationId("d_child".into()),
            module: ModuleId("root::child".into()),
            kind: DeclarationKind::Function,
            name: "g".into(),
            qualified_name: "root::child::g".into(),
            owner: None,
            visibility: Visibility::Public,
            definition: span("src/child.rs", 1),
            body: None,
            exported: Some(true),
            forwards_to: None,
            forwards_field: None,
            origin: Origin::Source,
        },
    ];
    let references = vec![
        ReferenceRecord {
            from: DeclarationId("d_parent".into()),
            target: ReferenceTarget::Internal(DeclarationId("d_child".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/lib.rs", 2),
            context: ctx(),
            type_only: false,
            dynamic_or_conditional: false,
        },
        ReferenceRecord {
            from: DeclarationId("d_child".into()),
            target: ReferenceTarget::Internal(DeclarationId("d_parent".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/child.rs", 2),
            context: ctx(),
            type_only: false,
            dynamic_or_conditional: false,
        },
    ];

    let sib = project_sibling_module_graphs(
        &modules,
        &declarations,
        &references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    let sib_edges: usize = sib.values().map(DirectedGraph::edge_count).sum();
    assert_eq!(sib_edges, 0, "parent-child must not create sibling cycle");

    let decl_graphs = project_declaration_graphs(&modules, &declarations, &references, true, true);
    let sccs = decl_graphs
        .get(&ctx())
        .unwrap()
        .strongly_connected_components();
    assert!(
        sccs.iter().any(|c| c.len() == 2),
        "declaration tangle must detect parent-child mutual cycle"
    );
}

#[test]
fn g12_mutually_exclusive_contexts_never_fabricate_cycle() {
    let modules = vec![
        ModuleRecord {
            id: ModuleId("A".into()),
            language: Language::Rust,
            project: ProjectId("p".into()),
            logical_path: vec!["A".into()],
            parent: None,
            source_files: vec!["src/a.rs".into()],
            is_test: false,
            is_generated: false,
        },
        ModuleRecord {
            id: ModuleId("B".into()),
            language: Language::Rust,
            project: ProjectId("p".into()),
            logical_path: vec!["B".into()],
            parent: None,
            source_files: vec!["src/b.rs".into()],
            is_test: false,
            is_generated: false,
        },
    ];
    let declarations = vec![
        DeclarationRecord {
            id: DeclarationId("fa".into()),
            module: ModuleId("A".into()),
            kind: DeclarationKind::Function,
            name: "fa".into(),
            qualified_name: "A::fa".into(),
            owner: None,
            visibility: Visibility::Public,
            definition: span("src/a.rs", 1),
            body: None,
            exported: Some(true),
            forwards_to: None,
            forwards_field: None,
            origin: Origin::Source,
        },
        DeclarationRecord {
            id: DeclarationId("fb".into()),
            module: ModuleId("B".into()),
            kind: DeclarationKind::Function,
            name: "fb".into(),
            qualified_name: "B::fb".into(),
            owner: None,
            visibility: Visibility::Public,
            definition: span("src/b.rs", 1),
            body: None,
            exported: Some(true),
            forwards_to: None,
            forwards_field: None,
            origin: Origin::Source,
        },
    ];
    let references = vec![
        ReferenceRecord {
            from: DeclarationId("fa".into()),
            target: ReferenceTarget::Internal(DeclarationId("fb".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/a.rs", 2),
            context: ContextId("feature_x".into()),
            type_only: false,
            dynamic_or_conditional: false,
        },
        ReferenceRecord {
            from: DeclarationId("fb".into()),
            target: ReferenceTarget::Internal(DeclarationId("fa".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/b.rs", 2),
            context: ContextId("feature_y".into()),
            type_only: false,
            dynamic_or_conditional: false,
        },
    ];

    let graphs = project_sibling_module_graphs(
        &modules,
        &declarations,
        &references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    assert_eq!(graphs.len(), 2);
    for graph in graphs.values() {
        assert!(
            graph
                .strongly_connected_components()
                .iter()
                .all(|c| c.len() == 1),
            "no cycle may be fabricated across exclusive contexts"
        );
    }
}

#[test]
fn g13_type_only_cycle_present_in_knowledge_absent_in_runtime() {
    let modules = vec![
        ModuleRecord {
            id: ModuleId("A".into()),
            language: Language::TypeScript,
            project: ProjectId("p".into()),
            logical_path: vec!["A".into()],
            parent: None,
            source_files: vec!["src/a.ts".into()],
            is_test: false,
            is_generated: false,
        },
        ModuleRecord {
            id: ModuleId("B".into()),
            language: Language::TypeScript,
            project: ProjectId("p".into()),
            logical_path: vec!["B".into()],
            parent: None,
            source_files: vec!["src/b.ts".into()],
            is_test: false,
            is_generated: false,
        },
    ];
    let declarations = vec![
        DeclarationRecord {
            id: DeclarationId("ta".into()),
            module: ModuleId("A".into()),
            kind: DeclarationKind::Type,
            name: "TA".into(),
            qualified_name: "A.TA".into(),
            owner: None,
            visibility: Visibility::Public,
            definition: span("src/a.ts", 1),
            body: None,
            exported: Some(true),
            forwards_to: None,
            forwards_field: None,
            origin: Origin::Source,
        },
        DeclarationRecord {
            id: DeclarationId("tb".into()),
            module: ModuleId("B".into()),
            kind: DeclarationKind::Type,
            name: "TB".into(),
            qualified_name: "B.TB".into(),
            owner: None,
            visibility: Visibility::Public,
            definition: span("src/b.ts", 1),
            body: None,
            exported: Some(true),
            forwards_to: None,
            forwards_field: None,
            origin: Origin::Source,
        },
    ];
    let references = vec![
        ReferenceRecord {
            from: DeclarationId("ta".into()),
            target: ReferenceTarget::Internal(DeclarationId("tb".into())),
            kinds: BTreeSet::from([ReferenceKind::TypeReference]),
            resolution: Resolution::Semantic,
            site: span("src/a.ts", 2),
            context: ctx(),
            type_only: true,
            dynamic_or_conditional: false,
        },
        ReferenceRecord {
            from: DeclarationId("tb".into()),
            target: ReferenceTarget::Internal(DeclarationId("ta".into())),
            kinds: BTreeSet::from([ReferenceKind::TypeReference]),
            resolution: Resolution::Semantic,
            site: span("src/b.ts", 2),
            context: ctx(),
            type_only: true,
            dynamic_or_conditional: false,
        },
    ];

    let knowledge = project_sibling_module_graphs(
        &modules,
        &declarations,
        &references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    assert!(
        knowledge[&ctx()]
            .strongly_connected_components()
            .iter()
            .any(|c| c.len() == 2)
    );

    let runtime = project_sibling_module_graphs(
        &modules,
        &declarations,
        &references,
        ModuleProjectionKind::Runtime,
        true,
        true,
    );
    assert!(runtime.is_empty());
}

#[test]
fn g14_and_g15_added_edge_detected_even_when_net_fanout_unchanged() {
    let base = graph_from_edges(&[("A", "B"), ("A", "C")]);
    let head = graph_from_edges(&[("A", "C"), ("A", "D")]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    let a = diff
        .coupling_deltas
        .iter()
        .find(|d| d.vertex == "A")
        .unwrap();
    assert_eq!(a.base_outgoing, 2);
    assert_eq!(a.head_outgoing, 2);
    assert_eq!(a.added_outgoing, vec!["D".to_string()]);
    assert_eq!(a.removed_outgoing, vec!["B".to_string()]);
}

#[test]
fn tarjan_scc_matches_independent_reachability_oracle() {
    // Test multiple topologies against a simple Floyd-Warshall reachability oracle.
    let edge_sets: &[&[(&str, &str)]] = &[
        &[
            ("0", "1"),
            ("1", "2"),
            ("2", "0"),
            ("2", "3"),
            ("3", "4"),
            ("4", "3"),
        ],
        &[
            ("a", "b"),
            ("b", "c"),
            ("c", "d"),
            ("d", "b"),
            ("d", "e"),
            ("e", "f"),
            ("f", "a"),
        ],
        &[("x", "y"), ("y", "z"), ("w", "x"), ("z", "w"), ("m", "n")],
    ];

    for edges in edge_sets {
        let g = graph_from_edges(edges);
        let sccs = g.strongly_connected_components();

        // Independent reachability oracle
        let verts: Vec<String> = g.vertices.iter().cloned().collect();
        let n = verts.len();
        let mut reach = vec![vec![false; n]; n];
        for i in 0..n {
            reach[i][i] = true;
            if let Some(targets) = g.adjacency.get(&verts[i]) {
                for t in targets.keys() {
                    let j = verts.iter().position(|v| v == t).unwrap();
                    reach[i][j] = true;
                }
            }
        }
        for k in 0..n {
            for i in 0..n {
                for j in 0..n {
                    if reach[i][k] && reach[k][j] {
                        reach[i][j] = true;
                    }
                }
            }
        }

        let mut oracle_groups: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for i in 0..n {
            let rep = (0..n).find(|&j| reach[i][j] && reach[j][i]).unwrap();
            oracle_groups.entry(rep).or_default().push(verts[i].clone());
        }
        let mut oracle_sccs: Vec<Vec<String>> = oracle_groups
            .into_values()
            .map(|mut v| {
                v.sort();
                v
            })
            .collect();
        oracle_sccs.sort();

        assert_eq!(sccs, oracle_sccs);
    }
}

#[test]
fn validation_rejects_malformed_bundles_and_sidecars() {
    let valid_digest = Digest::of_bytes(b"abc");
    let mut bundle = SemanticFactBundle {
        schema_version: 99,
        snapshot_fingerprint: valid_digest.clone(),
        context_fingerprint: valid_digest.clone(),
        provider: ProviderDescriptor {
            name: "mock".into(),
            version: "1.0.0".into(),
            build_digest: None,
            languages: BTreeSet::from([Language::Rust]),
            capabilities: BTreeSet::from([Capability::ModuleResolution]),
        },
        files: vec![FileIdentity {
            path: "src/a.rs".into(),
            content_hash: Digest::of_bytes(b"fn a() {}"),
            byte_len: 9,
            language: Some(Language::Rust),
        }],
        modules: vec![],
        declarations: vec![],
        references: vec![],
        coverage: vec![],
    };
    assert!(bundle.validate_and_canonicalize().is_err());

    // Parent cycle in modules must be rejected.
    bundle.schema_version = SEMANTIC_FACT_SCHEMA_VERSION;
    bundle.modules = vec![
        ModuleRecord {
            id: ModuleId("m1".into()),
            language: Language::Rust,
            project: ProjectId("p".into()),
            logical_path: vec!["m1".into()],
            parent: Some(ModuleId("m2".into())),
            source_files: vec!["src/a.rs".into()],
            is_test: false,
            is_generated: false,
        },
        ModuleRecord {
            id: ModuleId("m2".into()),
            language: Language::Rust,
            project: ProjectId("p".into()),
            logical_path: vec!["m2".into()],
            parent: Some(ModuleId("m1".into())),
            source_files: vec!["src/a.rs".into()],
            is_test: false,
            is_generated: false,
        },
    ];
    assert!(bundle.validate_and_canonicalize().is_err());

    // Path traversal must be rejected.
    bundle.modules.clear();
    bundle.files[0].path = "../escape.rs".into();
    assert!(bundle.validate_and_canonicalize().is_err());
}

#[test]
fn pure_api_round_trips_sidecar_and_enforces_determinism_and_tamper_checks() {
    let policy = parse_policy(b"").unwrap();
    let cancelled = AtomicBool::new(false);
    let limits = ArchitectureLimits::default();

    let src_a = b"pub fn a() {}\n".to_vec();
    let src_b = b"pub fn b() {}\n".to_vec();

    let snap_order_1 = SourceSnapshot {
        id: "base".into(),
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
    let snap_order_2 = SourceSnapshot {
        id: "base".into(),
        entries: vec![
            snap_order_1.entries[1].clone(),
            snap_order_1.entries[0].clone(),
        ],
    };

    let fp1 = compute_snapshot_fingerprint(&snap_order_1).unwrap();
    let fp2 = compute_snapshot_fingerprint(&snap_order_2).unwrap();
    assert_eq!(fp1, fp2, "snapshot fingerprint must be order-independent");

    let structural = build_index(
        &snap_order_1,
        &policy,
        &cancelled,
        ResourceLimits::default(),
    )
    .unwrap();

    let bundle = SemanticFactBundle {
        schema_version: SEMANTIC_FACT_SCHEMA_VERSION,
        snapshot_fingerprint: fp1.clone(),
        context_fingerprint: Digest::of_bytes(b"ctx-v1"),
        provider: ProviderDescriptor {
            name: "mock".into(),
            version: "1.0.0".into(),
            build_digest: None,
            languages: BTreeSet::from([Language::Rust]),
            capabilities: BTreeSet::from([Capability::ModuleResolution]),
        },
        files: vec![
            FileIdentity {
                path: "src/b.rs".into(),
                content_hash: Digest::of_bytes(&src_b),
                byte_len: src_b.len() as u64,
                language: Some(Language::Rust),
            },
            FileIdentity {
                path: "src/a.rs".into(),
                content_hash: Digest::of_bytes(&src_a),
                byte_len: src_a.len() as u64,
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
                definition: span("src/a.rs", 1),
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
                definition: span("src/b.rs", 1),
                body: None,
                exported: Some(true),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
        ],
        references: vec![ReferenceRecord {
            from: DeclarationId("a::a".into()),
            target: ReferenceTarget::Internal(DeclarationId("b::b".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/a.rs", 1),
            context: ctx(),
            type_only: false,
            dynamic_or_conditional: false,
        }],
        coverage: vec![SemanticCoverage {
            project: ProjectId("demo".into()),
            context: ctx(),
            file: None,
            capability: Capability::ModuleResolution,
            status: ScopeStatus::Complete,
            counts: CoverageCounts {
                considered: Some(1),
                resolved: 1,
                unresolved: 0,
                ambiguous: 0,
            },
            detail: None,
        }],
    };

    let idx = build_architecture_index(
        &snap_order_1,
        &structural,
        &policy,
        std::slice::from_ref(&bundle),
        &cancelled,
        &limits,
    )
    .unwrap();
    assert_eq!(idx.schema_version, ARCHITECTURE_INDEX_SCHEMA_VERSION);
    assert!(idx.completeness.complete);

    let json = idx.to_json().unwrap();
    let decoded = ArchitectureIndex::from_json(&json, &policy, &limits).unwrap();
    assert_eq!(idx, decoded);

    // Tampered content_hash must be rejected.
    let mut tampered = decoded.clone();
    tampered.source_id = "tampered".into();
    let tampered_bytes = tampered.to_json().unwrap();
    assert!(ArchitectureIndex::from_json(&tampered_bytes, &policy, &limits).is_err());

    // Oversized bundle must be rejected before decoding.
    let tiny_limits = ArchitectureLimits {
        max_bundle_bytes: Some(10),
        ..ArchitectureLimits::default()
    };
    assert!(ArchitectureIndex::from_json(&json, &policy, &tiny_limits).is_err());

    // Pure evaluate_architecture round-trip.
    let report = evaluate_architecture(
        &idx,
        &idx,
        &ChangeManifest::default(),
        &policy,
        &cancelled,
        &limits,
    )
    .unwrap();
    assert!(report.completeness.complete);
    assert_eq!(report.context_diffs.len(), 1);
    assert!(report.context_diffs[0].cyclic_deltas.is_empty());
}

#[test]
fn m01_and_m02_module_coupling_growth_detects_new_and_replaced_edges() {
    let policy = parse_policy(
        br#"
version = 1
[rules.module_coupling_growth]
severity = "warn"
max_new_edges_per_module = 3
max_outgoing = 5
"#,
    )
    .unwrap();

    // M01: 4 outgoing -> 8 outgoing (4 new, limit 3) => warning
    let base = graph_from_edges(&[("A", "B1"), ("A", "B2"), ("A", "B3"), ("A", "B4")]);
    let head = graph_from_edges(&[
        ("A", "B1"),
        ("A", "B2"),
        ("A", "B3"),
        ("A", "B4"),
        ("A", "C1"),
        ("A", "C2"),
        ("A", "C3"),
        ("A", "C4"),
    ]);
    let diff = compare_graphs(&base, &head, &empty_renames(), &no_incomplete()).unwrap();
    let findings = crate::architecture::rules::coupling::evaluate_module_coupling_growth(
        &diff,
        &head,
        &[],
        ModuleProjectionKind::Knowledge,
        &policy.config().rules.module_coupling_growth,
        8,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "module-coupling-growth");
    assert_eq!(findings[0].severity, ArchSeverity::Warning);

    // M02: 4 outgoing -> 4 outgoing, all four replaced => warning despite zero net growth
    let head_replaced = graph_from_edges(&[("A", "D1"), ("A", "D2"), ("A", "D3"), ("A", "D4")]);
    let diff_replaced =
        compare_graphs(&base, &head_replaced, &empty_renames(), &no_incomplete()).unwrap();
    let findings_replaced = crate::architecture::rules::coupling::evaluate_module_coupling_growth(
        &diff_replaced,
        &head_replaced,
        &[],
        ModuleProjectionKind::Knowledge,
        &policy.config().rules.module_coupling_growth,
        8,
    );
    assert_eq!(findings_replaced.len(), 1);
    assert_eq!(findings_replaced[0].properties["base_outgoing"], "4");
    assert_eq!(findings_replaced[0].properties["head_outgoing"], "4");
    assert_eq!(findings_replaced[0].properties["added_outgoing_count"], "4");
}

#[test]
fn m15_through_m18_layout_rules_handle_threshold_crossings_and_improvements() {
    let policy = parse_policy(
        br#"
version = 1
[rules.wide_directory]
severity = "warn"
max_children = 15

[rules.long_file]
severity = "warn"
max_lines = 2000
"#,
    )
    .unwrap();

    let make_dir_snap = |id: &str, count: usize| SourceSnapshot {
        id: id.into(),
        entries: (0..count)
            .map(|i| SnapshotEntry {
                path: format!("src/mod_{i:02}.rs"),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"pub fn f() {}\n".to_vec(),
            })
            .collect(),
    };

    // M15: 15 -> 16 triggers wide-directory
    let s15 = make_dir_snap("s15", 15);
    let s16 = make_dir_snap("s16", 16);
    let s17 = make_dir_snap("s17", 17);
    let f15_16 = evaluate_layout(&s15, &s16, &policy);
    assert_eq!(f15_16.len(), 1);
    assert_eq!(f15_16[0].rule_id, "wide-directory");
    assert_eq!(f15_16[0].path, "src/mod_15.rs");

    // M16: 16 -> 17 worsens; 16 -> 16 unchanged
    assert_eq!(evaluate_layout(&s16, &s17, &policy).len(), 1);
    assert!(evaluate_layout(&s16, &s16, &policy).is_empty());

    // M17 & M18: 2000 -> 2001 triggers long-file; 2100 -> 2050 is improvement (no check finding, scan still flags)
    let make_file_snap = |id: &str, lines: usize| SourceSnapshot {
        id: id.into(),
        entries: vec![SnapshotEntry {
            path: "src/big.rs".into(),
            kind: EntryKind::File,
            mode: 0o100644,
            bytes: "let x = 1;\n".repeat(lines).into_bytes(),
        }],
    };
    let f2000 = make_file_snap("f2000", 2000);
    let f2001 = make_file_snap("f2001", 2001);
    let f2050 = make_file_snap("f2050", 2050);
    let f2100 = make_file_snap("f2100", 2100);

    let res_cross = evaluate_layout(&f2000, &f2001, &policy);
    assert_eq!(res_cross.len(), 1);
    assert_eq!(res_cross[0].rule_id, "long-file");

    assert!(evaluate_layout(&f2100, &f2050, &policy).is_empty());
    let scan_res = scan_layout(&f2050, &policy);
    assert_eq!(scan_res.len(), 1);
    assert_eq!(scan_res[0].rule_id, "long-file");
}

#[test]
fn section_11_exit_decisions_and_scan_architecture_work_end_to_end() {
    let policy_err = parse_policy(
        br#"
version = 1
[rules.module_cycle_growth]
severity = "error"
"#,
    )
    .unwrap();
    let policy_warn_report = parse_policy(
        br#"
version = 1
[architecture]
incomplete_warning = "report"
[rules.module_cycle_growth]
severity = "warn"
"#,
    )
    .unwrap();
    let policy_warn_fail = parse_policy(
        br#"
version = 1
[architecture]
incomplete_warning = "fail"
[rules.module_cycle_growth]
severity = "warn"
"#,
    )
    .unwrap();

    let incomplete_report = crate::architecture::ArchitectureReport {
        schema_version: ARCHITECTURE_INDEX_SCHEMA_VERSION,
        base_snapshot_fingerprint: Digest::of_bytes(b"b"),
        head_snapshot_fingerprint: Digest::of_bytes(b"h"),
        policy_fingerprint: policy_err.fingerprint().to_string(),
        projection: ModuleProjectionKind::Knowledge,
        context_diffs: vec![],
        findings: vec![],
        completeness: crate::api::Completeness {
            complete: false,
            reasons: vec![crate::api::IncompleteReason::UnsupportedInput(
                "missing provider".into(),
            )],
        },
    };

    assert_eq!(
        decide_architecture_exit(&incomplete_report, &policy_err),
        ArchitectureExit::IncompleteFailure
    );
    assert_eq!(
        decide_architecture_exit(&incomplete_report, &policy_warn_report),
        ArchitectureExit::Pass
    );
    assert_eq!(
        decide_architecture_exit(&incomplete_report, &policy_warn_fail),
        ArchitectureExit::IncompleteFailure
    );

    // Ensure scan_architecture rejects policy mismatch.
    let empty_idx = ArchitectureIndex {
        schema_version: ARCHITECTURE_INDEX_SCHEMA_VERSION,
        snapshot_fingerprint: Digest::of_bytes(b"x"),
        source_id: "x".into(),
        policy_fingerprint: "wrong".into(),
        analyzer_fingerprint: crate::architecture::ARCHITECTURE_ANALYZER_FINGERPRINT.into(),
        structural_snapshot_id: "x".into(),
        providers: vec![],
        context_fingerprints: BTreeMap::new(),
        files: vec![],
        modules: vec![],
        declarations: vec![],
        references: vec![],
        coverage: vec![],
        completeness: crate::api::Completeness {
            complete: true,
            reasons: vec![],
        },
        content_hash: Digest::of_bytes(b"h"),
    };
    assert!(scan_architecture(&empty_idx, &policy_err, &ArchitectureLimits::default()).is_err());
}

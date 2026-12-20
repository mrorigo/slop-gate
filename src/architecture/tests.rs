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
        declaration_mass: BTreeMap::new(),
        mass_join_coverage: Default::default(),
        completeness: crate::api::Completeness {
            complete: true,
            reasons: vec![],
        },
        content_hash: Digest::of_bytes(b"h"),
    };
    assert!(scan_architecture(&empty_idx, &policy_err, &ArchitectureLimits::default()).is_err());
}

#[test]
fn m03_through_m08_module_depth_erosion_and_forwarding_wrappers() {
    let policy = parse_policy(
        br#"
version = 1
[architecture]
most_in_mind = 7
[rules.module_depth_erosion]
severity = "warn"
max_interface_growth = 0.20
min_new_operations = 2
max_depth_decline = 0.15
"#,
    )
    .unwrap();
    let rule = &policy.config().rules.module_depth_erosion;

    let build_depth_scenario = |shown: usize, hidden: usize, with_wrapper: bool| {
        let modules = vec![
            ModuleRecord {
                id: ModuleId("target".into()),
                language: Language::TypeScript,
                project: ProjectId("p".into()),
                logical_path: vec!["target".into()],
                parent: None,
                source_files: vec!["src/target.ts".into()],
                is_test: false,
                is_generated: false,
            },
            ModuleRecord {
                id: ModuleId("caller".into()),
                language: Language::TypeScript,
                project: ProjectId("p".into()),
                logical_path: vec!["caller".into()],
                parent: None,
                source_files: vec!["src/caller.ts".into()],
                is_test: false,
                is_generated: false,
            },
        ];
        let mut decls = vec![
            DeclarationRecord {
                id: DeclarationId("caller::use".into()),
                module: ModuleId("caller".into()),
                kind: DeclarationKind::Function,
                name: "use_all".into(),
                qualified_name: "caller::use".into(),
                owner: None,
                visibility: Visibility::Public,
                definition: span("src/caller.ts", 1),
                body: None,
                exported: Some(true),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
            DeclarationRecord {
                id: DeclarationId("target::Svc".into()),
                module: ModuleId("target".into()),
                kind: DeclarationKind::Type,
                name: "Svc".into(),
                qualified_name: "target::Svc".into(),
                owner: None,
                visibility: Visibility::Public,
                definition: span("src/target.ts", 1),
                body: None,
                exported: Some(true),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
        ];
        let mut refs = Vec::new();
        for i in 0..shown {
            let id = DeclarationId(format!("target::Svc#s{i}"));
            decls.push(DeclarationRecord {
                id: id.clone(),
                module: ModuleId("target".into()),
                kind: DeclarationKind::Method,
                name: format!("s{i}"),
                qualified_name: id.0.clone(),
                owner: Some(DeclarationId("target::Svc".into())),
                visibility: Visibility::Public,
                definition: span("src/target.ts", 1),
                body: None,
                exported: Some(true),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            });
            let call_target = if with_wrapper && i == 0 {
                let wrap_id = DeclarationId("target::wrap_s0".into());
                decls.push(DeclarationRecord {
                    id: wrap_id.clone(),
                    module: ModuleId("target".into()),
                    kind: DeclarationKind::Function,
                    name: "wrap_s0".into(),
                    qualified_name: wrap_id.0.clone(),
                    owner: None,
                    visibility: Visibility::Public,
                    definition: span("src/target.ts", 1),
                    body: None,
                    exported: Some(true),
                    forwards_to: Some(id.clone()),
                    forwards_field: None,
                    origin: Origin::Source,
                });
                wrap_id
            } else {
                id
            };
            refs.push(ReferenceRecord {
                from: DeclarationId("caller::use".into()),
                target: ReferenceTarget::Internal(call_target),
                kinds: BTreeSet::from([ReferenceKind::Call]),
                resolution: Resolution::Semantic,
                site: span("src/caller.ts", 1),
                context: ctx(),
                type_only: false,
                dynamic_or_conditional: false,
            });
        }
        for i in 0..hidden {
            let id = DeclarationId(format!("target::Svc#h{i}"));
            decls.push(DeclarationRecord {
                id: id.clone(),
                module: ModuleId("target".into()),
                kind: DeclarationKind::Method,
                name: format!("h{i}"),
                qualified_name: id.0.clone(),
                owner: Some(DeclarationId("target::Svc".into())),
                visibility: Visibility::Private,
                definition: span("src/target.ts", 1),
                body: None,
                exported: Some(false),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            });
        }
        if with_wrapper {
            // M08: unused forwarding wrappers must not count as hidden behavior.
            for i in 0..5 {
                decls.push(DeclarationRecord {
                    id: DeclarationId(format!("target::unused_wrap_{i}")),
                    module: ModuleId("target".into()),
                    kind: DeclarationKind::Function,
                    name: format!("unused_wrap_{i}"),
                    qualified_name: format!("target::unused_wrap_{i}"),
                    owner: None,
                    visibility: Visibility::Private,
                    definition: span("src/target.ts", 1),
                    body: None,
                    exported: Some(false),
                    forwards_to: Some(DeclarationId("target::Svc#s0".into())),
                    forwards_field: None,
                    origin: Origin::Source,
                });
            }
        }
        crate::architecture::compute_module_depth_metrics(
            &modules,
            &decls,
            &refs,
            &BTreeMap::new(),
            7,
            true,
            true,
        )
    };

    // M03: 7/7 -> 9/7 becomes newly shallow
    let m_7_7 = build_depth_scenario(7, 7, false);
    let m_9_7 = build_depth_scenario(9, 7, false);
    assert!(!m_7_7[&ModuleId("target".into())].is_shallow);
    assert!(m_9_7[&ModuleId("target".into())].is_shallow);
    let f_m03 =
        crate::architecture::rules::depth::evaluate_module_depth_erosion(&m_7_7, &m_9_7, rule, 7);
    assert_eq!(f_m03.len(), 1);

    // M04: 9/12 -> 14/12 interface growth + depth decline even while not shallow (W < H? 14 >= 12 is shallow, test 8/20 -> 12/20 pre-shallow!)
    let m_8_20 = build_depth_scenario(8, 20, false);
    let m_12_20 = build_depth_scenario(12, 20, false);
    assert!(!m_12_20[&ModuleId("target".into())].is_shallow);
    let f_m04 = crate::architecture::rules::depth::evaluate_module_depth_erosion(
        &m_8_20, &m_12_20, rule, 7,
    );
    assert_eq!(f_m04.len(), 1);

    // M05: 9/3 unchanged -> scan finds it, check does not
    let m_9_3 = build_depth_scenario(9, 3, false);
    assert!(
        crate::architecture::rules::depth::evaluate_module_depth_erosion(&m_9_3, &m_9_3, rule, 7)
            .is_empty()
    );
    assert_eq!(
        crate::architecture::rules::depth::scan_module_depth(&m_9_3, rule, 7).len(),
        1
    );

    // M06: 9/3 -> 9/2 existing shallow worsens
    let m_9_2 = build_depth_scenario(9, 2, false);
    assert_eq!(
        crate::architecture::rules::depth::evaluate_module_depth_erosion(&m_9_3, &m_9_2, rule, 7)
            .len(),
        1
    );

    // M07 & M08: forwarding wrapper preserves underlying width (9) and unused wrappers do not add to hidden (3)
    let m_9_3_wrap = build_depth_scenario(9, 3, true);
    assert_eq!(m_9_3_wrap[&ModuleId("target".into())].shown, 9);
    assert_eq!(m_9_3_wrap[&ModuleId("target".into())].hidden, 3);
}

#[test]
fn m09_through_m14_encapsulation_erosion_getters_sticky_owners_and_tangles() {
    let policy = parse_policy(
        br#"
version = 1
[rules.encapsulation_erosion]
severity = "warn"
max_new_external_writers = 0
max_new_reach_relationships = 0
"#,
    )
    .unwrap();
    let rule = &policy.config().rules.encapsulation_erosion;

    let modules = vec![ModuleRecord {
        id: ModuleId("m".into()),
        language: Language::TypeScript,
        project: ProjectId("p".into()),
        logical_path: vec!["m".into()],
        parent: None,
        source_files: vec!["src/m.ts".into()],
        is_test: false,
        is_generated: false,
    }];

    let make_decls = |field_vis: Visibility| {
        vec![
            DeclarationRecord {
                id: DeclarationId("Q".into()),
                module: ModuleId("m".into()),
                kind: DeclarationKind::Type,
                name: "Q".into(),
                qualified_name: "Q".into(),
                owner: None,
                visibility: Visibility::Public,
                definition: span("src/m.ts", 1),
                body: None,
                exported: Some(true),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
            DeclarationRecord {
                id: DeclarationId("Q#items".into()),
                module: ModuleId("m".into()),
                kind: DeclarationKind::Field,
                name: "items".into(),
                qualified_name: "Q#items".into(),
                owner: Some(DeclarationId("Q".into())),
                visibility: field_vis,
                definition: span("src/m.ts", 1),
                body: None,
                exported: None,
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
            DeclarationRecord {
                id: DeclarationId("Q#push".into()),
                module: ModuleId("m".into()),
                kind: DeclarationKind::Method,
                name: "push".into(),
                qualified_name: "Q#push".into(),
                owner: Some(DeclarationId("Q".into())),
                visibility: Visibility::Public,
                definition: span("src/m.ts", 1),
                body: None,
                exported: None,
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
            // M11: forwarding getter returning backing collection
            DeclarationRecord {
                id: DeclarationId("Q#raw_items".into()),
                module: ModuleId("m".into()),
                kind: DeclarationKind::Accessor,
                name: "raw_items".into(),
                qualified_name: "Q#raw_items".into(),
                owner: Some(DeclarationId("Q".into())),
                visibility: Visibility::Public,
                definition: span("src/m.ts", 1),
                body: None,
                exported: None,
                forwards_to: None,
                forwards_field: Some(DeclarationId("Q#items".into())),
                origin: Origin::Source,
            },
            // M12: getter returning derived copy (`forwards_field: None`)
            DeclarationRecord {
                id: DeclarationId("Q#len".into()),
                module: ModuleId("m".into()),
                kind: DeclarationKind::Accessor,
                name: "len".into(),
                qualified_name: "Q#len".into(),
                owner: Some(DeclarationId("Q".into())),
                visibility: Visibility::Public,
                definition: span("src/m.ts", 1),
                body: None,
                exported: None,
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
            DeclarationRecord {
                id: DeclarationId("Outsider".into()),
                module: ModuleId("m".into()),
                kind: DeclarationKind::Function,
                name: "outsider".into(),
                qualified_name: "Outsider".into(),
                owner: None,
                visibility: Visibility::Public,
                definition: span("src/m.ts", 1),
                body: None,
                exported: Some(true),
                forwards_to: None,
                forwards_field: None,
                origin: Origin::Source,
            },
        ]
    };

    let internal_state_ref = ReferenceRecord {
        from: DeclarationId("Q#push".into()),
        target: ReferenceTarget::Internal(DeclarationId("Q#items".into())),
        kinds: BTreeSet::from([ReferenceKind::Write]),
        resolution: Resolution::Semantic,
        site: span("src/m.ts", 1),
        context: ctx(),
        type_only: false,
        dynamic_or_conditional: false,
    };

    // Base: Q has private `items`, Outsider only calls derived `Q#len` (M12: not a leak)
    let base_decls = make_decls(Visibility::Private);
    let base_refs = vec![
        internal_state_ref.clone(),
        ReferenceRecord {
            from: DeclarationId("Outsider".into()),
            target: ReferenceTarget::Internal(DeclarationId("Q#len".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/m.ts", 1),
            context: ctx(),
            type_only: false,
            dynamic_or_conditional: false,
        },
    ];
    let base_owners = crate::architecture::classify_behavioral_abstractions(
        &modules,
        &base_decls,
        &base_refs,
        true,
        true,
    );
    assert!(base_owners.contains(&DeclarationId("Q".into())));
    let base_leaks = crate::architecture::collect_encapsulation_leaks(
        &modules,
        &base_decls,
        &base_refs,
        &base_owners,
        crate::architecture::LeakCollectionOptions {
            decl_graph: None,
            tangle_insider_compat: false,
            exclude_tests: true,
            exclude_generated: true,
        },
    );
    assert!(base_leaks.is_empty(), "M12 copy getter must not be a leak");

    // Head: Q exposes `items` as Public (M13 sticky owner), Outsider calls forwarding getter (M11 Reach)
    // AND writes directly to `Q#items` (M10 Write), AND forms a mutual tangle with Q (M14 default keeps leak!)
    let head_decls = make_decls(Visibility::Public);
    let head_refs = vec![
        internal_state_ref,
        ReferenceRecord {
            from: DeclarationId("Outsider".into()),
            target: ReferenceTarget::Internal(DeclarationId("Q#raw_items".into())),
            kinds: BTreeSet::from([ReferenceKind::Call]),
            resolution: Resolution::Semantic,
            site: span("src/m.ts", 1),
            context: ctx(),
            type_only: false,
            dynamic_or_conditional: false,
        },
        ReferenceRecord {
            from: DeclarationId("Outsider".into()),
            target: ReferenceTarget::Internal(DeclarationId("Q#items".into())),
            kinds: BTreeSet::from([ReferenceKind::Write]),
            resolution: Resolution::Semantic,
            site: span("src/m.ts", 1),
            context: ctx(),
            type_only: false,
            dynamic_or_conditional: false,
        },
    ];
    let mut sticky_owners = crate::architecture::classify_behavioral_abstractions(
        &modules,
        &head_decls,
        &head_refs,
        true,
        true,
    );
    assert!(!sticky_owners.contains(&DeclarationId("Q".into())));
    sticky_owners.extend(base_owners.iter().cloned()); // M13 baseline-sticky

    let tangle_graph = graph_from_edges(&[("Q", "Outsider"), ("Outsider", "Q")]);
    let head_leaks = crate::architecture::collect_encapsulation_leaks(
        &modules,
        &head_decls,
        &head_refs,
        &sticky_owners,
        crate::architecture::LeakCollectionOptions {
            decl_graph: Some(&tangle_graph),
            tangle_insider_compat: false, // M14 default policy: tangle does NOT erase leak
            exclude_tests: true,
            exclude_generated: true,
        },
    );
    let findings = crate::architecture::rules::encapsulation::evaluate_encapsulation_erosion(
        &base_leaks,
        &head_leaks,
        rule,
    );
    assert_eq!(
        findings.len(),
        2,
        "must report both new Write (M10) and new Reach (M11)"
    );
}

#[test]
fn m19_and_m20_tangled_mass_growth_and_disclosed_unjoined_coverage() {
    let policy = parse_policy(
        br#"
version = 1
[rules.tangle_growth]
severity = "warn"
mass_growth_limit = 0.08
"#,
    )
    .unwrap();
    let rule = &policy.config().rules.tangle_growth;

    let decls = vec![
        DeclarationRecord {
            id: DeclarationId("a::f".into()),
            module: ModuleId("a".into()),
            kind: DeclarationKind::Function,
            name: "f".into(),
            qualified_name: "a::f".into(),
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
            id: DeclarationId("b::g".into()),
            module: ModuleId("b".into()),
            kind: DeclarationKind::Function,
            name: "g".into(),
            qualified_name: "b::g".into(),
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

    // M20: structural index has no matching function for `a::f` or `b::g` -> explicitly unjoined, zero fabricated mass
    let empty_structural = build_index(
        &SourceSnapshot {
            id: "empty".into(),
            entries: vec![],
        },
        &policy,
        &AtomicBool::new(false),
        ResourceLimits::default(),
    )
    .unwrap();
    let (joined_map, cov) = crate::architecture::join_structural_mass(&decls, &empty_structural);
    assert!(joined_map.is_empty());
    assert_eq!(cov.eligible_declarations, 2);
    assert_eq!(cov.joined_declarations, 0);
    assert_eq!(cov.unjoined_declarations, 2);
    assert_eq!(cov.total_joined_mass, 0.0);

    // M19: Tangled mass 100 -> 110 (+10% > 8%), total mass 200 -> 1000 (ratio falls 0.50 -> 0.11)
    let g = graph_from_edges(&[("a::f", "b::g"), ("b::g", "a::f")]);
    let diff = compare_graphs(&g, &g, &empty_renames(), &no_incomplete()).unwrap();
    let base_mass = BTreeMap::from([
        (DeclarationId("a::f".into()), 50.0),
        (DeclarationId("b::g".into()), 50.0),
    ]);
    let head_mass = BTreeMap::from([
        (DeclarationId("a::f".into()), 55.0),
        (DeclarationId("b::g".into()), 55.0),
    ]);
    let base_cov = crate::architecture::MassJoinCoverage {
        eligible_declarations: 2,
        joined_declarations: 2,
        unjoined_declarations: 0,
        total_joined_mass: 200.0,
    };
    let head_cov = crate::architecture::MassJoinCoverage {
        eligible_declarations: 2,
        joined_declarations: 2,
        unjoined_declarations: 0,
        total_joined_mass: 1000.0,
    };
    let findings = crate::architecture::rules::tangles::evaluate_tangle_growth(
        &crate::architecture::rules::tangles::TangleEvalContext {
            diff: &diff,
            base_graph: &g,
            head_graph: &g,
            base_declarations: &decls,
            head_declarations: &decls,
            base_decl_mass: &base_mass,
            head_decl_mass: &head_mass,
            base_mass_cov: &base_cov,
            head_mass_cov: &head_cov,
            most_in_mind: 7,
            rule,
            max_witnesses: 8,
        },
    );
    assert_eq!(
        findings.len(),
        1,
        "M19 absolute tangled mass growth must not be concealed by lower ratio"
    );
    assert_eq!(findings[0].properties["base_tangled_mass"], "100.00");
    assert_eq!(findings[0].properties["head_tangled_mass"], "110.00");
}

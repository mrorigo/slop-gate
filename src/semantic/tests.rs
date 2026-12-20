// Rust guideline compliant 2026-12-20
//! P2 tests: bounded SCIP decoding, UTF-16/emoji spans, security boundaries, mock runner, and native provider spikes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::api::{EntryKind, SnapshotEntry, SourceSnapshot};
use crate::architecture::{
    Capability, ContextId, Digest, Language, ModuleProjectionKind, ProjectId, ReferenceTarget,
    ScopeStatus, project_sibling_module_graphs,
};
use crate::error::{AppError, AppResult};
use crate::semantic::{
    CommandOutput, CommandSpec, ExecutionTrustMode, HostCommandRunner, HostLimits,
    MaterializedSnapshot, PyreflyConfig, PyreflyScipProvider, RustAnalyzerConfig,
    RustAnalyzerScipProvider, ScipImportLimits, ScipProvenanceEnvelope, SemanticProvider,
    SemanticRequest, TsrsApiSession, TsrsConfig, TsrsProjectInfo, TsrsProvider, TsrsSessionFactory,
    TsrsSymbolInfo, decode_scip_index, import_scip_bytes,
};

// Minimal Protobuf wire encoder for deterministic unit-test SCIP payloads.
fn push_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn push_bytes_field(out: &mut Vec<u8>, field_num: u32, data: &[u8]) {
    push_varint(out, (u64::from(field_num) << 3) | 2);
    push_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn push_varint_field(out: &mut Vec<u8>, field_num: u32, val: u64) {
    push_varint(out, u64::from(field_num) << 3);
    push_varint(out, val);
}

fn encode_occurrence(range: &[i32], symbol: &str, roles: u64, enclosing: &[i32]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut packed_range = Vec::new();
    for &v in range {
        push_varint(&mut packed_range, v as u64);
    }
    push_bytes_field(&mut out, 1, &packed_range);
    push_bytes_field(&mut out, 2, symbol.as_bytes());
    if roles != 0 {
        push_varint_field(&mut out, 3, roles);
    }
    if !enclosing.is_empty() {
        let mut packed_enc = Vec::new();
        for &v in enclosing {
            push_varint(&mut packed_enc, v as u64);
        }
        push_bytes_field(&mut out, 7, &packed_enc);
    }
    out
}

fn encode_document(path: &str, lang: &str, pos_enc: u64, occs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    push_bytes_field(&mut out, 1, path.as_bytes());
    for occ in occs {
        push_bytes_field(&mut out, 2, occ);
    }
    push_bytes_field(&mut out, 4, lang.as_bytes());
    if pos_enc != 0 {
        push_varint_field(&mut out, 5, pos_enc);
    }
    out
}

fn encode_index(tool_name: &str, tool_ver: &str, docs: &[Vec<u8>]) -> Vec<u8> {
    let mut tool_info = Vec::new();
    push_bytes_field(&mut tool_info, 1, tool_name.as_bytes());
    push_bytes_field(&mut tool_info, 2, tool_ver.as_bytes());
    let mut meta = Vec::new();
    push_bytes_field(&mut meta, 2, &tool_info);

    let mut out = Vec::new();
    push_bytes_field(&mut out, 1, &meta);
    for doc in docs {
        push_bytes_field(&mut out, 2, doc);
    }
    out
}

fn make_envelope(lang: Language) -> ScipProvenanceEnvelope {
    ScipProvenanceEnvelope {
        language: lang,
        project: ProjectId("demo".into()),
        context: ContextId("default".into()),
        context_fingerprint: Digest::of_bytes(b"ctx"),
        provider_name: None,
        provider_version: None,
        provider_build_digest: None,
    }
}

#[test]
fn scip_importer_normalizes_utf16_emoji_crlf_and_strips_version_from_identity() {
    // Emoji `😀` is 4 bytes in UTF-8 and 2 code units in UTF-16.
    // Line 0: "// 😀\r\n"
    // Line 1: "pub struct S { pub x: i32 }\r\n"
    // Line 2: "pub fn f(s: &S) -> i32 { s.x }" (no trailing newline)
    let src_a = "// 😀\r\npub struct S { pub x: i32 }\r\n"
        .as_bytes()
        .to_vec();
    let src_b = "pub fn f(s: &S) -> i32 { s.x }".as_bytes().to_vec();

    let snapshot = SourceSnapshot {
        id: "snap-1".into(),
        entries: vec![
            SnapshotEntry {
                path: "src/a.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: src_a,
            },
            SnapshotEntry {
                path: "src/b.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: src_b,
            },
        ],
    };

    let build_scip = |pkg_ver: &str| {
        let sym_s = format!("rust-analyzer cargo demo {pkg_ver} a/S#");
        let sym_x = format!("rust-analyzer cargo demo {pkg_ver} a/S#x.");
        let sym_f = format!("rust-analyzer cargo demo {pkg_ver} b/f().");

        let doc_a = encode_document(
            "src/a.rs",
            "rust",
            2, // UTF-16
            &[
                encode_occurrence(&[1, 11, 12], &sym_s, 1, &[1, 0, 1, 27]),
                encode_occurrence(&[1, 19, 20], &sym_x, 1, &[1, 15, 1, 25]),
            ],
        );
        let doc_b = encode_document(
            "src/b.rs",
            "rust",
            2, // UTF-16
            &[
                encode_occurrence(&[0, 7, 8], &sym_f, 1, &[0, 0, 0, 30]),
                encode_occurrence(&[0, 27, 28], &sym_x, 0, &[]),
            ],
        );
        // External document not in snapshot must be ignored.
        let doc_ext = encode_document("vendor/ext.rs", "rust", 1, &[]);
        encode_index("rust-analyzer", "1.99.1", &[doc_a, doc_b, doc_ext])
    };

    let scip_v1 = build_scip("0.1.0");
    let scip_v2 = build_scip("0.2.0");

    let bundle1 = import_scip_bytes(
        &scip_v1,
        &snapshot,
        &make_envelope(Language::Rust),
        &ScipImportLimits::default(),
    )
    .unwrap();
    let bundle2 = import_scip_bytes(
        &scip_v2,
        &snapshot,
        &make_envelope(Language::Rust),
        &ScipImportLimits::default(),
    )
    .unwrap();

    // Version bump must not reset canonical DeclarationIds.
    let ids1: Vec<_> = bundle1.declarations.iter().map(|d| &d.id).collect();
    let ids2: Vec<_> = bundle2.declarations.iter().map(|d| &d.id).collect();
    assert_eq!(ids1, ids2);

    // Owner of field `S#x.` must link to `S#`.
    let field_decl = bundle1.declarations.iter().find(|d| d.name == "x").unwrap();
    assert!(
        field_decl
            .owner
            .as_ref()
            .is_some_and(|o| o.0.ends_with("a/S#"))
    );

    // Reference `s.x` in `src/b.rs` must resolve internally to `S#x.` from enclosing `b/f().`.
    assert_eq!(bundle1.references.len(), 1);
    let r = &bundle1.references[0];
    assert!(r.from.0.ends_with("b/f()."));
    assert!(matches!(&r.target, ReferenceTarget::Internal(id) if id.0.ends_with("a/S#x.")));

    // Sibling module graph must contain edge `demo::b -> demo::a`.
    let graphs = project_sibling_module_graphs(
        &bundle1.modules,
        &bundle1.declarations,
        &bundle1.references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    let g = graphs.get(&ContextId("default".into())).unwrap();
    assert!(
        g.edge_pairs()
            .contains(&("demo::b".into(), "demo::a".into()))
    );

    // AccessClassification must be Partial because symbol_roles == 0 on the reference.
    let access_cov = bundle1
        .coverage
        .iter()
        .find(|c| c.capability == Capability::AccessClassification)
        .unwrap();
    assert_eq!(access_cov.status, ScopeStatus::Partial);
}

#[test]
fn scip_importer_isolates_build_rs_and_excludes_crate_root_hub_edges() {
    let snapshot = SourceSnapshot {
        id: "build-rs-dup".into(),
        entries: vec![
            SnapshotEntry {
                path: "build.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"fn main() {}\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/lib.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"pub mod a;\npub mod b;\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/a.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"pub struct S;\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/b.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"use crate::a::S;\npub fn f(_: S) {}\n".to_vec(),
            },
        ],
    };

    let sym_crate = "rust-analyzer cargo demo 0.1.0 crate/";
    let sym_a = "rust-analyzer cargo demo 0.1.0 a/";
    let sym_s = "rust-analyzer cargo demo 0.1.0 a/S#";
    let sym_f = "rust-analyzer cargo demo 0.1.0 b/f().";

    let doc_build = encode_document(
        "build.rs",
        "rust",
        1,
        &[encode_occurrence(&[0, 0, 12], sym_crate, 1, &[0, 0, 12])],
    );
    let doc_lib = encode_document(
        "src/lib.rs",
        "rust",
        1,
        &[encode_occurrence(&[0, 0, 10], sym_crate, 1, &[0, 0, 10])],
    );
    let doc_a = encode_document(
        "src/a.rs",
        "rust",
        1,
        &[
            encode_occurrence(&[0, 0, 13], sym_a, 1, &[0, 0, 13]),
            encode_occurrence(&[0, 11, 12], sym_s, 1, &[0, 0, 13]),
        ],
    );
    let doc_b = encode_document(
        "src/b.rs",
        "rust",
        1,
        &[
            encode_occurrence(&[0, 4, 9], sym_crate, 0, &[]),
            encode_occurrence(&[0, 11, 12], sym_a, 0, &[]),
            encode_occurrence(&[0, 14, 15], sym_s, 0, &[]),
            encode_occurrence(&[1, 7, 8], sym_f, 1, &[1, 0, 1, 17]),
        ],
    );

    let scip = encode_index(
        "rust-analyzer",
        "1.99.1",
        &[doc_build, doc_lib, doc_a, doc_b],
    );
    let bundle = import_scip_bytes(
        &scip,
        &snapshot,
        &make_envelope(Language::Rust),
        &ScipImportLimits::default(),
    )
    .unwrap();

    // `a/` and `crate/` must be ModuleScope (never tangled declaration nodes).
    assert!(
        bundle
            .declarations
            .iter()
            .filter(|d| d.qualified_name.ends_with('/'))
            .all(|d| d.kind == crate::architecture::DeclarationKind::ModuleScope)
    );

    // `demo::b` must point ONLY to `demo::a`, never to `demo::build` or `demo::crate`.
    let graphs = project_sibling_module_graphs(
        &bundle.modules,
        &bundle.declarations,
        &bundle.references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    let edges = graphs[&ContextId("default".into())].edge_pairs();
    assert_eq!(
        edges,
        std::collections::BTreeSet::from([("demo::b".to_string(), "demo::a".to_string())])
    );
}

#[test]
fn scip_decoder_enforces_size_count_and_wire_safety_bounds() {
    let tiny = ScipImportLimits {
        max_scip_bytes: 4,
        ..ScipImportLimits::default()
    };
    assert!(matches!(
        decode_scip_index(&[0u8; 8], &tiny),
        Err(AppError::BudgetExceeded(_))
    ));

    // Truncated varint must fail safely.
    assert!(decode_scip_index(&[0x80, 0x80], &ScipImportLimits::default()).is_err());

    // Document count limit.
    let doc = encode_document("src/a.rs", "rust", 1, &[]);
    let bytes = encode_index("t", "1", &[doc.clone(), doc]);
    let doc_limit = ScipImportLimits {
        max_documents: 1,
        ..ScipImportLimits::default()
    };
    assert!(matches!(
        decode_scip_index(&bytes, &doc_limit),
        Err(AppError::BudgetExceeded(_))
    ));
}

struct MockRunner {
    calls: AtomicUsize,
    exit_code: Option<i32>,
    write_scip: Option<Vec<u8>>,
}

impl HostCommandRunner for MockRunner {
    fn run(
        &self,
        spec: &CommandSpec,
        _limits: &HostLimits,
        cancellation: &AtomicBool,
    ) -> AppResult<CommandOutput> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if cancellation.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled);
        }
        // If `--report-scip <path>` or `--output <path>` was passed, write mock SCIP bytes there.
        if let Some(bytes) = &self.write_scip {
            for window in spec.args.windows(2) {
                if window[0] == "--report-scip" || window[0] == "--output" {
                    std::fs::write(&window[1], bytes).unwrap();
                }
            }
        }
        Ok(CommandOutput {
            exit_code: self.exit_code,
            stdout: Vec::new(),
            stderr: b"mock diagnostic".to_vec(),
            stderr_truncated: false,
        })
    }
}

#[test]
fn rust_analyzer_provider_refuses_restricted_mode_without_spawning() {
    let runner = MockRunner {
        calls: AtomicUsize::new(0),
        exit_code: Some(0),
        write_scip: None,
    };
    let provider = RustAnalyzerScipProvider::with_runner(
        RustAnalyzerConfig {
            executable: PathBuf::from("rust-analyzer"),
            version: "1.99.1".into(),
            build_digest: None,
            num_threads: Some(1),
            scip_limits: ScipImportLimits::default(),
        },
        runner,
    );
    let request = SemanticRequest {
        snapshot: SourceSnapshot {
            id: "s".into(),
            entries: vec![],
        },
        project: ProjectId("demo".into()),
        context: ContextId("default".into()),
        trust_mode: ExecutionTrustMode::Restricted,
        limits: HostLimits::default(),
    };
    let res = provider.collect(&request, &AtomicBool::new(false));
    assert!(matches!(res, Err(AppError::UnsupportedRequiredInput(_))));
}

#[test]
fn pyrefly_provider_accepts_valid_scip_with_nonzero_type_error_exit_and_rejects_missing_scip() {
    let snapshot = SourceSnapshot {
        id: "py-snap".into(),
        entries: vec![SnapshotEntry {
            path: "pkg/a.py".into(),
            kind: EntryKind::File,
            mode: 0o100644,
            bytes: b"def f() -> int:\n    return 1\n".to_vec(),
        }],
    };
    let doc = encode_document(
        "pkg/a.py",
        "python",
        1,
        &[encode_occurrence(
            &[0, 4, 5],
            "scip-python python demo 0.1.0 `pkg.a`/f().",
            1,
            &[0, 0, 1, 12],
        )],
    );
    let scip_bytes = encode_index("pyrefly", "1.5.3", &[doc]);

    let ok_runner = MockRunner {
        calls: AtomicUsize::new(0),
        exit_code: Some(1), // Pyrefly type-error exit code
        write_scip: Some(scip_bytes),
    };
    let provider = PyreflyScipProvider::with_runner(
        PyreflyConfig {
            executable: PathBuf::from("pyrefly"),
            version: "1.5.3".into(),
            build_digest: None,
            python_version: "3.12".into(),
            python_platform: "linux".into(),
            site_packages_paths: vec![],
            threads: Some(1),
            scip_limits: ScipImportLimits::default(),
        },
        ok_runner,
    );
    let request = SemanticRequest {
        snapshot: snapshot.clone(),
        project: ProjectId("demo".into()),
        context: ContextId("default".into()),
        trust_mode: ExecutionTrustMode::Restricted,
        limits: HostLimits::default(),
    };
    let bundle = provider.collect(&request, &AtomicBool::new(false)).unwrap();
    assert_eq!(bundle.files.len(), 1);
    assert!(bundle.declarations.iter().any(|d| d.name == "f"));

    // Missing SCIP output on failure must return an explicit error.
    let fail_runner = MockRunner {
        calls: AtomicUsize::new(0),
        exit_code: Some(2),
        write_scip: None,
    };
    let fail_provider = PyreflyScipProvider::with_runner(
        PyreflyConfig {
            executable: PathBuf::from("pyrefly"),
            version: "1.5.3".into(),
            build_digest: None,
            python_version: "3.12".into(),
            python_platform: "linux".into(),
            site_packages_paths: vec![],
            threads: Some(1),
            scip_limits: ScipImportLimits::default(),
        },
        fail_runner,
    );
    assert!(
        fail_provider
            .collect(&request, &AtomicBool::new(false))
            .is_err()
    );
}

#[test]
fn materialized_snapshot_rejects_traversal_and_case_collisions() {
    let bad_traversal = SourceSnapshot {
        id: "bad".into(),
        entries: vec![SnapshotEntry {
            path: "../escape.rs".into(),
            kind: EntryKind::File,
            mode: 0o100644,
            bytes: b"fn x() {}".to_vec(),
        }],
    };
    assert!(MaterializedSnapshot::create(&bad_traversal, "test").is_err());

    let bad_case = SourceSnapshot {
        id: "bad-case".into(),
        entries: vec![
            SnapshotEntry {
                path: "src/Foo.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"fn a() {}".to_vec(),
            },
            SnapshotEntry {
                path: "src/foo.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"fn b() {}".to_vec(),
            },
        ],
    };
    assert!(MaterializedSnapshot::create(&bad_case, "test").is_err());
}

/// Native integration test exercising real `rust-analyzer` and `pyrefly` binaries when configured.
///
/// Run with: `RUST_ANALYZER_BIN=rust-analyzer PYREFLY_BIN=<path> cargo test -- --ignored native_`
#[test]
#[ignore]
fn native_rust_analyzer_and_pyrefly_produce_cross_module_graphs() {
    let ra_bin = std::env::var("RUST_ANALYZER_BIN").unwrap_or_else(|_| "rust-analyzer".into());
    let ra_snapshot = SourceSnapshot {
        id: "native-rust".into(),
        entries: vec![
            SnapshotEntry {
                path: "Cargo.toml".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"[package]\nname = \"demo_ra\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                    .to_vec(),
            },
            SnapshotEntry {
                path: "src/lib.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"pub mod a;\npub mod b;\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/a.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"pub struct Counter { pub value: i32 }\nimpl Counter { pub fn inc(&mut self) { self.value += 1; } }\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/b.rs".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"use crate::a::Counter;\npub fn bump(c: &mut Counter) -> i32 { c.value = 1; c.inc(); c.value }\n".to_vec(),
            },
        ],
    };
    let ra_provider = RustAnalyzerScipProvider::new(RustAnalyzerConfig {
        executable: PathBuf::from(ra_bin),
        version: "1.99.1".into(),
        build_digest: None,
        num_threads: Some(2),
        scip_limits: ScipImportLimits::default(),
    });
    let ra_bundle = ra_provider
        .collect(
            &SemanticRequest {
                snapshot: ra_snapshot,
                project: ProjectId("demo_ra".into()),
                context: ContextId("default".into()),
                trust_mode: ExecutionTrustMode::IsolatedSandbox,
                limits: HostLimits::default(),
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    let ra_graphs = project_sibling_module_graphs(
        &ra_bundle.modules,
        &ra_bundle.declarations,
        &ra_bundle.references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    let ra_edges = ra_graphs[&ContextId("default".into())].edge_pairs();
    assert!(
        ra_edges.contains(&("demo_ra::b".into(), "demo_ra::a".into())),
        "expected demo_ra::b -> demo_ra::a in {ra_edges:?}"
    );

    if let Ok(pyrefly_bin) = std::env::var("PYREFLY_BIN") {
        let py_snapshot = SourceSnapshot {
            id: "native-py".into(),
            entries: vec![
                SnapshotEntry {
                    path: "pyproject.toml".into(),
                    kind: EntryKind::File,
                    mode: 0o100644,
                    bytes: b"[project]\nname = \"demo-py\"\nversion = \"0.1.0\"\n".to_vec(),
                },
                SnapshotEntry {
                    path: "pkg/__init__.py".into(),
                    kind: EntryKind::File,
                    mode: 0o100644,
                    bytes: b"from .a import Counter\n".to_vec(),
                },
                SnapshotEntry {
                    path: "pkg/a.py".into(),
                    kind: EntryKind::File,
                    mode: 0o100644,
                    bytes: b"class Counter:\n    def __init__(self, v: int) -> None:\n        self.value = v\n    def inc(self) -> None:\n        self.value += 1\n".to_vec(),
                },
                SnapshotEntry {
                    path: "pkg/b.py".into(),
                    kind: EntryKind::File,
                    mode: 0o100644,
                    bytes: b"from pkg.a import Counter\ndef bump(c: Counter) -> int:\n    c.value = 1\n    c.inc()\n    return c.value\n".to_vec(),
                },
            ],
        };
        let py_provider = PyreflyScipProvider::new(PyreflyConfig {
            executable: PathBuf::from(pyrefly_bin),
            version: "1.5.3".into(),
            build_digest: None,
            python_version: "3.12".into(),
            python_platform: "linux".into(),
            site_packages_paths: vec![],
            threads: Some(2),
            scip_limits: ScipImportLimits::default(),
        });
        let py_bundle = py_provider
            .collect(
                &SemanticRequest {
                    snapshot: py_snapshot,
                    project: ProjectId("demo_py".into()),
                    context: ContextId("default".into()),
                    trust_mode: ExecutionTrustMode::Restricted,
                    limits: HostLimits::default(),
                },
                &AtomicBool::new(false),
            )
            .unwrap();
        let py_graphs = project_sibling_module_graphs(
            &py_bundle.modules,
            &py_bundle.declarations,
            &py_bundle.references,
            ModuleProjectionKind::Knowledge,
            true,
            true,
        );
        let py_edges = py_graphs[&ContextId("default".into())].edge_pairs();
        assert!(
            py_edges.contains(&("demo_py::pkg::b".into(), "demo_py::pkg::a".into())),
            "expected demo_py::pkg::b -> demo_py::pkg::a in {py_edges:?}"
        );
    }
}

struct MockTsrsSession {
    cwd: PathBuf,
}

impl TsrsApiSession for MockTsrsSession {
    fn open_snapshot(
        &mut self,
        _tsconfig_abs_paths: &[PathBuf],
    ) -> AppResult<(u64, Vec<TsrsProjectInfo>)> {
        Ok((
            1,
            vec![TsrsProjectInfo {
                handle: 1,
                file_names: vec![
                    self.cwd.join("src/a.ts").to_string_lossy().into_owned(),
                    self.cwd.join("src/b.ts").to_string_lossy().into_owned(),
                ],
            }],
        ))
    }

    fn get_symbols_at_positions(
        &mut self,
        _snapshot_id: u64,
        _project_handle: u64,
        file_abs_path: &std::path::Path,
        positions: &[u32],
    ) -> AppResult<Vec<Option<TsrsSymbolInfo>>> {
        let a_abs = self.cwd.join("src/a.ts").to_string_lossy().into_owned();
        let is_b = file_abs_path.ends_with("src/b.ts");
        let text = std::fs::read_to_string(file_abs_path).unwrap_or_default();
        Ok(positions
            .iter()
            .map(|&pos| {
                if !is_b {
                    return None;
                }
                let slice = text.get(pos as usize..).unwrap_or("");
                if slice.starts_with("value") {
                    Some(TsrsSymbolInfo {
                        reference: None,
                        name: "value".into(),
                        flags: 4,
                        file_name: Some(a_abs.clone()),
                        parent_id: None,
                        symbol_id: Some(10),
                    })
                } else if slice.starts_with("inc") {
                    Some(TsrsSymbolInfo {
                        reference: None,
                        name: "inc".into(),
                        flags: 8192,
                        file_name: Some(a_abs.clone()),
                        parent_id: None,
                        symbol_id: Some(11),
                    })
                } else if slice.starts_with("Counter") {
                    Some(TsrsSymbolInfo {
                        reference: Some(serde_json::json!({"id": 12})),
                        name: "Counter".into(),
                        flags: 2_097_152, // Alias
                        file_name: Some(file_abs_path.to_string_lossy().into_owned()),
                        parent_id: None,
                        symbol_id: Some(12),
                    })
                } else {
                    None
                }
            })
            .collect())
    }

    fn get_aliased_symbol(
        &mut self,
        _snapshot_id: u64,
        _project_handle: u64,
        _symbol_ref: &serde_json::Value,
    ) -> AppResult<Option<TsrsSymbolInfo>> {
        Ok(Some(TsrsSymbolInfo {
            reference: None,
            name: "Counter".into(),
            flags: 32,
            file_name: Some(self.cwd.join("src/a.ts").to_string_lossy().into_owned()),
            parent_id: None,
            symbol_id: Some(100),
        }))
    }
}

struct MockTsrsFactory;

impl TsrsSessionFactory for MockTsrsFactory {
    type Session = MockTsrsSession;

    fn start(
        &self,
        _executable: &std::path::Path,
        cwd: &std::path::Path,
        _limits: &HostLimits,
    ) -> AppResult<Self::Session> {
        Ok(MockTsrsSession {
            cwd: cwd.to_path_buf(),
        })
    }
}

#[test]
fn tsrs_provider_mock_classifies_writes_calls_and_aliases() {
    let snapshot = SourceSnapshot {
        id: "ts-mock".into(),
        entries: vec![
            SnapshotEntry {
                path: "tsconfig.json".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"{}".to_vec(),
            },
            SnapshotEntry {
                path: "src/a.ts".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"export class Counter { public value: number = 0; inc(): void { this.value += 1; } }\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/b.ts".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"import type { Counter } from './a';\nexport function bump(c: Counter): number { c.value = 10; c.inc(); return c.value; }\n".to_vec(),
            },
        ],
    };

    let provider = TsrsProvider::with_factory(
        TsrsConfig {
            executable: PathBuf::from("tsrs"),
            version: "7.1.0".into(),
            build_digest: None,
            tsconfig_paths: vec![],
        },
        MockTsrsFactory,
    );
    let bundle = provider
        .collect(
            &SemanticRequest {
                snapshot,
                project: ProjectId("demo_ts".into()),
                context: ContextId("default".into()),
                trust_mode: ExecutionTrustMode::Restricted,
                limits: HostLimits::default(),
            },
            &AtomicBool::new(false),
        )
        .unwrap();

    // Verify Write to `value` and Call to `inc` were classified and resolved internally.
    assert!(bundle.references.iter().any(|r| {
        r.kinds.contains(&crate::architecture::ReferenceKind::Write)
            && matches!(&r.target, ReferenceTarget::Internal(id) if id.0.ends_with("#value"))
    }));
    assert!(bundle.references.iter().any(|r| {
        r.kinds.contains(&crate::architecture::ReferenceKind::Call)
            && matches!(&r.target, ReferenceTarget::Internal(id) if id.0.ends_with("#inc"))
    }));
    // Verify sibling edge `demo_ts::src::b -> demo_ts::src::a`.
    let graphs = project_sibling_module_graphs(
        &bundle.modules,
        &bundle.declarations,
        &bundle.references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    assert!(
        graphs[&ContextId("default".into())]
            .edge_pairs()
            .contains(&("demo_ts::src::b".into(), "demo_ts::src::a".into()))
    );
}

/// Live native integration test exercising standalone `tsrs 7.1.0` (`--api --async`) without Node.js.
///
/// Run with: `TSRS_BIN=<path> cargo test --offline -- --ignored native_tsrs_`
#[test]
#[ignore]
fn native_tsrs_resolves_cross_module_members_barrels_and_is_deterministic() {
    let tsrs_bin = std::env::var("TSRS_BIN").expect("set TSRS_BIN to standalone tsrs binary");
    let snapshot = SourceSnapshot {
        id: "native-ts".into(),
        entries: vec![
            SnapshotEntry {
                path: "tsconfig.json".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: br#"{"compilerOptions":{"target":"ES2022","module":"ESNext","moduleResolution":"Bundler","strict":true,"noEmit":true},"include":["src/**/*.ts"]}"#.to_vec(),
            },
            SnapshotEntry {
                path: "src/a.ts".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"export class Counter {\n  public value: number = 0;\n  inc(): void { this.value += 1; }\n}\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/barrel/index.ts".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"export { Counter } from '../a';\n".to_vec(),
            },
            SnapshotEntry {
                path: "src/b.ts".into(),
                kind: EntryKind::File,
                mode: 0o100644,
                bytes: b"import { Counter } from './barrel';\nexport function bump(c: Counter): number {\n  c.value = 10;\n  c.inc();\n  return c.value;\n}\n".to_vec(),
            },
        ],
    };

    let provider = TsrsProvider::new(TsrsConfig {
        executable: PathBuf::from(tsrs_bin),
        version: "7.1.0".into(),
        build_digest: None,
        tsconfig_paths: vec![],
    });
    let req = SemanticRequest {
        snapshot,
        project: ProjectId("demo_ts".into()),
        context: ContextId("default".into()),
        trust_mode: ExecutionTrustMode::Restricted,
        limits: HostLimits::default(),
    };

    let b1 = provider.collect(&req, &AtomicBool::new(false)).unwrap();
    let b2 = provider.collect(&req, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        b1.canonical_digest().unwrap(),
        b2.canonical_digest().unwrap(),
        "repeated tsrs collections must be byte-identical"
    );

    // Barrel import must resolve through `src/barrel/index.ts` directly to `src/a.ts`'s Counter/value/inc.
    assert!(b1.references.iter().any(|r| {
        r.kinds.contains(&crate::architecture::ReferenceKind::Write)
            && matches!(&r.target, ReferenceTarget::Internal(id) if id.0.ends_with("Counter#value"))
    }));
    assert!(b1.references.iter().any(|r| {
        r.kinds.contains(&crate::architecture::ReferenceKind::Call)
            && matches!(&r.target, ReferenceTarget::Internal(id) if id.0.ends_with("Counter#inc"))
    }));

    let graphs = project_sibling_module_graphs(
        &b1.modules,
        &b1.declarations,
        &b1.references,
        ModuleProjectionKind::Knowledge,
        true,
        true,
    );
    let edges = graphs[&ContextId("default".into())].edge_pairs();
    assert!(
        edges.contains(&("demo_ts::src::b".into(), "demo_ts::src::a".into())),
        "expected demo_ts::src::b -> demo_ts::src::a in {edges:?}"
    );
}

// Rust guideline compliant 2026-12-20
//! TypeScript/TSX semantic provider backed by Oxc's Rust-native `tsrs --api --async` JSON-RPC server.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tree_sitter::{Node, Parser};

use crate::api::EntryKind;
use crate::architecture::{
    Capability, CoverageCounts, DeclarationId, DeclarationKind, DeclarationRecord, Digest,
    ExternalSymbolKey, FileIdentity, Language, ModuleId, ModuleRecord, Origin, ProjectId,
    ProviderDescriptor, ReferenceKind, ReferenceRecord, ReferenceTarget, Resolution,
    SEMANTIC_FACT_SCHEMA_VERSION, ScopeStatus, SemanticCoverage, SemanticFactBundle, SourceSpan,
    UnresolvedReason, Visibility, compute_snapshot_fingerprint,
};
use crate::error::{AppError, AppResult};
use crate::semantic::host::{HostLimits, MaterializedSnapshot, SemanticProvider, SemanticRequest};

/// TypeScript `SymbolFlags` bitmasks relevant to architectural normalization.
const TS_SYM_PROPERTY: u64 = 4;
const TS_SYM_CLASS: u64 = 32;
const TS_SYM_INTERFACE: u64 = 64;
const TS_SYM_ENUM: u64 = 384; // RegularEnum (128) | ConstEnum (256)
const TS_SYM_FUNCTION: u64 = 16;
const TS_SYM_METHOD: u64 = 8192;
const TS_SYM_GET_ACCESSOR: u64 = 32768;
const TS_SYM_SET_ACCESSOR: u64 = 65536;
const TS_SYM_TYPE_ALIAS: u64 = 524_288;
const TS_SYM_ALIAS: u64 = 2_097_152;

/// Configuration for [`TsrsProvider`].
#[derive(Debug, Clone)]
pub struct TsrsConfig {
    /// Trusted path to the pinned standalone `tsrs` native binary.
    pub executable: PathBuf,
    /// Pinned `tsrs` version string.
    pub version: String,
    /// Optional binary digest for provenance.
    pub build_digest: Option<Digest>,
    /// Repository-relative paths to `tsconfig.json` files to open; if empty, auto-discovers
    /// `tsconfig.json` entries inside the snapshot.
    pub tsconfig_paths: Vec<String>,
}

/// Resolved symbol payload returned by `tsrs --api` (`getSymbolsAtPositions` / `getAliasedSymbol`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TsrsSymbolInfo {
    /// Raw opaque reference object returned by `tsrs` (used for `getAliasedSymbol`).
    #[serde(default)]
    pub reference: Option<Value>,
    /// Unqualified symbol name.
    pub name: String,
    /// TypeScript `SymbolFlags` bitmask.
    #[serde(default)]
    pub flags: u64,
    /// Absolute file path of the declaring file, if available.
    #[serde(default)]
    pub file_name: Option<String>,
    /// Optional parent symbol ID (e.g. owning class/interface).
    #[serde(default)]
    pub parent_id: Option<u64>,
    /// Optional numeric symbol ID within this session.
    #[serde(default)]
    pub symbol_id: Option<u64>,
}

/// Project metadata returned by `tsrs` `createSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsrsProjectInfo {
    /// Numeric project handle used in subsequent requests.
    pub handle: u64,
    /// Absolute file names belonging to this configured project.
    pub file_names: Vec<String>,
}

/// Mockable `tsrs --api` JSON-RPC session boundary (`M-MOCKABLE-SYSCALLS`).
pub trait TsrsApiSession {
    /// Initializes the server and opens a snapshot for the given absolute `tsconfig.json` paths.
    fn open_snapshot(
        &mut self,
        tsconfig_abs_paths: &[PathBuf],
    ) -> AppResult<(u64, Vec<TsrsProjectInfo>)>;

    /// Resolves symbols at all UTF-8 byte `positions` in `file_abs_path` in one batch request.
    fn get_symbols_at_positions(
        &mut self,
        snapshot_id: u64,
        project_handle: u64,
        file_abs_path: &Path,
        positions: &[u32],
    ) -> AppResult<Vec<Option<TsrsSymbolInfo>>>;

    /// Follows an import/re-export alias symbol to its original target symbol.
    fn get_aliased_symbol(
        &mut self,
        snapshot_id: u64,
        project_handle: u64,
        symbol_ref: &Value,
    ) -> AppResult<Option<TsrsSymbolInfo>>;
}

/// Factory creating a [`TsrsApiSession`] for one materialized snapshot directory.
pub trait TsrsSessionFactory: Send + Sync {
    /// Concrete session type.
    type Session: TsrsApiSession;

    /// Spawns or opens a `tsrs` session rooted at `cwd`.
    fn start(&self, executable: &Path, cwd: &Path, limits: &HostLimits)
    -> AppResult<Self::Session>;
}

/// Production [`TsrsSessionFactory`] spawning `tsrs --api --async --cwd <dir>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemTsrsSessionFactory;

impl TsrsSessionFactory for SystemTsrsSessionFactory {
    type Session = StdioTsrsSession;

    fn start(
        &self,
        executable: &Path,
        cwd: &Path,
        limits: &HostLimits,
    ) -> AppResult<Self::Session> {
        StdioTsrsSession::spawn(executable, cwd, limits.max_stdout_bytes)
    }
}

/// Live JSON-RPC stdio session connected to `tsrs --api --async`.
pub struct StdioTsrsSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    max_frame_bytes: usize,
}

impl StdioTsrsSession {
    fn spawn(executable: &Path, cwd: &Path, max_frame_bytes: usize) -> AppResult<Self> {
        let mut child = Command::new(executable)
            .args(["--api", "--async", "--cwd"])
            .arg(cwd)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| AppError::Io {
                operation: "spawn tsrs --api",
                path: executable.to_path_buf(),
                source,
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::invalid("tsrs --api", "missing stdin pipe"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::invalid("tsrs --api", "missing stdout pipe"))?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
            max_frame_bytes,
        })
    }

    fn request(&mut self, method: &str, params: Value) -> AppResult<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|e| AppError::Persistence(e.to_string()))?;

        let header = format!("Content-Length: {}\r\n\r\n", payload.len());
        self.stdin
            .write_all(header.as_bytes())
            .and_then(|()| self.stdin.write_all(&payload))
            .and_then(|()| self.stdin.flush())
            .map_err(|source| AppError::Io {
                operation: "write tsrs JSON-RPC request",
                path: PathBuf::from("tsrs"),
                source,
            })?;

        let mut content_length: Option<usize> = None;
        let mut line = String::new();
        loop {
            line.clear();
            let n = self
                .stdout
                .read_line(&mut line)
                .map_err(|source| AppError::Io {
                    operation: "read tsrs JSON-RPC header",
                    path: PathBuf::from("tsrs"),
                    source,
                })?;
            if n == 0 {
                return Err(AppError::invalid(
                    "tsrs --api",
                    "unexpected EOF reading JSON-RPC header",
                ));
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                content_length = v.trim().parse::<usize>().ok();
            }
        }

        let len = content_length
            .ok_or_else(|| AppError::invalid("tsrs --api", "missing Content-Length header"))?;
        if len > self.max_frame_bytes {
            return Err(AppError::BudgetExceeded(format!(
                "tsrs JSON-RPC frame ({len} bytes) exceeds limit {}",
                self.max_frame_bytes
            )));
        }
        let mut body = vec![0u8; len];
        self.stdout
            .read_exact(&mut body)
            .map_err(|source| AppError::Io {
                operation: "read tsrs JSON-RPC body",
                path: PathBuf::from("tsrs"),
                source,
            })?;

        let resp: Value = serde_json::from_slice(&body)
            .map_err(|e| AppError::invalid("tsrs JSON-RPC", e.to_string()))?;
        if let Some(err) = resp.get("error") {
            return Err(AppError::invalid("tsrs JSON-RPC error", err.to_string()));
        }
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }
}

impl Drop for StdioTsrsSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl TsrsApiSession for StdioTsrsSession {
    fn open_snapshot(
        &mut self,
        tsconfig_abs_paths: &[PathBuf],
    ) -> AppResult<(u64, Vec<TsrsProjectInfo>)> {
        let _ = self.request("initialize", json!({}))?;
        let open_projects: Vec<String> = tsconfig_abs_paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let res = self.request("createSnapshot", json!({ "openProjects": open_projects }))?;
        let snap_id = res
            .get("snapshot")
            .and_then(Value::as_u64)
            .ok_or_else(|| AppError::invalid("tsrs createSnapshot", "missing snapshot id"))?;
        let mut projects = Vec::new();
        if let Some(arr) = res.get("projects").and_then(Value::as_array) {
            for proj in arr {
                let Some(handle) = proj.get("handle").and_then(Value::as_u64) else {
                    continue;
                };
                let file_names = proj
                    .get("parsedCommandLine")
                    .and_then(|p| p.get("fileNames"))
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                projects.push(TsrsProjectInfo { handle, file_names });
            }
        }
        Ok((snap_id, projects))
    }

    fn get_symbols_at_positions(
        &mut self,
        snapshot_id: u64,
        project_handle: u64,
        file_abs_path: &Path,
        positions: &[u32],
    ) -> AppResult<Vec<Option<TsrsSymbolInfo>>> {
        if positions.is_empty() {
            return Ok(Vec::new());
        }
        let res = self.request(
            "getSymbolsAtPositions",
            json!({
                "snapshot": snapshot_id,
                "project": project_handle,
                "file": file_abs_path.to_string_lossy(),
                "positions": positions,
            }),
        )?;
        let arr = res.as_array().ok_or_else(|| {
            AppError::invalid("tsrs getSymbolsAtPositions", "expected JSON array")
        })?;
        Ok(arr.iter().map(parse_tsrs_symbol).collect())
    }

    fn get_aliased_symbol(
        &mut self,
        snapshot_id: u64,
        project_handle: u64,
        symbol_ref: &Value,
    ) -> AppResult<Option<TsrsSymbolInfo>> {
        let res = self.request(
            "getAliasedSymbol",
            json!({
                "snapshot": snapshot_id,
                "project": project_handle,
                "symbol": symbol_ref,
            }),
        )?;
        Ok(parse_tsrs_symbol(&res))
    }
}

fn parse_tsrs_symbol(v: &Value) -> Option<TsrsSymbolInfo> {
    if v.is_null() {
        return None;
    }
    let name = v.get("name")?.as_str()?.to_string();
    let flags = v.get("flags").and_then(Value::as_u64).unwrap_or(0);
    let reference = v.get("reference").cloned();
    let file_name = reference
        .as_ref()
        .and_then(|r| r.get("file"))
        .and_then(|f| f.get("fileName"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let symbol_id = reference
        .as_ref()
        .and_then(|r| r.get("id"))
        .and_then(Value::as_u64);
    let parent_id = v
        .get("parent")
        .and_then(|p| p.get("id"))
        .and_then(Value::as_u64);
    Some(TsrsSymbolInfo {
        reference,
        name,
        flags,
        file_name,
        parent_id,
        symbol_id,
    })
}

/// Host semantic provider for TypeScript/TSX powered by standalone native `tsrs`.
#[derive(Debug, Clone)]
pub struct TsrsProvider<F = SystemTsrsSessionFactory> {
    config: TsrsConfig,
    factory: F,
}

impl TsrsProvider<SystemTsrsSessionFactory> {
    /// Creates a provider using the system `tsrs --api --async` binary.
    pub fn new(config: TsrsConfig) -> Self {
        Self {
            config,
            factory: SystemTsrsSessionFactory,
        }
    }
}

impl<F: TsrsSessionFactory> TsrsProvider<F> {
    /// Creates a provider with a caller-injected [`TsrsSessionFactory`] for deterministic testing.
    pub fn with_factory(config: TsrsConfig, factory: F) -> Self {
        Self { config, factory }
    }

    fn context_fingerprint(&self, request: &SemanticRequest) -> Digest {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"tsrs-api-v1\0");
        hasher.update(self.config.version.as_bytes());
        hasher.update(b"\0");
        hasher.update(request.context.0.as_bytes());
        Digest(hasher.finalize().to_hex().to_string())
    }
}

impl<F: TsrsSessionFactory> SemanticProvider for TsrsProvider<F> {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            name: "tsrs".to_string(),
            version: self.config.version.clone(),
            build_digest: self.config.build_digest.clone(),
            languages: BTreeSet::from([Language::TypeScript]),
            capabilities: BTreeSet::from([
                Capability::ModuleResolution,
                Capability::DeclarationResolution,
                Capability::MemberResolution,
                Capability::AccessClassification,
                Capability::OwnerAndVisibility,
                Capability::ImplementationRelationships,
            ]),
        }
    }

    fn collect(
        &self,
        request: &SemanticRequest,
        cancellation: &AtomicBool,
    ) -> AppResult<SemanticFactBundle> {
        if cancellation.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled);
        }

        let snapshot_fingerprint = compute_snapshot_fingerprint(&request.snapshot)?;
        let materialized = MaterializedSnapshot::create(&request.snapshot, "tsrs-api")?;
        let root_canonical = materialized
            .root()
            .canonicalize()
            .unwrap_or_else(|_| materialized.root().to_path_buf());

        let tsconfig_rel_paths: Vec<String> = if !self.config.tsconfig_paths.is_empty() {
            self.config.tsconfig_paths.clone()
        } else {
            request
                .snapshot
                .entries
                .iter()
                .filter(|e| {
                    e.kind == EntryKind::File
                        && (e.path == "tsconfig.json" || e.path.ends_with("/tsconfig.json"))
                })
                .map(|e| e.path.clone())
                .collect()
        };

        if tsconfig_rel_paths.is_empty() {
            return Err(AppError::UnsupportedRequiredInput(
                "tsrs provider requires at least one tsconfig.json in the snapshot".to_string(),
            ));
        }

        let tsconfig_abs_paths: Vec<PathBuf> = tsconfig_rel_paths
            .iter()
            .map(|p| root_canonical.join(p))
            .collect();

        let mut session =
            self.factory
                .start(&self.config.executable, &root_canonical, &request.limits)?;
        let (snap_id, projects) = session.open_snapshot(&tsconfig_abs_paths)?;

        // Map snapshot TS/TSX source bytes by repo-relative path.
        let mut snap_ts_files: BTreeMap<String, &[u8]> = BTreeMap::new();
        for entry in &request.snapshot.entries {
            if entry.kind == EntryKind::File && is_ts_source_path(&entry.path) {
                snap_ts_files.insert(entry.path.clone(), entry.bytes.as_slice());
            }
        }

        let mut files = Vec::new();
        let mut modules_map: BTreeMap<ModuleId, ModuleRecord> = BTreeMap::new();
        let mut declarations_map: BTreeMap<DeclarationId, DeclarationRecord> = BTreeMap::new();
        let mut references = Vec::new();
        let mut alias_cache: BTreeMap<u64, Option<TsrsSymbolInfo>> = BTreeMap::new();
        let mut indexed_files: BTreeSet<String> = BTreeSet::new();

        let mut total_sites: u64 = 0;
        let mut resolved_sites: u64 = 0;
        let mut unresolved_sites: u64 = 0;

        // First collect all declarations via Tree-sitter across snapshot TS files in projects.
        let mut project_file_pairs: Vec<(u64, String, PathBuf)> = Vec::new();
        for proj in &projects {
            for abs_str in &proj.file_names {
                if let Some(rel) = abs_to_repo_rel(abs_str, &root_canonical, materialized.root())
                    && snap_ts_files.contains_key(&rel)
                    && indexed_files.insert(rel.clone())
                {
                    project_file_pairs.push((proj.handle, rel.clone(), root_canonical.join(&rel)));
                }
            }
        }
        project_file_pairs.sort_by(|a, b| a.1.cmp(&b.1));

        // Per-file AST extraction cache.
        let mut file_asts: BTreeMap<String, TsFileAst> = BTreeMap::new();
        // Lookup: (repo_rel_path, symbol_name, optional_owner_name) -> DeclarationId
        let mut decl_lookup: BTreeMap<(String, String), Vec<DeclarationId>> = BTreeMap::new();

        for (_, rel_path, _) in &project_file_pairs {
            if cancellation.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled);
            }
            let Some(&bytes) = snap_ts_files.get(rel_path) else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };

            files.push(FileIdentity {
                path: rel_path.clone(),
                content_hash: Digest::of_bytes(bytes),
                byte_len: bytes.len() as u64,
                language: Some(Language::TypeScript),
            });

            let (mod_id, logical_path, parent_id) = derive_ts_module(rel_path, &request.project);
            let is_test = is_ts_test_path(rel_path);
            modules_map
                .entry(mod_id.clone())
                .or_insert_with(|| ModuleRecord {
                    id: mod_id.clone(),
                    language: Language::TypeScript,
                    project: request.project.clone(),
                    logical_path,
                    parent: parent_id,
                    source_files: vec![rel_path.clone()],
                    is_test,
                    is_generated: false,
                });
            ensure_ts_parent_modules(&mut modules_map, &mod_id, &request.project, rel_path);

            let scope_id = DeclarationId(format!("{}::<module_scope>", mod_id.0));
            declarations_map
                .entry(scope_id.clone())
                .or_insert_with(|| DeclarationRecord {
                    id: scope_id.clone(),
                    module: mod_id.clone(),
                    kind: DeclarationKind::ModuleScope,
                    name: "<module_scope>".to_string(),
                    qualified_name: format!("{}::<module_scope>", mod_id.0),
                    owner: None,
                    visibility: Visibility::Internal,
                    definition: SourceSpan {
                        path: rel_path.clone(),
                        start: 0,
                        end: 0,
                        start_line: 1,
                        start_col: 1,
                    },
                    body: None,
                    exported: None,
                    forwards_to: None,
                    forwards_field: None,
                    origin: Origin::Source,
                });

            let ast = extract_ts_file_ast(rel_path, text, &mod_id)?;
            for decl in &ast.declarations {
                decl_lookup
                    .entry((rel_path.clone(), decl.name.clone()))
                    .or_default()
                    .push(decl.id.clone());
                declarations_map
                    .entry(decl.id.clone())
                    .or_insert_with(|| decl.clone());
            }
            file_asts.insert(rel_path.clone(), ast);
        }

        // Batch-resolve every candidate reference site via `tsrs --api`.
        for (proj_handle, rel_path, abs_path) in &project_file_pairs {
            if cancellation.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled);
            }
            let Some(ast) = file_asts.get(rel_path) else {
                continue;
            };
            let positions: Vec<u32> = ast.sites.iter().map(|s| s.span.start).collect();
            let resolved_batch =
                session.get_symbols_at_positions(snap_id, *proj_handle, abs_path, &positions)?;

            for (site, sym_opt) in ast.sites.iter().zip(resolved_batch) {
                total_sites += 1;
                let Some(mut sym) = sym_opt else {
                    unresolved_sites += 1;
                    references.push(ReferenceRecord {
                        from: site.from.clone(),
                        target: ReferenceTarget::Unresolved {
                            category: UnresolvedReason::Dynamic,
                        },
                        kinds: site.kinds.clone(),
                        resolution: Resolution::Incomplete,
                        site: site.span.clone(),
                        context: request.context.clone(),
                        type_only: site.type_only,
                        dynamic_or_conditional: false,
                    });
                    continue;
                };

                // Follow import/re-export alias chains to the original declaration.
                if (sym.flags & TS_SYM_ALIAS) != 0
                    && let Some(ref sym_ref) = sym.reference
                {
                    let aliased = if let Some(sid) = sym.symbol_id {
                        if let Some(cached) = alias_cache.get(&sid) {
                            cached.clone()
                        } else {
                            let fetched = session
                                .get_aliased_symbol(snap_id, *proj_handle, sym_ref)
                                .ok()
                                .flatten();
                            alias_cache.insert(sid, fetched.clone());
                            fetched
                        }
                    } else {
                        session
                            .get_aliased_symbol(snap_id, *proj_handle, sym_ref)
                            .ok()
                            .flatten()
                    };
                    if let Some(target_sym) = aliased {
                        sym = target_sym;
                    }
                }

                let target = resolve_ts_symbol_target(
                    &sym,
                    &root_canonical,
                    materialized.root(),
                    &decl_lookup,
                    &declarations_map,
                    &mut declarations_map.clone(),
                );

                // Avoid self-referential noise when querying a declaration's own identifier.
                if matches!(&target, ReferenceTarget::Internal(id) if id == &site.from) {
                    resolved_sites += 1;
                    continue;
                }

                resolved_sites += 1;
                references.push(ReferenceRecord {
                    from: site.from.clone(),
                    target,
                    kinds: site.kinds.clone(),
                    resolution: Resolution::SemanticWithSyntaxKind,
                    site: site.span.clone(),
                    context: request.context.clone(),
                    type_only: site.type_only,
                    dynamic_or_conditional: false,
                });
            }
        }

        let expected_ts = snap_ts_files.len();
        let missing_ts = expected_ts.saturating_sub(indexed_files.len());
        let mod_status = if missing_ts == 0 && !indexed_files.is_empty() {
            ScopeStatus::Complete
        } else if !indexed_files.is_empty() {
            ScopeStatus::Partial
        } else {
            ScopeStatus::Failed
        };
        let member_status = if unresolved_sites == 0 {
            mod_status
        } else {
            ScopeStatus::Partial
        };

        let coverage = vec![
            SemanticCoverage {
                project: request.project.clone(),
                context: request.context.clone(),
                file: None,
                capability: Capability::ModuleResolution,
                status: mod_status,
                counts: CoverageCounts {
                    considered: Some(expected_ts as u64),
                    resolved: indexed_files.len() as u64,
                    unresolved: missing_ts as u64,
                    ambiguous: 0,
                },
                detail: (missing_ts > 0)
                    .then(|| format!("{missing_ts} TypeScript file(s) outside tsconfig scope")),
            },
            SemanticCoverage {
                project: request.project.clone(),
                context: request.context.clone(),
                file: None,
                capability: Capability::MemberResolution,
                status: member_status,
                counts: CoverageCounts {
                    considered: Some(total_sites),
                    resolved: resolved_sites,
                    unresolved: unresolved_sites,
                    ambiguous: 0,
                },
                detail: (unresolved_sites > 0)
                    .then(|| format!("{unresolved_sites} dynamic/unresolved TypeScript site(s)")),
            },
        ];

        let mut bundle = SemanticFactBundle {
            schema_version: SEMANTIC_FACT_SCHEMA_VERSION,
            snapshot_fingerprint,
            context_fingerprint: self.context_fingerprint(request),
            provider: self.descriptor(),
            files,
            modules: modules_map.into_values().collect(),
            declarations: declarations_map.into_values().collect(),
            references,
            coverage,
        };
        bundle.validate_and_canonicalize()?;
        Ok(bundle)
    }
}

// ---------------------------------------------------------------------------
// Tree-sitter TypeScript/TSX AST extractor for declarations and reference sites
// ---------------------------------------------------------------------------

struct TsRefSite {
    from: DeclarationId,
    span: SourceSpan,
    kinds: BTreeSet<ReferenceKind>,
    type_only: bool,
}

struct TsFileAst {
    declarations: Vec<DeclarationRecord>,
    sites: Vec<TsRefSite>,
}

fn extract_ts_file_ast(path: &str, text: &str, mod_id: &ModuleId) -> AppResult<TsFileAst> {
    let mut parser = Parser::new();
    let lang = if path.ends_with(".tsx") {
        tree_sitter_typescript::LANGUAGE_TSX.into()
    } else {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
    };
    parser
        .set_language(&lang)
        .map_err(|e| AppError::invalid("tree-sitter-typescript", e.to_string()))?;

    let tree = parser
        .parse(text, None)
        .ok_or_else(|| AppError::ParseFailure {
            path: path.to_string(),
            detail: "tree-sitter failed to parse TypeScript source".to_string(),
        })?;

    let scope_id = DeclarationId(format!("{}::<module_scope>", mod_id.0));
    let mut declarations = Vec::new();
    let mut sites = Vec::new();

    walk_ts_node(
        tree.root_node(),
        path,
        text,
        mod_id,
        &scope_id,
        None,
        false,
        &mut declarations,
        &mut sites,
    );

    Ok(TsFileAst {
        declarations,
        sites,
    })
}

#[allow(clippy::too_many_arguments)]
fn walk_ts_node(
    node: Node<'_>,
    path: &str,
    text: &str,
    mod_id: &ModuleId,
    current_from: &DeclarationId,
    current_owner: Option<&DeclarationId>,
    in_type_context: bool,
    declarations: &mut Vec<DeclarationRecord>,
    sites: &mut Vec<TsRefSite>,
) {
    let kind = node.kind();
    let is_exported = node
        .parent()
        .is_some_and(|p| p.kind() == "export_statement");
    let next_type_ctx = in_type_context
        || matches!(
            kind,
            "type_annotation"
                | "type_arguments"
                | "type_alias_declaration"
                | "interface_declaration"
        )
        || (kind == "import_statement" && node_starts_with_import_type(node, text));

    match kind {
        "class_declaration"
        | "abstract_class_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "enum_declaration"
        | "function_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = node_text(name_node, text).to_string();
                let decl_kind = match kind {
                    "class_declaration" | "abstract_class_declaration" => DeclarationKind::Type,
                    "interface_declaration" => DeclarationKind::Interface,
                    "type_alias_declaration" => DeclarationKind::TypeAlias,
                    "enum_declaration" => DeclarationKind::Enum,
                    _ => DeclarationKind::Function,
                };
                let decl_id = DeclarationId(format!("{}::{}", mod_id.0, name));
                declarations.push(DeclarationRecord {
                    id: decl_id.clone(),
                    module: mod_id.clone(),
                    kind: decl_kind,
                    name: name.clone(),
                    qualified_name: format!("{}::{}", mod_id.0, name),
                    owner: None,
                    visibility: if is_exported {
                        Visibility::Public
                    } else {
                        Visibility::Private
                    },
                    definition: node_to_span(path, name_node),
                    body: Some(node_to_span(path, node)),
                    exported: Some(is_exported),
                    forwards_to: None,
                    forwards_field: None,
                    origin: Origin::Source,
                });

                let next_owner = matches!(
                    decl_kind,
                    DeclarationKind::Type | DeclarationKind::Interface | DeclarationKind::Enum
                )
                .then_some(&decl_id);
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.id() == name_node.id() {
                        continue;
                    }
                    walk_ts_node(
                        child,
                        path,
                        text,
                        mod_id,
                        &decl_id,
                        next_owner.or(current_owner),
                        next_type_ctx,
                        declarations,
                        sites,
                    );
                }
                return;
            }
        }
        "method_definition"
        | "public_field_definition"
        | "property_signature"
        | "method_signature" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = node_text(name_node, text).to_string();
                let decl_kind = if kind == "public_field_definition" || kind == "property_signature"
                {
                    DeclarationKind::Field
                } else if name == "constructor" {
                    DeclarationKind::Constructor
                } else {
                    DeclarationKind::Method
                };
                let owner_prefix = current_owner
                    .map(|o| o.0.as_str())
                    .unwrap_or(mod_id.0.as_str());
                let decl_id = DeclarationId(format!("{owner_prefix}#{name}"));
                let visibility = ts_member_visibility(node, text);
                declarations.push(DeclarationRecord {
                    id: decl_id.clone(),
                    module: mod_id.clone(),
                    kind: decl_kind,
                    name: name.clone(),
                    qualified_name: format!("{owner_prefix}#{name}"),
                    owner: current_owner.cloned(),
                    visibility,
                    definition: node_to_span(path, name_node),
                    body: Some(node_to_span(path, node)),
                    exported: None,
                    forwards_to: None,
                    forwards_field: None,
                    origin: Origin::Source,
                });

                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.id() == name_node.id() {
                        continue;
                    }
                    walk_ts_node(
                        child,
                        path,
                        text,
                        mod_id,
                        &decl_id,
                        current_owner,
                        next_type_ctx,
                        declarations,
                        sites,
                    );
                }
                return;
            }
        }
        "identifier" | "property_identifier" | "type_identifier" => {
            if let Some((kinds, type_only)) = classify_ts_identifier(node, next_type_ctx) {
                sites.push(TsRefSite {
                    from: current_from.clone(),
                    span: node_to_span(path, node),
                    kinds,
                    type_only,
                });
            }
            return;
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_ts_node(
            child,
            path,
            text,
            mod_id,
            current_from,
            current_owner,
            next_type_ctx,
            declarations,
            sites,
        );
    }
}

fn classify_ts_identifier(
    node: Node<'_>,
    in_type_context: bool,
) -> Option<(BTreeSet<ReferenceKind>, bool)> {
    let parent = node.parent()?;
    let pkind = parent.kind();

    // Skip binding/parameter names that are not references to external symbols.
    if matches!(
        pkind,
        "required_parameter"
            | "optional_parameter"
            | "variable_declarator"
            | "shorthand_property_identifier_pattern"
            | "pair"
    ) && parent
        .child_by_field_name("name")
        .or_else(|| parent.child_by_field_name("pattern"))
        .or_else(|| parent.child_by_field_name("key"))
        .is_some_and(|n| n.id() == node.id())
    {
        return None;
    }

    let mut kinds = BTreeSet::new();
    let mut type_only = in_type_context;

    match pkind {
        "import_specifier" | "import_clause" | "namespace_import" => {
            kinds.insert(ReferenceKind::Import);
            if type_only {
                kinds.insert(ReferenceKind::TypeReference);
            }
        }
        "export_specifier" => {
            kinds.insert(ReferenceKind::ReExport);
        }
        "extends_clause" => {
            kinds.insert(ReferenceKind::Inherit);
        }
        "implements_clause" => {
            kinds.insert(ReferenceKind::Implements);
            type_only = true;
        }
        "member_expression" => {
            // Check if this member expression is a call, assignment LHS, or read.
            if parent
                .child_by_field_name("property")
                .is_some_and(|p| p.id() == node.id())
            {
                if let Some(gp) = parent.parent() {
                    match gp.kind() {
                        "call_expression"
                            if gp
                                .child_by_field_name("function")
                                .is_some_and(|f| f.id() == parent.id()) =>
                        {
                            kinds.insert(ReferenceKind::Call);
                        }
                        "assignment_expression" | "augmented_assignment_expression"
                            if gp
                                .child_by_field_name("left")
                                .is_some_and(|l| l.id() == parent.id()) =>
                        {
                            kinds.insert(ReferenceKind::Write);
                        }
                        "update_expression" => {
                            kinds.insert(ReferenceKind::Write);
                        }
                        _ => {
                            kinds.insert(ReferenceKind::Read);
                        }
                    }
                } else {
                    kinds.insert(ReferenceKind::Read);
                }
            } else {
                kinds.insert(ReferenceKind::Read);
            }
        }
        "call_expression" | "new_expression"
            if parent
                .child_by_field_name("function")
                .or_else(|| parent.child_by_field_name("constructor"))
                .is_some_and(|f| f.id() == node.id()) =>
        {
            kinds.insert(ReferenceKind::Call);
        }
        _ => {
            if type_only || node.kind() == "type_identifier" {
                kinds.insert(ReferenceKind::TypeReference);
                type_only = true;
            } else {
                kinds.insert(ReferenceKind::Read);
            }
        }
    }

    Some((kinds, type_only))
}

fn node_starts_with_import_type(node: Node<'_>, text: &str) -> bool {
    let slice = node_text(node, text);
    slice.starts_with("import type ") || slice.starts_with("import type{")
}

fn ts_member_visibility(node: Node<'_>, text: &str) -> Visibility {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "accessibility_modifier" {
            return match node_text(child, text) {
                "private" => Visibility::Private,
                "protected" => Visibility::Protected,
                "public" => Visibility::Public,
                _ => Visibility::Unknown,
            };
        }
    }
    if node
        .child_by_field_name("name")
        .is_some_and(|n| node_text(n, text).starts_with('#'))
    {
        return Visibility::Private;
    }
    Visibility::Public
}

fn node_text<'a>(node: Node<'_>, text: &'a str) -> &'a str {
    text.get(node.start_byte()..node.end_byte()).unwrap_or("")
}

fn node_to_span(path: &str, node: Node<'_>) -> SourceSpan {
    let start_pos = node.start_position();
    SourceSpan {
        path: path.to_string(),
        start: node.start_byte() as u32,
        end: node.end_byte() as u32,
        start_line: (start_pos.row + 1) as u32,
        start_col: (start_pos.column + 1) as u32,
    }
}

fn resolve_ts_symbol_target(
    sym: &TsrsSymbolInfo,
    root_canonical: &Path,
    root_raw: &Path,
    decl_lookup: &BTreeMap<(String, String), Vec<DeclarationId>>,
    declarations_map: &BTreeMap<DeclarationId, DeclarationRecord>,
    _unused: &mut BTreeMap<DeclarationId, DeclarationRecord>,
) -> ReferenceTarget {
    let Some(file_name) = &sym.file_name else {
        return ReferenceTarget::External(ExternalSymbolKey {
            package: "typescript".to_string(),
            symbol: sym.name.clone(),
        });
    };
    let Some(rel_path) = abs_to_repo_rel(file_name, root_canonical, root_raw) else {
        return ReferenceTarget::External(ExternalSymbolKey {
            package: "external".to_string(),
            symbol: format!("{file_name}:{}", sym.name),
        });
    };

    if let Some(candidates) = decl_lookup.get(&(rel_path.clone(), sym.name.clone())) {
        if candidates.len() == 1 {
            return ReferenceTarget::Internal(candidates[0].clone());
        }
        // Disambiguate by symbol kind when multiple declarations share a name in one file.
        let expected_kind = ts_flags_to_kind(sym.flags);
        let filtered: Vec<DeclarationId> = candidates
            .iter()
            .filter(|id| {
                declarations_map
                    .get(*id)
                    .is_some_and(|rec| expected_kind.is_none_or(|k| rec.kind == k))
            })
            .cloned()
            .collect();
        if filtered.len() == 1 {
            return ReferenceTarget::Internal(filtered[0].clone());
        }
        if !filtered.is_empty() {
            return ReferenceTarget::Ambiguous(filtered);
        }
    }

    // Fallback to module scope of the resolved internal file if declaration wasn't extracted
    // (e.g. const variable or destructured export).
    for (decl_id, rec) in declarations_map {
        if rec.kind == DeclarationKind::ModuleScope && rec.definition.path == rel_path {
            return ReferenceTarget::Internal(decl_id.clone());
        }
    }

    ReferenceTarget::External(ExternalSymbolKey {
        package: rel_path,
        symbol: sym.name.clone(),
    })
}

fn ts_flags_to_kind(flags: u64) -> Option<DeclarationKind> {
    if (flags & TS_SYM_PROPERTY) != 0 {
        Some(DeclarationKind::Field)
    } else if (flags & TS_SYM_METHOD) != 0 {
        Some(DeclarationKind::Method)
    } else if (flags & TS_SYM_CLASS) != 0 {
        Some(DeclarationKind::Type)
    } else if (flags & TS_SYM_INTERFACE) != 0 {
        Some(DeclarationKind::Interface)
    } else if (flags & TS_SYM_FUNCTION) != 0 {
        Some(DeclarationKind::Function)
    } else if (flags & TS_SYM_ENUM) != 0 {
        Some(DeclarationKind::Enum)
    } else if (flags & TS_SYM_TYPE_ALIAS) != 0 {
        Some(DeclarationKind::TypeAlias)
    } else if (flags & (TS_SYM_GET_ACCESSOR | TS_SYM_SET_ACCESSOR)) != 0 {
        Some(DeclarationKind::Accessor)
    } else {
        None
    }
}

fn abs_to_repo_rel(abs_str: &str, root_canonical: &Path, root_raw: &Path) -> Option<String> {
    let abs_path = Path::new(abs_str);
    let rel = abs_path
        .strip_prefix(root_canonical)
        .or_else(|_| abs_path.strip_prefix(root_raw))
        .ok()?;
    let posix = rel.to_string_lossy().replace('\\', "/");
    (!posix.is_empty() && !posix.starts_with("..")).then_some(posix)
}

fn is_ts_source_path(path: &str) -> bool {
    (path.ends_with(".ts") || path.ends_with(".tsx") || path.ends_with(".mts"))
        && !path.ends_with(".d.ts")
}

fn is_ts_test_path(path: &str) -> bool {
    path.ends_with(".test.ts")
        || path.ends_with(".test.tsx")
        || path.ends_with(".spec.ts")
        || path.ends_with(".spec.tsx")
        || path.contains("/__tests__/")
}

fn derive_ts_module(path: &str, project: &ProjectId) -> (ModuleId, Vec<String>, Option<ModuleId>) {
    let mut segments: Vec<String> = path.split('/').map(ToOwned::to_owned).collect();
    if let Some(last) = segments.last_mut() {
        for ext in [".tsx", ".ts", ".mts"] {
            if let Some(stem) = last.strip_suffix(ext) {
                *last = stem.to_string();
                break;
            }
        }
    }
    if segments.last().is_some_and(|s| s == "index") && segments.len() > 1 {
        segments.pop();
    }
    if segments.is_empty() {
        segments.push("root".to_string());
    }
    let id = ModuleId(format!("{}::{}", project.0, segments.join("::")));
    let parent = if segments.len() > 1 {
        Some(ModuleId(format!(
            "{}::{}",
            project.0,
            segments[..segments.len() - 1].join("::")
        )))
    } else {
        None
    };
    (id, segments, parent)
}

fn ensure_ts_parent_modules(
    modules_map: &mut BTreeMap<ModuleId, ModuleRecord>,
    child_id: &ModuleId,
    project: &ProjectId,
    fallback_file: &str,
) {
    let mut current = child_id.clone();
    while let Some(parent_id) = modules_map.get(&current).and_then(|m| m.parent.clone()) {
        if modules_map.contains_key(&parent_id) {
            break;
        }
        let parent_segments: Vec<String> = parent_id
            .0
            .strip_prefix(&format!("{}::", project.0))
            .unwrap_or(&parent_id.0)
            .split("::")
            .map(ToOwned::to_owned)
            .collect();
        let grandparent = if parent_segments.len() > 1 {
            Some(ModuleId(format!(
                "{}::{}",
                project.0,
                parent_segments[..parent_segments.len() - 1].join("::")
            )))
        } else {
            None
        };
        modules_map.insert(
            parent_id.clone(),
            ModuleRecord {
                id: parent_id.clone(),
                language: Language::TypeScript,
                project: project.clone(),
                logical_path: parent_segments,
                parent: grandparent,
                source_files: vec![fallback_file.to_string()],
                is_test: false,
                is_generated: false,
            },
        );
        current = parent_id;
    }
}

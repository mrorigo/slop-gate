// Rust guideline compliant 2026-12-20
//! Bounded pure-Rust SCIP Protobuf wire-format decoder and source-bound fact normalizer.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::api::{EntryKind, SourceSnapshot};
use crate::architecture::{
    Capability, ContextId, CoverageCounts, DeclarationId, DeclarationKind, DeclarationRecord,
    Digest, ExternalSymbolKey, FileIdentity, Language, ModuleId, ModuleRecord, Origin, ProjectId,
    ProviderDescriptor, ReferenceKind, ReferenceRecord, ReferenceTarget, Resolution,
    SEMANTIC_FACT_SCHEMA_VERSION, ScopeStatus, SemanticCoverage, SemanticFactBundle, SourceSpan,
    Visibility, compute_snapshot_fingerprint,
};
use crate::error::{AppError, AppResult};
use crate::path::is_relative_path;

/// SCIP symbol role bitmask constants from `scip.proto`.
const ROLE_DEFINITION: u64 = 0x1;
const ROLE_IMPORT: u64 = 0x2;
const ROLE_WRITE_ACCESS: u64 = 0x4;
const ROLE_READ_ACCESS: u64 = 0x8;
const ROLE_GENERATED: u64 = 0x10;
const ROLE_TEST: u64 = 0x20;

/// Resource bounds for decoding and normalizing a SCIP payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScipImportLimits {
    /// Maximum accepted SCIP binary size in bytes.
    pub max_scip_bytes: usize,
    /// Maximum number of documents decoded from a single SCIP index.
    pub max_documents: usize,
    /// Maximum number of symbol definitions decoded per document.
    pub max_symbols_per_document: usize,
    /// Maximum number of occurrences decoded per document.
    pub max_occurrences_per_document: usize,
    /// Maximum protobuf nesting depth allowed.
    pub max_recursion_depth: usize,
}

impl Default for ScipImportLimits {
    fn default() -> Self {
        Self {
            max_scip_bytes: 128 * 1024 * 1024,
            max_documents: 100_000,
            max_symbols_per_document: 200_000,
            max_occurrences_per_document: 500_000,
            max_recursion_depth: 16,
        }
    }
}

/// Trusted provenance envelope accompanying a raw SCIP payload.
///
/// Raw SCIP files do not authenticate snapshot bytes, toolchain settings, or context;
/// callers must supply this trusted envelope when importing SCIP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScipProvenanceEnvelope {
    /// Target language expected for this SCIP index.
    pub language: Language,
    /// Logical project identifier within the repository.
    pub project: ProjectId,
    /// Build/toolchain/feature context identifier.
    pub context: ContextId,
    /// Canonical digest of the toolchain, dependency, and configuration context.
    pub context_fingerprint: Digest,
    /// Optional provider name override (defaults to SCIP `tool_info.name`).
    pub provider_name: Option<String>,
    /// Optional provider version override (defaults to SCIP `tool_info.version`).
    pub provider_version: Option<String>,
    /// Optional provider binary digest.
    pub provider_build_digest: Option<Digest>,
}

/// SCIP position encoding declared per document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScipPositionEncoding {
    /// UTF-8 code unit (byte) offset from line start (SCIP default when unspecified).
    Utf8,
    /// UTF-16 code unit offset from line start.
    Utf16,
    /// UTF-32 Unicode scalar value offset from line start.
    Utf32,
}

/// Decoded SCIP index subset required for architectural normalization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedScipIndex {
    /// Tool name from `Metadata.tool_info.name`.
    pub tool_name: String,
    /// Tool version from `Metadata.tool_info.version`.
    pub tool_version: String,
    /// Project root URI from `Metadata.project_root`.
    pub project_root: String,
    /// Decoded documents.
    pub documents: Vec<DecodedScipDocument>,
}

/// One decoded SCIP document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedScipDocument {
    /// Document relative path.
    pub relative_path: String,
    /// Document language string.
    pub language: String,
    /// Declared position encoding.
    pub position_encoding: ScipPositionEncoding,
    /// Symbol information records defined in this document.
    pub symbols: Vec<DecodedScipSymbol>,
    /// Occurrence records in this document.
    pub occurrences: Vec<DecodedScipOccurrence>,
}

/// One decoded SCIP `SymbolInformation` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedScipSymbol {
    /// Canonical SCIP symbol string.
    pub symbol: String,
    /// SCIP `SymbolInformation.Kind` enum value.
    pub kind: u64,
    /// Optional display name.
    pub display_name: String,
    /// Optional enclosing symbol string.
    pub enclosing_symbol: String,
    /// Decoded symbol relationships.
    pub relationships: Vec<DecodedScipRelationship>,
}

/// One decoded SCIP `Relationship` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedScipRelationship {
    /// Target SCIP symbol string.
    pub symbol: String,
    /// Whether this is an implementation relationship (`impl Trait` / `implements`).
    pub is_implementation: bool,
    /// Whether this is a reference relationship.
    pub is_reference: bool,
    /// Whether this is a type definition relationship.
    pub is_type_definition: bool,
}

/// One decoded SCIP `Occurrence` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedScipOccurrence {
    /// 3-element `[line, start_col, end_col]` or 4-element `[start_line, start_col, end_line, end_col]`.
    pub range: Vec<i32>,
    /// SCIP symbol string.
    pub symbol: String,
    /// SCIP `SymbolRole` bitmask.
    pub symbol_roles: u64,
    /// Optional enclosing range (`[start_line, start_col, end_line, end_col]` or 3-element).
    pub enclosing_range: Vec<i32>,
}

/// Decodes raw SCIP Protobuf wire bytes with strict size, count, and recursion bounds.
///
/// # Arguments
/// * `bytes` - Raw SCIP binary payload.
/// * `limits` - Explicit resource bounds enforced during decoding.
///
/// # Errors
/// Returns [`AppError::BudgetExceeded`] or [`AppError::Invalid`] if limits are exceeded or the
/// Protobuf wire format is malformed.
pub fn decode_scip_index(bytes: &[u8], limits: &ScipImportLimits) -> AppResult<DecodedScipIndex> {
    if bytes.len() > limits.max_scip_bytes {
        return Err(AppError::BudgetExceeded(format!(
            "SCIP payload size {} exceeds max_scip_bytes {}",
            bytes.len(),
            limits.max_scip_bytes
        )));
    }
    if limits.max_recursion_depth == 0 {
        return Err(AppError::BudgetExceeded(
            "SCIP max_recursion_depth must be positive".to_string(),
        ));
    }

    let mut reader = ProtoReader::new(bytes);
    let mut tool_name = String::new();
    let mut tool_version = String::new();
    let mut project_root = String::new();
    let mut documents = Vec::new();

    while !reader.is_eof() {
        let (field_num, wire_type) = reader.read_tag()?;
        match (field_num, wire_type) {
            (1, 2) => {
                let meta_bytes = reader.read_bytes()?;
                decode_metadata(
                    meta_bytes,
                    limits.max_recursion_depth - 1,
                    &mut tool_name,
                    &mut tool_version,
                    &mut project_root,
                )?;
            }
            (2, 2) => {
                if documents.len() >= limits.max_documents {
                    return Err(AppError::BudgetExceeded(format!(
                        "SCIP document count exceeds max_documents {}",
                        limits.max_documents
                    )));
                }
                let doc_bytes = reader.read_bytes()?;
                documents.push(decode_document(
                    doc_bytes,
                    limits,
                    limits.max_recursion_depth - 1,
                )?);
            }
            (_, wt) => reader.skip_field(wt)?,
        }
    }

    Ok(DecodedScipIndex {
        tool_name,
        tool_version,
        project_root,
        documents,
    })
}

/// Imports and normalizes a raw SCIP binary payload into a validated [`SemanticFactBundle`].
///
/// Binds every decoded document and span strictly to `snapshot` bytes; documents not present
/// in `snapshot` are never allowed to masquerade as internal repository nodes.
///
/// # Arguments
/// * `bytes` - Raw SCIP Protobuf payload.
/// * `snapshot` - Immutable caller-owned source snapshot.
/// * `envelope` - Trusted provenance envelope supplying project, context, and language.
/// * `limits` - Explicit decoding bounds.
///
/// # Errors
/// Returns an error if the SCIP payload is malformed, exceeds limits, or fails bundle validation.
pub fn import_scip_bytes(
    bytes: &[u8],
    snapshot: &SourceSnapshot,
    envelope: &ScipProvenanceEnvelope,
    limits: &ScipImportLimits,
) -> AppResult<SemanticFactBundle> {
    let decoded = decode_scip_index(bytes, limits)?;
    normalize_decoded_scip(&decoded, snapshot, envelope)
}

/// Normalizes an already-decoded SCIP index against an immutable [`SourceSnapshot`].
///
/// # Errors
/// Returns an error if snapshot fingerprinting or canonical bundle validation fails.
pub fn normalize_decoded_scip(
    decoded: &DecodedScipIndex,
    snapshot: &SourceSnapshot,
    envelope: &ScipProvenanceEnvelope,
) -> AppResult<SemanticFactBundle> {
    let snapshot_fingerprint = compute_snapshot_fingerprint(snapshot)?;

    let mut snap_files: BTreeMap<&str, &[u8]> = BTreeMap::new();
    for entry in &snapshot.entries {
        if entry.kind == EntryKind::File {
            snap_files.insert(entry.path.as_str(), entry.bytes.as_slice());
        }
    }

    // Collect matched snapshot documents and build symbol metadata lookup.
    let mut matched_docs: Vec<(String, &DecodedScipDocument, &[u8])> = Vec::new();
    let mut symbol_info_map: BTreeMap<String, &DecodedScipSymbol> = BTreeMap::new();
    let mut internal_symbols: BTreeSet<String> = BTreeSet::new();

    for doc in &decoded.documents {
        let Some(norm_path) = normalize_scip_path(&doc.relative_path) else {
            continue;
        };
        let Some(&source_bytes) = snap_files.get(norm_path.as_str()) else {
            // Document outside snapshot (e.g. external dependency/stub) cannot become internal.
            continue;
        };
        if !doc_matches_language(doc, &norm_path, envelope.language) {
            continue;
        }
        for sym in &doc.symbols {
            if !sym.symbol.is_empty() && !sym.symbol.starts_with("local ") {
                symbol_info_map.insert(sym.symbol.clone(), sym);
            }
        }
        for occ in &doc.occurrences {
            if (occ.symbol_roles & ROLE_DEFINITION) != 0
                && !occ.symbol.is_empty()
                && !occ.symbol.starts_with("local ")
            {
                internal_symbols.insert(occ.symbol.clone());
            }
        }
        matched_docs.push((norm_path, doc, source_bytes));
    }

    let mut files = Vec::new();
    let mut modules_map: BTreeMap<ModuleId, ModuleRecord> = BTreeMap::new();
    let mut declarations_map: BTreeMap<DeclarationId, DeclarationRecord> = BTreeMap::new();
    // Per-file sorted list of (span_start, span_end, decl_id) for enclosing declaration lookup.
    let mut file_enclosing_spans: BTreeMap<String, Vec<(u32, u32, DeclarationId)>> =
        BTreeMap::new();
    let mut file_module_scope_id: BTreeMap<String, DeclarationId> = BTreeMap::new();

    // Pass 1: Files, Modules, and Declarations (including synthetic ModuleScope per module).
    for (norm_path, doc, source_bytes) in &matched_docs {
        let Ok(source_text) = std::str::from_utf8(source_bytes) else {
            continue;
        };
        let line_index = LineIndex::new(source_text);

        files.push(FileIdentity {
            path: norm_path.clone(),
            content_hash: Digest::of_bytes(source_bytes),
            byte_len: source_bytes.len() as u64,
            language: Some(envelope.language),
        });

        let (mod_id, logical_path, parent_id) =
            derive_module_identity(norm_path, envelope.language, &envelope.project);
        let is_test_path = is_likely_test_path(norm_path);
        let entry = modules_map
            .entry(mod_id.clone())
            .or_insert_with(|| ModuleRecord {
                id: mod_id.clone(),
                language: envelope.language,
                project: envelope.project.clone(),
                logical_path,
                parent: parent_id,
                source_files: Vec::new(),
                is_test: is_test_path,
                is_generated: false,
            });
        if !entry.source_files.contains(norm_path) {
            entry.source_files.push(norm_path.clone());
        }

        // Ensure parent chain modules exist if referenced.
        ensure_parent_modules(
            &mut modules_map,
            &mod_id,
            envelope.language,
            &envelope.project,
            norm_path,
        );

        // Synthetic module-level scope declaration for top-level imports/references.
        let scope_id = DeclarationId(format!("{}::<module_scope>", mod_id.0));
        file_module_scope_id.insert(norm_path.clone(), scope_id.clone());
        declarations_map
            .entry(scope_id.clone())
            .or_insert_with(|| DeclarationRecord {
                id: scope_id,
                module: mod_id.clone(),
                kind: DeclarationKind::ModuleScope,
                name: "<module_scope>".to_string(),
                qualified_name: format!("{}::<module_scope>", mod_id.0),
                owner: None,
                visibility: Visibility::Internal,
                definition: SourceSpan {
                    path: norm_path.clone(),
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

        let mut spans_for_file = Vec::new();
        for occ in &doc.occurrences {
            if (occ.symbol_roles & ROLE_DEFINITION) == 0
                || occ.symbol.is_empty()
                || occ.symbol.starts_with("local ")
            {
                continue;
            }
            let Some(def_span) =
                scip_range_to_span(norm_path, &occ.range, doc.position_encoding, &line_index)
            else {
                continue;
            };
            let body_span = if !occ.enclosing_range.is_empty() {
                scip_range_to_span(
                    norm_path,
                    &occ.enclosing_range,
                    doc.position_encoding,
                    &line_index,
                )
            } else {
                None
            };

            let sym_info = symbol_info_map.get(&occ.symbol).copied();
            let kind = classify_scip_symbol_kind(&occ.symbol, sym_info);
            let name = extract_short_name(&occ.symbol, sym_info);
            let decl_id = DeclarationId(canonical_scip_symbol_id(&occ.symbol));
            let origin = if (occ.symbol_roles & ROLE_GENERATED) != 0 {
                Origin::Generated
            } else {
                Origin::Source
            };

            if let Some(ref b) = body_span {
                spans_for_file.push((b.start, b.end, decl_id.clone()));
            } else {
                spans_for_file.push((def_span.start, def_span.end, decl_id.clone()));
            }

            declarations_map
                .entry(decl_id.clone())
                .or_insert_with(|| DeclarationRecord {
                    id: decl_id,
                    module: mod_id.clone(),
                    kind,
                    name,
                    qualified_name: occ.symbol.clone(),
                    owner: None,
                    visibility: Visibility::Unknown,
                    definition: def_span,
                    body: body_span,
                    exported: None,
                    forwards_to: None,
                    forwards_field: None,
                    origin,
                });
        }
        file_enclosing_spans.insert(norm_path.clone(), spans_for_file);
    }

    // Link owners where SCIP symbol hierarchy or enclosing_symbol names an existing internal declaration.
    let known_decl_ids: BTreeSet<DeclarationId> = declarations_map.keys().cloned().collect();
    let owner_updates: Vec<(DeclarationId, DeclarationId)> = declarations_map
        .iter()
        .filter_map(|(id, rec)| {
            let candidate_owner = infer_scip_owner(&rec.qualified_name, &symbol_info_map)?;
            let owner_id = DeclarationId(canonical_scip_symbol_id(&candidate_owner));
            if owner_id != *id && known_decl_ids.contains(&owner_id) {
                Some((id.clone(), owner_id))
            } else {
                None
            }
        })
        .collect();
    for (decl_id, owner_id) in owner_updates {
        if let Some(rec) = declarations_map.get_mut(&decl_id) {
            rec.owner = Some(owner_id);
        }
    }

    // Pass 2: References + Role Coverage Tracking.
    let mut references = Vec::new();
    let mut ref_total: u64 = 0;
    let mut ref_with_roles: u64 = 0;

    for (norm_path, doc, source_bytes) in &matched_docs {
        let Ok(source_text) = std::str::from_utf8(source_bytes) else {
            continue;
        };
        let line_index = LineIndex::new(source_text);
        let Some(scope_id) = file_module_scope_id.get(norm_path) else {
            continue;
        };
        let enclosing = file_enclosing_spans
            .get(norm_path)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        for occ in &doc.occurrences {
            if (occ.symbol_roles & ROLE_DEFINITION) != 0
                || occ.symbol.is_empty()
                || occ.symbol.starts_with("local ")
            {
                continue;
            }
            let Some(site) =
                scip_range_to_span(norm_path, &occ.range, doc.position_encoding, &line_index)
            else {
                continue;
            };

            let from_decl = find_tightest_enclosing_decl(site.start, site.end, enclosing)
                .unwrap_or_else(|| scope_id.clone());

            let target = if internal_symbols.contains(&occ.symbol) {
                let target_id = DeclarationId(canonical_scip_symbol_id(&occ.symbol));
                if known_decl_ids.contains(&target_id) {
                    ReferenceTarget::Internal(target_id)
                } else {
                    ReferenceTarget::External(external_symbol_key(&occ.symbol))
                }
            } else {
                ReferenceTarget::External(external_symbol_key(&occ.symbol))
            };

            let mut kinds = BTreeSet::new();
            if (occ.symbol_roles & ROLE_IMPORT) != 0 {
                kinds.insert(ReferenceKind::Import);
            }
            if (occ.symbol_roles & ROLE_WRITE_ACCESS) != 0 {
                kinds.insert(ReferenceKind::Write);
            }
            if (occ.symbol_roles & ROLE_READ_ACCESS) != 0 {
                kinds.insert(ReferenceKind::Read);
            }
            ref_total += 1;
            if !kinds.is_empty() {
                ref_with_roles += 1;
            }

            references.push(ReferenceRecord {
                from: from_decl,
                target,
                kinds,
                resolution: Resolution::Semantic,
                site,
                context: envelope.context.clone(),
                type_only: false,
                dynamic_or_conditional: false,
            });
        }
    }

    // Compute honest capability coverage.
    let expected_lang_files: usize = snapshot
        .entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && path_matches_language(&e.path, envelope.language))
        .count();
    let indexed_lang_files = matched_docs.len();
    let missing_files = expected_lang_files.saturating_sub(indexed_lang_files);

    let module_status = if missing_files == 0 && indexed_lang_files > 0 {
        ScopeStatus::Complete
    } else if indexed_lang_files > 0 {
        ScopeStatus::Partial
    } else {
        ScopeStatus::Failed
    };

    let access_status = if ref_total > 0 && ref_with_roles == ref_total {
        ScopeStatus::Complete
    } else {
        ScopeStatus::Partial
    };

    let mut coverage = vec![
        SemanticCoverage {
            project: envelope.project.clone(),
            context: envelope.context.clone(),
            file: None,
            capability: Capability::ModuleResolution,
            status: module_status,
            counts: CoverageCounts {
                considered: Some(expected_lang_files as u64),
                resolved: indexed_lang_files as u64,
                unresolved: missing_files as u64,
                ambiguous: 0,
            },
            detail: (missing_files > 0)
                .then(|| format!("{missing_files} snapshot source file(s) absent from SCIP index")),
        },
        SemanticCoverage {
            project: envelope.project.clone(),
            context: envelope.context.clone(),
            file: None,
            capability: Capability::DeclarationResolution,
            status: module_status,
            counts: CoverageCounts {
                considered: Some(declarations_map.len() as u64),
                resolved: declarations_map.len() as u64,
                unresolved: 0,
                ambiguous: 0,
            },
            detail: None,
        },
        SemanticCoverage {
            project: envelope.project.clone(),
            context: envelope.context.clone(),
            file: None,
            capability: Capability::AccessClassification,
            status: access_status,
            counts: CoverageCounts {
                considered: Some(ref_total),
                resolved: ref_with_roles,
                unresolved: ref_total.saturating_sub(ref_with_roles),
                ambiguous: 0,
            },
            detail: (access_status != ScopeStatus::Complete).then(|| {
                "SCIP provider did not populate symbol_roles on all references".to_string()
            }),
        },
    ];
    coverage.sort();

    let provider_name = envelope
        .provider_name
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| (!decoded.tool_name.is_empty()).then(|| decoded.tool_name.clone()))
        .unwrap_or_else(|| "scip-import".to_string());
    let provider_version = envelope
        .provider_version
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| (!decoded.tool_version.is_empty()).then(|| decoded.tool_version.clone()))
        .unwrap_or_else(|| "unknown".to_string());

    let mut bundle = SemanticFactBundle {
        schema_version: SEMANTIC_FACT_SCHEMA_VERSION,
        snapshot_fingerprint,
        context_fingerprint: envelope.context_fingerprint.clone(),
        provider: ProviderDescriptor {
            name: provider_name,
            version: provider_version,
            build_digest: envelope.provider_build_digest.clone(),
            languages: BTreeSet::from([envelope.language]),
            capabilities: BTreeSet::from([
                Capability::ModuleResolution,
                Capability::DeclarationResolution,
                Capability::MemberResolution,
            ]),
        },
        files,
        modules: modules_map.into_values().collect(),
        declarations: declarations_map.into_values().collect(),
        references,
        coverage,
    };

    // Suppress unused constant warning until P5/P6 test-role classification consumes it.
    let _ = ROLE_TEST;

    bundle.validate_and_canonicalize()?;
    Ok(bundle)
}

// ---------------------------------------------------------------------------
// Bounded Protobuf wire-format decoder
// ---------------------------------------------------------------------------

struct ProtoReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ProtoReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn read_varint(&mut self) -> AppResult<u64> {
        let mut result: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            if self.pos >= self.buf.len() {
                return Err(AppError::invalid(
                    "SCIP protobuf",
                    "unexpected EOF in varint",
                ));
            }
            let byte = self.buf[self.pos];
            self.pos += 1;
            if shift >= 64 {
                return Err(AppError::invalid("SCIP protobuf", "varint overflow"));
            }
            result |= u64::from(byte & 0x7f) << shift;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
    }

    fn read_tag(&mut self) -> AppResult<(u32, u8)> {
        let tag = self.read_varint()?;
        let field_num = u32::try_from(tag >> 3)
            .map_err(|_| AppError::invalid("SCIP protobuf", "field number overflow"))?;
        let wire_type = (tag & 0x7) as u8;
        if field_num == 0 {
            return Err(AppError::invalid("SCIP protobuf", "invalid field number 0"));
        }
        Ok((field_num, wire_type))
    }

    fn read_bytes(&mut self) -> AppResult<&'a [u8]> {
        let len_u64 = self.read_varint()?;
        let len = usize::try_from(len_u64)
            .map_err(|_| AppError::invalid("SCIP protobuf", "length-delimited size overflow"))?;
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| AppError::invalid("SCIP protobuf", "slice end overflow"))?;
        if end > self.buf.len() {
            return Err(AppError::invalid(
                "SCIP protobuf",
                "length-delimited field exceeds remaining bytes",
            ));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_string(&mut self) -> AppResult<String> {
        let raw = self.read_bytes()?;
        std::str::from_utf8(raw)
            .map(ToOwned::to_owned)
            .map_err(|e| AppError::Utf8 {
                subject: "SCIP string field",
                detail: e.to_string(),
            })
    }

    fn skip_field(&mut self, wire_type: u8) -> AppResult<()> {
        match wire_type {
            0 => {
                self.read_varint()?;
                Ok(())
            }
            1 => self.advance(8),
            2 => {
                self.read_bytes()?;
                Ok(())
            }
            5 => self.advance(4),
            other => Err(AppError::invalid(
                "SCIP protobuf",
                format!("unsupported wire type {other}"),
            )),
        }
    }

    fn advance(&mut self, n: usize) -> AppResult<()> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| AppError::invalid("SCIP protobuf", "offset overflow"))?;
        if end > self.buf.len() {
            return Err(AppError::invalid(
                "SCIP protobuf",
                "unexpected EOF skipping fixed-width field",
            ));
        }
        self.pos = end;
        Ok(())
    }
}

fn decode_metadata(
    bytes: &[u8],
    depth: usize,
    tool_name: &mut String,
    tool_version: &mut String,
    project_root: &mut String,
) -> AppResult<()> {
    if depth == 0 {
        return Err(AppError::BudgetExceeded(
            "SCIP protobuf recursion depth exceeded".to_string(),
        ));
    }
    let mut reader = ProtoReader::new(bytes);
    while !reader.is_eof() {
        let (field_num, wire_type) = reader.read_tag()?;
        match (field_num, wire_type) {
            (2, 2) => {
                let ti = reader.read_bytes()?;
                let mut tr = ProtoReader::new(ti);
                while !tr.is_eof() {
                    let (tf, tw) = tr.read_tag()?;
                    match (tf, tw) {
                        (1, 2) => *tool_name = tr.read_string()?,
                        (2, 2) => *tool_version = tr.read_string()?,
                        (_, w) => tr.skip_field(w)?,
                    }
                }
            }
            (3, 2) => *project_root = reader.read_string()?,
            (_, wt) => reader.skip_field(wt)?,
        }
    }
    Ok(())
}

fn decode_document(
    bytes: &[u8],
    limits: &ScipImportLimits,
    depth: usize,
) -> AppResult<DecodedScipDocument> {
    if depth == 0 {
        return Err(AppError::BudgetExceeded(
            "SCIP protobuf recursion depth exceeded".to_string(),
        ));
    }
    let mut reader = ProtoReader::new(bytes);
    let mut relative_path = String::new();
    let mut language = String::new();
    let mut position_encoding = ScipPositionEncoding::Utf8;
    let mut symbols = Vec::new();
    let mut occurrences = Vec::new();

    while !reader.is_eof() {
        let (field_num, wire_type) = reader.read_tag()?;
        match (field_num, wire_type) {
            (1, 2) => relative_path = reader.read_string()?,
            (2, 2) => {
                if occurrences.len() >= limits.max_occurrences_per_document {
                    return Err(AppError::BudgetExceeded(format!(
                        "SCIP occurrence count exceeds max_occurrences_per_document {}",
                        limits.max_occurrences_per_document
                    )));
                }
                let occ_bytes = reader.read_bytes()?;
                occurrences.push(decode_occurrence(occ_bytes, depth - 1)?);
            }
            (3, 2) => {
                if symbols.len() >= limits.max_symbols_per_document {
                    return Err(AppError::BudgetExceeded(format!(
                        "SCIP symbol count exceeds max_symbols_per_document {}",
                        limits.max_symbols_per_document
                    )));
                }
                let sym_bytes = reader.read_bytes()?;
                symbols.push(decode_symbol_info(sym_bytes, depth - 1)?);
            }
            (4, 2) => language = reader.read_string()?,
            (5, 0) => {
                position_encoding = match reader.read_varint()? {
                    0 | 1 => ScipPositionEncoding::Utf8,
                    2 => ScipPositionEncoding::Utf16,
                    3 => ScipPositionEncoding::Utf32,
                    other => {
                        return Err(AppError::invalid(
                            "SCIP position_encoding",
                            format!("unsupported position encoding {other}"),
                        ));
                    }
                };
            }
            (_, wt) => reader.skip_field(wt)?,
        }
    }

    Ok(DecodedScipDocument {
        relative_path,
        language,
        position_encoding,
        symbols,
        occurrences,
    })
}

fn decode_occurrence(bytes: &[u8], depth: usize) -> AppResult<DecodedScipOccurrence> {
    if depth == 0 {
        return Err(AppError::BudgetExceeded(
            "SCIP protobuf recursion depth exceeded".to_string(),
        ));
    }
    let mut reader = ProtoReader::new(bytes);
    let mut range = Vec::new();
    let mut symbol = String::new();
    let mut symbol_roles = 0;
    let mut enclosing_range = Vec::new();

    while !reader.is_eof() {
        let (field_num, wire_type) = reader.read_tag()?;
        match (field_num, wire_type) {
            (1, 0) => range.push(reader.read_varint()? as i32),
            (1, 2) => decode_packed_i32(reader.read_bytes()?, &mut range)?,
            (2, 2) => symbol = reader.read_string()?,
            (3, 0) => symbol_roles = reader.read_varint()?,
            (7, 0) => enclosing_range.push(reader.read_varint()? as i32),
            (7, 2) => decode_packed_i32(reader.read_bytes()?, &mut enclosing_range)?,
            (_, wt) => reader.skip_field(wt)?,
        }
    }

    Ok(DecodedScipOccurrence {
        range,
        symbol,
        symbol_roles,
        enclosing_range,
    })
}

fn decode_symbol_info(bytes: &[u8], depth: usize) -> AppResult<DecodedScipSymbol> {
    if depth == 0 {
        return Err(AppError::BudgetExceeded(
            "SCIP protobuf recursion depth exceeded".to_string(),
        ));
    }
    let mut reader = ProtoReader::new(bytes);
    let mut symbol = String::new();
    let mut kind = 0;
    let mut display_name = String::new();
    let mut enclosing_symbol = String::new();
    let mut relationships = Vec::new();

    while !reader.is_eof() {
        let (field_num, wire_type) = reader.read_tag()?;
        match (field_num, wire_type) {
            (1, 2) => symbol = reader.read_string()?,
            (4, 2) => {
                let rel_bytes = reader.read_bytes()?;
                relationships.push(decode_relationship(rel_bytes)?);
            }
            (5, 0) => kind = reader.read_varint()?,
            (6, 2) => display_name = reader.read_string()?,
            (8, 2) => enclosing_symbol = reader.read_string()?,
            (_, wt) => reader.skip_field(wt)?,
        }
    }

    Ok(DecodedScipSymbol {
        symbol,
        kind,
        display_name,
        enclosing_symbol,
        relationships,
    })
}

fn decode_relationship(bytes: &[u8]) -> AppResult<DecodedScipRelationship> {
    let mut reader = ProtoReader::new(bytes);
    let mut symbol = String::new();
    let mut is_reference = false;
    let mut is_implementation = false;
    let mut is_type_definition = false;

    while !reader.is_eof() {
        let (field_num, wire_type) = reader.read_tag()?;
        match (field_num, wire_type) {
            (1, 2) => symbol = reader.read_string()?,
            (2, 0) => is_reference = reader.read_varint()? != 0,
            (3, 0) => is_implementation = reader.read_varint()? != 0,
            (4, 0) => is_type_definition = reader.read_varint()? != 0,
            (_, wt) => reader.skip_field(wt)?,
        }
    }

    Ok(DecodedScipRelationship {
        symbol,
        is_implementation,
        is_reference,
        is_type_definition,
    })
}

fn decode_packed_i32(bytes: &[u8], out: &mut Vec<i32>) -> AppResult<()> {
    let mut reader = ProtoReader::new(bytes);
    while !reader.is_eof() {
        if out.len() >= 8 {
            return Err(AppError::invalid(
                "SCIP range",
                "range contains more than 8 elements",
            ));
        }
        out.push(reader.read_varint()? as i32);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Source coordinate conversion and symbol normalization helpers
// ---------------------------------------------------------------------------

struct LineIndex<'a> {
    text: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(text: &'a str) -> Self {
        let mut line_starts = vec![0usize];
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self { text, line_starts }
    }

    fn line_slice(&self, line: usize) -> Option<(usize, &'a str)> {
        let &start = self.line_starts.get(line)?;
        let end = self
            .line_starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.text.len());
        let slice = self.text.get(start..end)?;
        let trimmed = slice.trim_end_matches(['\r', '\n']);
        Some((start, trimmed))
    }

    fn byte_offset_and_col(
        &self,
        line: usize,
        col: usize,
        encoding: ScipPositionEncoding,
    ) -> Option<(u32, u32)> {
        let (line_start, line_text) = self.line_slice(line)?;
        let (rel_byte, char_col) = match encoding {
            ScipPositionEncoding::Utf8 => {
                let clamped = col.min(line_text.len());
                // Ensure UTF-8 boundary.
                let mut byte_idx = clamped;
                while byte_idx > 0 && !line_text.is_char_boundary(byte_idx) {
                    byte_idx -= 1;
                }
                let char_col = line_text[..byte_idx].chars().count();
                (byte_idx, char_col)
            }
            ScipPositionEncoding::Utf16 => {
                let mut utf16_seen = 0usize;
                let mut byte_idx = 0usize;
                let mut char_col = 0usize;
                for (b_i, ch) in line_text.char_indices() {
                    if utf16_seen >= col {
                        byte_idx = b_i;
                        break;
                    }
                    utf16_seen += ch.len_utf16();
                    byte_idx = b_i + ch.len_utf8();
                    char_col += 1;
                }
                (byte_idx, char_col)
            }
            ScipPositionEncoding::Utf32 => {
                let mut byte_idx = 0usize;
                let mut char_col = 0usize;
                for (b_i, ch) in line_text.char_indices() {
                    if char_col >= col {
                        byte_idx = b_i;
                        break;
                    }
                    byte_idx = b_i + ch.len_utf8();
                    char_col += 1;
                }
                (byte_idx, char_col)
            }
        };
        let abs_byte = u32::try_from(line_start + rel_byte).ok()?;
        let one_based_col = u32::try_from(char_col + 1).ok()?;
        Some((abs_byte, one_based_col))
    }
}

fn scip_range_to_span(
    path: &str,
    range: &[i32],
    encoding: ScipPositionEncoding,
    line_index: &LineIndex<'_>,
) -> Option<SourceSpan> {
    let (sl, sc, el, ec) = match range {
        [l, s, e] if *l >= 0 && *s >= 0 && *e >= 0 => {
            (*l as usize, *s as usize, *l as usize, *e as usize)
        }
        [sl, sc, el, ec] if *sl >= 0 && *sc >= 0 && *el >= 0 && *ec >= 0 => {
            (*sl as usize, *sc as usize, *el as usize, *ec as usize)
        }
        _ => return None,
    };

    let (start_byte, start_col) = line_index.byte_offset_and_col(sl, sc, encoding)?;
    let (end_byte, _) = line_index
        .byte_offset_and_col(el, ec, encoding)
        .unwrap_or((start_byte, start_col));
    let (start, end) = if start_byte <= end_byte {
        (start_byte, end_byte)
    } else {
        (end_byte, start_byte)
    };
    let start_line = u32::try_from(sl + 1).ok()?;
    Some(SourceSpan {
        path: path.to_string(),
        start,
        end,
        start_line,
        start_col,
    })
}

fn normalize_scip_path(raw: &str) -> Option<String> {
    let trimmed = raw.strip_prefix("./").unwrap_or(raw);
    if trimmed.is_empty() || trimmed.contains('\\') || !is_relative_path(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

fn doc_matches_language(doc: &DecodedScipDocument, path: &str, expected: Language) -> bool {
    if !doc.language.is_empty() {
        let lower = doc.language.to_ascii_lowercase();
        return match expected {
            Language::Rust => lower == "rust",
            Language::Python => lower == "python",
            Language::TypeScript => {
                lower == "typescript" || lower == "typescriptreact" || lower == "tsx"
            }
        };
    }
    path_matches_language(path, expected)
}

fn path_matches_language(path: &str, expected: Language) -> bool {
    match expected {
        Language::Rust => path.ends_with(".rs"),
        Language::Python => path.ends_with(".py"),
        Language::TypeScript => {
            path.ends_with(".ts") || path.ends_with(".tsx") || path.ends_with(".mts")
        }
    }
}

fn derive_module_identity(
    path: &str,
    language: Language,
    project: &ProjectId,
) -> (ModuleId, Vec<String>, Option<ModuleId>) {
    let mut segments: Vec<String> = path.split('/').map(ToOwned::to_owned).collect();
    if let Some(last) = segments.last_mut() {
        for ext in [".rs", ".py", ".tsx", ".ts", ".mts"] {
            if let Some(stem) = last.strip_suffix(ext) {
                *last = stem.to_string();
                break;
            }
        }
    }
    // Normalize language-specific directory module files.
    match language {
        Language::Rust => {
            if segments.first().is_some_and(|s| s == "src") && segments.len() > 1 {
                segments.remove(0);
            }
            if segments.last().is_some_and(|s| s == "mod") && segments.len() > 1 {
                segments.pop();
            } else if segments.len() == 1 && (segments[0] == "lib" || segments[0] == "main") {
                segments[0] = "crate".to_string();
            }
        }
        Language::Python => {
            if segments.first().is_some_and(|s| s == "src") && segments.len() > 1 {
                segments.remove(0);
            }
            if segments.last().is_some_and(|s| s == "__init__") && segments.len() > 1 {
                segments.pop();
            }
        }
        Language::TypeScript => {
            if segments.last().is_some_and(|s| s == "index") && segments.len() > 1 {
                segments.pop();
            }
        }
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

fn ensure_parent_modules(
    modules_map: &mut BTreeMap<ModuleId, ModuleRecord>,
    child_id: &ModuleId,
    language: Language,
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
                language,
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

fn is_likely_test_path(path: &str) -> bool {
    path.starts_with("tests/")
        || path.contains("/tests/")
        || path.ends_with("_test.rs")
        || path.ends_with("_test.py")
        || path.ends_with(".test.ts")
        || path.ends_with(".spec.ts")
}

/// Strips volatile package versions from SCIP symbol strings so version bumps do not reset identity.
fn canonical_scip_symbol_id(scip_symbol: &str) -> String {
    // SCIP format: `<scheme> <manager> <package> <version> <descriptors>`
    let parts: Vec<&str> = scip_symbol.splitn(5, ' ').collect();
    if parts.len() == 5 {
        format!("{}:{}:{}", parts[1], parts[2], parts[4])
    } else {
        scip_symbol.to_string()
    }
}

fn external_symbol_key(scip_symbol: &str) -> ExternalSymbolKey {
    let parts: Vec<&str> = scip_symbol.splitn(5, ' ').collect();
    if parts.len() == 5 {
        ExternalSymbolKey {
            package: parts[2].to_string(),
            symbol: parts[4].to_string(),
        }
    } else {
        ExternalSymbolKey {
            package: "external".to_string(),
            symbol: scip_symbol.to_string(),
        }
    }
}

fn classify_scip_symbol_kind(symbol: &str, info: Option<&DecodedScipSymbol>) -> DeclarationKind {
    if let Some(si) = info {
        // SCIP SymbolInformation.Kind constants (from scip.proto)
        match si.kind {
            7 | 49 => return DeclarationKind::Type,   // Class | Struct
            11 => return DeclarationKind::Enum,       // Enum
            15 | 41 => return DeclarationKind::Field, // Field | Property
            17 => return DeclarationKind::Function,   // Function
            21 | 53 => return DeclarationKind::Interface, // Interface | Trait
            26 => return DeclarationKind::Method,     // Method
            80 => return DeclarationKind::Constructor, // Constructor
            55 => return DeclarationKind::Implementation, // Type / Impl
            _ => {}
        }
    }
    if symbol.ends_with("().") {
        if symbol.contains('#') {
            if symbol.ends_with("#__init__().") || symbol.ends_with("]new().") {
                DeclarationKind::Constructor
            } else {
                DeclarationKind::Method
            }
        } else {
            DeclarationKind::Function
        }
    } else if symbol.ends_with('#') {
        DeclarationKind::Type
    } else if symbol.ends_with('.') && symbol.contains('#') {
        DeclarationKind::Field
    } else {
        DeclarationKind::Value
    }
}

fn extract_short_name(symbol: &str, info: Option<&DecodedScipSymbol>) -> String {
    if let Some(si) = info
        && !si.display_name.is_empty()
    {
        return si.display_name.clone();
    }
    let trimmed = symbol
        .trim_end_matches("().")
        .trim_end_matches(['#', '.', '/', ':']);
    trimmed
        .rsplit(['/', '#', '.', ']'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(symbol)
        .to_string()
}

fn infer_scip_owner(
    symbol: &str,
    info_map: &BTreeMap<String, &DecodedScipSymbol>,
) -> Option<String> {
    if let Some(si) = info_map.get(symbol)
        && !si.enclosing_symbol.is_empty()
    {
        return Some(si.enclosing_symbol.clone());
    }
    // Rust inherent impl pattern: `... a/impl#[Counter]inc().` -> `... a/Counter#`
    if let Some(impl_idx) = symbol.find("impl#[") {
        let after = &symbol[impl_idx + "impl#[".len()..];
        if let Some(close_idx) = after.find(']') {
            let type_name = &after[..close_idx];
            if !type_name.contains('<') && !type_name.contains(' ') {
                return Some(format!("{}{}#", &symbol[..impl_idx], type_name));
            }
        }
    }
    // Field/method under type: `... Counter#value.` or `... Counter#inc().` -> `... Counter#`
    if let Some(hash_idx) = symbol.rfind('#')
        && hash_idx + 1 < symbol.len()
    {
        return Some(symbol[..=hash_idx].to_string());
    }
    None
}

fn find_tightest_enclosing_decl(
    start: u32,
    end: u32,
    enclosing: &[(u32, u32, DeclarationId)],
) -> Option<DeclarationId> {
    enclosing
        .iter()
        .filter(|(s, e, _)| *s <= start && end <= *e && *s < *e)
        .min_by_key(|(s, e, _)| e - s)
        .map(|(_, _, id)| id.clone())
}

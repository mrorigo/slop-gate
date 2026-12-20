// Rust guideline compliant 2026-12-20
//! Canonical provider-independent semantic fact schema, validation, and canonicalization.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::path::is_relative_path;

/// Supported schema version for [`SemanticFactBundle`].
pub const SEMANTIC_FACT_SCHEMA_VERSION: u32 = 1;

/// Lowercase hexadecimal BLAKE3 digest.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Digest(pub String);

impl Digest {
    /// Computes a deterministic BLAKE3 digest over raw bytes.
    ///
    /// # Arguments
    /// * `bytes` - Raw input bytes to hash.
    ///
    /// # Returns
    /// A 64-character lowercase hexadecimal BLAKE3 digest.
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self(blake3::hash(bytes).to_hex().to_string())
    }

    /// Returns the digest string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Validates that the digest is a non-empty 64-character lowercase hex string.
    ///
    /// # Errors
    /// Returns [`AppError::Invalid`] if the digest is malformed.
    pub fn validate(&self, subject: &'static str) -> AppResult<()> {
        if self.0.len() != 64
            || !self
                .0
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(AppError::invalid(
                subject,
                format!(
                    "expected 64-char lowercase hex BLAKE3 digest, got {:?}",
                    self.0
                ),
            ));
        }
        Ok(())
    }
}

impl AsRef<str> for Digest {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Stable project identifier within a repository snapshot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(pub String);

/// Stable logical module identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModuleId(pub String);

/// Stable canonical declaration identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeclarationId(pub String);

/// Stable build/toolchain/feature context identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContextId(pub String);

/// Supported semantic analysis languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Rust (`rust-analyzer`).
    Rust,
    /// TypeScript and TSX (`tsrs`).
    TypeScript,
    /// Python (`pyrefly`).
    Python,
}

impl Language {
    /// Returns the canonical lowercase identifier for this language.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Python => "python",
        }
    }
}

/// Provider capability classes advertised in a [`ProviderDescriptor`] and tracked in coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Logical module discovery and import resolution.
    ModuleResolution,
    /// Top-level and nested declaration resolution.
    DeclarationResolution,
    /// Field, property, and method member resolution via receiver types.
    MemberResolution,
    /// Classification of reference access kinds (read, write, borrow, call, reach).
    AccessClassification,
    /// Owner grouping and visibility/export resolution.
    OwnerAndVisibility,
    /// Inheritance, trait implementation, and interface relationships.
    ImplementationRelationships,
    /// Forwarding wrapper and getter classification.
    ForwardingClassification,
    /// Core physical directory/file layout facts.
    PhysicalLayout,
    /// Incremental overlay updates validated against cold builds.
    IncrementalOverlay,
}

/// Metadata identifying the semantic provider and build that emitted a fact bundle.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderDescriptor {
    /// Stable provider identifier (e.g. `rust-analyzer`, `tsrs`, `pyrefly`, `scip-import`).
    pub name: String,
    /// Exact pinned version string or commit hash.
    pub version: String,
    /// Optional binary or build digest for provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_digest: Option<Digest>,
    /// Languages covered by this provider invocation.
    pub languages: BTreeSet<Language>,
    /// Fact capabilities advertised by this provider.
    pub capabilities: BTreeSet<Capability>,
}

/// Content-addressed repository-relative file record inside a [`SemanticFactBundle`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    /// Normalized repository-relative POSIX path.
    pub path: String,
    /// BLAKE3 digest of the exact UTF-8 source bytes.
    pub content_hash: Digest,
    /// Byte length of the source file, used for span bounds validation.
    pub byte_len: u64,
    /// Language of this source file, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
}

/// UTF-8 byte range `[start, end)` relative to a repository-relative file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    /// Normalized repository-relative POSIX path.
    pub path: String,
    /// Inclusive start UTF-8 byte offset.
    pub start: u32,
    /// Exclusive end UTF-8 byte offset.
    pub end: u32,
    /// One-based start line for human/SARIF presentation.
    pub start_line: u32,
    /// One-based start column (UTF-8 character column) for presentation.
    pub start_col: u32,
}

/// Logical module within a project.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleRecord {
    /// Canonical module identifier.
    pub id: ModuleId,
    /// Language of the module.
    pub language: Language,
    /// Owning project identifier.
    pub project: ProjectId,
    /// Language-aware logical module path segments (e.g. `["crate", "storage"]`).
    pub logical_path: Vec<String>,
    /// Optional enclosing parent module identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ModuleId>,
    /// Repository-relative source files belonging to this module.
    pub source_files: Vec<String>,
    /// Whether this module is classified as test code by trusted policy/conventions.
    #[serde(default)]
    pub is_test: bool,
    /// Whether this module is generated code.
    #[serde(default)]
    pub is_generated: bool,
}

/// Semantic category of a [`DeclarationRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclarationKind {
    /// Synthetic module initialization / top-level scope.
    ModuleScope,
    /// Free or module-level function.
    Function,
    /// Method belonging to a type or trait.
    Method,
    /// Constructor or initializer.
    Constructor,
    /// Struct, class, record, or dataclass.
    Type,
    /// Enum or tagged union.
    Enum,
    /// Trait, interface, or protocol.
    Interface,
    /// Trait implementation block.
    Implementation,
    /// Struct/class field or property.
    Field,
    /// Property getter or setter accessor.
    Accessor,
    /// Constant, static, or module variable.
    Value,
    /// Type alias.
    TypeAlias,
}

/// Visibility level of a declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Publicly exported across package/crate boundaries.
    Public,
    /// Visible within the enclosing project/crate/package.
    Internal,
    /// Visible to subclasses/inheritors.
    Protected,
    /// Private to the declaring module or type.
    Private,
    /// Visibility could not be positively established by the provider.
    Unknown,
}

/// Provenance origin of a declaration or reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Directly written in repository source.
    Source,
    /// Generated file (e.g. protobuf/codegen).
    Generated,
    /// Expanded from a macro or compiler synthesis.
    MacroExpansion,
    /// External dependency or stub.
    External,
}

/// Canonical semantic declaration within a module.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclarationRecord {
    /// Canonical declaration identifier.
    pub id: DeclarationId,
    /// Enclosing logical module.
    pub module: ModuleId,
    /// Semantic kind of this declaration.
    pub kind: DeclarationKind,
    /// Unqualified symbol name.
    pub name: String,
    /// Qualified symbol name within its project/module.
    pub qualified_name: String,
    /// Optional owning type/trait/declaration (e.g. struct owning a field or inherent method).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<DeclarationId>,
    /// Positively established visibility.
    pub visibility: Visibility,
    /// Definition span in repository source.
    pub definition: SourceSpan,
    /// Optional body span in repository source (used for structural-mass joins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<SourceSpan>,
    /// Whether this declaration is explicitly exported from its module, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported: Option<bool>,
    /// Target operation if this declaration is positively classified as a forwarding wrapper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwards_to: Option<DeclarationId>,
    /// Target backing field if this declaration is positively classified as a forwarding getter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwards_field: Option<DeclarationId>,
    /// Origin of this declaration.
    pub origin: Origin,
}

/// Key identifying a resolved external (non-repository) symbol.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalSymbolKey {
    /// External package or stdlib name.
    pub package: String,
    /// Provider-normalized symbol identifier.
    pub symbol: String,
}

/// Reason a semantic reference could not be resolved to a unique target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnresolvedReason {
    /// Dynamic typing, `Any`, reflection, or indexed property access.
    Dynamic,
    /// Missing external dependency, stub, or build output.
    MissingDependency,
    /// Unexpanded macro or disabled proc-macro / build script.
    UnexpandedMacro,
    /// Syntax or type error prevented resolution.
    TypeOrSyntaxError,
    /// Provider does not support resolving this syntactic construct.
    ProviderUnsupported,
}

/// Target of a [`ReferenceRecord`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum ReferenceTarget {
    /// Resolved internal repository declaration.
    Internal(DeclarationId),
    /// Resolved external library/stdlib symbol.
    External(ExternalSymbolKey),
    /// Multiple candidate internal declarations (cannot be uniquely resolved).
    Ambiguous(Vec<DeclarationId>),
    /// Unresolved reference with structured cause.
    Unresolved {
        /// Structured reason resolution did not succeed.
        category: UnresolvedReason,
    },
}

/// Positively established semantic relationship kinds for a reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    /// Module or symbol import.
    Import,
    /// Explicit re-export / barrel forwarding.
    ReExport,
    /// Pure type-level reference (annotations, `import type`, `TYPE_CHECKING`).
    TypeReference,
    /// Direct function or method call.
    Call,
    /// Value read of a field or variable.
    Read,
    /// Direct write/assignment to a field or variable.
    Write,
    /// Representation reach through a field or forwarding getter.
    Reach,
    /// Shared borrow (`&self.field`).
    BorrowShared,
    /// Mutable borrow (`&mut self.field`).
    BorrowMutable,
    /// Class/interface inheritance (`extends`).
    Inherit,
    /// Trait/interface implementation (`impl Trait for T`, `implements`).
    Implements,
    /// Reference to a trait/interface bound.
    TraitReference,
}

impl ReferenceKind {
    /// Returns whether this kind represents a runtime (non-type-only) dependency.
    pub fn is_runtime(self) -> bool {
        !matches!(self, Self::TypeReference | Self::TraitReference)
    }
}

/// Confidence / derivation level of a resolved reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// Directly resolved by the semantic provider's type checker / binder.
    Semantic,
    /// Target resolved semantically, access kind refined via verified syntax context.
    SemanticWithSyntaxKind,
    /// Unresolved or ambiguous; retained for coverage accounting.
    Incomplete,
}

/// One directed semantic reference from a repository declaration to a target.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceRecord {
    /// Enclosing source declaration (including synthetic [`DeclarationKind::ModuleScope`]).
    pub from: DeclarationId,
    /// Resolved or unresolved target.
    pub target: ReferenceTarget,
    /// Positively established semantic kinds for this reference.
    pub kinds: BTreeSet<ReferenceKind>,
    /// How this reference was resolved.
    pub resolution: Resolution,
    /// Source site span where the reference occurs.
    pub site: SourceSpan,
    /// Build/target/cfg context under which this reference was resolved.
    pub context: ContextId,
    /// Whether this reference is explicitly marked type-only (e.g. `import type`, `TYPE_CHECKING`).
    #[serde(default)]
    pub type_only: bool,
    /// Whether this reference is dynamic or conditional.
    #[serde(default)]
    pub dynamic_or_conditional: bool,
}

/// Completion state for one scope and capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeStatus {
    /// All relevant sites in scope were analyzed completely.
    Complete,
    /// Some sites were unresolved, ambiguous, or skipped.
    Partial,
    /// Provider does not support this capability for this scope.
    Unsupported,
    /// Scope was excluded by trusted policy.
    ExcludedByTrustedPolicy,
    /// Provider failed operationally for this scope.
    Failed,
    /// Analysis was cancelled before completion.
    Cancelled,
    /// Explicit resource budget was exhausted.
    BudgetExceeded,
}

/// Site-level resolution counts for a [`SemanticCoverage`] record.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct CoverageCounts {
    /// Total sites considered, or `None` if the denominator is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub considered: Option<u64>,
    /// Positively resolved sites.
    pub resolved: u64,
    /// Unresolved sites.
    pub unresolved: u64,
    /// Ambiguous sites.
    pub ambiguous: u64,
}

/// Granular semantic coverage report per project, context, optional file, and capability.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticCoverage {
    /// Project covered by this record.
    pub project: ProjectId,
    /// Build/toolchain context covered by this record.
    pub context: ContextId,
    /// Optional repository-relative file path (`None` indicates project-wide summary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Capability being reported.
    pub capability: Capability,
    /// Completion status.
    pub status: ScopeStatus,
    /// Resolution counts.
    pub counts: CoverageCounts,
    /// Structured explanation when status is not [`ScopeStatus::Complete`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Canonical provider-independent bundle of semantic facts for one snapshot and provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticFactBundle {
    /// Fact bundle schema version; must equal [`SEMANTIC_FACT_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Canonical BLAKE3 digest of the input source snapshot.
    pub snapshot_fingerprint: Digest,
    /// Canonical BLAKE3 digest of the provider/toolchain/dependency context.
    pub context_fingerprint: Digest,
    /// Metadata describing the provider that produced this bundle.
    pub provider: ProviderDescriptor,
    /// Repository-relative files indexed in this bundle.
    pub files: Vec<FileIdentity>,
    /// Logical modules discovered in this bundle.
    pub modules: Vec<ModuleRecord>,
    /// Semantic declarations discovered in this bundle.
    pub declarations: Vec<DeclarationRecord>,
    /// Directed references discovered in this bundle.
    pub references: Vec<ReferenceRecord>,
    /// Per-scope capability coverage records.
    pub coverage: Vec<SemanticCoverage>,
}

impl SemanticFactBundle {
    /// Validates all structural invariants and canonicalizes ordering in place.
    ///
    /// # Errors
    /// Returns [`AppError::Invalid`] if schema version, digests, paths, spans,
    /// duplicate IDs, dangling edges, or parent/owner cycles violate the contract.
    pub fn validate_and_canonicalize(&mut self) -> AppResult<()> {
        self.validate_header()?;
        let file_map = validate_bundle_files(&self.files)?;
        let module_parents = validate_bundle_modules(&mut self.modules, &file_map)?;
        let decl_owners =
            validate_bundle_declarations(&self.declarations, &module_parents, &file_map)?;
        validate_bundle_references(&mut self.references, &decl_owners, &file_map)?;
        validate_bundle_coverage(&self.coverage, &file_map)?;

        // Canonical deterministic ordering across all collections.
        self.files.sort();
        self.modules.sort();
        self.declarations.sort();
        self.references.sort();
        self.references.dedup();
        self.coverage.sort();

        Ok(())
    }

    fn validate_header(&self) -> AppResult<()> {
        if self.schema_version != SEMANTIC_FACT_SCHEMA_VERSION {
            return Err(AppError::invalid(
                "semantic fact bundle",
                format!(
                    "unsupported schema_version {}, expected {}",
                    self.schema_version, SEMANTIC_FACT_SCHEMA_VERSION
                ),
            ));
        }
        self.snapshot_fingerprint.validate("snapshot_fingerprint")?;
        self.context_fingerprint.validate("context_fingerprint")?;
        if self.provider.name.trim().is_empty() || self.provider.version.trim().is_empty() {
            return Err(AppError::invalid(
                "provider descriptor",
                "provider name and version must be non-empty",
            ));
        }
        if let Some(digest) = &self.provider.build_digest {
            digest.validate("provider.build_digest")?;
        }
        Ok(())
    }

    /// Computes a deterministic BLAKE3 digest over the canonical JSON encoding of this bundle.
    ///
    /// Callers should invoke [`Self::validate_and_canonicalize`] before computing the digest.
    ///
    /// # Errors
    /// Returns [`AppError::Persistence`] if serialization fails.
    pub fn canonical_digest(&self) -> AppResult<Digest> {
        let bytes =
            serde_json::to_vec(self).map_err(|error| AppError::Persistence(error.to_string()))?;
        Ok(Digest::of_bytes(&bytes))
    }
}

fn validate_bundle_files(files: &[FileIdentity]) -> AppResult<BTreeMap<String, u64>> {
    let mut file_map: BTreeMap<String, u64> = BTreeMap::new();
    for file in files {
        validate_repo_path(&file.path, "file path")?;
        file.content_hash.validate("file.content_hash")?;
        if file_map.insert(file.path.clone(), file.byte_len).is_some() {
            return Err(AppError::invalid(
                "semantic fact bundle",
                format!("duplicate file identity for {}", file.path),
            ));
        }
    }
    Ok(file_map)
}

fn validate_bundle_modules(
    modules: &mut [ModuleRecord],
    file_map: &BTreeMap<String, u64>,
) -> AppResult<BTreeMap<ModuleId, Option<ModuleId>>> {
    let mut module_parents: BTreeMap<ModuleId, Option<ModuleId>> = BTreeMap::new();
    for module in modules {
        if module.id.0.is_empty() || module.project.0.is_empty() {
            return Err(AppError::invalid(
                "module record",
                "module id and project id must be non-empty",
            ));
        }
        if module.logical_path.is_empty() || module.logical_path.iter().any(String::is_empty) {
            return Err(AppError::invalid(
                "module record",
                format!("module {} has empty logical_path segment", module.id.0),
            ));
        }
        for src in &module.source_files {
            validate_repo_path(src, "module.source_files")?;
            if !file_map.contains_key(src) {
                return Err(AppError::invalid(
                    "module record",
                    format!("module {} references unknown file {}", module.id.0, src),
                ));
            }
        }
        module.source_files.sort();
        module.source_files.dedup();
        if module_parents
            .insert(module.id.clone(), module.parent.clone())
            .is_some()
        {
            return Err(AppError::invalid(
                "semantic fact bundle",
                format!("duplicate module id {}", module.id.0),
            ));
        }
    }
    validate_acyclic_parents(&module_parents, "module parent")?;
    Ok(module_parents)
}

fn validate_bundle_declarations(
    declarations: &[DeclarationRecord],
    module_parents: &BTreeMap<ModuleId, Option<ModuleId>>,
    file_map: &BTreeMap<String, u64>,
) -> AppResult<BTreeMap<DeclarationId, Option<DeclarationId>>> {
    let mut decl_owners: BTreeMap<DeclarationId, Option<DeclarationId>> = BTreeMap::new();
    for decl in declarations {
        if decl.id.0.is_empty() {
            return Err(AppError::invalid(
                "declaration record",
                "declaration id must be non-empty",
            ));
        }
        if !module_parents.contains_key(&decl.module) {
            return Err(AppError::invalid(
                "declaration record",
                format!(
                    "declaration {} references unknown module {}",
                    decl.id.0, decl.module.0
                ),
            ));
        }
        validate_span(&decl.definition, file_map, "declaration.definition")?;
        if let Some(body) = &decl.body {
            validate_span(body, file_map, "declaration.body")?;
        }
        if decl_owners
            .insert(decl.id.clone(), decl.owner.clone())
            .is_some()
        {
            return Err(AppError::invalid(
                "semantic fact bundle",
                format!("duplicate declaration id {}", decl.id.0),
            ));
        }
    }
    validate_acyclic_parents(&decl_owners, "declaration owner")?;
    for decl in declarations {
        if let Some(target) = &decl.forwards_to
            && !decl_owners.contains_key(target)
        {
            return Err(AppError::invalid(
                "declaration record",
                format!(
                    "declaration {} forwards_to unknown declaration {}",
                    decl.id.0, target.0
                ),
            ));
        }
        if let Some(field) = &decl.forwards_field
            && !decl_owners.contains_key(field)
        {
            return Err(AppError::invalid(
                "declaration record",
                format!(
                    "declaration {} forwards_field unknown declaration {}",
                    decl.id.0, field.0
                ),
            ));
        }
    }
    Ok(decl_owners)
}

fn validate_bundle_references(
    references: &mut [ReferenceRecord],
    decl_owners: &BTreeMap<DeclarationId, Option<DeclarationId>>,
    file_map: &BTreeMap<String, u64>,
) -> AppResult<()> {
    for reference in references {
        if reference.context.0.is_empty() {
            return Err(AppError::invalid(
                "reference record",
                "reference context must be non-empty",
            ));
        }
        if !decl_owners.contains_key(&reference.from) {
            return Err(AppError::invalid(
                "reference record",
                format!("reference from unknown declaration {}", reference.from.0),
            ));
        }
        validate_span(&reference.site, file_map, "reference.site")?;
        validate_reference_target(&mut reference.target, decl_owners)?;
    }
    Ok(())
}

fn validate_reference_target(
    target: &mut ReferenceTarget,
    decl_owners: &BTreeMap<DeclarationId, Option<DeclarationId>>,
) -> AppResult<()> {
    match target {
        ReferenceTarget::Internal(target_id) if !decl_owners.contains_key(target_id) => {
            Err(AppError::invalid(
                "reference record",
                format!("reference to unknown declaration {}", target_id.0),
            ))
        }
        ReferenceTarget::External(ext) if ext.package.is_empty() || ext.symbol.is_empty() => {
            Err(AppError::invalid(
                "reference record",
                "external symbol package and symbol must be non-empty",
            ))
        }
        ReferenceTarget::Ambiguous(targets) => {
            if targets.is_empty() {
                return Err(AppError::invalid(
                    "reference record",
                    "ambiguous reference target list must be non-empty",
                ));
            }
            for target_id in targets.iter() {
                if !decl_owners.contains_key(target_id) {
                    return Err(AppError::invalid(
                        "reference record",
                        format!(
                            "ambiguous reference contains unknown declaration {}",
                            target_id.0
                        ),
                    ));
                }
            }
            targets.sort();
            targets.dedup();
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_bundle_coverage(
    coverage: &[SemanticCoverage],
    file_map: &BTreeMap<String, u64>,
) -> AppResult<()> {
    let mut cov_keys: BTreeSet<(ProjectId, ContextId, Option<String>, Capability)> =
        BTreeSet::new();
    for cov in coverage {
        if cov.project.0.is_empty() || cov.context.0.is_empty() {
            return Err(AppError::invalid(
                "semantic coverage",
                "coverage project and context must be non-empty",
            ));
        }
        if let Some(file) = &cov.file {
            validate_repo_path(file, "coverage.file")?;
            if !file_map.contains_key(file) {
                return Err(AppError::invalid(
                    "semantic coverage",
                    format!("coverage references unknown file {}", file),
                ));
            }
        }
        if !cov_keys.insert((
            cov.project.clone(),
            cov.context.clone(),
            cov.file.clone(),
            cov.capability,
        )) {
            return Err(AppError::invalid(
                "semantic coverage",
                format!(
                    "duplicate coverage record for project={}, context={}, capability={:?}",
                    cov.project.0, cov.context.0, cov.capability
                ),
            ));
        }
    }
    Ok(())
}

/// Validates a repository-relative POSIX path, rejecting traversal, backslashes, and control characters.
pub(crate) fn validate_repo_path(path: &str, subject: &'static str) -> AppResult<()> {
    if path.is_empty()
        || path.contains('\\')
        || path.bytes().any(|b| b < 0x20 || b == 0x7f)
        || !is_relative_path(path)
    {
        return Err(AppError::invalid(
            subject,
            format!("invalid repository-relative path {:?}", path),
        ));
    }
    Ok(())
}

fn validate_span(
    span: &SourceSpan,
    file_map: &BTreeMap<String, u64>,
    subject: &'static str,
) -> AppResult<()> {
    validate_repo_path(&span.path, subject)?;
    let Some(&byte_len) = file_map.get(&span.path) else {
        return Err(AppError::invalid(
            subject,
            format!("span references unknown file {}", span.path),
        ));
    };
    if span.start > span.end {
        return Err(AppError::invalid(
            subject,
            format!(
                "span start {} exceeds end {} in {}",
                span.start, span.end, span.path
            ),
        ));
    }
    if u64::from(span.end) > byte_len {
        return Err(AppError::invalid(
            subject,
            format!(
                "span end {} exceeds file length {} in {}",
                span.end, byte_len, span.path
            ),
        ));
    }
    if span.start_line == 0 || span.start_col == 0 {
        return Err(AppError::invalid(
            subject,
            format!("span lines and columns must be 1-based in {}", span.path),
        ));
    }
    Ok(())
}

fn validate_acyclic_parents<K: Ord + Clone>(
    parents: &BTreeMap<K, Option<K>>,
    subject: &'static str,
) -> AppResult<()> {
    // 0 = unvisited, 1 = visiting, 2 = verified acyclic
    let mut state: BTreeMap<K, u8> = BTreeMap::new();
    for start in parents.keys() {
        if state.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }
        let mut chain = Vec::new();
        let mut current = Some(start.clone());
        while let Some(node) = current {
            match state.get(&node).copied().unwrap_or(0) {
                2 => break,
                1 => {
                    return Err(AppError::invalid(
                        subject,
                        "detected cycle in parent/owner hierarchy",
                    ));
                }
                _ => {
                    state.insert(node.clone(), 1);
                    chain.push(node.clone());
                    let Some(parent_opt) = parents.get(&node) else {
                        return Err(AppError::invalid(
                            subject,
                            "dangling parent/owner reference",
                        ));
                    };
                    if let Some(parent) = parent_opt
                        && !parents.contains_key(parent)
                    {
                        return Err(AppError::invalid(
                            subject,
                            "dangling parent/owner reference",
                        ));
                    }
                    current = parent_opt.clone();
                }
            }
        }
        for visited in chain {
            state.insert(visited, 2);
        }
    }
    Ok(())
}

// Rust guideline compliant 2026-12-20
//! Snapshot manifest fingerprinting and injective cross-revision identity matching.

use std::collections::{BTreeMap, BTreeSet};

use crate::api::{ChangeManifest, EntryKind, SourceSnapshot};
use crate::architecture::facts::{DeclarationId, Digest, ModuleId, validate_repo_path};
use crate::error::{AppError, AppResult};

/// Deterministic fingerprint of a complete [`SourceSnapshot`], including paths, kinds, modes, and bytes.
///
/// Rejects invalid paths, duplicate paths, and case-insensitive path collisions.
///
/// # Arguments
/// * `snapshot` - Caller-owned source snapshot.
///
/// # Returns
/// A canonical [`Digest`] binding all snapshot entries.
///
/// # Errors
/// Returns [`AppError::InvalidSnapshot`] if paths are invalid, duplicated, or case-colliding.
pub fn compute_snapshot_fingerprint(snapshot: &SourceSnapshot) -> AppResult<Digest> {
    let mut entries: Vec<(&str, EntryKind, u32, Digest)> =
        Vec::with_capacity(snapshot.entries.len());
    let mut seen_exact: BTreeSet<&str> = BTreeSet::new();
    let mut seen_lower: BTreeMap<String, &str> = BTreeMap::new();

    for entry in &snapshot.entries {
        validate_repo_path(&entry.path, "snapshot entry path")
            .map_err(|e| AppError::InvalidSnapshot(e.to_string()))?;
        if !seen_exact.insert(entry.path.as_str()) {
            return Err(AppError::InvalidSnapshot(format!(
                "duplicate snapshot entry path {:?}",
                entry.path
            )));
        }
        let lower = entry.path.to_ascii_lowercase();
        if let Some(existing) = seen_lower.insert(lower, entry.path.as_str()) {
            return Err(AppError::InvalidSnapshot(format!(
                "case-colliding snapshot paths {:?} and {:?}",
                existing, entry.path
            )));
        }
        entries.push((
            entry.path.as_str(),
            entry.kind,
            entry.mode,
            Digest::of_bytes(&entry.bytes),
        ));
    }

    entries.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = blake3::Hasher::new();
    hasher.update(b"slop-gate-arch-snapshot-v1\0");
    let count = u64::try_from(entries.len())
        .map_err(|_| AppError::InvalidSnapshot("snapshot entry count overflow".to_string()))?;
    hasher.update(&count.to_le_bytes());

    for (path, kind, mode, content_hash) in entries {
        let path_len = u64::try_from(path.len())
            .map_err(|_| AppError::InvalidSnapshot("path length overflow".to_string()))?;
        hasher.update(&path_len.to_le_bytes());
        hasher.update(path.as_bytes());
        let kind_tag: u8 = match kind {
            EntryKind::File => 1,
            EntryKind::Symlink => 2,
            EntryKind::Submodule => 3,
        };
        hasher.update(&[kind_tag]);
        hasher.update(&mode.to_le_bytes());
        hasher.update(content_hash.as_str().as_bytes());
    }

    Ok(Digest(hasher.finalize().to_hex().to_string()))
}

/// Validated injective rename map from head (candidate) IDs to base IDs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenameMap {
    /// Maps candidate repository path -> base repository path.
    pub head_to_base_path: BTreeMap<String, String>,
    /// Maps candidate module ID -> base module ID.
    pub head_to_base_module: BTreeMap<ModuleId, ModuleId>,
    /// Maps candidate declaration ID -> base declaration ID.
    pub head_to_base_declaration: BTreeMap<DeclarationId, DeclarationId>,
}

impl RenameMap {
    /// Builds a validated injective path rename map from a [`ChangeManifest`].
    ///
    /// # Arguments
    /// * `manifest` - Caller-supplied change manifest containing `renamed_from`.
    ///
    /// # Errors
    /// Returns [`AppError::InvalidSnapshot`] if paths are invalid or if two candidate
    /// paths claim to be renamed from the same base path (non-injective).
    pub fn from_change_manifest(manifest: &ChangeManifest) -> AppResult<Self> {
        let mut head_to_base_path = BTreeMap::new();
        let mut used_base_paths = BTreeSet::new();

        for (head_path, base_path) in &manifest.renamed_from {
            validate_repo_path(head_path, "rename head path")
                .map_err(|e| AppError::InvalidSnapshot(e.to_string()))?;
            validate_repo_path(base_path, "rename base path")
                .map_err(|e| AppError::InvalidSnapshot(e.to_string()))?;
            if !used_base_paths.insert(base_path.clone()) {
                return Err(AppError::InvalidSnapshot(format!(
                    "non-injective rename map: multiple candidate paths map to base path {:?}",
                    base_path
                )));
            }
            head_to_base_path.insert(head_path.clone(), base_path.clone());
        }

        Ok(Self {
            head_to_base_path,
            head_to_base_module: BTreeMap::new(),
            head_to_base_declaration: BTreeMap::new(),
        })
    }

    /// Registers a validated injective module rename (`head_id` was `base_id` in baseline).
    ///
    /// # Errors
    /// Returns [`AppError::InvalidSnapshot`] if either side would violate injectivity.
    pub fn insert_module_rename(&mut self, head_id: ModuleId, base_id: ModuleId) -> AppResult<()> {
        if self.head_to_base_module.contains_key(&head_id)
            || self.head_to_base_module.values().any(|b| b == &base_id)
        {
            return Err(AppError::InvalidSnapshot(format!(
                "non-injective module rename {} <- {}",
                head_id.0, base_id.0
            )));
        }
        self.head_to_base_module.insert(head_id, base_id);
        Ok(())
    }

    /// Resolves a candidate module ID to its corresponding baseline module ID, if any.
    ///
    /// Checks explicit module rename map first, then falls back to exact identity match
    /// when `base_modules` contains `head_id` (and `head_id` was not the target of another rename).
    pub fn match_module_to_base<'a>(
        &'a self,
        head_id: &'a ModuleId,
        base_modules: &BTreeSet<ModuleId>,
    ) -> Option<&'a ModuleId> {
        if let Some(base_id) = self.head_to_base_module.get(head_id) {
            return base_modules.contains(base_id).then_some(base_id);
        }
        if base_modules.contains(head_id)
            && !self.head_to_base_module.values().any(|b| b == head_id)
        {
            return Some(head_id);
        }
        None
    }
}

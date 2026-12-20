// Rust guideline compliant 2026-12-20
//! `encapsulation-erosion` differential and absolute rule evaluation (Section 8.5, M09–M14).

use std::collections::{BTreeMap, BTreeSet};

use crate::architecture::facts::{
    DeclarationId, DeclarationKind, DeclarationRecord, ModuleId, ModuleRecord, ReferenceKind,
    ReferenceRecord, ReferenceTarget, SourceSpan, Visibility,
};
use crate::architecture::graph::{DeltaConfidence, DirectedGraph};
use crate::architecture::rules::{ArchSeverity, ArchitectureFinding, stable_finding_fingerprint};
use crate::config::EncapsulationErosionRule;

/// Stable rule identifier for encapsulation erosion.
pub const RULE_ENCAPSULATION_EROSION: &str = "encapsulation-erosion";

/// Classification of an external field access leak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccessLeakKind {
    /// External write or mutable borrow of a field.
    Write,
    /// External representation reach through a field or forwarding getter.
    Reach,
}

impl AccessLeakKind {
    /// Returns the canonical lowercase label (`"write"` or `"reach"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Reach => "reach",
        }
    }
}

/// Deduplicated external access relationship `(consumer_owner, target_field, kind)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccessLeakKey {
    /// External consumer declaration or owning type.
    pub consumer: DeclarationId,
    /// Target field owned by a behavioral abstraction.
    pub field: DeclarationId,
    /// Owning type of `field`.
    pub owner: DeclarationId,
    /// Whether this relationship is a direct write or representation reach.
    pub kind: AccessLeakKind,
}

/// Classifies behavioral abstractions (types with state-using methods and owned/protected state).
pub fn classify_behavioral_abstractions(
    modules: &[ModuleRecord],
    declarations: &[DeclarationRecord],
    references: &[ReferenceRecord],
    exclude_tests: bool,
    exclude_generated: bool,
) -> BTreeSet<DeclarationId> {
    let active_mods: BTreeSet<&ModuleId> = modules
        .iter()
        .filter(|m| (!exclude_tests || !m.is_test) && (!exclude_generated || !m.is_generated))
        .map(|m| &m.id)
        .collect();

    let decl_map: BTreeMap<&DeclarationId, &DeclarationRecord> = declarations
        .iter()
        .filter(|d| active_mods.contains(&d.module))
        .map(|d| (&d.id, d))
        .collect();

    let mut types_with_protected_fields: BTreeSet<DeclarationId> = BTreeSet::new();
    let mut field_owner: BTreeMap<&DeclarationId, &DeclarationId> = BTreeMap::new();
    for decl in decl_map.values() {
        if decl.kind == DeclarationKind::Field
            && let Some(owner) = &decl.owner
            && decl_map.contains_key(owner)
        {
            field_owner.insert(&decl.id, owner);
            if matches!(
                decl.visibility,
                Visibility::Private | Visibility::Protected | Visibility::Internal
            ) {
                types_with_protected_fields.insert(owner.clone());
            }
        }
    }

    // An owner is behavioral if it has at least one method/accessor referencing one of its own fields.
    let mut types_with_state_methods: BTreeSet<DeclarationId> = BTreeSet::new();
    for reference in references {
        let ReferenceTarget::Internal(target_id) = &reference.target else {
            continue;
        };
        let Some(&owner_of_field) = field_owner.get(target_id) else {
            continue;
        };
        if let Some(from_decl) = decl_map.get(&reference.from)
            && matches!(
                from_decl.kind,
                DeclarationKind::Method | DeclarationKind::Accessor | DeclarationKind::Constructor
            )
            && from_decl.owner.as_ref() == Some(owner_of_field)
        {
            types_with_state_methods.insert(owner_of_field.clone());
        }
    }

    types_with_protected_fields
        .intersection(&types_with_state_methods)
        .cloned()
        .collect()
}

/// Configuration for [`collect_encapsulation_leaks`].
#[derive(Debug, Clone, Copy, Default)]
pub struct LeakCollectionOptions<'a> {
    /// Optional declaration graph used when `tangle_insider_compat` is enabled.
    pub decl_graph: Option<&'a DirectedGraph>,
    /// Whether same-tangle entities are treated as insiders (`ts-invariants` compatibility).
    pub tangle_insider_compat: bool,
    /// Exclude test modules.
    pub exclude_tests: bool,
    /// Exclude generated modules.
    pub exclude_generated: bool,
}

/// Collects deduplicated external [`AccessLeakKey`]s and their sample source sites.
pub fn collect_encapsulation_leaks(
    modules: &[ModuleRecord],
    declarations: &[DeclarationRecord],
    references: &[ReferenceRecord],
    protected_owners: &BTreeSet<DeclarationId>,
    options: LeakCollectionOptions<'_>,
) -> BTreeMap<AccessLeakKey, Vec<SourceSpan>> {
    let active_mods: BTreeSet<&ModuleId> = modules
        .iter()
        .filter(|m| {
            (!options.exclude_tests || !m.is_test)
                && (!options.exclude_generated || !m.is_generated)
        })
        .map(|m| &m.id)
        .collect();

    let decl_map: BTreeMap<&DeclarationId, &DeclarationRecord> = declarations
        .iter()
        .filter(|d| active_mods.contains(&d.module))
        .map(|d| (&d.id, d))
        .collect();

    // Optional compatibility mode: map each declaration group to its SCC index.
    let scc_of: BTreeMap<String, usize> = if options.tangle_insider_compat {
        options
            .decl_graph
            .map(|g| {
                g.strongly_connected_components()
                    .into_iter()
                    .enumerate()
                    .flat_map(|(i, comp)| comp.into_iter().map(move |v| (v, i)))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let mut leaks: BTreeMap<AccessLeakKey, Vec<SourceSpan>> = BTreeMap::new();

    for reference in references {
        let ReferenceTarget::Internal(raw_target) = &reference.target else {
            continue;
        };
        let (Some(from_decl), Some(target_decl)) =
            (decl_map.get(&reference.from), decl_map.get(raw_target))
        else {
            continue;
        };
        let Some((field_decl, leak_kind)) = classify_leak_target(target_decl, reference, &decl_map)
        else {
            continue;
        };
        let Some(owner_id) = &field_decl.owner else {
            continue;
        };
        if !protected_owners.contains(owner_id) {
            continue;
        }

        // Insider check: methods/accessors of the same owner are insiders.
        let consumer_owner = from_decl.owner.as_ref().unwrap_or(&from_decl.id);
        if consumer_owner == owner_id {
            continue;
        }

        // Optional ts-invariants compatibility mode: same-tangle entities treated as insiders.
        // Disabled by default so growing a tangle cannot erase an existing leak (M14).
        if options.tangle_insider_compat
            && let (Some(&c_scc), Some(&o_scc)) =
                (scc_of.get(&consumer_owner.0), scc_of.get(&owner_id.0))
            && c_scc == o_scc
        {
            continue;
        }

        let key = AccessLeakKey {
            consumer: consumer_owner.clone(),
            field: field_decl.id.clone(),
            owner: owner_id.clone(),
            kind: leak_kind,
        };
        let sites = leaks.entry(key).or_default();
        if !sites.contains(&reference.site) {
            sites.push(reference.site.clone());
            sites.sort();
        }
    }

    leaks
}

fn classify_leak_target<'a>(
    target_decl: &'a DeclarationRecord,
    reference: &ReferenceRecord,
    decl_map: &BTreeMap<&'a DeclarationId, &'a DeclarationRecord>,
) -> Option<(&'a DeclarationRecord, AccessLeakKind)> {
    if target_decl.kind == DeclarationKind::Field {
        if reference.kinds.contains(&ReferenceKind::Write)
            || reference.kinds.contains(&ReferenceKind::BorrowMutable)
        {
            return Some((target_decl, AccessLeakKind::Write));
        }
        if reference.kinds.contains(&ReferenceKind::Reach) {
            return Some((target_decl, AccessLeakKind::Reach));
        }
        return None;
    }
    if let Some(backed_field_id) = &target_decl.forwards_field
        && let Some(&backed_field) = decl_map.get(backed_field_id)
        && (reference.kinds.contains(&ReferenceKind::Call)
            || reference.kinds.contains(&ReferenceKind::Read)
            || reference.kinds.contains(&ReferenceKind::Reach))
    {
        return Some((backed_field, AccessLeakKind::Reach));
    }
    None
}

/// Evaluates `encapsulation-erosion` differentially with baseline-sticky owner classification (M13).
pub(crate) fn evaluate_encapsulation_erosion(
    base_leaks: &BTreeMap<AccessLeakKey, Vec<SourceSpan>>,
    head_leaks: &BTreeMap<AccessLeakKey, Vec<SourceSpan>>,
    rule: &EncapsulationErosionRule,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };

    let mut new_writers = Vec::new();
    let mut new_reaches = Vec::new();
    for (key, sites) in head_leaks {
        if base_leaks.contains_key(key) {
            continue;
        }
        match key.kind {
            AccessLeakKind::Write => new_writers.push((key, sites)),
            AccessLeakKind::Reach => new_reaches.push((key, sites)),
        }
    }

    let mut findings = Vec::new();
    if new_writers.len() > rule.max_new_external_writers {
        for (key, sites) in new_writers {
            findings.push(build_encapsulation_finding(key, sites, severity, false));
        }
    }
    if new_reaches.len() > rule.max_new_reach_relationships {
        for (key, sites) in new_reaches {
            findings.push(build_encapsulation_finding(key, sites, severity, false));
        }
    }
    findings
}

/// Evaluates absolute `encapsulation-erosion` audit findings (`scan` mode).
pub(crate) fn scan_encapsulation(
    leaks: &BTreeMap<AccessLeakKey, Vec<SourceSpan>>,
    rule: &EncapsulationErosionRule,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };
    leaks
        .iter()
        .map(|(key, sites)| build_encapsulation_finding(key, sites, severity, true))
        .collect()
}

fn build_encapsulation_finding(
    key: &AccessLeakKey,
    sites: &[SourceSpan],
    severity: ArchSeverity,
    is_scan: bool,
) -> ArchitectureFinding {
    let (path, line) = sites
        .first()
        .map(|s| (s.path.clone(), s.start_line as usize))
        .unwrap_or_else(|| ("<declaration>".to_string(), 1));

    let mut props = BTreeMap::new();
    props.insert("consumer".to_string(), key.consumer.0.clone());
    props.insert("owner".to_string(), key.owner.0.clone());
    props.insert("field".to_string(), key.field.0.clone());
    props.insert("access_kind".to_string(), key.kind.as_str().to_string());
    props.insert("site_count".to_string(), sites.len().to_string());

    let mode = if is_scan { "scan" } else { "check" };
    let fingerprint = stable_finding_fingerprint(
        RULE_ENCAPSULATION_EROSION,
        &[&key.consumer.0, &key.field.0, key.kind.as_str(), mode],
    );

    let verb = match key.kind {
        AccessLeakKind::Write => "writes directly to",
        AccessLeakKind::Reach => "reaches into backing representation of",
    };

    ArchitectureFinding {
        rule_id: RULE_ENCAPSULATION_EROSION.to_string(),
        severity,
        path,
        line,
        fingerprint,
        message: format!(
            "Encapsulation erosion: {} {verb} field {} owned by {}",
            key.consumer.0, key.field.0, key.owner.0
        ),
        confidence: DeltaConfidence::Proven,
        related_locations: Vec::new(),
        properties: props,
    }
}
